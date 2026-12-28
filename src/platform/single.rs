use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows::core::HSTRING;

use crate::error::{AppError, Result};

/// Held for as long as the app runs.
pub struct SingleCopy {
    mutex: HANDLE,
}

impl SingleCopy {
    /// `None` means the app is already running with this data folder. That copy was asked to
    /// show its window. Otherwise, `show` is called whenever another copy is started.
    pub fn claim(data: &Path, show: impl Fn() + Send + 'static) -> Result<Option<Self>> {
        let problem = |e: windows::core::Error| AppError::Window(e.message());
        // Names cannot hold a path, so its checksum is used.
        let folder = data.to_string_lossy().to_lowercase();
        let id = blake3::hash(folder.as_bytes()).to_hex();
        let mutex_name = HSTRING::from(format!("Local\\Homereel-{id}"));
        let event_name = HSTRING::from(format!("Local\\HomereelShow-{id}"));
        // SAFETY: the names live through the calls, and the handles are kept or closed below.
        unsafe {
            let event = CreateEventW(None, false, false, &event_name).map_err(problem)?;
            let mutex = CreateMutexW(None, false, &mutex_name).map_err(problem)?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = SetEvent(event);
                let _ = CloseHandle(event);
                let _ = CloseHandle(mutex);
                return Ok(None);
            }
            let event = event.0 as usize;
            std::thread::spawn(move || {
                // Lasts until the app exits, which also closes the event.
                while WaitForSingleObject(HANDLE(event as *mut _), INFINITE).0 == 0 {
                    show();
                }
            });
            Ok(Some(Self { mutex }))
        }
    }
}

impl Drop for SingleCopy {
    fn drop(&mut self) {
        // SAFETY: the handle was made in claim and is closed only here.
        let _ = unsafe { CloseHandle(self.mutex) };
    }
}
