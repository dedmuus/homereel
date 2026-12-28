mod common;

use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use common::{H264, Setup, ffmpeg, run_ffmpeg, sample};
use video_hub::library::MAX_FAILURES;
use video_hub::media::{MediaJobs, Prepare, probe, thumbs};
use video_hub::paths::{LARGE, SMALL};

static GO: AtomicBool = AtomicBool::new(false);

#[test]
fn makes_details_and_both_thumbnails() {
    let mut s = Setup::new();
    std::fs::create_dir_all(s.at("one/v")).unwrap();
    sample(&s.at("one/v/a.mp4"), 4, H264);
    s.select("one/v");
    s.scan();
    let video = s.store.unprepared().unwrap().remove(0);
    let (done, results) = mpsc::channel();
    let jobs = MediaJobs::start(s.paths.clone(), Some(ffmpeg()), move |p| {
        let _ = done.send(p);
    });
    jobs.set_waiting(vec![Prepare {
        video: video.id,
        file: video.file.unwrap(),
        duration: None,
        thumbnails: true,
    }]);
    let prepared = results.recv_timeout(Duration::from_secs(20)).unwrap();
    prepared.result.unwrap();
    s.store
        .save_details(video.id, &prepared.details.unwrap())
        .unwrap();
    let video = s.store.video(video.id).unwrap().unwrap();
    assert_eq!((video.width, video.height), (Some(320), Some(180)));
    assert!((video.duration.unwrap() - 4000).abs() < 100);
    assert_eq!(video.audio_codec.as_deref(), Some("aac"));
    assert_eq!(
        thumbs::open(&s.paths.thumb(video.id, SMALL))
            .unwrap()
            .width(),
        320
    );
    assert!(s.paths.thumb(video.id, LARGE).exists());
    assert!(s.store.unprepared().unwrap().is_empty());
    jobs.close();
}

#[test]
fn images_and_gifs_need_no_ffmpeg() {
    let s = Setup::new();
    let (done, results) = mpsc::channel();
    let jobs = MediaJobs::start(s.paths.clone(), None, move |p| {
        let _ = done.send(p);
    });
    let mut waiting = vec![Prepare {
        video: 9,
        file: s.at("waits for FFmpeg.mp4"),
        duration: None,
        thumbnails: true,
    }];
    for (video, name) in [
        (1, "a.png"),
        (2, "b.gif"),
        (3, "c.jpg"),
        (4, "d.webp"),
        (5, "e.bmp"),
    ] {
        let file = s.at(name);
        run_ffmpeg(
            &["-f", "lavfi", "-i", "testsrc=s=600x300", "-frames:v", "1"],
            &file,
        );
        waiting.push(Prepare {
            video,
            file,
            duration: None,
            thumbnails: true,
        });
    }
    jobs.set_waiting(waiting);
    for _ in 0..5 {
        let prepared = results.recv_timeout(Duration::from_secs(20)).unwrap();
        prepared.result.unwrap();
        assert_eq!(prepared.details.unwrap().width, Some(600));
        let small = thumbs::open(&s.paths.thumb(prepared.video, SMALL)).unwrap();
        assert_eq!((small.width(), small.height()), (480, 240));
    }
    assert_eq!(jobs.remaining(), 1);
    jobs.close();
}

#[test]
fn a_dark_start_is_skipped() {
    let s = Setup::new();
    let file = s.at("dark.mp4");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:d=3",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:d=7",
            "-filter_complex",
            "[0][1]concat=n=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
        ],
        &file,
    );
    thumbs::make(&ffmpeg(), &file, 10_000, &s.paths, 1, &GO).unwrap();
    let picture = thumbs::open(&s.paths.thumb(1, SMALL)).unwrap().to_luma8();
    assert!(picture.get_pixel(5, 5).0[0] > 200);
}

#[test]
fn a_damaged_file_stops_after_two_failures_until_it_changes() {
    let mut s = Setup::new();
    let file = s.file("one/v/a.mp4", "not a video");
    s.select("one/v");
    s.scan();
    let id = s.id("a");
    for _ in 0..MAX_FAILURES {
        assert_eq!(s.store.unprepared().unwrap().len(), 1);
        assert!(probe::details(&ffmpeg(), &file, &GO).is_err());
        s.store.thumbnail_failed(id).unwrap();
    }
    assert!(s.store.unprepared().unwrap().is_empty());
    s.file("one/v/a.mp4", "changed, still not a video");
    s.scan();
    assert_eq!(s.store.unprepared().unwrap().len(), 1);
}

#[test]
fn a_custom_image_is_not_replaced() {
    let mut s = Setup::new();
    s.file("one/v/a.mp4", "a");
    s.select("one/v");
    s.scan();
    let id = s.id("a");
    let picture = s.at("picture.png");
    image::RgbImage::from_pixel(2000, 1000, image::Rgb([200, 30, 30]))
        .save(&picture)
        .unwrap();
    thumbs::set_custom(&s.paths, id, &picture).unwrap();
    s.store.set_custom_image(id, true).unwrap();
    let large = std::fs::read(s.paths.thumb(id, LARGE)).unwrap();
    s.file("one/v/a.mp4", "a changed file");
    s.scan();
    assert_eq!(std::fs::read(s.paths.thumb(id, LARGE)).unwrap(), large);
    assert!(s.store.video(id).unwrap().unwrap().custom_image);
    thumbs::clear_custom(&s.paths, id);
    s.store.set_custom_image(id, false).unwrap();
    assert!(!s.paths.thumb(id, LARGE).exists() && !s.paths.custom(id).exists());
}

#[test]
fn a_disguised_playlist_never_contacts_a_server() {
    let s = Setup::new();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let address = server.local_addr().unwrap();
    let file = s.file(
        "net.mp4",
        &format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXTINF:5,\nhttp://{address}/a.ts\n#EXT-X-ENDLIST\n"
        ),
    );
    assert!(probe::details(&ffmpeg(), &file, &GO).is_err());
    assert!(thumbs::make(&ffmpeg(), &file, 5_000, &s.paths, 1, &GO).is_err());
    assert!(
        server.accept().is_err(),
        "something connected to the server"
    );
}
