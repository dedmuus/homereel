pub mod graphics;
pub mod hotkeys;
pub mod http;
pub mod opening;
pub mod overlay;
pub mod recycle;
pub mod screens;
pub mod single;

use windows::Win32::Foundation::POINT;
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};
use windows::core::BOOL;

/// Keeps the screen on and the PC awake while a video plays. Call it on the interface thread.
pub fn keep_awake(on: bool) {
    let flags = if on {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: only changes this thread's request, which ends with the app.
    unsafe { SetThreadExecutionState(flags) };
}

/// False when animations are turned off in Windows settings.
pub fn animations_on() -> bool {
    let mut on = BOOL(1);
    // SAFETY: this setting is a BOOL, and `on` is valid for the call.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

/// The pointer's place on the desktop, in pixels.
pub fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    // SAFETY: `at` is valid for the call.
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}
