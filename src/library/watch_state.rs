use super::{Store, now_ms};
use crate::error::Result;

/// A video counts as finished at 95%.
fn is_finished(position: i64, duration: i64) -> bool {
    duration > 0 && position * 100 >= duration * 95
}

/// Shown in Continue Watching: at least 30 seconds in, and not finished.
pub fn can_continue(position: i64, duration: i64) -> bool {
    position >= 30_000 && !is_finished(position, duration)
}

impl Store {
    /// Both times are in milliseconds. `duration` comes from the player.
    pub fn save_position(&mut self, video: i64, position: i64, duration: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO watch_state (video_id, position, last_watched_at, finished)
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM videos WHERE id = ?1)
             ON CONFLICT (video_id) DO UPDATE SET position = excluded.position,
                 last_watched_at = excluded.last_watched_at, finished = excluded.finished",
            (video, position, now_ms(), is_finished(position, duration)),
        )?;
        if duration > 0 {
            self.db.execute(
                "UPDATE videos SET duration = ?2 WHERE id = ?1 AND duration IS NULL",
                (video, duration),
            )?;
        }
        Ok(())
    }

    /// Takes a video out of Continue Watching.
    pub fn forget_position(&mut self, video: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM watch_state WHERE video_id = ?1", [video])?;
        Ok(())
    }
}
