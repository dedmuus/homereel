use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use walkdir::WalkDir;

pub const VIDEO_TYPES: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "ts", "m2ts", "mts", "flv",
    "3gp",
];
const IMAGE_TYPES: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];

/// What a file is. It is worked out from the name, so it is not stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Image,
    Gif,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Self::Video, Self::Image, Self::Gif];

    /// `None` for files the app does not show.
    pub fn of(file: &Path) -> Option<Self> {
        let end = file.extension()?.to_str()?.to_ascii_lowercase();
        let end = end.as_str();
        match end {
            "gif" => Some(Self::Gif),
            _ if VIDEO_TYPES.contains(&end) => Some(Self::Video),
            _ if IMAGE_TYPES.contains(&end) => Some(Self::Image),
            _ => None,
        }
    }
}

const GROUP: usize = 100;
const EDGE: u64 = 64 * 1024;

/// A drive id and a path in it, with letter case removed the way SQLite's NOCASE does.
pub type Place = (i64, String);

pub fn place(drive: i64, path: &str) -> Place {
    (drive, path.to_ascii_lowercase())
}

/// True if `folder` holds `path` at any depth. An empty folder is the whole drive.
pub fn holds(folder: &str, path: &str) -> bool {
    folder.is_empty()
        || (path.len() > folder.len()
            && path.as_bytes()[folder.len()] == b'\\'
            && path.as_bytes()[..folder.len()].eq_ignore_ascii_case(folder.as_bytes()))
}

#[derive(Clone, Debug)]
pub struct Root {
    pub drive: i64,
    /// The drive's root now, such as `E:\`.
    pub base: PathBuf,
    pub path: String,
}

/// What the scanner needs to know before it starts, so it never touches the database.
pub struct Plan {
    pub roots: Vec<Root>,
    /// Size, date, and whether the fingerprint is known, for every saved video.
    pub known: HashMap<Place, (u64, i64, bool)>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub drive: i64,
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified_at: i64,
    /// Only for new and changed files.
    pub fingerprint: Option<[u8; 32]>,
}

#[derive(Default)]
pub struct Outcome {
    pub roots: Vec<Root>,
    pub seen: HashSet<Place>,
    /// Folders and files that exist but could not be read.
    pub unreadable: HashSet<Place>,
}

/// Reads one file's details, or `None` if the app does not show its type or it cannot be read.
pub fn look_at(root: &Root, file: &Path, known: Option<&(u64, i64, bool)>) -> Option<Found> {
    Kind::of(file)?;
    let data = file.metadata().ok()?;
    let modified = data.modified().ok()?;
    let modified_at = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let unchanged = known.is_some_and(|k| *k == (data.len(), modified_at, true));
    Some(Found {
        drive: root.drive,
        path: file.strip_prefix(&root.base).ok()?.to_str()?.to_string(),
        name: file.file_stem()?.to_str()?.to_string(),
        size: data.len(),
        modified_at,
        fingerprint: (!unchanged).then(|| fingerprint(file).ok()).flatten(),
    })
}

/// A checksum of the size and the first and last 64 KB.
pub fn fingerprint(file: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(file)?;
    let size = file.metadata()?.len();
    let mut hash = blake3::Hasher::new();
    hash.update(&size.to_le_bytes());
    let mut data = Vec::new();
    if size <= 2 * EDGE {
        file.read_to_end(&mut data)?;
    } else {
        (&mut file).take(EDGE).read_to_end(&mut data)?;
        file.seek(SeekFrom::End(-(EDGE as i64)))?;
        file.read_to_end(&mut data)?;
    }
    hash.update(&data);
    Ok(*hash.finalize().as_bytes())
}

/// Walks the folders and hands over what it finds in groups. Links are not followed.
pub fn scan(plan: Plan, mut found: impl FnMut(Vec<Found>)) -> Outcome {
    let mut outcome = Outcome {
        roots: plan.roots.clone(),
        ..Default::default()
    };
    let mut group = Vec::new();
    for root in &plan.roots {
        let start = root.base.join(&root.path);
        match start.try_exists() {
            // The folder is gone, so everything in it is missing.
            Ok(false) => continue,
            Ok(true) => {}
            Err(_) => {
                outcome.unreadable.insert(place(root.drive, &root.path));
                continue;
            }
        }
        for entry in WalkDir::new(&start) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    let path = e.path().unwrap_or(&start);
                    let path = path
                        .strip_prefix(&root.base)
                        .unwrap_or(Path::new(&root.path));
                    log::warn!("could not read {}: {e}", path.display());
                    outcome
                        .unreadable
                        .insert(place(root.drive, &path.to_string_lossy()));
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let Some(path) = entry
                .path()
                .strip_prefix(&root.base)
                .ok()
                .and_then(|p| p.to_str())
            else {
                continue;
            };
            let key = place(root.drive, path);
            let Some(file) = look_at(root, entry.path(), plan.known.get(&key)) else {
                // A known video that could not be opened is not the same as a missing one.
                outcome.unreadable.insert(key);
                continue;
            };
            outcome.seen.insert(key);
            group.push(file);
            if group.len() == GROUP {
                found(std::mem::take(&mut group));
            }
        }
    }
    if !group.is_empty() {
        found(group);
    }
    outcome
}

impl Outcome {
    /// True if the scan proves that the file is no longer there.
    pub fn is_gone(&self, drive: i64, path: &str) -> bool {
        let covered = self
            .roots
            .iter()
            .any(|r| r.drive == drive && holds(&r.path, path));
        if !covered || self.seen.contains(&place(drive, path)) {
            return false;
        }
        let mut at = Some(path);
        while let Some(p) = at {
            if self.unreadable.contains(&place(drive, p)) {
                return false;
            }
            at = match p.rfind('\\') {
                Some(i) => Some(&p[..i]),
                None if p.is_empty() => None,
                None => Some(""),
            };
        }
        true
    }
}
