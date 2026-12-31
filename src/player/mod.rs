pub mod backdrop;
pub mod picture;
pub mod pipeline;
pub mod queue;
pub mod tracks;
pub mod video_sink;

use crate::error::AppError;

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// A frame is ready after opening, seeking, or stepping.
    Ready,
    /// The list of tracks, or which ones are in use, changed.
    Tracks,
    /// Playback has to be paused and started again to pick a new clock.
    ClockLost,
    Ended,
    Failed(String),
}

fn playback(error: impl std::fmt::Display) -> AppError {
    AppError::Playback(error.to_string())
}
