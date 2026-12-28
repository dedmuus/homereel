mod common;

use common::Setup;
use video_hub::library::videos::{Query, Source, Video};

fn items(s: &Setup, list: i64) -> Vec<Video> {
    s.store.list(&Query::new(Source::Playlist(list))).unwrap()
}

#[test]
fn playlists_hold_videos_from_several_folders_in_any_order() {
    let mut s = Setup::new();
    let a = s.file("one/v/a.mp4", "a");
    s.file("one/w/b.mp4", "b");
    s.file("one/w/c.mp4", "c");
    s.select("one/v");
    s.select("one/w");
    s.scan();
    let list = s.store.create_playlist("  Mine ").unwrap();
    assert!(s.store.create_playlist(" ").is_err());
    let ids = [s.id("a"), s.id("b"), s.id("c"), s.id("a")];
    s.store.add_to_playlist(list, &ids).unwrap();
    let names = |s: &Setup| {
        items(s, list)
            .iter()
            .map(|v| v.name.clone())
            .collect::<String>()
    };
    assert_eq!(names(&s), "abca");
    let last = items(&s, list)[3].item.unwrap();
    s.store.move_in_playlist(list, last, 1).unwrap();
    assert_eq!(names(&s), "aabc");
    let first = items(&s, list)[0].item.unwrap();
    s.store.move_in_playlist(list, first, 99).unwrap();
    assert_eq!(names(&s), "abca");
    s.store.remove_from_playlist(last).unwrap();
    assert_eq!(names(&s), "bca");

    s.store.rename_playlist(list, "Other").unwrap();
    let has_row = |s: &Setup| {
        s.store
            .home_rows()
            .unwrap()
            .iter()
            .any(|r| r.title == "Other")
    };
    assert!(has_row(&s));
    s.store.delete_playlist(list).unwrap();
    assert!(!has_row(&s));
    assert!(a.exists());
    assert_eq!(s.all().len(), 3);
}

fn two_videos() -> (Setup, i64, i64) {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.file("one/v/b.mp4", "b");
    s.select("one/v");
    s.scan();
    let (a, b) = (s.id("a"), s.id("b"));
    (s, a, b)
}

#[test]
fn liking_makes_favorites_once_and_toggles() {
    let (mut s, a, b) = two_videos();
    assert!(!s.store.liked(a).unwrap());
    assert!(s.store.playlists().unwrap().is_empty());
    assert_eq!(s.store.toggle_like(a).unwrap(), (true, "Favorites".into()));
    s.store.toggle_like(b).unwrap();
    assert_eq!(s.store.playlists().unwrap().len(), 1);
    let list = s.store.favorites().unwrap().unwrap().id;
    assert_eq!(items(&s, list).len(), 2);
    // Added a second time by hand, and unliking takes out both.
    s.store.add_to_playlist(list, &[a]).unwrap();
    assert!(!s.store.toggle_like(a).unwrap().0);
    assert!(!s.store.liked(a).unwrap());
    assert_eq!(items(&s, list).len(), 1);
    assert!(s.store.toggle_like(a).unwrap().0);
    assert_eq!(items(&s, list).len(), 2);
}

#[test]
fn favorites_survives_a_rename_and_is_made_again_after_deletion() {
    let (mut s, a, _) = two_videos();
    s.store.toggle_like(a).unwrap();
    let list = s.store.favorites().unwrap().unwrap().id;
    s.store.rename_playlist(list, "Best").unwrap();
    assert!(s.store.liked(a).unwrap());
    assert_eq!(s.store.toggle_like(a).unwrap(), (false, "Best".into()));
    s.store.delete_playlist(list).unwrap();
    // The new playlist may get the old id.
    s.store.create_playlist("Other").unwrap();
    assert!(s.store.favorites().unwrap().is_none());
    assert_eq!(s.store.toggle_like(a).unwrap(), (true, "Favorites".into()));
    assert_eq!(s.store.playlists().unwrap().len(), 2);
}

#[test]
fn an_existing_favourites_playlist_is_used() {
    let (mut s, a, _) = two_videos();
    let list = s.store.create_playlist("FAVOURITES").unwrap();
    s.store.add_to_playlist(list, &[a]).unwrap();
    assert!(s.store.liked(a).unwrap());
    assert!(!s.store.toggle_like(a).unwrap().0);
    assert_eq!(s.store.playlists().unwrap().len(), 1);
}
