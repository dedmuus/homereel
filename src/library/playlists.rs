use rusqlite::OptionalExtension;

use super::{Store, now_ms};
use crate::error::{AppError, Result};

/// The settings key that holds the id of the Favorites playlist.
const FAVORITES: &str = "favorites_playlist";

#[derive(Clone, Debug, PartialEq)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
}

impl Store {
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, name FROM playlists ORDER BY created_at, id")?;
        let rows = query.query_map([], |r| {
            Ok(Playlist {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Also gives the playlist a homepage row.
    pub fn create_playlist(&mut self, name: &str) -> Result<i64> {
        let name = checked(name)?;
        let change = self.db.transaction()?;
        change.execute(
            "INSERT INTO playlists (name, created_at) VALUES (?1, ?2)",
            (name, now_ms()),
        )?;
        let id = change.last_insert_rowid();
        change.execute(
            "INSERT INTO home_rows (kind, playlist_id, sort_order)
             SELECT 'playlist', ?1, COALESCE(MAX(sort_order), -1) + 1 FROM home_rows",
            [id],
        )?;
        change.commit()?;
        Ok(id)
    }

    pub fn rename_playlist(&mut self, id: i64, name: &str) -> Result<()> {
        self.db.execute(
            "UPDATE playlists SET name = ?2 WHERE id = ?1",
            (id, checked(name)?),
        )?;
        Ok(())
    }

    /// The videos are not touched. The homepage row goes with it.
    pub fn delete_playlist(&mut self, id: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM playlists WHERE id = ?1", [id])?;
        // A new playlist can get the same id, and must not count as Favorites.
        self.db.execute(
            "DELETE FROM settings WHERE key = ?1 AND value = ?2",
            (FAVORITES, id.to_string()),
        )?;
        Ok(())
    }

    pub fn add_to_playlist(&mut self, id: i64, videos: &[i64]) -> Result<()> {
        let change = self.db.transaction()?;
        for video in videos {
            change.execute(
                "INSERT INTO playlist_items (playlist_id, video_id, sort_order)
                 SELECT ?1, ?2, COALESCE(MAX(sort_order), -1) + 1
                 FROM playlist_items WHERE playlist_id = ?1",
                (id, video),
            )?;
        }
        Ok(change.commit()?)
    }

    /// The Favorites playlist, if there is one. It never makes one.
    pub fn favorites(&self) -> Result<Option<Playlist>> {
        let kept: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [FAVORITES],
                |r| r.get(0),
            )
            .optional()?;
        let kept: Option<i64> = kept.and_then(|v| v.parse().ok());
        let named = |p: &Playlist| {
            let names = ["favorites", "favourites"];
            names.iter().any(|n| p.name.eq_ignore_ascii_case(n))
        };
        let mut all = self.playlists()?;
        let found = all.iter().position(|p| Some(p.id) == kept);
        let found = found.or_else(|| all.iter().position(named));
        Ok(found.map(|n| all.swap_remove(n)))
    }

    /// Finds the Favorites playlist or makes it, and remembers which one it is.
    pub fn make_favorites(&mut self) -> Result<Playlist> {
        let list = match self.favorites()? {
            Some(list) => list,
            None => {
                let name = "Favorites".to_string();
                let id = self.create_playlist(&name)?;
                Playlist { id, name }
            }
        };
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (FAVORITES, list.id.to_string()),
        )?;
        Ok(list)
    }

    pub fn liked(&self, video: i64) -> Result<bool> {
        let Some(list) = self.favorites()? else {
            return Ok(false);
        };
        Ok(self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM playlist_items
             WHERE playlist_id = ?1 AND video_id = ?2)",
            (list.id, video),
            |r| r.get(0),
        )?)
    }

    /// Adds the video to Favorites, or takes out every entry of it. Says whether it is
    /// liked now, and the playlist's name.
    pub fn toggle_like(&mut self, video: i64) -> Result<(bool, String)> {
        let list = self.make_favorites()?;
        let liked = self.liked(video)?;
        if liked {
            self.db.execute(
                "DELETE FROM playlist_items WHERE playlist_id = ?1 AND video_id = ?2",
                (list.id, video),
            )?;
        } else {
            self.add_to_playlist(list.id, &[video])?;
        }
        Ok((!liked, list.name))
    }

    /// `item` is the entry's own id, because a playlist can hold a video twice.
    pub fn remove_from_playlist(&mut self, item: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM playlist_items WHERE id = ?1", [item])?;
        Ok(())
    }

    /// Moves one entry to a place in the list, counted after it was taken out.
    pub fn move_in_playlist(&mut self, id: i64, item: i64, to: usize) -> Result<()> {
        let change = self.db.transaction()?;
        let mut order: Vec<i64> = change
            .prepare(
                "SELECT id FROM playlist_items WHERE playlist_id = ?1 ORDER BY sort_order, id",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(from) = order.iter().position(|i| *i == item) else {
            return Ok(());
        };
        order.remove(from);
        order.insert(to.min(order.len()), item);
        for (n, item) in order.iter().enumerate() {
            change.execute(
                "UPDATE playlist_items SET sort_order = ?2 WHERE id = ?1",
                (item, n as i64),
            )?;
        }
        Ok(change.commit()?)
    }
}

fn checked(name: &str) -> Result<&str> {
    match name.trim() {
        "" => Err(AppError::Database("a playlist needs a name".into())),
        name => Ok(name),
    }
}
