mod common;

use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use common::Setup;
use video_hub::error::AppError;
use video_hub::library::videos::State;
use video_hub::platform::recycle::recycle;

/// Takes the test's own file out of the Recycle Bin again, with the note Windows keeps on it.
fn restore(place: &Path, to: &Path) {
    let name = place.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("$R"), "{place:?}");
    std::fs::rename(place, to).unwrap();
    let _ = std::fs::remove_file(place.with_file_name(name.replacen("$R", "$I", 1)));
}

#[test]
fn a_recycled_file_comes_back_with_everything_saved() {
    let mut s = Setup::new();
    s.file("one/v/keep.mp4", "keep");
    s.file("one/v/away.mp4", "away");
    s.select("one/v");
    s.scan();
    let id = s.id("away");
    s.store.save_position(id, 40_000, 100_000).unwrap();
    let file = s.dir.path().join("one/v/away.mp4").canonicalize().unwrap();
    let file = PathBuf::from(file.to_str().unwrap().trim_start_matches(r"\\?\"));
    let before = std::fs::read(&file).unwrap();

    let place = recycle(&file).unwrap();
    assert!(!file.exists() && place.exists());
    assert_eq!(std::fs::read(&place).unwrap(), before);
    s.store.mark_missing(id).unwrap();
    let names: Vec<_> = s.store.visible_videos().unwrap();
    assert_eq!(names.len(), 1);

    restore(&place, &file);
    s.scan();
    let back = s.store.video(id).unwrap().unwrap();
    assert_eq!(
        (back.state, back.position),
        (State::Available, Some(40_000))
    );
}

#[test]
fn a_file_that_cannot_be_recycled_stays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    std::fs::write(&file, "a").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    assert!(matches!(recycle(&file), Err(AppError::NotRecycled(_))));
    drop(held);
    assert!(matches!(recycle(dir.path()), Err(AppError::NotRecycled(_))));

    // This PC's own network share has no Recycle Bin. Not every account can open it.
    let path = file.to_str().unwrap();
    let share = PathBuf::from(format!(r"\\localhost\{}${}", &path[..1], &path[2..]));
    if share.exists() {
        assert_eq!(recycle(&share), Err(AppError::NoRecycleBin));
    } else {
        eprintln!("skipped: the network share could not be opened");
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"a");
}
