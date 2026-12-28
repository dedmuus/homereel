mod common;

use common::Setup;
use rusqlite::Connection;
use video_hub::library::dates::Date;
use video_hub::library::db::{self, UPGRADES};
use video_hub::library::views::{BestDay, Streak, counts};
use video_hub::paths::AppPaths;

/// Milliseconds of a time on this PC's clock, so the tests work in any time zone.
fn at(db: &Connection, local: &str) -> i64 {
    db.query_row("SELECT unixepoch(?1, 'utc') * 1000", [local], |r| r.get(0))
        .unwrap()
}

fn date(text: &str) -> Date {
    Date::parse(text).unwrap()
}

/// Records a view of an hour-long video.
fn watch(s: &mut Setup, name: &str, when: &str, seconds: i64) {
    let id = s.id(name);
    let started = at(s.store.db(), when);
    s.store
        .record_view(id, started, seconds * 1000, 3_600_000)
        .unwrap();
}

fn library(names: &[&str]) -> Setup {
    let mut s = Setup::new();
    for name in names {
        s.file(&format!("one/v/{name}.mp4"), name);
    }
    s.select("one/v");
    s.scan();
    s
}

fn rows(db: &Connection) -> i64 {
    db.query_row("SELECT COUNT(*) FROM views", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_view_counts_after_30_seconds_or_half_of_a_short_video() {
    assert!(!counts(29_999, 100_000));
    assert!(counts(30_000, 100_000));
    assert!(counts(30_000, 0));
    assert!(counts(5_000, 10_000));
    assert!(!counts(4_999, 10_000));
    assert!(!counts(29_000, 60_000));
    assert!(!counts(1_000, 0));
}

#[test]
fn saving_a_view_again_updates_it() {
    let mut s = library(&["a"]);
    watch(&mut s, "a", "2026-03-01 12:00:00", 20);
    assert_eq!(s.store.wrapped(2026).unwrap().views, 0);
    watch(&mut s, "a", "2026-03-01 12:00:00", 40);
    let w = s.store.wrapped(2026).unwrap();
    assert_eq!((w.views, w.videos, w.watched), (1, 1, 40_000));
    assert_eq!(rows(s.store.db()), 1);
    // A video that no longer exists is skipped.
    s.store.record_view(999, 1, 40_000, 0).unwrap();
    assert_eq!(rows(s.store.db()), 1);
}

#[test]
fn the_years_numbers() {
    let mut s = library(&["a", "b", "c"]);
    // A streak over the end of a month: 30 March to 2 April.
    watch(&mut s, "a", "2028-03-30 21:10:00", 100);
    watch(&mut s, "a", "2028-03-31 21:20:00", 100);
    watch(&mut s, "b", "2028-04-01 09:00:00", 100);
    watch(&mut s, "a", "2028-04-02 21:00:00", 100);
    watch(&mut s, "a", "2028-04-02 21:30:00", 100);
    watch(&mut s, "a", "2028-04-02 22:00:00", 100);
    watch(&mut s, "b", "2028-06-10 15:00:00", 2_000);
    // Too short to count, but its time does.
    watch(&mut s, "c", "2028-06-12 15:00:00", 10);
    // Other years.
    watch(&mut s, "c", "2027-12-31 23:30:00", 500);
    watch(&mut s, "c", "2029-01-01 00:30:00", 500);

    let w = s.store.wrapped(2028).unwrap();
    assert_eq!((w.watched, w.views, w.videos), (2_610_000, 7, 2));
    let top: Vec<_> = w.top.iter().map(|v| (v.name.as_str(), v.times)).collect();
    assert_eq!(top, [("a", 5), ("b", 2)]);
    assert_eq!(
        w.best_day,
        Some(BestDay {
            date: date("2028-06-10"),
            watched: 2_000_000,
            views: 1,
        })
    );
    assert_eq!(
        w.streak,
        Some(Streak {
            first: date("2028-03-30"),
            last: date("2028-04-02"),
            length: 4,
        })
    );
    // Thursday 30 March, and Saturdays 1 April and 10 June.
    assert_eq!(w.weekdays[3], 100_000);
    assert_eq!(w.weekdays[5], 2_100_000);
    assert_eq!(w.weekdays.iter().sum::<i64>(), w.watched);
    assert_eq!(
        (w.hours[21], w.hours[9], w.hours[15]),
        (400_000, 100_000, 2_010_000)
    );
    assert_eq!(w.days.len(), 5);
    let record = w.record.unwrap();
    assert_eq!((record.name.as_str(), record.times), ("a", 3));
    assert_eq!(record.date, date("2028-04-02"));
    assert_eq!(w.folder, Some(("v".into(), 2_610_000)));
    assert_eq!(w.counting_from, None);

    assert_eq!(s.store.wrapped(2027).unwrap().watched, 500_000);
    assert_eq!(s.store.wrapped(2029).unwrap().watched, 500_000);
}

#[test]
fn the_history_of_a_deleted_video_stays() {
    let mut s = library(&["a"]);
    watch(&mut s, "a", "2026-05-01 12:00:00", 60);
    let id = s.id("a");
    s.store
        .db()
        .execute("DELETE FROM videos WHERE id = ?1", [id])
        .unwrap();
    let w = s.store.wrapped(2026).unwrap();
    assert_eq!((w.views, w.videos), (1, 1));
    assert_eq!((w.top[0].id, w.top[0].name.as_str()), (None, "a"));
    assert_eq!(w.folder, None);
}

#[test]
fn a_moved_file_keeps_its_history() {
    let mut s = library(&["a"]);
    watch(&mut s, "a", "2026-05-01 12:00:00", 60);
    let id = s.id("a");
    std::fs::create_dir(s.at("one/v/new")).unwrap();
    std::fs::rename(s.at("one/v/a.mp4"), s.at("one/v/new/b.mp4")).unwrap();
    s.scan();
    watch(&mut s, "b", "2026-05-02 12:00:00", 60);
    let w = s.store.wrapped(2026).unwrap();
    assert_eq!(w.top.len(), 1);
    assert_eq!(
        (w.top[0].id, w.top[0].name.as_str(), w.top[0].times),
        (Some(id), "b", 2)
    );
    assert_eq!(w.folder.unwrap().0, "new");
}

#[test]
fn the_first_wrapped_has_the_last_days_of_the_year_before() {
    let mut s = library(&["a"]);
    for day in ["2026-12-30", "2026-12-31", "2027-01-01", "2027-12-30"] {
        watch(&mut s, "a", &format!("{day} 12:00:00"), 60);
    }
    let w = s.store.wrapped(2027).unwrap();
    assert_eq!((w.views, w.days.len()), (4, 4));
    assert_eq!(w.counting_from, Some(date("2026-12-30")));
    assert_eq!(w.first_day(), date("2026-12-30"));
    assert_eq!(w.streak.unwrap().length, 3);
    // Only the first one reaches back.
    assert_eq!(s.store.wrapped(2028).unwrap().views, 0);
}

#[test]
fn the_upgrade_starts_with_an_empty_history() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::new(dir.path()).unwrap();
    let old = db::open_with(&paths, &UPGRADES[..1]).unwrap();
    old.execute_batch(
        "INSERT INTO drives (id, volume_serial) VALUES (1, 1);
         INSERT INTO videos (id, drive_id, path, name, size, modified_at, added_at)
             VALUES (1, 1, 'v.mp4', 'v', 1, 1, 1);
         INSERT INTO watch_state VALUES (1, 40000, 1, 0);",
    )
    .unwrap();
    drop(old);
    let db = db::open(&paths).unwrap();
    assert_eq!(rows(&db), 0);
    let kept: i64 = db
        .query_row("SELECT position FROM watch_state", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 40_000);
}
