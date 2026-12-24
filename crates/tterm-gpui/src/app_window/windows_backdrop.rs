//! Windows 11 DWM system backdrop synchronization for the main window.
//!
//! GPUI's Windows `Blurred` appearance uses the legacy composition attribute
//! path, which leaves `DWMWA_SYSTEMBACKDROP_TYPE` unset on Windows 11. Setting
//! that attribute directly selects acrylic or mica instead. Older Windows
//! versions reject the attribute; the error is ignored so GPUI's own
//! appearance remains the fallback.

use gpui_kit::Window;

/// DWM system backdrop values from `DWM_SYSTEMBACKDROP_TYPE`.
const BACKDROP_NONE: i32 = 1;
const BACKDROP_MAINWINDOW: i32 = 2;
const BACKDROP_TRANSIENTWINDOW: i32 = 3;

#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use std::cell::RefCell;
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute,
};

#[cfg(windows)]
thread_local! {
    /// The HWND and backdrop type last handed to DWM on this thread.
    static LAST_APPLIED: RefCell<Option<(isize, i32)>> = const { RefCell::new(None) };
}

/// The DWM system backdrop type for the saved window blur settings.
fn backdrop_type(window_blur: bool, material: &str) -> i32 {
    if !window_blur {
        BACKDROP_NONE
    } else if material.eq_ignore_ascii_case("mica") {
        BACKDROP_MAINWINDOW
    } else {
        BACKDROP_TRANSIENTWINDOW
    }
}

/// Applies the saved blur material's DWM backdrop to `window`.
///
/// The cache keeps a steady frame from calling DWM again; the appearance
/// change path resets it whenever GPUI touches the window appearance.
#[cfg(windows)]
pub(crate) fn apply(window: &Window, window_blur: bool, material: &str) {
    let backdrop = DWM_SYSTEMBACKDROP_TYPE(backdrop_type(window_blur, material));
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    let key = (hwnd.0 as isize, backdrop.0);
    LAST_APPLIED.with(|last| {
        let mut last = last.borrow_mut();
        if *last == Some(key) {
            return;
        }
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as *const c_void,
                std::mem::size_of_val(&backdrop) as u32,
            )
        };
        *last = Some(key);
    });
}

/// Clears the last-applied backdrop, so the next [`apply`] reaches DWM.
#[cfg(windows)]
pub(crate) fn reset() {
    LAST_APPLIED.with(|last| {
        *last.borrow_mut() = None;
    });
}

#[cfg(windows)]
fn window_hwnd(window: &Window) -> Option<HWND> {
    let handle = <Window as HasWindowHandle>::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

/// A no-op on platforms without the Windows DWM backdrop API.
#[cfg(not(windows))]
pub(crate) fn apply(_window: &Window, _window_blur: bool, _material: &str) {}

/// A no-op on platforms that have no backdrop cache to clear.
#[cfg(not(windows))]
pub(crate) fn reset() {}

#[cfg(test)]
mod tests {
    use super::{BACKDROP_MAINWINDOW, BACKDROP_NONE, BACKDROP_TRANSIENTWINDOW, backdrop_type};

    #[test]
    fn the_backdrop_type_follows_the_saved_blur_and_material() {
        assert_eq!(backdrop_type(false, "acrylic"), BACKDROP_NONE);
        assert_eq!(backdrop_type(false, "mica"), BACKDROP_NONE);
        assert_eq!(backdrop_type(true, "mica"), BACKDROP_MAINWINDOW);
        assert_eq!(backdrop_type(true, "Mica"), BACKDROP_MAINWINDOW);
        assert_eq!(backdrop_type(true, "acrylic"), BACKDROP_TRANSIENTWINDOW);
        assert_eq!(backdrop_type(true, "glass"), BACKDROP_TRANSIENTWINDOW);
    }
}
