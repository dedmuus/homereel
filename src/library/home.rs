use super::scanner::Kind;
use super::videos::{Query, Source, Video, keep_kind};
use super::{Store, watch_state};
use crate::error::Result;

const RECENT: usize = 30;

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Continue,
    Recent,
    Playlist(i64),
    Folder(i64, String),
}

/// One row as settings shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct RowSetting {
    pub id: i64,
    pub kind: RowKind,
    pub title: String,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct HomeRow {
    pub id: i64,
    pub kind: RowKind,
    pub title: String,
    pub videos: Vec<Video>,
}

impl Store {
    /// Every row in order. Rows for folders that are no longer selected are left out.
    pub fn row_settings(&self) -> Result<Vec<RowSetting>> {
        let mut query = self.db.prepare_cached(
            "SELECT h.id, h.kind, h.drive_id, h.folder_path, h.playlist_id, h.hidden, p.name
             FROM home_rows h LEFT JOIN playlists p ON p.id = h.playlist_id
             ORDER BY h.sort_order, h.id",
        )?;
        let rows = query.query_map([], |r| {
            let kind: String = r.get(1)?;
            let (kind, title) = match kind.as_str() {
                "continue" => (RowKind::Continue, "Continue Watching".to_string()),
                "recent" => (RowKind::Recent, "Recently Added".to_string()),
                "playlist" => (RowKind::Playlist(r.get(4)?), r.get(6)?),
                _ => {
                    let (drive, path): (i64, String) = (r.get(2)?, r.get(3)?);
                    let title = self.folder_title(drive, &path);
                    (RowKind::Folder(drive, path), title)
                }
            };
            Ok(RowSetting {
                id: r.get(0)?,
                kind,
                title,
                hidden: r.get(5)?,
            })
        })?;
        let rows: Vec<RowSetting> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .filter(|row| match &row.kind {
                RowKind::Folder(drive, path) => self.is_selected(*drive, path),
                _ => true,
            })
            .collect())
    }

    /// The homepage. Hidden and empty rows are left out.
    pub fn home_rows(&self) -> Result<Vec<HomeRow>> {
        let all = self.visible_videos()?;
        let mut rows = Vec::new();
        for row in self.row_settings()?.into_iter().filter(|r| !r.hidden) {
            let videos = match &row.kind {
                RowKind::Continue => {
                    let mut videos: Vec<Video> = all
                        .iter()
                        .filter(|v| {
                            v.position.is_some_and(|p| {
                                watch_state::can_continue(p, v.duration.unwrap_or(0))
                            })
                        })
                        .cloned()
                        .collect();
                    videos.sort_by_key(|v| std::cmp::Reverse(v.last_watched_at));
                    videos
                }
                RowKind::Recent => {
                    let mut videos = all.clone();
                    keep_kind(&mut videos, Some(Kind::Video));
                    videos.sort_by_key(|v| std::cmp::Reverse((v.added_at, v.id)));
                    videos.truncate(RECENT);
                    videos
                }
                RowKind::Playlist(id) => self.list(&Query::new(Source::Playlist(*id)))?,
                RowKind::Folder(drive, path) => self.list(&Query {
                    // Videos if there are any, otherwise its images or GIFs.
                    kind: Some(Kind::Video),
                    ..Query::new(Source::Folder(*drive, path.clone()))
                })?,
            };
            if !videos.is_empty() {
                rows.push(HomeRow {
                    id: row.id,
                    kind: row.kind,
                    title: row.title,
                    videos,
                });
            }
        }
        Ok(rows)
    }

    pub fn add_folder_row(&mut self, drive: i64, path: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO home_rows (kind, drive_id, folder_path, sort_order)
             SELECT 'folder', ?1, ?2, COALESCE(MAX(sort_order), -1) + 1 FROM home_rows
             WHERE true
             ON CONFLICT (drive_id, folder_path) DO UPDATE SET hidden = 0",
            (drive, path),
        )?;
        Ok(())
    }

    /// Only folder rows can be removed. The others can be hidden.
    pub fn remove_folder_row(&mut self, id: i64) -> Result<()> {
        self.db.execute(
            "DELETE FROM home_rows WHERE id = ?1 AND kind = 'folder'",
            [id],
        )?;
        Ok(())
    }

    pub fn hide_row(&mut self, id: i64, hidden: bool) -> Result<()> {
        self.db.execute(
            "UPDATE home_rows SET hidden = ?2 WHERE id = ?1",
            (id, hidden),
        )?;
        Ok(())
    }

    /// Swaps a row with the shown one before or after it.
    pub fn move_row(&mut self, id: i64, by: i32) -> Result<()> {
        let mut order: Vec<i64> = self.row_settings()?.iter().map(|r| r.id).collect();
        let Some(from) = order.iter().position(|r| *r == id) else {
            return Ok(());
        };
        let to = from.saturating_add_signed(by as isize).min(order.len() - 1);
        order.remove(from);
        order.insert(to, id);
        let change = self.db.transaction()?;
        // Rows for unselected folders keep their numbers, which only affects where they return.
        for (n, row) in order.iter().enumerate() {
            change.execute(
                "UPDATE home_rows SET sort_order = ?2 WHERE id = ?1",
                (row, n as i64),
            )?;
        }
        Ok(change.commit()?)
    }
}
