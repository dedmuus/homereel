//! What was watched and when, and the year's numbers for Wrapped.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::Store;
use super::dates::Date;
use crate::error::Result;

/// Counting started in the last days of 2026, too late for a Wrapped of that year. The first
/// one is for 2027, and has those days too.
pub const FIRST_YEAR: i32 = 2027;

/// A view counts after 30 seconds of play, or half of a video shorter than a minute.
/// Both times are in milliseconds, and an unknown length is zero.
pub fn counts(watched: i64, duration: i64) -> bool {
    watched >= 30_000 || (duration > 0 && duration < 60_000 && watched * 2 >= duration)
}

/// The year's numbers. All times are milliseconds of real play, and all days are local.
#[derive(Clone, Debug, Default)]
pub struct Wrapped {
    pub year: i32,
    pub watched: i64,
    /// Views that count.
    pub views: usize,
    pub videos: usize,
    /// At most five, most played first.
    pub top: Vec<TopVideo>,
    pub best_day: Option<BestDay>,
    /// Monday first.
    pub weekdays: [i64; 7],
    pub hours: [i64; 24],
    /// Days with a view that counts, and the time watched then.
    pub days: Vec<(Date, i64)>,
    pub streak: Option<Streak>,
    /// The most views of one video in a single day.
    pub record: Option<Record>,
    /// The folder watched the longest, by name.
    pub folder: Option<(String, i64)>,
    /// The day counting started, if these are the first numbers.
    pub counting_from: Option<Date>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopVideo {
    /// `None` once the video is gone from the library.
    pub id: Option<i64>,
    pub name: String,
    pub times: usize,
    pub watched: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BestDay {
    pub date: Date,
    pub watched: i64,
    pub views: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Streak {
    pub first: Date,
    pub last: Date,
    pub length: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub name: String,
    pub times: usize,
    pub date: Date,
}

/// A video by its id. One that is gone only has its name left.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Id(i64),
    Name(String),
}

#[derive(Default)]
struct Day {
    watched: i64,
    views: usize,
}

impl Store {
    /// Today on this PC's clock. Tests set `VIDEO_HUB_TODAY` to choose another day.
    pub fn today(&self) -> Result<Date> {
        let set = std::env::var("VIDEO_HUB_TODAY").ok();
        if let Some(date) = set.as_deref().and_then(Date::parse) {
            return Ok(date);
        }
        let text: String = self
            .db
            .query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;
        Ok(Date::parse(&text).unwrap_or(Date::new(1970, 1, 1)))
    }

    /// Saves one opening of a video, and saves it again as it goes on. Times are milliseconds.
    pub fn record_view(
        &mut self,
        video: i64,
        started_at: i64,
        watched: i64,
        duration: i64,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO views (video_id, name, started_at, watched, counted)
             SELECT id, name, ?2, ?3, ?4 FROM videos WHERE id = ?1
             ON CONFLICT (video_id, started_at) DO UPDATE SET
                 watched = MAX(watched, excluded.watched),
                 counted = MAX(counted, excluded.counted)",
            (video, started_at, watched, counts(watched, duration)),
        )?;
        Ok(())
    }

    pub fn wrapped(&self, year: i32) -> Result<Wrapped> {
        let mut wrapped = Wrapped {
            year,
            ..Default::default()
        };
        let mut query = self.db.prepare_cached(
            "SELECT w.video_id, COALESCE(v.name, w.name), v.drive_id, v.path, w.watched,
                 w.counted,
                 date(w.started_at / 1000, 'unixepoch', 'localtime'),
                 CAST(strftime('%H', w.started_at / 1000, 'unixepoch', 'localtime') AS INTEGER)
             FROM views w LEFT JOIN videos v ON v.id = w.video_id
             WHERE w.started_at >= unixepoch(?1, 'utc') * 1000
                 AND w.started_at < unixepoch(?2, 'utc') * 1000
             ORDER BY w.started_at",
        )?;
        let from = if year == FIRST_YEAR { year - 1 } else { year };
        let bounds = [
            Date::new(from, 1, 1).to_string(),
            Date::new(year + 1, 1, 1).to_string(),
        ];
        let mut rows = query.query(bounds)?;
        let mut videos: HashMap<Key, TopVideo> = HashMap::new();
        let mut days: BTreeMap<Date, Day> = BTreeMap::new();
        let mut same_day: BTreeMap<(Date, Key), usize> = BTreeMap::new();
        let mut folders: BTreeMap<(i64, String), (String, i64)> = BTreeMap::new();
        let mut counted_videos = HashSet::new();
        while let Some(r) = rows.next()? {
            let id: Option<i64> = r.get(0)?;
            let name: String = r.get(1)?;
            let place: (Option<i64>, Option<String>) = (r.get(2)?, r.get(3)?);
            let watched: i64 = r.get(4)?;
            let counted: bool = r.get(5)?;
            let date = Date::parse(&r.get::<_, String>(6)?);
            let hour = r.get::<_, i64>(7)?.clamp(0, 23) as usize;
            let Some(date) = date else { continue };
            wrapped.watched += watched;
            wrapped.weekdays[date.weekday()] += watched;
            wrapped.hours[hour] += watched;

            let key = id.map_or_else(|| Key::Name(name.clone()), Key::Id);
            let video = videos.entry(key.clone()).or_insert_with(|| TopVideo {
                id,
                name,
                times: 0,
                watched: 0,
            });
            video.watched += watched;
            let day = days.entry(date).or_default();
            day.watched += watched;
            if counted {
                video.times += 1;
                day.views += 1;
                wrapped.views += 1;
                counted_videos.insert(key.clone());
                *same_day.entry((date, key)).or_default() += 1;
            }
            if let (Some(drive), Some(path)) = place {
                let parent = path.rsplit_once('\\').map_or("", |(parent, _)| parent);
                let folder = folders
                    .entry((drive, parent.to_ascii_lowercase()))
                    .or_insert_with(|| (parent.to_string(), 0));
                folder.1 += watched;
            }
        }
        wrapped.videos = counted_videos.len();

        let mut run: Option<Streak> = None;
        for (date, day) in days.iter().filter(|(_, day)| day.views > 0) {
            wrapped.days.push((*date, day.watched));
            if wrapped.best_day.is_none_or(|b| day.watched > b.watched) {
                wrapped.best_day = Some(BestDay {
                    date: *date,
                    watched: day.watched,
                    views: day.views,
                });
            }
            run = match run {
                Some(before) if before.last.add_days(1) == *date => Some(Streak {
                    last: *date,
                    length: before.length + 1,
                    ..before
                }),
                _ => Some(Streak {
                    first: *date,
                    last: *date,
                    length: 1,
                }),
            };
            let longest = wrapped.streak.map_or(0, |s| s.length);
            if run.is_some_and(|r| r.length > longest) {
                wrapped.streak = run;
            }
        }

        for ((date, key), times) in same_day {
            if wrapped.record.as_ref().is_none_or(|r| times > r.times) {
                wrapped.record = Some(Record {
                    name: videos[&key].name.clone(),
                    times,
                    date,
                });
            }
        }

        let mut top: Vec<TopVideo> = videos.into_values().filter(|v| v.times > 0).collect();
        top.sort_by(|a, b| {
            let most = (b.times, b.watched).cmp(&(a.times, a.watched));
            most.then_with(|| a.name.cmp(&b.name))
        });
        top.truncate(5);
        wrapped.top = top;

        wrapped.folder = folders
            .into_iter()
            .max_by_key(|(_, (_, watched))| *watched)
            .map(|((drive, _), (path, watched))| (self.folder_title(drive, &path), watched));

        let first: Option<String> = self.db.query_row(
            "SELECT date(MIN(started_at) / 1000, 'unixepoch', 'localtime')
             FROM views",
            [],
            |r| r.get(0),
        )?;
        wrapped.counting_from = first
            .and_then(|d| Date::parse(&d))
            .filter(|d| (from..=year).contains(&d.year));
        Ok(wrapped)
    }
}

impl Wrapped {
    /// Where the calendar starts: 1 January, or earlier in the first Wrapped.
    pub fn first_day(&self) -> Date {
        let january = Date::new(self.year, 1, 1);
        self.days.first().map_or(january, |d| d.0.min(january))
    }
}
