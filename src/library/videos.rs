use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use rusqlite::Row;
use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::HSTRING;

use super::Store;
use super::scanner::{Kind, holds};
use crate::error::Result;
use crate::settings::Sort;

/// What a list shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    All,
    /// A drive id and a path in it.
    Folder(i64, String),
    Playlist(i64),
}

/// Which files a page shows, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub source: Source,
    /// Videos, images, and GIFs are kept apart. `None` shows them together.
    pub kind: Option<Kind>,
    pub sort: Sort,
    pub search: String,
    /// One section per subfolder. Off puts everything below the folder in one list.
    pub grouped: bool,
}

impl Query {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            kind: None,
            sort: Sort::Name,
            search: String::new(),
            grouped: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    /// The kind asked for, or the first one the source has if it has none of that kind.
    pub kind: Option<Kind>,
    /// Files of each kind before the search, in the order of `Kind::ALL`.
    pub counts: [usize; 3],
    pub sections: Vec<Section>,
    /// Folders whose name matches the search.
    pub folders: Vec<FoundFolder>,
}

/// A folder that a search found.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundFolder {
    pub drive: i64,
    pub path: String,
    pub name: String,
    /// The name of the folder it is in. Empty at the top of a drive.
    pub inside: String,
    /// Files of the kind shown, in it and below it.
    pub count: usize,
}

/// One file in the library: a video, an image, or a GIF.
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub id: i64,
    /// Set only in a playlist, where it identifies the entry.
    pub item: Option<i64>,
    pub drive: i64,
    pub path: String,
    pub name: String,
    pub size: i64,
    pub modified_at: i64,
    pub duration: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub added_at: i64,
    pub custom_image: bool,
    pub thumb_failures: i64,
    pub position: Option<i64>,
    pub finished: bool,
    pub last_watched_at: i64,
    pub state: State,
    /// Where the file is now. `None` while the drive is not connected.
    pub file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Available,
    Offline,
    /// Not found on a connected drive, or outside every selected folder.
    Missing,
}

impl Video {
    pub fn is_playable(&self) -> bool {
        self.state == State::Available
    }

    pub fn kind(&self) -> Kind {
        Kind::of(Path::new(&self.path)).unwrap_or(Kind::Video)
    }

    /// Where playback should start.
    pub fn resume_at(&self) -> i64 {
        match self.position {
            Some(position) if !self.finished => position,
            _ => 0,
        }
    }
}

/// One part of a folder page. `folder` is `None` for videos outside any subfolder.
#[derive(Clone, Debug)]
pub struct Section {
    pub title: String,
    pub folder: Option<String>,
    pub videos: Vec<Video>,
}

const COLUMNS: &str = "v.id, v.drive_id, v.path, v.name, v.size, v.modified_at, v.duration, \
    v.width, v.height, v.video_codec, v.audio_codec, v.added_at, v.custom_image, \
    v.thumb_failures, w.position, w.finished, w.last_watched_at, v.missing";

impl Store {
    fn read_video(&self, r: &Row) -> rusqlite::Result<Video> {
        let (drive, path): (i64, String) = (r.get(1)?, r.get(2)?);
        let root = self.root_of(drive);
        let missing: bool = r.get(17)?;
        let state = if missing || !self.is_selected(drive, &path) {
            State::Missing
        } else if root.is_none() {
            State::Offline
        } else {
            State::Available
        };
        Ok(Video {
            id: r.get(0)?,
            item: None,
            drive,
            file: root.map(|root| root.join(&path)),
            path,
            name: r.get(3)?,
            size: r.get(4)?,
            modified_at: r.get(5)?,
            duration: r.get(6)?,
            width: r.get(7)?,
            height: r.get(8)?,
            video_codec: r.get(9)?,
            audio_codec: r.get(10)?,
            added_at: r.get(11)?,
            custom_image: r.get(12)?,
            thumb_failures: r.get(13)?,
            position: r.get(14)?,
            finished: r.get::<_, Option<bool>>(15)?.unwrap_or(false),
            last_watched_at: r.get::<_, Option<i64>>(16)?.unwrap_or(0),
            state,
        })
    }

    /// Every video in a selected folder that is not missing, in no particular order.
    pub fn visible_videos(&self) -> Result<Vec<Video>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM videos v LEFT JOIN watch_state w ON w.video_id = v.id
             WHERE v.missing = 0"
        ))?;
        let videos = query.query_map([], |r| self.read_video(r))?;
        let videos: Vec<Video> = videos.collect::<rusqlite::Result<_>>()?;
        Ok(videos
            .into_iter()
            .filter(|v| v.state != State::Missing)
            .collect())
    }

    pub fn video(&self, id: i64) -> Result<Option<Video>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM videos v LEFT JOIN watch_state w ON w.video_id = v.id
             WHERE v.id = ?1"
        ))?;
        let mut found = query.query_map([id], |r| self.read_video(r))?;
        Ok(found.next().transpose()?)
    }

    /// Everything on a page as one run, in the order shown.
    pub fn list(&self, query: &Query) -> Result<Vec<Video>> {
        let sections = self.page(query)?.sections;
        Ok(sections.into_iter().flat_map(|s| s.videos).collect())
    }

    /// A playlist keeps its own order and shows missing videos.
    pub fn page(&self, query: &Query) -> Result<Page> {
        let mut videos = match &query.source {
            Source::Playlist(id) => self.playlist_videos(*id)?,
            _ => self.visible_videos()?,
        };
        if let Source::Folder(drive, folder) = &query.source {
            videos.retain(|v| v.drive == *drive && holds(folder, &v.path));
        }
        let (kind, counts) = keep_kind(&mut videos, query.kind);
        let folders = self.find_folders(&videos, query);
        keep_matches(&mut videos, &query.search);
        if !matches!(query.source, Source::Playlist(_)) {
            sort_videos(&mut videos, query.sort);
        }
        let sections = match &query.source {
            Source::Folder(_, folder) if query.grouped => split(folder, videos),
            _ => vec![Section {
                title: String::new(),
                folder: None,
                videos,
            }],
        };
        Ok(Page {
            kind,
            counts,
            sections,
            folders,
        })
    }

    /// The folders of these videos that match the search, A to Z.
    fn find_folders(&self, videos: &[Video], query: &Query) -> Vec<FoundFolder> {
        let words = words(&query.search);
        if words.is_empty() || matches!(query.source, Source::Playlist(_)) {
            return Vec::new();
        }
        let shown = |drive, path: &str| match &query.source {
            Source::Folder(_, folder) => holds(folder, path),
            _ => self.is_selected(drive, path),
        };
        // `None` is a folder that does not match.
        let mut seen: HashMap<(i64, String), Option<FoundFolder>> = HashMap::new();
        for video in videos {
            for (end, _) in video.path.match_indices('\\') {
                let path = &video.path[..end];
                let found = seen
                    .entry((video.drive, path.to_ascii_lowercase()))
                    .or_insert_with(|| {
                        let (above, name) = path.rsplit_once('\\').unwrap_or(("", path));
                        let matches = has_words(name, &words) && shown(video.drive, path);
                        matches.then(|| FoundFolder {
                            drive: video.drive,
                            path: path.into(),
                            name: name.into(),
                            inside: above.rsplit('\\').next().unwrap_or_default().into(),
                            count: 0,
                        })
                    });
                if let Some(found) = found {
                    found.count += 1;
                }
            }
        }
        let mut found: Vec<FoundFolder> = seen.into_values().flatten().collect();
        found.sort_by(|a, b| compare_names(&a.name, &b.name).then_with(|| a.path.cmp(&b.path)));
        found
    }

    fn playlist_videos(&self, id: i64) -> Result<Vec<Video>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT {COLUMNS}, i.id FROM playlist_items i JOIN videos v ON v.id = i.video_id
             LEFT JOIN watch_state w ON w.video_id = v.id
             WHERE i.playlist_id = ?1 ORDER BY i.sort_order, i.id"
        ))?;
        let videos = query.query_map([id], |r| {
            let mut video = self.read_video(r)?;
            video.item = Some(r.get(18)?);
            Ok(video)
        })?;
        Ok(videos.collect::<rusqlite::Result<_>>()?)
    }

    /// Connected videos that still need details or a thumbnail, newest first.
    pub fn unprepared(&self) -> Result<Vec<Video>> {
        let mut videos = self.visible_videos()?;
        videos.retain(|v| v.is_playable() && self.needs_work(v));
        videos.sort_by_key(|v| std::cmp::Reverse(v.added_at));
        Ok(videos)
    }
}

/// Keeps one kind. If there is nothing of that kind, keeps the first kind there is.
pub fn keep_kind(videos: &mut Vec<Video>, wanted: Option<Kind>) -> (Option<Kind>, [usize; 3]) {
    let counts = Kind::ALL.map(|k| videos.iter().filter(|v| v.kind() == k).count());
    let has = |k: Kind| counts[k as usize] > 0;
    let kind = wanted.map(|w| {
        let first = Kind::ALL.into_iter().find(|k| has(*k));
        if has(w) { w } else { first.unwrap_or(w) }
    });
    if let Some(kind) = kind {
        videos.retain(|v| v.kind() == kind);
    }
    (kind, counts)
}

/// Files directly in the folder first, then one section per subfolder.
fn split(folder: &str, videos: Vec<Video>) -> Vec<Section> {
    let start = if folder.is_empty() {
        0
    } else {
        folder.len() + 1
    };
    let mut loose = Vec::new();
    let mut below: BTreeMap<String, Section> = BTreeMap::new();
    for video in videos {
        match video.path[start..].split_once('\\') {
            None => loose.push(video),
            Some((name, _)) => below
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| Section {
                    title: name.to_string(),
                    folder: Some(video.path[..start + name.len()].to_string()),
                    videos: Vec::new(),
                })
                .videos
                .push(video),
        }
    }
    let mut below: Vec<Section> = below.into_values().collect();
    below.sort_by(|a, b| natural(&HSTRING::from(&a.title), &HSTRING::from(&b.title)));
    let mut sections = Vec::new();
    if !loose.is_empty() {
        sections.push(Section {
            title: String::new(),
            folder: None,
            videos: loose,
        });
    }
    sections.extend(below);
    sections
}

fn words(search: &str) -> Vec<String> {
    search
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .collect()
}

fn has_words(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w))
}

fn keep_matches(videos: &mut Vec<Video>, search: &str) {
    let words = words(search);
    if !words.is_empty() {
        videos.retain(|v| has_words(&v.name, &words));
    }
}

/// The order File Explorer uses, so "Clip 2" comes before "Clip 10".
fn natural(a: &HSTRING, b: &HSTRING) -> Ordering {
    // SAFETY: both strings live through the call.
    unsafe { StrCmpLogicalW(a, b) }.cmp(&0)
}

/// The same order for two plain names.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    natural(&HSTRING::from(a), &HSTRING::from(b))
}

/// Names go A to Z. Everything else puts the newest, longest, or largest first.
fn sort_videos(videos: &mut Vec<Video>, sort: Sort) {
    let mut named: Vec<(HSTRING, Video)> = videos
        .drain(..)
        .map(|v| (HSTRING::from(&v.name), v))
        .collect();
    named.sort_by(|(a_name, a), (b_name, b)| {
        let by = match sort {
            Sort::Name => Ordering::Equal,
            Sort::Added => b.added_at.cmp(&a.added_at),
            Sort::Modified => b.modified_at.cmp(&a.modified_at),
            Sort::Length => b.duration.cmp(&a.duration),
            Sort::Size => b.size.cmp(&a.size),
        };
        by.then_with(|| natural(a_name, b_name))
            .then_with(|| a.id.cmp(&b.id))
    });
    videos.extend(named.into_iter().map(|(_, v)| v));
}
