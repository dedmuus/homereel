mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{H264, ffmpeg, run_ffmpeg, sample};
use video_hub::error::AppError;
use video_hub::media::trim::{Failure, Trim, default_name, find_cut, trim};

static GO: AtomicBool = AtomicBool::new(false);

/// A checksum of every decoded picture.
fn pictures(file: &Path) -> Vec<String> {
    let out = Command::new(ffmpeg().ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-f", "framemd5", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.rsplit(',').next().unwrap().trim().to_string())
        .collect()
}

fn job(file: &Path, start: i64, end: i64) -> Trim {
    Trim {
        file: file.into(),
        cut: find_cut(&ffmpeg(), file, start, &GO).unwrap(),
        end,
        destination: default_name(file),
        leave_out_others: false,
    }
}

fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path());
    files
        .filter(|f| f.extension().is_some_and(|e| e == "part"))
        .collect()
}

#[test]
fn every_type_starts_on_the_right_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mpeg4 = &["-c:v", "mpeg4", "-g", "60", "-c:a", "libmp3lame"][..];
    let vp8 = &[
        "-c:v",
        "libvpx",
        "-deadline",
        "realtime",
        "-g",
        "60",
        "-c:a",
        "libopus",
    ][..];
    let prores = &["-c:v", "prores_ks", "-c:a", "pcm_s16le"][..];
    let types = [
        ("a.mp4", H264),
        ("b.m4v", H264),
        ("c.mov", H264),
        ("d.3gp", H264),
        ("e.mkv", H264),
        ("f.webm", vp8),
        ("g.avi", mpeg4),
        ("h.flv", H264),
        ("i.mov", prores),
    ];
    std::thread::scope(|threads| {
        for (name, codecs) in types {
            let file = dir.path().join(name);
            threads.spawn(move || {
                sample(&file, 8, codecs);
                let before = std::fs::read(&file).unwrap();
                let trim_job = job(&file, 3_100, 6_000);
                let cut = if name == "i.mov" { 3_100 } else { 2_000 };
                assert!(
                    (trim_job.cut.at - cut).abs() <= 34,
                    "{name}: {:?}",
                    trim_job.cut
                );
                let new = trim(&ffmpeg(), &trim_job, &GO, |_| {})
                    .unwrap_or_else(|e| panic!("{name}: {e:?}"));
                // In AVI and FLV files the video starts a little after zero, so times do not give the number.
                let first = if name == "i.mov" { 93 } else { 60 };
                let (old, new) = (pictures(&file), pictures(&new));
                assert_eq!(old[first], new[0], "{name}");
                let wanted = (6_000 - trim_job.cut.at) as f64 * 0.03;
                assert!(
                    (new.len() as f64 - wanted).abs() <= 6.0,
                    "{name}: {}",
                    new.len()
                );
                assert_eq!(std::fs::read(&file).unwrap(), before);
            });
        }
    });
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn other_types_are_refused() {
    for kind in ["ts", "m2ts", "mts", "wmv", "mpg", "mpeg"] {
        let file = PathBuf::from(format!("a.{kind}"));
        let refused = find_cut(&ffmpeg(), &file, 0, &GO);
        assert!(matches!(refused, Err(AppError::CannotTrim(_))));
    }
}

#[test]
fn existing_files_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    sample(&file, 4, H264);
    std::fs::write(dir.path().join("a trimmed.mp4"), "mine").unwrap();
    std::fs::write(dir.path().join("a trimmed.mp4.part"), "from a crash").unwrap();
    let new = trim(&ffmpeg(), &job(&file, 0, 3_000), &GO, |_| {}).unwrap();
    assert_eq!(new, dir.path().join("a trimmed (2).mp4"));
    let kept = std::fs::read_to_string(dir.path().join("a trimmed.mp4")).unwrap();
    assert_eq!(kept, "mine");
}

#[test]
fn nothing_is_left_after_cancelling_or_failing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    sample(&file, 4, H264);
    let cancel = AtomicBool::new(false);
    let whole = job(&file, 0, 4_000);
    let stopped = trim(&ffmpeg(), &whole, &cancel, |_| {
        cancel.store(true, Ordering::Relaxed)
    });
    assert_eq!(stopped, Err(Failure::Other(AppError::Cancelled)));
    let mut wrong = whole.clone();
    wrong.destination = dir.path().join("b.webm");
    let failed = trim(&ffmpeg(), &wrong, &GO, |_| {});
    assert!(matches!(
        failed,
        Err(Failure::Other(AppError::FfmpegFailed(_)))
    ));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_track_that_cannot_be_copied_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, file) = (dir.path().join("p.mkv"), dir.path().join("a.mkv"));
    sample(&plain, 4, H264);
    let font = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/fonts/RobotoSlab-Regular.ttf"
    );
    let input = plain.to_str().unwrap();
    run_ffmpeg(
        &[
            "-i",
            input,
            "-attach",
            font,
            "-metadata:s:t",
            "mimetype=font/ttf",
            "-c",
            "copy",
        ],
        &file,
    );
    let mut all = job(&file, 0, 3_000);
    all.destination = dir.path().join("out.mp4");
    let failed = trim(&ffmpeg(), &all, &GO, |_| {});
    assert!(
        matches!(&failed, Err(Failure::Tracks { names, .. }) if names == &["attachment"]),
        "{failed:?}"
    );
    all.leave_out_others = true;
    trim(&ffmpeg(), &all, &GO, |_| {}).unwrap();
}
