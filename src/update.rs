//! Gets new versions of the app from its GitHub releases. Nothing else goes online.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

use crate::error::{AppError, Result};
use crate::platform::http;

/// The file that a release must have beside the zip.
const FILE: &str = "homereel.exe";
const LIST_LIMIT: usize = 4_000_000;
const APP_LIMIT: u64 = 500_000_000;

/// Where releases come from.
pub struct Source {
    pub latest: String,
    /// Every download must start with this.
    pub files: String,
}

impl Source {
    /// GitHub. For test runs, `HOMEREEL_UPDATES` names a server on this PC instead.
    pub fn from_environment() -> Self {
        match std::env::var("HOMEREEL_UPDATES") {
            Ok(test) if !test.is_empty() => Self {
                latest: format!("{test}/latest"),
                files: format!("{test}/"),
            },
            _ => Self {
                latest: "https://api.github.com/repos/dedmuus/homereel/releases/latest".into(),
                files: "https://github.com/dedmuus/homereel/releases/download/".into(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

/// "v1.2.3" as numbers, to compare.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}

/// The newest release, if it is newer than `current`.
pub fn check(source: &Source, current: &str) -> Result<Option<Release>> {
    let mut text = Vec::new();
    http::get(&source.latest, |piece| {
        text.extend_from_slice(piece);
        if text.len() > LIST_LIMIT {
            return Err(AppError::Update("the answer was too long".into()));
        }
        Ok(())
    })?;
    let wrong = |why: &str| AppError::Update(why.into());
    let answer: Answer =
        serde_json::from_slice(&text).map_err(|_| wrong("the answer could not be read"))?;
    let newest = numbers(&answer.tag_name).ok_or_else(|| wrong("the version is not a number"))?;
    if Some(newest) <= numbers(current) {
        return Ok(None);
    }
    let file = answer.assets.into_iter().find(|a| a.name == FILE);
    let file = file.ok_or_else(|| wrong("the new version has no app file"))?;
    let sha256 = file
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or_else(|| wrong("the new version has no checksum"))?
        .to_ascii_lowercase();
    if !file.browser_download_url.starts_with(&source.files) || file.size > APP_LIMIT {
        return Err(wrong("the new version is not where it should be"));
    }
    let [a, b, c] = newest;
    Ok(Some(Release {
        version: format!("{a}.{b}.{c}"),
        url: file.browser_download_url,
        size: file.size,
        sha256,
    }))
}

fn sha256(bytes: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    // SAFETY: the buffers are valid, and 32 bytes is the size of this checksum.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) }
        .ok()
        .map_err(|e| AppError::Update(e.message()))?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// `homereel.exe` as `homereel.old.exe`, for example.
fn beside(app: &Path, what: &str) -> PathBuf {
    let mut name: OsString = app.file_stem().unwrap_or_default().to_owned();
    name.push(format!(".{what}.exe"));
    app.with_file_name(name)
}

/// Downloads a release and puts it in the place of `app`, which may be running. Its file is
/// changed only after all of the new one has arrived with the right checksum.
pub fn install(release: &Release, app: &Path, mut percent: impl FnMut(u32)) -> Result<()> {
    let mut bytes = Vec::with_capacity(release.size as usize);
    let mut told = 0;
    http::get(&release.url, |piece| {
        bytes.extend_from_slice(piece);
        if bytes.len() as u64 > release.size {
            return Err(AppError::Update("the download was too long".into()));
        }
        let now = (bytes.len() as u64 * 100 / release.size.max(1)) as u32;
        if std::mem::replace(&mut told, now) != now {
            percent(now);
        }
        Ok(())
    })?;
    if sha256(&bytes)? != release.sha256 {
        return Err(AppError::Update("the download was damaged".into()));
    }
    let (new, old) = (beside(app, "new"), beside(app, "old"));
    let placed = place(&bytes, app, &new, &old);
    if placed.is_err() {
        let _ = std::fs::remove_file(new);
    }
    placed
}

fn place(bytes: &[u8], app: &Path, new: &Path, old: &Path) -> Result<()> {
    let mut file = std::fs::File::create(new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    // Windows lets a running program be renamed, but not replaced.
    std::fs::rename(app, old)?;
    if let Err(e) = std::fs::rename(new, app) {
        std::fs::rename(old, app)?;
        return Err(e.into());
    }
    Ok(())
}

/// Removes the version that an update replaced. It may still be closing.
pub fn remove_old(app: &Path) {
    let old = beside(app, "old");
    for _ in 0..10 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
