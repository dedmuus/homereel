//! Reads one address from the internet. Only `update` uses it.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::{
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::error::{AppError, Result};

/// Milliseconds to connect, and to wait for the next piece.
const CONNECT: i32 = 10_000;
const WAIT: i32 = 30_000;

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(problem(windows::core::Error::from_thread()));
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and is closed only here.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn problem(e: windows::core::Error) -> AppError {
    log::warn!("no connection: {e}");
    AppError::NoConnection
}

/// Gives the answer to `each`, piece by piece. Secure addresses only, apart from this PC's own,
/// which the tests use.
pub fn get(url: &str, mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let wide: Vec<u16> = url.encode_utf16().collect();
    let mut parts = URL_COMPONENTS {
        dwStructSize: size_of::<URL_COMPONENTS>() as u32,
        dwHostNameLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        dwExtraInfoLength: u32::MAX,
        ..Default::default()
    };
    // SAFETY: `wide` outlives `parts`, which points into it.
    let (host, path) = unsafe {
        WinHttpCrackUrl(&wide, 0, &mut parts).map_err(problem)?;
        let text = |start: windows::core::PWSTR, length: u32| {
            HSTRING::from_wide(std::slice::from_raw_parts(start.0, length as usize))
        };
        // What follows a "?" comes right after the path.
        let path = parts.dwUrlPathLength + parts.dwExtraInfoLength;
        (
            text(parts.lpszHostName, parts.dwHostNameLength),
            text(parts.lpszUrlPath, path),
        )
    };
    let secure = url.starts_with("https://");
    if !secure && host.to_string_lossy() != "127.0.0.1" {
        return Err(AppError::Update("the address is not secure".into()));
    }
    let flags = if secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };

    // SAFETY: each handle is checked and outlives the ones made from it, and every buffer is as
    // long as the call is told.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Homereel"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, CONNECT, CONNECT, WAIT, WAIT).map_err(problem)?;
        let server = Handle::new(WinHttpConnect(session.0, &host, parts.nPort, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(problem)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(problem)?;

        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(problem)?;
        if status != 200 {
            return Err(AppError::Update(format!("GitHub answered with {status}")));
        }

        let mut piece = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                piece.as_mut_ptr().cast(),
                piece.len() as u32,
                &mut read,
            )
            .map_err(problem)?;
            if read == 0 {
                return Ok(());
            }
            each(&piece[..read as usize])?;
        }
    }
}
