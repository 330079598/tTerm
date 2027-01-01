//! Windows 10/11 DWM backdrop synchronization for the main window.
//!
//! GPUI's Windows `Blurred` appearance uses the legacy composition attribute
//! path, which leaves `DWMWA_SYSTEMBACKDROP_TYPE` unset on Windows 11 and can
//! leave old acrylic behind when the material changes. This module selects the
//! acrylic or mica backdrop directly on Windows 11 22H2+, extends the DWM frame
//! over the client area so the backdrop covers a borderless window, and falls
//! back to the legacy acrylic accent on Windows 10. It also keeps the DWM dark
//! mode attribute in step with the application theme, because the Windows 11
//! backdrop picks its light or dark glass tint from that attribute.

use gpui_kit::Window;

/// DWM system backdrop values from `DWM_SYSTEMBACKDROP_TYPE`.
#[cfg(any(windows, test))]
const BACKDROP_NONE: i32 = 1;
#[cfg(any(windows, test))]
const BACKDROP_MAINWINDOW: i32 = 2;
#[cfg(any(windows, test))]
const BACKDROP_TRANSIENTWINDOW: i32 = 3;

#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use std::cell::{Cell, RefCell};
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
#[cfg(windows)]
use windows::Win32::UI::Controls::MARGINS;
#[cfg(windows)]
use windows::core::{BOOL, PCSTR};

/// `ACCENT_STATE` values for the legacy composition attribute.
#[cfg(windows)]
const ACCENT_DISABLED: u32 = 0;
#[cfg(windows)]
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
/// The `WINDOWCOMPOSITIONATTRIB` value that selects the accent policy.
#[cfg(windows)]
const WCA_ACCENT_POLICY: u32 = 0x13;

#[cfg(windows)]
#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[cfg(windows)]
#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: u32,
    data: *mut c_void,
    size_of_data: usize,
}

#[cfg(windows)]
type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> BOOL;

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AppliedState {
    hwnd: isize,
    backdrop: i32,
    dark_mode: bool,
}

#[cfg(any(windows, test))]
impl AppliedState {
    fn new(hwnd: isize, window_blur: bool, material: &str, dark_mode: bool) -> Self {
        Self {
            hwnd,
            backdrop: backdrop_type(window_blur, material),
            dark_mode,
        }
    }
}

#[cfg(windows)]
thread_local! {
    /// The HWND, backdrop and theme polarity last handed to DWM on this thread.
    static LAST_APPLIED: RefCell<Option<AppliedState>> = const { RefCell::new(None) };
    /// Whether the DWM frame currently extends over the window's client area.
    static EXTENDED_FRAME: Cell<bool> = const { Cell::new(false) };
}

/// The DWM system backdrop type for the saved window blur settings.
#[cfg(any(windows, test))]
fn backdrop_type(window_blur: bool, material: &str) -> i32 {
    if !window_blur {
        BACKDROP_NONE
    } else if material.eq_ignore_ascii_case("mica") {
        BACKDROP_MAINWINDOW
    } else {
        BACKDROP_TRANSIENTWINDOW
    }
}

/// Applies the saved blur material, the theme polarity and the Windows 11
/// backdrop to `window`.
///
/// The cache keeps a steady frame from calling DWM again; the appearance
/// change path resets it whenever GPUI touches the window appearance.
#[cfg(windows)]
pub(crate) fn apply(window: &Window, window_blur: bool, material: &str, dark_mode: bool) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    let key = AppliedState::new(hwnd.0 as isize, window_blur, material, dark_mode);
    let unchanged = LAST_APPLIED.with(|last| *last.borrow() == Some(key));
    if unchanged {
        return;
    }
    unsafe {
        set_dark_mode(hwnd, dark_mode);
        if window_blur {
            apply_blur(hwnd, key.backdrop);
        } else {
            clear_blur(hwnd);
        }
    }
    LAST_APPLIED.with(|last| *last.borrow_mut() = Some(key));
}

/// Clears the last-applied backdrop, so the next [`apply`] reaches DWM.
#[cfg(windows)]
pub(crate) fn reset() {
    LAST_APPLIED.with(|last| {
        *last.borrow_mut() = None;
    });
}

#[cfg(windows)]
unsafe fn set_dark_mode(hwnd: HWND, dark_mode: bool) {
    let value = BOOL::from(dark_mode);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        )
    };
}

#[cfg(windows)]
unsafe fn apply_blur(hwnd: HWND, backdrop: i32) {
    let value = DWM_SYSTEMBACKDROP_TYPE(backdrop);
    let applied = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    };
    if applied.is_ok() {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
        EXTENDED_FRAME.with(|extended| extended.set(true));
        unsafe { set_window_composition_attribute(hwnd, ACCENT_DISABLED, None) };
    } else {
        // Windows 10 and Windows 11 before 22H2 reject the backdrop attribute,
        // so give them the legacy acrylic accent instead of a transparent hole.
        unsafe {
            set_window_composition_attribute(
                hwnd,
                ACCENT_ENABLE_ACRYLICBLURBEHIND,
                Some([0, 0, 0, 1]),
            )
        };
    }
}

#[cfg(windows)]
unsafe fn clear_blur(hwnd: HWND) {
    let none = DWM_SYSTEMBACKDROP_TYPE(BACKDROP_NONE);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &none as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    };
    let was_extended = EXTENDED_FRAME.with(|extended| extended.replace(false));
    if was_extended {
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        };
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
    }
    unsafe { set_window_composition_attribute(hwnd, ACCENT_DISABLED, None) };
}

#[cfg(windows)]
unsafe fn set_window_composition_attribute(hwnd: HWND, state: u32, color: Option<[u8; 4]>) {
    let function = unsafe { load_set_window_composition_attribute() };
    let Some(function) = function else {
        return;
    };
    let [red, green, blue, alpha] = color.unwrap_or_default();
    let is_acrylic = state == ACCENT_ENABLE_ACRYLICBLURBEHIND;
    let alpha = if is_acrylic && alpha == 0 { 1 } else { alpha };
    let gradient_color = u32::from(red)
        | (u32::from(green) << 8)
        | (u32::from(blue) << 16)
        | (u32::from(alpha) << 24);
    let accent = AccentPolicy {
        accent_state: state,
        accent_flags: if is_acrylic { 0 } else { 2 },
        gradient_color,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttributeData {
        attribute: WCA_ACCENT_POLICY,
        data: &accent as *const AccentPolicy as *mut c_void,
        size_of_data: std::mem::size_of::<AccentPolicy>(),
    };
    let _ = unsafe { function(hwnd, &mut data) };
}

/// Resolves `SetWindowCompositionAttribute` from `user32.dll` at runtime.
///
/// The function has no import library in the pinned `windows` crate, so the
/// legacy acrylic fallback looks it up dynamically.
#[cfg(windows)]
unsafe fn load_set_window_composition_attribute() -> Option<SetWindowCompositionAttributeFn> {
    let module_name = PCSTR::from_raw(c"user32.dll".as_ptr() as *const u8);
    let user32 = unsafe { GetModuleHandleA(module_name) }.ok()?;
    let function_name = PCSTR::from_raw(c"SetWindowCompositionAttribute".as_ptr() as *const u8);
    let raw = unsafe { GetProcAddress(user32, function_name) }?;
    // SAFETY: user32 exports SetWindowCompositionAttribute with this C signature.
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWindowCompositionAttributeFn>(
            raw,
        )
    })
}

#[cfg(windows)]
pub(super) fn window_hwnd(window: &Window) -> Option<HWND> {
    let handle = <Window as HasWindowHandle>::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

/// A no-op on platforms without the Windows DWM backdrop API.
#[cfg(not(windows))]
pub(crate) fn apply(_window: &Window, _window_blur: bool, _material: &str, _dark_mode: bool) {}

/// A no-op on platforms that have no backdrop cache to clear.
#[cfg(not(windows))]
pub(crate) fn reset() {}

#[cfg(test)]
mod tests {
    use super::{
        AppliedState, BACKDROP_MAINWINDOW, BACKDROP_NONE, BACKDROP_TRANSIENTWINDOW, backdrop_type,
    };

    #[test]
    fn the_backdrop_type_follows_the_saved_blur_and_material() {
        assert_eq!(backdrop_type(false, "acrylic"), BACKDROP_NONE);
        assert_eq!(backdrop_type(false, "mica"), BACKDROP_NONE);
        assert_eq!(backdrop_type(true, "mica"), BACKDROP_MAINWINDOW);
        assert_eq!(backdrop_type(true, "Mica"), BACKDROP_MAINWINDOW);
        assert_eq!(backdrop_type(true, "acrylic"), BACKDROP_TRANSIENTWINDOW);
        assert_eq!(backdrop_type(true, "glass"), BACKDROP_TRANSIENTWINDOW);
    }

    #[test]
    fn the_cache_key_changes_only_when_the_visual_state_changes() {
        let key = AppliedState::new(0x1234, true, "mica", false);
        assert_eq!(key, AppliedState::new(0x1234, true, "Mica", false));
        assert_ne!(key, AppliedState::new(0x2468, true, "mica", false));
        assert_ne!(key, AppliedState::new(0x1234, true, "acrylic", false));
        assert_ne!(key, AppliedState::new(0x1234, false, "mica", false));
        assert_ne!(key, AppliedState::new(0x1234, true, "mica", true));
    }
}
