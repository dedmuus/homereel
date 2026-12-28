#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use tempfile::TempDir;
use video_hub::library::Store;
use video_hub::library::drives::{Drive, DriveSource};
use video_hub::library::scanner::{self, Outcome};
use video_hub::library::videos::{Query, Source, Video};
use video_hub::paths::{AppPaths, Ffmpeg, find_ffmpeg};

/// Drives made from folders, which can be connected and removed.
#[derive(Default)]
pub struct FakeDrives(Mutex<Vec<Drive>>);

impl FakeDrives {
    pub fn connect(&self, serial: u32, root: &Path) {
        std::fs::create_dir_all(root).unwrap();
        self.0.lock().unwrap().push(Drive {
            serial,
            label: format!("Drive {serial}"),
            root: root.into(),
        });
    }

    pub fn remove(&self, serial: u32) {
        self.0.lock().unwrap().retain(|d| d.serial != serial);
    }
}

impl DriveSource for FakeDrives {
    fn connected(&self) -> Vec<Drive> {
        self.0.lock().unwrap().clone()
    }
}

/// An app folder and one connected drive, with serial 1.
pub struct Setup {
    pub dir: TempDir,
    pub paths: AppPaths,
    pub drives: FakeDrives,
    pub store: Store,
}

impl Setup {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().join("app")).unwrap();
        let drives = FakeDrives::default();
        drives.connect(1, &dir.path().join("one"));
        let store = Store::open(paths.clone(), drives.connected()).unwrap();
        Self {
            dir,
            paths,
            drives,
            store,
        }
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    /// Writes a small file. Files with the same text have the same fingerprint.
    pub fn file(&self, path: &str, text: &str) -> PathBuf {
        let file = self.at(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        file
    }

    pub fn select(&mut self, path: &str) -> (i64, String) {
        let folder = self.at(path);
        std::fs::create_dir_all(&folder).unwrap();
        self.store.add_folder(&folder).unwrap()
    }

    pub fn scan(&mut self) {
        let outcome = self.scan_files();
        self.store
            .finish_scan(&outcome, self.drives.connected())
            .unwrap();
    }

    /// The first part of a scan, so a test can change something before the end.
    pub fn scan_files(&mut self) -> Outcome {
        // Dates are in milliseconds, and later scans must have later ones.
        std::thread::sleep(Duration::from_millis(3));
        let mut groups = Vec::new();
        let outcome = scanner::scan(self.store.scan_plan().unwrap(), |g| groups.push(g));
        for group in groups {
            self.store.apply_found(&group).unwrap();
        }
        outcome
    }

    pub fn reconnect(&mut self) {
        self.store.set_drives(self.drives.connected()).unwrap();
    }

    pub fn all(&self) -> Vec<Video> {
        self.store.list(&Query::new(Source::All)).unwrap()
    }

    pub fn names(&self) -> Vec<String> {
        self.all().into_iter().map(|v| v.name).collect()
    }

    pub fn id(&self, name: &str) -> i64 {
        let all = self.all();
        let found = all.iter().find(|v| v.name == name);
        found.unwrap_or_else(|| panic!("{name} is not shown")).id
    }
}

pub fn ffmpeg() -> Ffmpeg {
    find_ffmpeg("").expect("these tests need ffmpeg.exe and ffprobe.exe in PATH")
}

pub fn run_ffmpeg(args: &[&str], to: &Path) {
    let output = Command::new(ffmpeg().ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(to)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A test picture with a tone. `codecs` are FFmpeg's encoder options.
pub fn sample(to: &Path, seconds: u32, codecs: &[&str]) {
    let picture = format!("testsrc2=s=320x180:r=30:d={seconds}");
    let tone = format!("sine=d={seconds}");
    let mut args = vec!["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &tone];
    args.extend(codecs);
    run_ffmpeg(&args, to);
}

pub const H264: &[&str] = &[
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-pix_fmt",
    "yuv420p",
    "-g",
    "60",
    "-c:a",
    "aac",
];
