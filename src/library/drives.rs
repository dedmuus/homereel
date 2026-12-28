use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::core::HSTRING;

/// A connected drive. The serial number identifies it, because its letter can change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub serial: u32,
    pub label: String,
    pub root: PathBuf,
}

pub trait DriveSource: Send + Sync {
    fn connected(&self) -> Vec<Drive>;
}

pub struct WindowsDrives;

const REMOVABLE: u32 = 2;
const FIXED: u32 = 3;

impl DriveSource for WindowsDrives {
    fn connected(&self) -> Vec<Drive> {
        // SAFETY: a plain query.
        let letters = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| letters & (1 << i) != 0)
            .filter_map(|i| {
                let root = format!("{}:\\", (b'A' + i) as char);
                let name = HSTRING::from(&root);
                // SAFETY: name lives through both calls, and the buffers have their real sizes.
                unsafe {
                    if ![REMOVABLE, FIXED].contains(&GetDriveTypeW(&name)) {
                        return None;
                    }
                    let (mut label, mut serial) = ([0u16; 261], 0u32);
                    // Fails for an empty card reader.
                    GetVolumeInformationW(
                        &name,
                        Some(&mut label),
                        Some(&mut serial),
                        None,
                        None,
                        None,
                    )
                    .ok()?;
                    let end = label.iter().position(|c| *c == 0).unwrap_or(0);
                    Some(Drive {
                        serial,
                        label: String::from_utf16_lossy(&label[..end]),
                        root: root.into(),
                    })
                }
            })
            .collect()
    }
}
