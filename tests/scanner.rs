mod common;

use std::path::Path;
use std::process::Command;

use common::Setup;
use video_hub::library::drives::DriveSource;
use video_hub::library::videos::{Query, Source, State};

fn in_playlist(s: &mut Setup, name: &str) -> i64 {
    let list = s.store.create_playlist("List").unwrap();
    s.store.add_to_playlist(list, &[s.id(name)]).unwrap();
    list
}

fn playlist(s: &Setup, list: i64) -> Vec<(String, State)> {
    let videos = s.store.list(&Query::new(Source::Playlist(list)));
    videos
        .unwrap()
        .into_iter()
        .map(|v| (v.path, v.state))
        .collect()
}

#[test]
fn finds_videos_in_subfolders_once() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.file("one/v/deep/er/B.MKV", "b");
    s.file("one/v/notes.txt", "c");
    s.file("one/other/c.mp4", "d");
    s.select("one/v");
    s.select("one/v/deep");
    s.scan();
    assert_eq!(s.names(), ["a", "B"]);
}

#[test]
fn links_are_not_followed() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.file("one/outside/b.mp4", "b");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args(
            [s.at("one/v/link"), s.at("one/outside")]
                .map(|p| p.to_string_lossy().replace('/', "\\")),
        )
        .output()
        .unwrap();
    assert!(made.status.success());
    s.select("one/v");
    s.scan();
    assert_eq!(s.names(), ["a"]);
}

#[test]
fn a_moved_file_keeps_its_playlists() {
    let mut s = Setup::new();
    let file = s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let list = in_playlist(&mut s, "a");
    let id = s.id("a");
    std::fs::create_dir(s.at("one/v/new")).unwrap();
    std::fs::rename(file, s.at("one/v/new/b.mp4")).unwrap();
    s.scan();
    assert_eq!(s.id("b"), id);
    assert_eq!(
        playlist(&s, list),
        [("v\\new\\b.mp4".into(), State::Available)]
    );
    assert_eq!(s.store.take_removed().len(), 1);
}

#[test]
fn two_matches_are_separate_videos() {
    let mut s = Setup::new();
    let file = s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let list = in_playlist(&mut s, "a");
    std::fs::copy(&file, s.at("one/v/b.mp4")).unwrap();
    std::fs::rename(&file, s.at("one/v/c.mp4")).unwrap();
    s.scan();
    assert_eq!(s.names(), ["b", "c"]);
    assert_eq!(playlist(&s, list), [("v\\a.mp4".into(), State::Missing)]);
}

#[test]
fn a_renamed_subfolder_keeps_its_playlists() {
    let mut s = Setup::new();
    s.file("one/v/old/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let list = in_playlist(&mut s, "a");
    std::fs::rename(s.at("one/v/old"), s.at("one/v/new")).unwrap();
    s.scan();
    assert_eq!(
        playlist(&s, list),
        [("v\\new\\a.mp4".into(), State::Available)]
    );
}

#[test]
fn a_move_found_late_merges_both_rows() {
    let mut s = Setup::new();
    s.file("one/keep/x.mp4", "x");
    let usb = s.at("two");
    s.drives.connect(2, &usb);
    s.reconnect();
    let file = s.file("two/v/a.mp4", "a");
    s.select("two/v");
    s.select("one/keep");
    s.scan();
    let list = in_playlist(&mut s, "a");
    let old = s.id("a");
    s.store.save_position(old, 1_000, 100_000).unwrap();

    // The file goes to the other drive while the first one is not connected.
    std::fs::rename(file, s.at("one/keep/a.mp4")).unwrap();
    s.drives.remove(2);
    s.scan();
    let both = s.all();
    let new = both
        .iter()
        .find(|v| v.name == "a" && v.id != old)
        .unwrap()
        .id;
    std::thread::sleep(std::time::Duration::from_millis(3));
    s.store.save_position(new, 50_000, 100_000).unwrap();
    s.store.add_to_playlist(list, &[new]).unwrap();

    s.drives.connect(2, &usb);
    s.reconnect();
    s.scan();
    let kept = s.store.video(old).unwrap().unwrap();
    assert_eq!(
        (kept.path.as_str(), kept.position),
        ("keep\\a.mp4", Some(50_000))
    );
    assert!(s.store.video(new).unwrap().is_none());
    assert_eq!(playlist(&s, list).len(), 2);

    // The number of a removed row is not used again, so its pictures are not either.
    s.file("one/keep/z.mp4", "z");
    s.scan();
    assert!(s.id("z") > new);
}

#[test]
fn a_swapped_file_loses_its_old_thumbnail() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let thumb = s.paths.thumb(s.id("a"), video_hub::paths::SMALL);
    std::fs::write(&thumb, "old").unwrap();
    s.scan();
    assert!(thumb.exists());
    s.file("one/v/a.mp4", "something longer");
    s.scan();
    assert!(!thumb.exists());
}

fn icacls(folder: &Path, args: &[&str]) {
    let done = Command::new("icacls")
        .arg(folder)
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success());
}

#[test]
fn an_unreadable_folder_marks_nothing_missing() {
    let mut s = Setup::new();
    s.file("one/v/locked/a.mp4", "a");
    s.file("one/v/b.mp4", "b");
    s.select("one/v");
    s.scan();
    let locked = s.at("one/v/locked");
    icacls(&locked, &["/deny", "*S-1-1-0:(RD)"]);
    std::fs::remove_file(s.at("one/v/b.mp4")).unwrap();
    s.scan();
    icacls(&locked, &["/remove:d", "*S-1-1-0"]);
    assert_eq!(s.names(), ["a"]);
}

#[test]
fn a_drive_removed_during_a_scan_marks_nothing_missing() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    std::fs::rename(s.at("one/v"), s.at("one/gone")).unwrap();
    let outcome = s.scan_files();
    s.drives.remove(1);
    s.store.finish_scan(&outcome, s.drives.connected()).unwrap();
    assert_eq!(s.all()[0].state, State::Offline);
}

#[test]
fn a_deleted_selected_folder_is_marked() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    std::fs::remove_dir_all(s.at("one/v")).unwrap();
    s.scan();
    assert!(s.all().is_empty());
    assert_eq!(s.store.folders().unwrap()[0].state, State::Missing);
}

#[test]
fn a_removed_folder_comes_back_with_its_data() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.file("one/v/in/b.mp4", "b");
    let (drive, path) = s.select("one/v");
    s.select("one/v/in");
    s.scan();
    s.store.add_folder_row(drive, &path).unwrap();
    let list = in_playlist(&mut s, "a");
    let folder = s.store.folders().unwrap()[0].id;
    assert_eq!(s.store.folder_loss(folder).unwrap(), 1);
    s.store.remove_folder(folder).unwrap();
    assert_eq!(s.names(), ["b"]);
    assert_eq!(playlist(&s, list)[0].1, State::Missing);
    let rows = s.store.row_settings().unwrap();
    assert!(!rows.iter().any(|r| r.title == "v"));
    s.select("one/v");
    s.scan();
    assert_eq!(playlist(&s, list)[0].1, State::Available);
    let rows = s.store.row_settings().unwrap();
    assert!(rows.iter().any(|r| r.title == "v"));
}

#[test]
fn a_whole_drive_can_be_selected() {
    let mut s = Setup::new();
    s.file("one/a.mp4", "a");
    s.file("one/sub/b.mp4", "b");
    s.select("one");
    s.scan();
    assert_eq!(s.names(), ["a", "b"]);
    assert!(s.store.folders().unwrap()[0].title.starts_with("Drive 1"));
}
