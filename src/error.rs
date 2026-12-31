use std::fmt;

/// Every error the owner can see. Each message is written for them, not for a log.
#[derive(Debug, Clone, PartialEq)]
pub enum AppError {
    Io(String),
    Database(String),
    DatabaseTooNew,
    FfmpegMissing,
    FfmpegFailed(String),
    NotEnoughSpace,
    CannotTrim(String),
    Cancelled,
    Playback(String),
    Window(String),
    Windows(String),
    ShortcutTaken,
    GStreamerMissing,
    NoRecycleBin,
    NotRecycled(String),
    NoConnection,
    Update(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(why) => write!(f, "A file or folder could not be used: {why}"),
            Self::Database(why) => write!(f, "The library could not be read or saved: {why}"),
            Self::DatabaseTooNew => write!(
                f,
                "This library was made by a newer version of Homereel. Nothing was changed."
            ),
            Self::FfmpegMissing => write!(
                f,
                "FFmpeg was not found. Thumbnails and trimming need it. Choose its folder in settings."
            ),
            Self::FfmpegFailed(why) => write!(f, "FFmpeg could not finish: {why}"),
            Self::NotEnoughSpace => write!(f, "There is not enough free space on that drive."),
            Self::CannotTrim(why) => write!(f, "{why}"),
            Self::Cancelled => write!(f, "Cancelled"),
            Self::Playback(why) => write!(f, "This video can't be played: {why}"),
            Self::Window(why) => write!(f, "The window could not be changed: {why}"),
            Self::Windows(why) => write!(f, "Windows did not accept the change: {why}"),
            Self::ShortcutTaken => write!(f, "Ctrl+Alt+P is already used by another app"),
            Self::GStreamerMissing => write!(
                f,
                "GStreamer was not found. Homereel needs it to play videos. Run the Homereel installer again."
            ),
            Self::NoRecycleBin => write!(
                f,
                "This drive has no Recycle Bin, so the file was left where it is."
            ),
            Self::NotRecycled(why) => {
                write!(f, "The file was not moved to the Recycle Bin: {why}.")
            }
            Self::NoConnection => {
                write!(
                    f,
                    "GitHub could not be reached. Check the internet connection."
                )
            }
            Self::Update(why) => write!(f, "The update did not work: {why}. Nothing was changed."),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::StorageFull => Self::NotEnoughSpace,
            _ => Self::Io(e.to_string()),
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
