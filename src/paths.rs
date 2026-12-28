use std::path::{Path, PathBuf};

use crate::error::{AppError, Result};

/// Where the app keeps its own files.
#[derive(Clone, Debug)]
pub struct AppPaths {
    root: PathBuf,
}

/// The two thumbnail sizes, by long side in pixels.
pub const SMALL: u32 = 480;
pub const LARGE: u32 = 1280;

impl AppPaths {
    /// `VIDEO_HUB_DATA` if set, otherwise `%LOCALAPPDATA%\VideoHub`.
    pub fn from_environment() -> Result<Self> {
        let root = match std::env::var_os("VIDEO_HUB_DATA").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(
                std::env::var_os("LOCALAPPDATA")
                    .ok_or_else(|| AppError::Io("LOCALAPPDATA is not set".into()))?,
            )
            .join("VideoHub"),
        };
        Self::new(root)
    }

    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let paths = Self { root: root.into() };
        for dir in ["backups", "thumbs", "custom", "subtitles"] {
            std::fs::create_dir_all(paths.root.join(dir))?;
        }
        Ok(paths)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("library.db")
    }

    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn thumb(&self, video: i64, size: u32) -> PathBuf {
        self.root.join("thumbs").join(format!("{video}-{size}.jpg"))
    }

    pub fn custom(&self, video: i64) -> PathBuf {
        self.root.join("custom").join(format!("{video}.jpg"))
    }

    /// Subtitle files changed into a type GStreamer reads.
    pub fn subtitles(&self) -> PathBuf {
        self.root.join("subtitles")
    }

    pub fn log(&self) -> PathBuf {
        self.root.join("video-hub.log")
    }

    pub fn remove_images(&self, video: i64) {
        for file in [self.thumb(video, SMALL), self.thumb(video, LARGE)] {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// Looks in the chosen folder, then everywhere in `PATH`.
pub fn find_ffmpeg(chosen: &str) -> Option<Ffmpeg> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(PathBuf::from(chosen))
        .filter(|p| !p.as_os_str().is_empty())
        .flat_map(|p| [p.clone(), p.join("bin")])
        .chain(std::env::split_paths(&path))
        .map(|dir| Ffmpeg {
            ffmpeg: dir.join("ffmpeg.exe"),
            ffprobe: dir.join("ffprobe.exe"),
        })
        .find(|f| f.ffmpeg.is_file() && f.ffprobe.is_file())
}
