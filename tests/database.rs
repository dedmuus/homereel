mod common;

use common::Setup;
use homereel::error::AppError;
use homereel::library::db::{self, UPGRADES};
use homereel::library::drives::DriveSource;
use homereel::library::videos::{Query, Source};
use homereel::paths::{AppPaths, SMALL};
use homereel::player::queue::QueueItem;
use homereel::settings::{Settings, Sort};

#[test]
fn an_older_version_is_upgraded_and_backed_up() {
    let mut s = Setup::new();
    s.store.create_playlist("Kept").unwrap();
    let paths = s.paths.clone();
    drop(s.store);
    let mut newer = UPGRADES.to_vec();
    newer.push("CREATE TABLE extra (id INTEGER PRIMARY KEY);");
    let db = db::open_with(&paths, &newer).unwrap();
    assert_eq!(db::version(&db).unwrap(), UPGRADES.len() + 1);
    let kept: String = db
        .query_row("SELECT name FROM playlists", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "Kept");
    let before = format!("before-v{}", newer.len());
    assert!(
        db::backups(&paths)
            .iter()
            .any(|b| b.to_string_lossy().contains(&before))
    );
}

#[test]
fn a_failed_upgrade_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::new(dir.path()).unwrap();
    drop(db::open(&paths).unwrap());
    let mut newer = UPGRADES.to_vec();
    newer.push("CREATE TABLE extra (id INTEGER); INSERT INTO nowhere VALUES (1);");
    assert!(db::open_with(&paths, &newer).is_err());
    let db = db::open(&paths).unwrap();
    assert_eq!(db::version(&db).unwrap(), UPGRADES.len());
    assert!(db.prepare("SELECT * FROM extra").is_err());
}

#[test]
fn a_newer_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::new(dir.path()).unwrap();
    let db = db::open(&paths).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    assert_eq!(db::open(&paths).unwrap_err(), AppError::DatabaseTooNew);
}

#[test]
fn three_backups_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::new(dir.path()).unwrap();
    drop(db::open(&paths).unwrap());
    for day in 1..=4 {
        std::fs::write(
            paths.backups().join(format!("library-2020-01-0{day}.db")),
            "",
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(db::open(&paths).unwrap());
    let kept = db::backups(&paths);
    assert_eq!(kept.len(), 3);
    assert!(kept[1].ends_with("library-2020-01-04.db"));
    assert!(kept[2].ends_with("library-2020-01-03.db"));
}

#[test]
fn restoring_brings_back_playlists() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let list = s.store.create_playlist("Mine").unwrap();
    s.store.add_to_playlist(list, &[s.id("a")]).unwrap();
    let (paths, connected) = (s.paths.clone(), s.drives.connected());
    drop(s.store);
    let (old, new) = (paths.thumb(1, SMALL), paths.thumb(99, SMALL));
    std::fs::write(&old, "").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    drop(db::open(&paths).unwrap()); // makes today's backup
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(&new, "").unwrap();
    std::fs::write(paths.database(), "this is not a database").unwrap();
    assert!(db::open(&paths).is_err());
    db::restore(&paths).unwrap();
    assert!(old.exists() && !new.exists());
    let store = homereel::library::Store::open(paths, connected).unwrap();
    let videos = store.list(&Query::new(Source::Playlist(list))).unwrap();
    assert_eq!(videos[0].name, "a");
}

#[test]
fn settings_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = db::open(&AppPaths::new(dir.path()).unwrap()).unwrap();
    let mut settings = Settings::read(&db).unwrap();
    assert_eq!((settings.volume, settings.sort), (100, Sort::Name));
    settings.volume = 150;
    settings.sort = Sort::Length;
    settings.cover_flow = true;
    settings.sidebar_visible = false;
    settings.blur_sides = false;
    settings.side_by_side = true;
    // On a screen to the left of the main one.
    settings.pill_at = Some((-1500, 40));
    settings.random_left_out = vec![(1, "Videos\\Old".into())];
    settings.queue = (
        vec![QueueItem::Library(4), QueueItem::File("D:\\é.mp4".into())],
        1,
    );
    settings.save(&mut db).unwrap();
    assert_eq!(Settings::read(&db).unwrap(), settings);
}
