use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;
use crate::player::queue::QueueItem;

/// A drive's id and a path on it.
pub type Place = (i64, String);

/// Everything remembered between sessions, apart from the library itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub volume: u32,
    pub muted: bool,
    /// Cover Flow instead of the grid.
    pub cover_flow: bool,
    pub sort: Sort,
    /// Folder pages have one section per subfolder.
    pub grouped: bool,
    pub sidebar_visible: bool,
    /// Long pages have a wheel of folders at the side, not the A to Z bar.
    pub wheel: bool,
    /// Show a blurred copy beside vertical videos, not black.
    pub blur_sides: bool,
    /// Show vertical videos as many times as fit beside each other.
    pub side_by_side: bool,
    /// Where the owner put the pill, in pixels across all screens.
    pub pill_at: Option<(i32, i32)>,
    /// The place and size of the player's own window, in pixels across all screens.
    pub pop_at: Option<(i32, i32, u32, u32)>,
    pub ffmpeg_dir: String,
    /// Folders that random mode leaves out, with everything below them.
    pub random_left_out: Vec<Place>,
    /// What the owner added to the queue, and how many of those played already.
    pub queue: (Vec<QueueItem>, usize),
    /// Look for a new version of the app at start.
    pub update_check: bool,
    /// The day this year's Wrapped may first pop up, as "2026-12-27".
    pub wrapped_day: String,
    /// The day Wrapped last popped up.
    pub wrapped_shown: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Added,
    Modified,
    Length,
    Size,
}

impl Sort {
    pub const ALL: [Sort; 5] = [
        Self::Name,
        Self::Added,
        Self::Modified,
        Self::Length,
        Self::Size,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Length => "length",
            Self::Size => "size",
        }
    }
}

impl Settings {
    pub fn read(db: &Connection) -> Result<Self> {
        let get = |key: &str| -> Result<Option<String>> {
            Ok(db
                .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()?)
        };
        let number = |key: &str, default: i32| -> Result<i32> {
            Ok(get(key)?.and_then(|v| v.parse().ok()).unwrap_or(default))
        };
        let sort = get("sort")?.unwrap_or_default();
        Ok(Self {
            volume: number("volume", 100)?.clamp(0, 200) as u32,
            muted: get("muted")?.as_deref() == Some("true"),
            cover_flow: get("view")?.as_deref() == Some("cover_flow"),
            sort: Sort::ALL
                .into_iter()
                .find(|s| s.key() == sort)
                .unwrap_or_default(),
            grouped: get("grouped")?.as_deref() != Some("false"),
            sidebar_visible: get("sidebar_visible")?.as_deref() != Some("false"),
            wheel: get("wheel")?.as_deref() != Some("false"),
            blur_sides: get("side_blur")?.as_deref() != Some("false"),
            side_by_side: get("side_by_side")?.as_deref() == Some("true"),
            pill_at: get("pill_at")?.and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            }),
            pop_at: get("pop_at")?.and_then(|v| serde_json::from_str(&v).ok()),
            ffmpeg_dir: get("ffmpeg_dir")?.unwrap_or_default(),
            random_left_out: get("random_left_out")?
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or_default(),
            queue: get("queue")?
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or_default(),
            update_check: get("update_check")?.as_deref() == Some("true"),
            wrapped_day: get("wrapped_day")?.unwrap_or_default(),
            wrapped_shown: get("wrapped_shown")?.unwrap_or_default(),
        })
    }

    pub fn save(&self, db: &mut Connection) -> Result<()> {
        let change = db.transaction()?;
        for (key, value) in [
            ("volume", self.volume.to_string()),
            ("muted", self.muted.to_string()),
            (
                "view",
                if self.cover_flow {
                    "cover_flow"
                } else {
                    "grid"
                }
                .into(),
            ),
            ("sort", self.sort.key().into()),
            ("grouped", self.grouped.to_string()),
            ("sidebar_visible", self.sidebar_visible.to_string()),
            ("wheel", self.wheel.to_string()),
            ("side_blur", self.blur_sides.to_string()),
            ("side_by_side", self.side_by_side.to_string()),
            (
                "pill_at",
                self.pill_at
                    .map_or(String::new(), |(x, y)| format!("{x},{y}")),
            ),
            ("pop_at", serde_json::json!(self.pop_at).to_string()),
            ("ffmpeg_dir", self.ffmpeg_dir.clone()),
            (
                "queue",
                serde_json::to_string(&self.queue).unwrap_or_default(),
            ),
            ("update_check", self.update_check.to_string()),
            ("wrapped_day", self.wrapped_day.clone()),
            ("wrapped_shown", self.wrapped_shown.clone()),
            (
                "random_left_out",
                serde_json::json!(self.random_left_out).to_string(),
            ),
        ] {
            change.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [key, &value],
            )?;
        }
        Ok(change.commit()?)
    }
}
