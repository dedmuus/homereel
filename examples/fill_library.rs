//! Fills an empty folder with a ready-made library, to measure starting and scrolling.
//!
//! cargo run --release --example fill_library -- <empty folder> [count, default 5000]
//!
//! Then start the app with HOMEREEL_DATA set to `<folder>\data`. The files in `<folder>\videos`
//! are stubs of a few bytes, so they cannot be played.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use homereel::error::{AppError, Result};
use homereel::library::Store;
use homereel::library::drives::{DriveSource, WindowsDrives};
use homereel::library::scanner::{self, Kind};
use homereel::library::videos::Video;
use homereel::media::probe::Details;
use homereel::media::thumbs;
use homereel::paths::{AppPaths, LARGE, SMALL};
use image::{DynamicImage, Rgb, RgbImage};

const FOLDERS: [&str; 20] = [
    "Travel",
    "Travel\\Iceland 2024",
    "Travel\\Japan 2023",
    "Travel\\Japan 2023\\Kyoto",
    "Family",
    "Family\\Birthdays",
    "Family\\Holidays",
    "Gaming",
    "Gaming\\Highlights",
    "Music Videos",
    "Concerts",
    "Cooking",
    "Tutorials",
    "Tutorials\\Blender",
    "Tutorials\\Rust",
    "Sports",
    "Drone Footage",
    "Nature",
    "Screen Recordings",
    "Short Films",
];
const FIRST: [&str; 16] = [
    "Morning",
    "Golden",
    "Quiet",
    "Hidden",
    "Snowy",
    "Late Night",
    "Summer",
    "Rainy",
    "Old Town",
    "Northern",
    "Slow",
    "First",
    "Wild",
    "Coastal",
    "Final",
    "Electric",
];
const SECOND: [&str; 16] = [
    "Harbour",
    "Walk",
    "Session",
    "Drive",
    "Garden",
    "Match",
    "Waterfall",
    "Rehearsal",
    "Market",
    "Skyline",
    "Trail",
    "Workshop",
    "Bridge",
    "Campfire",
    "Train Ride",
    "Interview",
];
const PICTURES: usize = 50;
const WATCHING: usize = 30;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let count = args.get(1).map_or(Some(5000), |c| c.parse().ok());
    let (Some(folder), Some(count), true) = (args.first(), count, args.len() <= 2) else {
        eprintln!("usage: fill_library <empty folder> [count, default 5000]");
        std::process::exit(2);
    };
    if let Err(e) = fill(Path::new(folder), count) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn fill(folder: &Path, count: usize) -> Result<()> {
    let started = Instant::now();
    let folder = std::path::absolute(folder)?;
    check_target(&folder)?;
    let videos = folder.join("videos");
    let bytes = write_stubs(&videos, count)?;
    println!("{count} stub files written, {bytes} bytes");

    let paths = AppPaths::new(folder.join("data"))?;
    let mut store = Store::open(paths.clone(), WindowsDrives.connected())?;
    let (drive, path) = store.add_folder(&videos)?;
    scan(&mut store)?;
    let saved = by_id(&store)?;
    if saved.len() != count {
        return Err(AppError::Io(format!(
            "{} of {count} files were saved",
            saved.len()
        )));
    }

    store.db().execute_batch("BEGIN")?;
    for (n, video) in saved.iter().enumerate() {
        store.save_details(video.id, &details(n, video.kind()))?;
    }
    store.db().execute_batch("COMMIT")?;
    println!("details saved");

    let ids: Vec<i64> = saved.iter().map(|v| v.id).collect();
    write_thumbnails(&paths, &ids)?;
    println!("{} thumbnails written", ids.len() * 2);

    store.add_folder_row(drive, &path)?;
    for (name, amount) in [("Favourites", 120), ("Watch Later", 40)] {
        let id = store.create_playlist(name)?;
        let chosen: Vec<i64> = spread(&ids, amount).copied().collect();
        store.add_to_playlist(id, &chosen)?;
        println!("playlist {name}: {} entries", chosen.len());
    }
    let watched = start_watching(&mut store)?;
    println!("{watched} videos partly watched");

    let before = by_id(&store)?;
    scan(&mut store)?;
    if by_id(&store)? != before || !store.take_removed().is_empty() {
        return Err(AppError::Io("a rescan changed the library".into()));
    }
    let unprepared = store.unprepared()?.len();
    if unprepared > 0 {
        return Err(AppError::Io(format!("{unprepared} files are not ready")));
    }
    println!("a rescan changes nothing");

    let of = |kind| before.iter().filter(|v| v.kind() == kind).count();
    println!(
        "{} videos, {} images, {} GIFs in {:.1} s",
        of(Kind::Video),
        of(Kind::Image),
        of(Kind::Gif),
        started.elapsed().as_secs_f64()
    );
    println!("HOMEREEL_DATA={}", paths.root().display());
    Ok(())
}

/// Only a new or empty folder outside the real library will do.
fn check_target(folder: &Path) -> Result<()> {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        // The second is its name from before the app was renamed.
        for name in ["Homereel", "VideoHub"] {
            let real = std::path::absolute(Path::new(&local).join(name))?;
            if lower(folder).starts_with(lower(&real)) {
                return Err(AppError::Io(format!(
                    "{} is the real library",
                    folder.display()
                )));
            }
        }
    }
    if folder.try_exists()? && std::fs::read_dir(folder)?.next().is_some() {
        return Err(AppError::Io(format!("{} is not empty", folder.display())));
    }
    Ok(())
}

/// The same well-spread number every time for the same `n` and `salt`.
fn pick(n: usize, salt: u64) -> usize {
    let mut x = (n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (salt << 56);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 1) as usize
}

/// About `amount` items, evenly spread over the list.
fn spread<T>(items: &[T], amount: usize) -> impl Iterator<Item = &T> {
    items
        .iter()
        .step_by((items.len() / amount).max(1))
        .take(amount)
}

/// Gives the total size. Some folders get far more files than others.
fn write_stubs(videos: &Path, count: usize) -> Result<usize> {
    for folder in FOLDERS {
        std::fs::create_dir_all(videos.join(folder))?;
    }
    let mut used: BTreeMap<&str, usize> = BTreeMap::new();
    let mut bytes = 0;
    for n in 0..count {
        let folder = match pick(n, 1) % 100 {
            0..3 => "",
            _ => FOLDERS[(pick(n, 2) % 20).min(pick(n, 3) % 20)],
        };
        let number = used.entry(folder).or_default();
        *number += 1;
        let title = format!("{} {}", FIRST[pick(n, 4) % 16], SECOND[pick(n, 5) % 16]);
        let name = match pick(n, 6) % 5 {
            0 => format!("{title} - Part {number}"),
            1 => format!("{title} ({number})"),
            2 => format!(
                "20{}-{:02}-{:02} {title} {number}",
                19 + pick(n, 7) % 7,
                1 + pick(n, 8) % 12,
                1 + pick(n, 9) % 28
            ),
            3 => format!("{title} {number} with everyone, full length and uncut"),
            _ => format!("{title} {number}"),
        };
        let end = match pick(n, 10) % 100 {
            0..90 => "mp4",
            90..96 => "jpg",
            _ => "gif",
        };
        let text = format!("stub {n}");
        let mut file = File::create(videos.join(folder).join(format!("{name}.{end}")))?;
        file.write_all(text.as_bytes())?;
        // Some time from 2020 to 2025.
        let date = 1_577_836_800 + pick(n, 11) as u64 % (6 * 365 * 86_400);
        file.set_modified(UNIX_EPOCH + Duration::from_secs(date))?;
        bytes += text.len();
    }
    Ok(bytes)
}

fn scan(store: &mut Store) -> Result<()> {
    let mut groups = Vec::new();
    let outcome = scanner::scan(store.scan_plan()?, |group| groups.push(group));
    for group in groups {
        store.apply_found(&group)?;
    }
    store.finish_scan(&outcome, WindowsDrives.connected())
}

fn by_id(store: &Store) -> Result<Vec<Video>> {
    let mut videos = store.visible_videos()?;
    videos.sort_by_key(|v| v.id);
    Ok(videos)
}

/// Most pictures are wide, some are upright, and some are 4:3.
fn picture_size(picture: usize) -> (u32, u32) {
    match picture % 10 {
        3 => (720, 1280),
        7 => (960, 720),
        _ => (1280, 720),
    }
}

/// Made-up details with the same shape as the thumbnail.
fn details(n: usize, kind: Kind) -> Details {
    let (width, height) = picture_size(n % PICTURES);
    let (times, over) = [(3, 2), (3, 2), (1, 1), (3, 1)][pick(n, 12) % 4];
    let mut details = Details {
        width: Some((width * times / over).into()),
        height: Some((height * times / over).into()),
        ..Default::default()
    };
    if kind == Kind::Video {
        let seconds = match pick(n, 13) % 10 {
            0..4 => 15 + pick(n, 14) % 285,
            4..8 => 300 + pick(n, 14) % 1500,
            _ => 1800 + pick(n, 14) % 7200,
        };
        details.duration = Some((seconds * 1000 + pick(n, 15) % 1000) as i64);
        details.video_codec = Some(["h264", "h264", "hevc", "av1"][pick(n, 16) % 4].into());
        details.audio_codec =
            [Some("aac"), Some("aac"), Some("opus"), None][pick(n, 17) % 4].map(String::from);
    }
    details
}

/// Real copies, not links, so reading them costs the disk as much as in a real library.
fn write_thumbnails(paths: &AppPaths, ids: &[i64]) -> Result<()> {
    for (n, id) in ids.iter().enumerate() {
        match n.checked_sub(PICTURES) {
            None => thumbs::save(&picture(n), paths, *id)?,
            Some(_) => {
                for size in [SMALL, LARGE] {
                    std::fs::copy(paths.thumb(ids[n % PICTURES], size), paths.thumb(*id, size))?;
                }
            }
        }
    }
    Ok(())
}

/// Colourful stripes, rings, or squares with the picture's number on them.
fn picture(n: usize) -> DynamicImage {
    let (width, height) = picture_size(n);
    let hue = (n * 7 % PICTURES) as f32 / PICTURES as f32;
    let (left, top) = (width / 2 - 200, height / 2 - 160);
    DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        let number = n + 1;
        if x >= left && y >= top {
            let (x, y) = (x - left, y - top);
            if is_lit(number / 10, x, y) || (x >= 220 && is_lit(number % 10, x - 220, y)) {
                return Rgb([255; 3]);
            }
        }
        let marked = match n % 3 {
            0 => (x + y) / 80 % 2 == 0,
            1 => {
                x.abs_diff(width / 2)
                    .pow(2)
                    .wrapping_add(y.abs_diff(height / 2).pow(2))
                    .isqrt()
                    / 60
                    % 2
                    == 0
            }
            _ => (x / 80 + y / 80) % 2 == 0,
        };
        let light = if marked { 0.75 } else { 0.55 };
        let hue = hue + 0.2 * x as f32 / width as f32;
        Rgb([0.0, 4.0, 2.0].map(|part| {
            let strength = (((hue * 6.0 + part) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
            (255.0 * light * (0.15 + 0.85 * strength)) as u8
        }))
    }))
}

/// A digit of seven bars, 180 wide and 320 high.
fn is_lit(digit: usize, x: u32, y: u32) -> bool {
    const BARS: [u8; 10] = [0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F];
    if x >= 180 || y >= 320 {
        return false;
    }
    let (left, right, upper) = (x < 40, x >= 140, y < 160);
    [
        y < 40,
        right && upper,
        right && !upper,
        y >= 280,
        left && !upper,
        left && upper,
        (140..180).contains(&y),
    ]
    .iter()
    .enumerate()
    .any(|(bar, here)| *here && BARS[digit] >> bar & 1 == 1)
}

/// Saves a position from 10% to 89% in videos of at least five minutes.
fn start_watching(store: &mut Store) -> Result<usize> {
    let mut long = by_id(store)?;
    long.retain(|v| v.kind() == Kind::Video && v.duration >= Some(300_000));
    let chosen: Vec<&Video> = spread(&long, WATCHING).collect();
    for (n, video) in chosen.iter().enumerate() {
        let duration = video.duration.unwrap_or(0);
        let position = duration * (10 + pick(n, 18) as i64 % 80) / 100;
        store.save_position(video.id, position, duration)?;
        // Continue Watching is sorted by this time, in milliseconds.
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(chosen.len())
}
