pub mod dates;
pub mod db;
pub mod drives;
pub mod home;
pub mod playlists;
pub mod scanner;
pub mod videos;
pub mod views;
pub mod watch_state;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension};

use crate::error::{AppError, Result};
use crate::media::probe::Details;
use crate::paths::{AppPaths, LARGE, SMALL};
use crate::settings::Settings;
use drives::{Drive, DriveSource};
use scanner::{Found, Outcome, Plan, Root, holds, place};
use videos::{State, Video};

/// After this many failures, a video shows a plain icon until its file changes.
pub const MAX_FAILURES: i64 = 2;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: i64,
    pub drive: i64,
    pub path: String,
    pub title: String,
    /// The full path, or the drive's name while it is not connected.
    pub shown: String,
    pub state: State,
}

/// The library's data. The library thread owns it. Tests use it directly.
pub struct Store {
    db: Connection,
    paths: AppPaths,
    connected: Vec<Drive>,
    /// Drive ids and their roots now.
    roots: HashMap<i64, PathBuf>,
    /// Drive id and path of every selected folder.
    selected: Vec<(i64, String)>,
    /// Videos whose row was removed, so their jobs can be cancelled.
    removed: Vec<i64>,
}

impl Store {
    pub fn open(paths: AppPaths, connected: Vec<Drive>) -> Result<Self> {
        Self::with(db::open(&paths)?, paths, connected)
    }

    pub fn with(db: Connection, paths: AppPaths, connected: Vec<Drive>) -> Result<Self> {
        let mut store = Self {
            db,
            paths,
            connected: Vec::new(),
            roots: HashMap::new(),
            selected: Vec::new(),
            removed: Vec::new(),
        };
        store.read_selected()?;
        store.set_drives(connected)?;
        Ok(store)
    }

    pub fn db(&mut self) -> &mut Connection {
        &mut self.db
    }

    pub fn settings(&self) -> Result<Settings> {
        Settings::read(&self.db)
    }

    pub fn save_settings(&mut self, settings: &Settings) -> Result<()> {
        settings.save(&mut self.db)
    }

    /// True if a drive the library uses was connected since the last call.
    pub fn set_drives(&mut self, connected: Vec<Drive>) -> Result<bool> {
        let known: Vec<(i64, u32)> = self
            .db
            .prepare("SELECT id, volume_serial FROM drives")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut roots = HashMap::new();
        for (id, serial) in known {
            if let Some(drive) = connected.iter().find(|d| d.serial == serial) {
                roots.insert(id, drive.root.clone());
                self.db.execute(
                    "UPDATE drives SET label = ?2 WHERE id = ?1 AND label <> ?2",
                    (id, &drive.label),
                )?;
            }
        }
        let arrived = roots.keys().any(|id| !self.roots.contains_key(id));
        self.roots = roots;
        self.connected = connected;
        Ok(arrived)
    }

    fn root_of(&self, drive: i64) -> Option<&PathBuf> {
        self.roots.get(&drive)
    }

    fn read_selected(&mut self) -> Result<()> {
        self.selected = self
            .db
            .prepare("SELECT drive_id, path FROM folders")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(())
    }

    /// True if a path is a selected folder or inside one.
    fn is_selected(&self, drive: i64, path: &str) -> bool {
        self.selected.iter().any(|(d, folder)| {
            *d == drive && (folder.eq_ignore_ascii_case(path) || holds(folder, path))
        })
    }

    /// Splits a full path into a saved drive and the path in it.
    pub fn locate(&mut self, full: &Path) -> Result<(i64, String)> {
        let outside = || AppError::Io(format!("{} is not on a drive in this PC", full.display()));
        let drive = self
            .connected
            .iter()
            .find(|d| full.starts_with(&d.root))
            .cloned()
            .ok_or_else(outside)?;
        let path = full.strip_prefix(&drive.root).map_err(|_| outside())?;
        // Windows accepts both slashes, but saved paths only use one.
        let path = path.to_str().ok_or_else(outside)?.replace('/', "\\");
        self.db.execute(
            "INSERT INTO drives (volume_serial, label) VALUES (?1, ?2)
             ON CONFLICT (volume_serial) DO UPDATE SET label = excluded.label",
            (drive.serial, &drive.label),
        )?;
        let id = self.db.query_row(
            "SELECT id FROM drives WHERE volume_serial = ?1",
            [drive.serial],
            |r| r.get(0),
        )?;
        self.roots.insert(id, drive.root);
        Ok((id, path))
    }

    pub fn folder_title(&self, drive: i64, path: &str) -> String {
        match path.rsplit('\\').next() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => self.drive_title(drive),
        }
    }

    fn drive_title(&self, drive: i64) -> String {
        let label: String = self
            .db
            .query_row("SELECT label FROM drives WHERE id = ?1", [drive], |r| {
                r.get(0)
            })
            .unwrap_or_default();
        let label = if label.is_empty() {
            "Drive".to_string()
        } else {
            label
        };
        match self.root_of(drive) {
            Some(root) => format!(
                "{label} ({})",
                root.display().to_string().trim_end_matches('\\')
            ),
            None => label,
        }
    }

    pub fn folders(&self) -> Result<Vec<Folder>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, drive_id, path FROM folders ORDER BY added_at, id")?;
        let rows = query.query_map([], |r| {
            let (id, drive, path): (i64, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let full = self.root_of(drive).map(|root| root.join(&path));
            let (state, shown) = match full {
                None => (
                    State::Offline,
                    format!("{} on {}", path, self.drive_title(drive)),
                ),
                Some(full) => (
                    if full.is_dir() {
                        State::Available
                    } else {
                        State::Missing
                    },
                    full.display().to_string(),
                ),
            };
            Ok(Folder {
                id,
                drive,
                title: self.folder_title(drive, &path),
                path,
                shown,
                state,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Selects a folder. Gives its drive and path. Selecting it again changes nothing.
    pub fn add_folder(&mut self, full: &Path) -> Result<(i64, String)> {
        if !full.is_dir() {
            return Err(AppError::Io(format!("{} is not a folder", full.display())));
        }
        let (drive, path) = self.locate(full)?;
        self.db.execute(
            "INSERT INTO folders (drive_id, path, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT DO NOTHING",
            (drive, &path, now_ms()),
        )?;
        self.read_selected()?;
        Ok((drive, path))
    }

    /// How many shown videos would be hidden by removing this folder.
    pub fn folder_loss(&self, id: i64) -> Result<usize> {
        let (drive, path): (i64, String) = self.db.query_row(
            "SELECT drive_id, path FROM folders WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let others: Vec<_> = self
            .selected
            .iter()
            .filter(|(d, p)| !(*d == drive && p.eq_ignore_ascii_case(&path)))
            .collect();
        Ok(self
            .visible_videos()?
            .iter()
            .filter(|v| v.drive == drive && holds(&path, &v.path))
            .filter(|v| {
                !others
                    .iter()
                    .any(|(d, p)| *d == v.drive && holds(p, &v.path))
            })
            .count())
    }

    /// Hides the folder's videos. All saved data stays, so adding it again restores everything.
    pub fn remove_folder(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM folders WHERE id = ?1", [id])?;
        self.read_selected()
    }

    /// What a scan of every connected folder needs.
    pub fn scan_plan(&self) -> Result<Plan> {
        let roots = self
            .selected
            .iter()
            // A folder inside another selected one is covered by it.
            .filter(|(d, p)| {
                !self
                    .selected
                    .iter()
                    .any(|(od, op)| od == d && op != p && holds(op, p))
            })
            .filter_map(|(drive, path)| {
                Some(Root {
                    drive: *drive,
                    base: self.root_of(*drive)?.clone(),
                    path: path.clone(),
                })
            })
            .collect();
        let known = self
            .db
            .prepare(
                "SELECT drive_id, path, size, modified_at, fingerprint IS NOT NULL FROM videos",
            )?
            .query_map([], |r| {
                let path: String = r.get(1)?;
                Ok((
                    place(r.get(0)?, &path),
                    (r.get::<_, i64>(2)? as u64, r.get(3)?, r.get(4)?),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Plan { roots, known })
    }

    /// Saves a group of scanned files.
    pub fn apply_found(&mut self, found: &[Found]) -> Result<()> {
        let mut changed = Vec::new();
        let change = self.db.transaction()?;
        for file in found {
            let size = file.size as i64;
            let print = file.fingerprint.as_ref().map(|f| f.as_slice());
            let saved: Option<(i64, i64, i64, bool)> = change
                .prepare_cached(
                    "SELECT id, size, modified_at, custom_image FROM videos
                     WHERE drive_id = ?1 AND path = ?2",
                )?
                .query_row((file.drive, &file.path), |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()?;
            match saved {
                None => {
                    change
                        .prepare_cached(
                            "INSERT INTO videos
                             (drive_id, path, name, size, modified_at, fingerprint, added_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        )?
                        .execute((
                            file.drive,
                            &file.path,
                            &file.name,
                            size,
                            file.modified_at,
                            print,
                            now_ms(),
                        ))?;
                }
                Some((id, old_size, old_date, custom))
                    if (old_size, old_date) != (size, file.modified_at) =>
                {
                    change.execute(
                        "UPDATE videos SET path = ?2, name = ?3, size = ?4, modified_at = ?5,
                             fingerprint = ?6, duration = NULL, width = NULL, height = NULL,
                             video_codec = NULL, audio_codec = NULL, thumb_failures = 0, missing = 0
                         WHERE id = ?1",
                        (id, &file.path, &file.name, size, file.modified_at, print),
                    )?;
                    if !custom {
                        changed.push(id);
                    }
                }
                Some((id, ..)) => {
                    change
                        .prepare_cached(
                            "UPDATE videos SET path = ?2, name = ?3, missing = 0,
                                 fingerprint = COALESCE(?4, fingerprint)
                             WHERE id = ?1
                                 AND (missing = 1 OR path <> ?2 COLLATE BINARY OR ?4 IS NOT NULL)",
                        )?
                        .execute((id, &file.path, &file.name, print))?;
                }
            }
        }
        change.commit()?;
        for id in changed {
            self.paths.remove_images(id);
        }
        Ok(())
    }

    /// Marks videos the scan proved are gone, then recognizes moved ones.
    /// `connected` is checked again, because a drive can be pulled out during a scan.
    pub fn finish_scan(&mut self, outcome: &Outcome, connected: Vec<Drive>) -> Result<()> {
        self.set_drives(connected)?;
        let here: Vec<(i64, i64, String)> = self
            .db
            .prepare("SELECT id, drive_id, path FROM videos WHERE missing = 0")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let gone: Vec<i64> = here
            .into_iter()
            .filter(|(_, drive, path)| {
                self.roots.contains_key(drive) && outcome.is_gone(*drive, path)
            })
            .map(|(id, ..)| id)
            .collect();
        let change = self.db.transaction()?;
        for id in gone {
            change.execute("UPDATE videos SET missing = 1 WHERE id = ?1", [id])?;
        }
        change.commit()?;
        self.match_moves()
    }

    /// Hides a video whose file is gone. It keeps its playlists and position, and a scan that
    /// finds the file again shows it again.
    pub fn mark_missing(&mut self, video: i64) -> Result<()> {
        self.db
            .execute("UPDATE videos SET missing = 1 WHERE id = ?1", [video])?;
        Ok(())
    }

    fn match_moves(&mut self) -> Result<()> {
        // Exactly one missing and one present video with the same content, found in that order.
        let pairs: Vec<(i64, i64)> = self
            .db
            .prepare(
                "SELECT MAX(CASE WHEN missing = 1 THEN id END), MAX(CASE WHEN missing = 0 THEN id END)
                 FROM videos WHERE fingerprint IS NOT NULL
                 GROUP BY size, fingerprint
                 HAVING SUM(missing = 1) = 1 AND SUM(missing = 0) = 1
                     AND MAX(CASE WHEN missing = 0 THEN added_at END)
                         > MAX(CASE WHEN missing = 1 THEN added_at END)",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (old, new) in pairs {
            self.merge(old, new)?;
        }
        Ok(())
    }

    /// The old row takes over the new row's place, and keeps its id and everything saved.
    fn merge(&mut self, old: i64, new: i64) -> Result<()> {
        let change = self.db.transaction()?;
        let custom = |id: i64| -> rusqlite::Result<bool> {
            change.query_row("SELECT custom_image FROM videos WHERE id = ?1", [id], |r| {
                r.get(0)
            })
        };
        let take_image = !custom(old)? && custom(new)?;
        change.execute(
            "UPDATE playlist_items SET video_id = ?1 WHERE video_id = ?2",
            (old, new),
        )?;
        change.execute(
            "INSERT INTO watch_state (video_id, position, last_watched_at, finished)
             SELECT ?1, position, last_watched_at, finished FROM watch_state WHERE video_id = ?2
             ON CONFLICT (video_id) DO UPDATE SET position = excluded.position,
                 last_watched_at = excluded.last_watched_at, finished = excluded.finished
             WHERE excluded.last_watched_at > last_watched_at",
            (old, new),
        )?;
        let (drive, path, name, date): (i64, String, String, i64) = change.query_row(
            "SELECT drive_id, path, name, modified_at FROM videos WHERE id = ?1",
            [new],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        change.execute(
            "UPDATE OR IGNORE views SET video_id = ?1 WHERE video_id = ?2",
            (old, new),
        )?;
        change.execute("DELETE FROM videos WHERE id = ?1", [new])?;
        change.execute(
            "UPDATE videos SET drive_id = ?2, path = ?3, name = ?4, modified_at = ?5, missing = 0,
                 custom_image = custom_image OR ?6
             WHERE id = ?1",
            (old, drive, path, name, date, take_image),
        )?;
        change.commit()?;
        if take_image {
            for (from, to) in [
                (self.paths.custom(new), self.paths.custom(old)),
                (self.paths.thumb(new, SMALL), self.paths.thumb(old, SMALL)),
                (self.paths.thumb(new, LARGE), self.paths.thumb(old, LARGE)),
            ] {
                let _ = std::fs::rename(from, to);
            }
        }
        self.paths.remove_images(new);
        self.removed.push(new);
        Ok(())
    }

    /// Videos whose rows were removed since the last call.
    pub fn take_removed(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.removed)
    }

    /// Adds one new file right away, if it is in a selected folder.
    pub fn add_file(&mut self, full: &Path) -> Result<Option<i64>> {
        let (drive, path) = self.locate(full)?;
        if !self.is_selected(drive, &path) {
            return Ok(None);
        }
        let root = Root {
            drive,
            base: self.roots[&drive].clone(),
            path: String::new(),
        };
        let Some(found) = scanner::look_at(&root, full, None) else {
            return Ok(None);
        };
        self.apply_found(&[found])?;
        self.find_file(full)
    }

    /// The shown video stored for a file, if there is one.
    pub fn find_file(&mut self, full: &Path) -> Result<Option<i64>> {
        let (drive, path) = self.locate(full)?;
        if !self.is_selected(drive, &path) {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row(
                "SELECT id FROM videos WHERE drive_id = ?1 AND path = ?2 AND missing = 0",
                (drive, path),
                |r| r.get(0),
            )
            .optional()?)
    }

    fn needs_work(&self, video: &Video) -> bool {
        video.thumb_failures < MAX_FAILURES
            && (video.duration.is_none()
                || !self.paths.thumb(video.id, SMALL).exists()
                || !self.paths.thumb(video.id, LARGE).exists())
    }

    pub fn save_details(&mut self, video: i64, details: &Details) -> Result<()> {
        self.db.execute(
            "UPDATE videos SET duration = ?2, width = ?3, height = ?4, video_codec = ?5,
                 audio_codec = ?6 WHERE id = ?1",
            (
                video,
                // Zero means the length is unknown, which is different from not checked yet.
                details.duration.unwrap_or(0),
                details.width,
                details.height,
                &details.video_codec,
                &details.audio_codec,
            ),
        )?;
        Ok(())
    }

    pub fn thumbnail_failed(&mut self, video: i64) -> Result<()> {
        self.db.execute(
            "UPDATE videos SET thumb_failures = thumb_failures + 1 WHERE id = ?1",
            [video],
        )?;
        Ok(())
    }

    pub fn set_custom_image(&mut self, video: i64, on: bool) -> Result<()> {
        self.db.execute(
            "UPDATE videos SET custom_image = ?2, thumb_failures = 0 WHERE id = ?1",
            (video, on),
        )?;
        Ok(())
    }

    /// Everything for the sidebar and settings, read together.
    pub fn overview(&self) -> Result<Overview> {
        Ok(Overview {
            folders: self.folders()?,
            playlists: self.playlists()?,
            rows: self.row_settings()?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub folders: Vec<Folder>,
    pub playlists: Vec<playlists::Playlist>,
    pub rows: Vec<home::RowSetting>,
}

#[derive(Clone, Debug)]
pub enum LibraryEvent {
    /// Lists should be read again.
    VideosChanged,
    DrivesChanged,
    /// Files found so far.
    ScanProgress(usize),
    ScanDone,
    /// These videos no longer exist, so their jobs should stop.
    Removed(Vec<i64>),
    Error(AppError),
}

type Job = Box<dyn FnOnce(&mut Store) + Send>;
type OnEvent = Arc<dyn Fn(LibraryEvent) + Send + Sync>;

const IDLE: u8 = 0;
const SCANNING: u8 = 1;
const SCAN_AGAIN: u8 = 2;

/// Runs work on the thread that owns the database.
#[derive(Clone)]
pub struct Library {
    jobs: mpsc::Sender<Job>,
    drives: Arc<dyn DriveSource>,
    scan: Arc<AtomicU8>,
    on_event: OnEvent,
}

impl Library {
    /// `on_event` is called on other threads.
    pub fn start(
        paths: AppPaths,
        drives: Arc<dyn DriveSource>,
        on_event: impl Fn(LibraryEvent) + Send + Sync + 'static,
    ) -> Result<Self> {
        let mut store = Store::open(paths, drives.connected())?;
        let (jobs, waiting) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for job in waiting {
                job(&mut store);
            }
        });
        let library = Self {
            jobs,
            drives,
            scan: Arc::default(),
            on_event: Arc::new(on_event),
        };
        library.clone().watch_drives();
        Ok(library)
    }

    /// Runs `work` on the library thread. An error is reported as an event.
    pub fn run(&self, work: impl FnOnce(&mut Store) -> Result<()> + Send + 'static) {
        let on_event = self.on_event.clone();
        let _ = self.jobs.send(Box::new(move |store| {
            if let Err(e) = work(store) {
                log::error!("{e}");
                on_event(LibraryEvent::Error(e));
            }
        }));
    }

    /// Like `run`, then says that lists changed.
    pub fn change(&self, work: impl FnOnce(&mut Store) -> Result<()> + Send + 'static) {
        let on_event = self.on_event.clone();
        self.run(move |store| {
            work(store)?;
            on_event(LibraryEvent::VideosChanged);
            Ok(())
        });
    }

    /// Waits for everything already sent, so nothing is lost when the app closes.
    pub fn finish(&self) {
        let (done, wait) = mpsc::channel();
        self.run(move |_| {
            let _ = done.send(());
            Ok(())
        });
        let _ = wait.recv_timeout(Duration::from_secs(5));
    }

    /// Scans every connected folder. During a scan, asks for one more after it.
    pub fn refresh(&self) {
        if self.scan.swap(SCAN_AGAIN, Ordering::SeqCst) == IDLE {
            self.start_scan();
        }
    }

    fn start_scan(&self) {
        self.scan.store(SCANNING, Ordering::SeqCst);
        let library = self.clone();
        self.run(move |store| match store.scan_plan() {
            Ok(plan) => {
                std::thread::spawn(move || library.scan(plan));
                Ok(())
            }
            Err(e) => {
                library.scan.store(IDLE, Ordering::SeqCst);
                Err(e)
            }
        });
    }

    fn scan(self, plan: Plan) {
        let started = std::time::Instant::now();
        let mut count = 0;
        let outcome = scanner::scan(plan, |group| {
            count += group.len();
            let (on_event, count) = (self.on_event.clone(), count);
            self.change(move |store| {
                on_event(LibraryEvent::ScanProgress(count));
                store.apply_found(&group)
            });
        });
        log::info!("scanned {count} videos in {:?}", started.elapsed());
        let connected = self.drives.connected();
        let library = self.clone();
        self.run(move |store| {
            let result = store.finish_scan(&outcome, connected);
            let removed = store.take_removed();
            if !removed.is_empty() {
                (library.on_event)(LibraryEvent::Removed(removed));
            }
            (library.on_event)(LibraryEvent::VideosChanged);
            if library
                .scan
                .compare_exchange(SCANNING, IDLE, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                library.start_scan();
            } else {
                (library.on_event)(LibraryEvent::ScanDone);
            }
            result
        });
    }

    /// Every two seconds, compares the connected drives with the last check.
    fn watch_drives(self) {
        std::thread::spawn(move || {
            let mut last = self.drives.connected();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let now = self.drives.connected();
                if now == last {
                    continue;
                }
                last.clone_from(&now);
                let library = self.clone();
                self.run(move |store| {
                    let arrived = store.set_drives(now)?;
                    (library.on_event)(LibraryEvent::DrivesChanged);
                    if arrived {
                        library.refresh();
                    }
                    Ok(())
                });
            }
        });
    }
}
