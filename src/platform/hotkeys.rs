use std::sync::mpsc;
use std::thread;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_P,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

use crate::error::{AppError, Result};

/// Calls `pressed` whenever Ctrl+Alt+P is pressed in any app. It runs on its own thread, which
/// lasts until the app exits.
pub fn on_unpin_shortcut(pressed: impl Fn() + Send + 'static) -> Result<()> {
    let (ready, registered) = mpsc::channel();
    thread::spawn(move || {
        // SAFETY: with no window, the shortcut belongs to this thread's message queue.
        let result =
            unsafe { RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_P.0 as u32) };
        let ok = result.is_ok();
        let _ = ready.send(ok);
        if !ok {
            return;
        }
        let mut msg = MSG::default();
        // SAFETY: msg is valid for the whole loop.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            if msg.message == WM_HOTKEY {
                pressed();
            }
        }
    });
    match registered.recv() {
        Ok(true) => Ok(()),
        _ => Err(AppError::ShortcutTaken),
    }
}
