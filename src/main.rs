#![windows_subsystem = "windows"]

mod app;

/// Everything Slint made from `ui/`.
mod ui {
    slint::include_modules!();
}

use std::time::Instant;

use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use simplelog::{ConfigBuilder, LevelFilter, WriteLogger};
use video_hub::error::{AppError, Result};
use video_hub::library::db;
use video_hub::paths::AppPaths;
use video_hub::platform::graphics;
use video_hub::platform::single::SingleCopy;

const GSTREAMER: &str = r"C:\gstreamer\bin";

/// The log starts again after it reaches this size.
const LOG_LIMIT: u64 = 2_000_000;

fn main() {
    let started = Instant::now();
    if let Err(e) = find_gstreamer().and_then(|()| start(started)) {
        log::error!("{e}");
        MessageDialog::new()
            .set_level(MessageLevel::Error)
            .set_title("Video Hub")
            .set_description(e.to_string())
            .show();
    }
}

/// The app must also start where PATH does not have GStreamer, such as from a desktop shortcut
/// before Windows has been restarted. Its own helper programs get the same PATH.
fn find_gstreamer() -> Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders = vec![std::path::PathBuf::from(GSTREAMER)];
    folders.extend(std::env::split_paths(&path));
    if !folders
        .iter()
        .any(|f| f.join("gstreamer-1.0-0.dll").is_file())
    {
        return Err(AppError::GStreamerMissing);
    }
    if let Ok(path) = std::env::join_paths(folders) {
        // SAFETY: nothing else runs yet.
        unsafe { std::env::set_var("PATH", path) };
    }
    Ok(())
}

fn start(started: Instant) -> Result<()> {
    let paths = AppPaths::from_environment()?;
    let Some(_copy) = SingleCopy::claim(paths.root(), || app::send(|a| a.come_forward()))? else {
        return Ok(());
    };
    start_log(&paths)?;
    // The slowest part of starting, so it goes on beside the rest.
    let graphics = std::thread::spawn(graphics::shared_device);
    if let Err(e) = db::open(&paths) {
        offer_restore(&paths, e)?;
    }
    app::run(paths, started, graphics)
}

fn start_log(paths: &AppPaths) -> Result<()> {
    let file = paths.log();
    let full = std::fs::metadata(&file).is_ok_and(|m| m.len() > LOG_LIMIT);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(file)?;
    // Only this app's own lines, not those of the libraries it uses.
    let config = ConfigBuilder::new()
        .add_filter_allow_str("video_hub")
        .build();
    let _ = WriteLogger::init(LevelFilter::Info, config, file);
    std::panic::set_hook(Box::new(|info| log::error!("the app stopped: {info}")));
    Ok(())
}

/// Asks before replacing a damaged library with its latest backup.
fn offer_restore(paths: &AppPaths, problem: AppError) -> Result<()> {
    if problem == AppError::DatabaseTooNew || db::backups(paths).is_empty() {
        return Err(problem);
    }
    let answer = MessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title("Video Hub")
        .set_description(format!(
            "{problem}\n\nRestore the latest backup? The damaged library is kept as library-damaged.db."
        ))
        .set_buttons(MessageButtons::YesNo)
        .show();
    if answer != MessageDialogResult::Yes {
        return Err(problem);
    }
    db::restore(paths)
}
