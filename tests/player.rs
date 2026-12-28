mod common;

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use common::{H264, run_ffmpeg, sample};
use video_hub::player::PlayerEvent;
use video_hub::player::picture::Picture;
use video_hub::player::pipeline::{self, Pipeline};
use video_hub::player::tracks::TrackKind;
use video_hub::player::video_sink::VideoSink;

const WAIT: Duration = Duration::from_secs(15);

fn wait_for(events: &Receiver<PlayerEvent>, wanted: PlayerEvent) {
    loop {
        let event = events.recv_timeout(WAIT);
        let event = event.unwrap_or_else(|_| panic!("{wanted:?} did not come"));
        assert!(!matches!(event, PlayerEvent::Failed(_)), "{event:?}");
        if event == wanted {
            return;
        }
    }
}

/// Silent, and needs no window.
#[test]
fn seeks_steps_and_changes_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, file) = (dir.path().join("p.mp4"), dir.path().join("a.mkv"));
    sample(&plain, 6, H264);
    let words = dir.path().join("a.srt");
    std::fs::write(&words, "1\n00:00:00,000 --> 00:00:05,000\nHello\n").unwrap();
    let (video, words) = (plain.to_str().unwrap(), words.to_str().unwrap());
    let maps = [
        "-map", "0:v", "-map", "0:a", "-map", "0:a", "-map", "1", "-c", "copy",
    ];
    let names = [
        "-metadata:s:a:1",
        "language=fre",
        "-metadata:s:s:0",
        "title=Words",
    ];
    let mut args = vec!["-i", video, "-i", words];
    args.extend(maps);
    args.extend(names);
    run_ffmpeg(&args, &file);

    pipeline::init().unwrap();
    let (send, events) = mpsc::channel();
    let sink = VideoSink::new(|| {}).unwrap();
    let player = Pipeline::new(&sink, move |e| {
        let _ = send.send(e);
    })
    .unwrap();
    player.set_muted(true);
    player.open(&file).unwrap();
    wait_for(&events, PlayerEvent::Ready);
    let length = player.duration().unwrap().as_millis();
    assert!((5_900..6_200).contains(&length), "{length}");

    let audio = player.tracks(TrackKind::Audio);
    assert_eq!(
        audio.iter().map(|t| t.selected).collect::<Vec<_>>(),
        [true, false]
    );
    assert!(audio[1].label.contains("Track 2"), "{audio:?}");
    assert!(
        player.tracks(TrackKind::Subtitle)[0]
            .label
            .contains("Words")
    );

    player.seek(Duration::from_secs(3), 2.0, true).unwrap();
    wait_for(&events, PlayerEvent::Ready);
    let at = player.position().unwrap().as_millis();
    assert!((2_950..3_050).contains(&at), "{at}");
    let before = sink.take_latest().unwrap().pts;
    // The first step after a seek shows the same frame again.
    for ms in [0, 33] {
        assert!(player.next_frame());
        wait_for(&events, PlayerEvent::Ready);
        let moved = sink.take_latest().unwrap().pts - before;
        assert_eq!(moved.mseconds(), ms);
    }

    player.play().unwrap();
    assert!(player.select(TrackKind::Audio, Some(&audio[1].id)));
    assert!(player.select(TrackKind::Subtitle, None));
    wait_for(&events, PlayerEvent::Ended);
    assert!(player.tracks(TrackKind::Audio)[1].selected);
    assert!(!player.tracks(TrackKind::Subtitle)[0].selected);

    std::fs::write(dir.path().join("bad.mp4"), "not a video").unwrap();
    player.open(&dir.path().join("bad.mp4")).ok();
    let failed = |e| matches!(e, PlayerEvent::Failed(_));
    while !failed(events.recv_timeout(WAIT).expect("no error came")) {}
}

#[test]
fn a_gif_repeats_and_an_image_shows_once() {
    let dir = tempfile::tempdir().unwrap();
    let (gif, png) = (dir.path().join("a.gif"), dir.path().join("a.png"));
    run_ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=64x48:r=25:d=0.2"], &gif);
    run_ffmpeg(
        &["-f", "lavfi", "-i", "testsrc=s=64x48", "-frames:v", "1"],
        &png,
    );
    let show = |file| {
        let (send, frames) = mpsc::channel();
        let picture = Picture::open(file, move |f| {
            let _ = send.send(f.unwrap().width());
        });
        (picture, frames)
    };
    let (picture, frames) = show(gif);
    for _ in 0..12 {
        assert_eq!(frames.recv_timeout(WAIT).unwrap(), 64);
    }
    picture.set_paused(true);
    std::thread::sleep(Duration::from_millis(100));
    while frames.try_recv().is_ok() {}
    assert!(frames.recv_timeout(Duration::from_millis(200)).is_err());
    let (_picture, frames) = show(png);
    assert_eq!(frames.iter().count(), 1);
}
