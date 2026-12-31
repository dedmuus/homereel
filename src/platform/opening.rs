//! Opening videos from Windows: the files another copy of the app was started with, and the
//! place in Windows' list of video players.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::error::{AppError, Result};
use crate::library::scanner::VIDEO_TYPES;

/// Where everything is written. Only for this Windows user, so it needs no administrator.
pub const BASE: &str = "Software";
const TYPE: &str = "Homereel.Video";
/// A request that nobody took in this time is from a copy that stopped.
const FRESH: Duration = Duration::from_secs(60);

// ---- files from another copy ----

/// Leaves files for the copy that is running, or for this one once it has started.
pub fn leave(folder: &Path, files: &[PathBuf]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let name = format!(
        "{:032}-{}",
        now.unwrap_or_default().as_nanos(),
        std::process::id()
    );
    let text = serde_json::to_string(files).map_err(|e| AppError::Io(e.to_string()))?;
    // Renamed once it is whole, so half of it is never read.
    let part = folder.join(&name).with_extension("part");
    std::fs::write(&part, text)?;
    Ok(std::fs::rename(&part, part.with_extension("json"))?)
}

/// Takes the files that were left, oldest first.
pub fn collect(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut requests: Vec<PathBuf> = entries
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    requests.sort();
    let mut files = Vec::new();
    for request in requests {
        let written = std::fs::metadata(&request).and_then(|m| m.modified()).ok();
        let old = written
            .and_then(|w| w.elapsed().ok())
            .is_some_and(|age| age > FRESH);
        let text = std::fs::read_to_string(&request).unwrap_or_default();
        let _ = std::fs::remove_file(&request);
        if !old {
            files.extend(serde_json::from_str::<Vec<PathBuf>>(&text).unwrap_or_default());
        }
    }
    files
}

// ---- Windows' list ----

fn check(result: WIN32_ERROR) -> Result<()> {
    if result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    Err(AppError::Windows(result.to_hresult().message()))
}

fn write(key: &str, name: &str, value: &str) -> Result<()> {
    let text: Vec<u16> = value.encode_utf16().chain([0]).collect();
    // SAFETY: the text ends with a zero, and its size in bytes is given.
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            (text.len() * 2) as u32,
        )
    })
}

fn read(key: &str, name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: the size of the buffer is given.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let length = (size as usize / 2).checked_sub(1)?;
    (result == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..length]))
}

fn command(app: &Path) -> String {
    format!("\"{}\" \"%1\"", app.display())
}

fn open_key(base: &str) -> String {
    format!(r"{base}\Classes\{TYPE}\shell\open\command")
}

/// Whether Windows knows this file of the app as a video player.
pub fn is_registered(base: &str, app: &Path) -> bool {
    read(&open_key(base), "") == Some(command(app))
}

/// Adds the app to the video players that Windows offers. Windows lets only the owner choose the
/// default one.
pub fn register(base: &str, app: &Path) -> Result<()> {
    let icon = format!("\"{}\",0", app.display());
    let kind = format!(r"{base}\Classes\{TYPE}");
    write(&kind, "", "Video")?;
    write(&format!(r"{kind}\DefaultIcon"), "", &icon)?;
    write(&open_key(base), "", &command(app))?;
    let about = format!(r"{base}\Homereel\Capabilities");
    write(&about, "ApplicationName", "Homereel")?;
    write(&about, "ApplicationDescription", "Plays your own videos")?;
    write(&about, "ApplicationIcon", &icon)?;
    for end in VIDEO_TYPES {
        write(
            &format!(r"{about}\FileAssociations"),
            &format!(".{end}"),
            TYPE,
        )?;
        write(&format!(r"{base}\Classes\.{end}\OpenWithProgids"), TYPE, "")?;
    }
    write(
        &format!(r"{base}\RegisteredApplications"),
        "Homereel",
        &about,
    )?;
    tell_windows();
    Ok(())
}

/// Takes out everything that `register` wrote.
pub fn unregister(base: &str) -> Result<()> {
    let value = |key: String, name: &str| {
        // SAFETY: the names live through the call.
        check(unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name))
        })
    };
    // SAFETY: as above. Both keys belong to the app.
    let tree =
        |key: String| check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) });
    value(format!(r"{base}\RegisteredApplications"), "Homereel")?;
    for end in VIDEO_TYPES {
        value(format!(r"{base}\Classes\.{end}\OpenWithProgids"), TYPE)?;
    }
    tree(format!(r"{base}\Homereel"))?;
    tree(format!(r"{base}\Classes\{TYPE}"))?;
    tell_windows();
    Ok(())
}

fn tell_windows() {
    // SAFETY: this event takes no items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Opens the app's page in Windows' own settings, where the owner chooses the default.
pub fn show_windows_settings() {
    let page = w!("ms-settings:defaultapps?registeredAppUser=Homereel");
    // SAFETY: the texts are constants.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            page,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}
