mod common;

use common::Setup;
use video_hub::library::drives::{DriveSource, WindowsDrives};
use video_hub::library::videos::{Query, Source, State};

#[test]
fn a_drive_can_come_back_with_another_letter() {
    let mut s = Setup::new();
    s.drives.connect(2, &s.at("e"));
    s.reconnect();
    s.file("e/v/a.mp4", "a");
    s.select("e/v");
    s.scan();
    let id = s.id("a");
    let list = s.store.create_playlist("List").unwrap();
    s.store.add_to_playlist(list, &[id]).unwrap();
    s.store.save_position(id, 40_000, 100_000).unwrap();

    s.drives.remove(2);
    s.reconnect();
    let video = &s.all()[0];
    assert_eq!((video.state, video.file.is_none()), (State::Offline, true));
    assert_eq!(s.store.folders().unwrap()[0].state, State::Offline);
    s.scan();
    assert_eq!(s.all()[0].state, State::Offline);

    std::fs::rename(s.at("e"), s.at("k")).unwrap();
    s.drives.connect(2, &s.at("k"));
    assert!(s.store.set_drives(s.drives.connected()).unwrap());
    s.scan();
    let video = &s.store.list(&Query::new(Source::Playlist(list))).unwrap()[0];
    assert_eq!((video.id, video.state), (id, State::Available));
    assert_eq!(
        video.file.as_deref(),
        Some(s.at("k").join("v\\a.mp4").as_path())
    );
    assert_eq!(video.position, Some(40_000));
}

#[test]
fn a_deleted_file_is_missing_and_can_return() {
    let mut s = Setup::new();
    let file = s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let id = s.id("a");
    std::fs::remove_file(&file).unwrap();
    s.scan();
    assert!(s.all().is_empty());
    assert_eq!(s.store.video(id).unwrap().unwrap().state, State::Missing);
    s.file("one/v/a.mp4", "a");
    s.scan();
    assert_eq!(s.id("a"), id);
}

#[test]
fn windows_lists_the_system_drive() {
    let drives = WindowsDrives.connected();
    assert!(
        drives
            .iter()
            .any(|d| d.root.as_os_str() == "C:\\" && d.serial != 0)
    );
}
