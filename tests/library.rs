mod common;

use common::Setup;
use homereel::library::home::RowKind;
use homereel::library::scanner::Kind;
use homereel::library::videos::{Query, Source, Video};

#[test]
fn continue_watching_starts_at_30_seconds_and_ends_at_95_percent() {
    let mut s = Setup::new();
    for name in ["29s", "30s", "94", "95"] {
        s.file(&format!("one/v/{name}.mp4"), name);
    }
    s.select("one/v");
    s.scan();
    for (name, position) in [
        ("29s", 29_000),
        ("30s", 30_000),
        ("94", 940_000),
        ("95", 950_000),
    ] {
        s.store
            .save_position(s.id(name), position, 1_000_000)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let rows = s.store.home_rows().unwrap();
    assert_eq!(rows[0].kind, RowKind::Continue);
    let names: Vec<_> = rows[0].videos.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["94", "30s"]);
    let start = |name| s.store.video(s.id(name)).unwrap().unwrap().resume_at();
    assert_eq!((start("29s"), start("95")), (29_000, 0));
    s.store.forget_position(s.id("94")).unwrap();
    assert_eq!(s.store.home_rows().unwrap()[0].videos.len(), 1);
}

#[test]
fn folder_pages_have_one_section_per_subfolder() {
    let mut s = Setup::new();
    for path in ["Clip 10", "Clip 2", "sub/x", "sub/deep/y", "Another/z"] {
        s.file(&format!("one/v/{path}.mp4"), path);
    }
    let (drive, path) = s.select("one/v");
    s.scan();
    let folder = Source::Folder(drive, path);
    let query = Query::new(folder);
    let sections = s.store.page(&query).unwrap().sections;
    let shown: Vec<(String, Vec<String>)> = sections
        .iter()
        .map(|s| {
            (
                s.title.clone(),
                s.videos.iter().map(|v| v.name.clone()).collect(),
            )
        })
        .collect();
    let expected = [
        ("", vec!["Clip 2", "Clip 10"]),
        ("Another", vec!["z"]),
        ("sub", vec!["x", "y"]),
    ];
    assert_eq!(
        shown,
        expected.map(|(t, v)| (t.to_string(), v.into_iter().map(String::from).collect()))
    );
    assert_eq!(sections[2].folder.as_deref(), Some("v\\sub"));
    assert_eq!(s.store.list(&query).unwrap().len(), 5);
    let search = Query {
        search: "CLIP 1".into(),
        ..query.clone()
    };
    assert_eq!(s.store.list(&search).unwrap().len(), 1);
    let flat = Query {
        grouped: false,
        ..query
    };
    let names = |v: Vec<Video>| v.into_iter().map(|v| v.name).collect::<Vec<_>>();
    assert_eq!(
        names(s.store.list(&flat).unwrap()),
        ["Clip 2", "Clip 10", "x", "y", "z"]
    );
}

#[test]
fn videos_images_and_gifs_are_kept_apart() {
    let mut s = Setup::new();
    for path in ["cars/a.mp4", "cars/b.JPG", "cars/c.gif", "pets/d.png"] {
        s.file(&format!("one/main/{path}"), path);
    }
    let (drive, path) = s.select("one/main");
    s.scan();
    let titles = |kind, below: &str| {
        let folder = Source::Folder(drive, format!("{path}{below}"));
        let page = s.store.page(&Query {
            kind: Some(kind),
            ..Query::new(folder)
        });
        let page = page.unwrap();
        let sections: Vec<_> = page.sections.iter().map(|s| s.title.clone()).collect();
        (page.kind.unwrap(), page.counts, sections.join(","))
    };
    assert_eq!(
        titles(Kind::Video, ""),
        (Kind::Video, [1, 2, 1], "cars".into())
    );
    assert_eq!(
        titles(Kind::Image, ""),
        (Kind::Image, [1, 2, 1], "cars,pets".into())
    );
    assert_eq!(titles(Kind::Gif, ""), (Kind::Gif, [1, 2, 1], "cars".into()));
    // A folder with no videos shows what it has.
    assert_eq!(
        titles(Kind::Video, "\\pets"),
        (Kind::Image, [0, 1, 0], "".into())
    );
}

#[test]
fn rows_can_be_moved_and_hidden() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    let (drive, path) = s.select("one/v");
    s.scan();
    s.store.add_folder_row(drive, &path).unwrap();
    s.store.add_folder_row(drive, &path).unwrap();
    let titles = |s: &Setup| -> Vec<String> {
        s.store
            .home_rows()
            .unwrap()
            .into_iter()
            .map(|r| r.title)
            .collect()
    };
    // Continue Watching is empty, so it is not shown.
    assert_eq!(titles(&s), ["Recently Added", "v"]);
    let id = s.store.row_settings().unwrap()[2].id;
    s.store.move_row(id, -2).unwrap();
    assert_eq!(titles(&s), ["v", "Recently Added"]);
    s.store.hide_row(id, true).unwrap();
    assert_eq!(titles(&s), ["Recently Added"]);
    s.store.remove_folder_row(id).unwrap();
    assert_eq!(s.store.row_settings().unwrap().len(), 2);
}

#[test]
fn search_finds_folders_too() {
    let mut s = Setup::new();
    for path in [
        "one/main/Cars/a",
        "one/main/Cars/Old cars/b",
        "one/main/pets/cars",
        "one/other/cars/c",
    ] {
        s.file(&format!("{path}.mp4"), path);
    }
    let (drive, path) = s.select("one/main");
    s.scan();
    let search = |source, words: &str| {
        let page = s.store.page(&Query {
            search: words.into(),
            ..Query::new(source)
        });
        let page = page.unwrap();
        let folders = page.folders.into_iter();
        let folders: Vec<_> = folders.map(|f| (f.name, f.inside, f.count)).collect();
        let videos: usize = page.sections.iter().map(|s| s.videos.len()).sum();
        (folders, videos)
    };
    let cars = || ("Cars".to_string(), "main".to_string(), 2);
    let old = || ("Old cars".to_string(), "Cars".to_string(), 1);
    assert_eq!(search(Source::All, "CAR"), (vec![cars(), old()], 1));
    assert_eq!(search(Source::All, "car old"), (vec![old()], 0));
    assert_eq!(search(Source::All, ""), (vec![], 3));
    // The selected folder itself is found from All Videos, but not from its own page.
    assert_eq!(search(Source::All, "main").0.len(), 1);
    let main = Source::Folder(drive, path);
    assert_eq!(search(main.clone(), "main").0.len(), 0);
    assert_eq!(search(main, "old").0, [old()]);
}
