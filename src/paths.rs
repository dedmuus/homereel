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
    /// `HOMEREEL_DATA` if set, otherwise `%LOCALAPPDATA%\Homereel`.
    pub fn from_environment() -> Result<Self> {
        let root = match std::env::var_os("HOMEREEL_DATA").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => data_folder(Path::new(
                &std::env::var_os("LOCALAPPDATA")
                    .ok_or_else(|| AppError::Io("LOCALAPPDATA is not set".into()))?,
            )),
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

    /// Files that another copy of the app was asked to open.
    pub fn opening(&self) -> PathBuf {
        self.root.join("open")
    }

    pub fn log(&self) -> PathBuf {
        self.root.join("homereel.log")
    }

    pub fn remove_images(&self, video: i64) {
        for file in [self.thumb(video, SMALL), self.thumb(video, LARGE)] {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The app was called Video Hub at first. Its folder gets the new name, so the library stays.
fn data_folder(local: &Path) -> PathBuf {
    let (new, old) = (local.join("Homereel"), local.join("VideoHub"));
    // In use by an open copy of the old app, for example. The next start tries again.
    if !new.exists() && old.is_dir() && std::fs::rename(&old, &new).is_err() {
        return old;
    }
    new
}

#[derive(Clone, Debug)]
pub struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// The folder of `homereel.exe`. The installer puts GStreamer and FFmpeg there too.
pub fn own_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// Looks in the chosen folder, then in the app's own, then everywhere in `PATH`.
pub fn find_ffmpeg(chosen: &str) -> Option<Ffmpeg> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let own = own_folder().map(|f| f.join("ffmpeg"));
    std::iter::once(PathBuf::from(chosen))
        .filter(|p| !p.as_os_str().is_empty())
        .flat_map(|p| [p.clone(), p.join("bin")])
        .chain(own)
        .chain(std::env::split_paths(&path))
        .map(|dir| Ffmpeg {
            ffmpeg: dir.join("ffmpeg.exe"),
            ffprobe: dir.join("ffprobe.exe"),
        })
        .find(|f| f.ffmpeg.is_file() && f.ffprobe.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_folder_gets_the_new_name() {
        let local = tempfile::tempdir().unwrap();
        let (new, old) = (local.path().join("Homereel"), local.path().join("VideoHub"));
        assert_eq!(data_folder(local.path()), new);

        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("library.db"), "mine").unwrap();
        let open = std::fs::File::open(old.join("library.db")).unwrap();
        assert_eq!(data_folder(local.path()), old);
        drop(open);
        assert_eq!(data_folder(local.path()), new);
        assert_eq!(std::fs::read(new.join("library.db")).unwrap(), b"mine");
        assert!(!old.exists());

        // An old folder that turns up later never replaces the new one.
        std::fs::create_dir(&old).unwrap();
        assert_eq!(data_folder(local.path()), new);
        assert_eq!(std::fs::read(new.join("library.db")).unwrap(), b"mine");
    }
}
