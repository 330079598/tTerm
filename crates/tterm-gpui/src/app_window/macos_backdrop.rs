//! macOS window blur radius synchronization for the main window.
//!
//! GPUI's macOS `Blurred` appearance adds an `NSVisualEffectView` subclass whose
//! layer carries a Gaussian blur filter at a fixed radius. The saved blur
//! radius is applied by locating that view's layer filters and updating their
//! `inputRadius` through the Objective-C runtime. The cache records only a
//! successful application, so a first frame whose blur view or layer is not
//! ready yet retries on the next frame.

use gpui_kit::Window;

#[cfg(any(target_os = "macos", test))]
use tterm_core::config::limits::WINDOW_BLUR_RADIUS_RANGE;

#[cfg(target_os = "macos")]
use objc2::runtime::AnyObject;
#[cfg(target_os = "macos")]
use objc2::{msg_send, sel};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSNumber, NSString, NSUInteger};
#[cfg(target_os = "macos")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(target_os = "macos")]
use std::cell::RefCell;

/// The deepest layer subtree walked while looking for the blur filter.
#[cfg(target_os = "macos")]
const MAX_LAYER_DEPTH: u8 = 16;

#[cfg(target_os = "macos")]
thread_local! {
    /// The NSView and clamped radius last applied on this thread.
    static LAST_APPLIED: RefCell<Option<(usize, u8)>> = const { RefCell::new(None) };
}

/// Clamps the saved blur radius into the shared configuration range.
#[cfg(any(target_os = "macos", test))]
fn clamp_radius(radius: u8) -> u8 {
    radius.clamp(
        *WINDOW_BLUR_RADIUS_RANGE.start(),
        *WINDOW_BLUR_RADIUS_RANGE.end(),
    )
}

/// Applies the saved blur radius to the window's visual-effect blur filters.
///
/// When the window is not blurring, only the cache is cleared. A view whose
/// layer or filter is not available yet leaves the cache untouched so the next
/// frame can try again.
#[cfg(target_os = "macos")]
pub(crate) fn apply(window: &Window, window_blur: bool, radius: u8) {
    let Some(view_ptr) = view_ptr(window) else {
        return;
    };
    if !window_blur {
        LAST_APPLIED.with(|last| {
            *last.borrow_mut() = None;
        });
        return;
    }
    let clamped = clamp_radius(radius);
    let unchanged = LAST_APPLIED.with(|last| *last.borrow() == Some((view_ptr, clamped)));
    if unchanged {
        return;
    }
    let applied = unsafe { set_blur_radius(view_ptr as *mut AnyObject, clamped) };
    if applied {
        LAST_APPLIED.with(|last| {
            *last.borrow_mut() = Some((view_ptr, clamped));
        });
    }
}

/// Clears the last-applied blur radius, so the next [`apply`] reaches AppKit.
#[cfg(target_os = "macos")]
pub(crate) fn reset() {
    LAST_APPLIED.with(|last| {
        *last.borrow_mut() = None;
    });
}

#[cfg(target_os = "macos")]
fn view_ptr(window: &Window) -> Option<usize> {
    let handle = <Window as HasWindowHandle>::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr() as usize),
        _ => None,
    }
}

/// Sets `inputRadius` on every Gaussian blur filter beneath the window's
/// content view, returning whether at least one filter was updated.
#[cfg(target_os = "macos")]
unsafe fn set_blur_radius(ns_view: *mut AnyObject, radius: u8) -> bool {
    unsafe {
        if ns_view.is_null() {
            return false;
        }
        let ns_window: *mut AnyObject = msg_send![ns_view, window];
        if ns_window.is_null() {
            return false;
        }
        let content_view: *mut AnyObject = msg_send![ns_window, contentView];
        if content_view.is_null() {
            return false;
        }
        let subviews: *mut AnyObject = msg_send![content_view, subviews];
        if subviews.is_null() {
            return false;
        }
        let count: NSUInteger = msg_send![subviews, count];
        let mut applied = false;
        for index in 0..count {
            let view: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
            if view.is_null() || !is_blur_view(view) {
                continue;
            }
            let layer: *mut AnyObject = msg_send![view, layer];
            if !layer.is_null() {
                applied |= apply_radius_to_layer(layer, radius, 0);
            }
        }
        applied
    }
}

/// Whether a content subview is the blur view GPUI mounts for `Blurred`.
#[cfg(target_os = "macos")]
unsafe fn is_blur_view(view: *mut AnyObject) -> bool {
    unsafe {
        let class_name: *mut AnyObject = msg_send![view, className];
        if class_name.is_null() {
            return false;
        }
        let name = object_text(class_name);
        name.contains("BlurredView") || name.contains("NSVisualEffectView")
    }
}

/// Reads a string object returned by an Objective-C message.
///
/// # Safety
///
/// `string` must be null or a valid `NSString` pointer that outlives the call.
#[cfg(target_os = "macos")]
unsafe fn object_text(string: *mut AnyObject) -> String {
    if string.is_null() {
        return String::new();
    }
    unsafe { (*(string as *const NSString)).to_string() }
}

/// Whether a filter's name or description identifies a Gaussian blur.
#[cfg(target_os = "macos")]
unsafe fn is_gaussian_blur_filter(filter: *mut AnyObject) -> bool {
    unsafe {
        let name_selector = sel!(name);
        let responds: bool = msg_send![filter, respondsToSelector: name_selector];
        if responds {
            let name: *mut AnyObject = msg_send![filter, name];
            if is_gaussian_blur_text(&object_text(name)) {
                return true;
            }
        }
        let description: *mut AnyObject = msg_send![filter, description];
        is_gaussian_blur_text(&object_text(description))
    }
}

#[cfg(target_os = "macos")]
fn is_gaussian_blur_text(text: &str) -> bool {
    text.to_ascii_lowercase().contains("gaussianblur")
}

/// Walks a layer and its sublayers, updating every Gaussian blur filter.
#[cfg(target_os = "macos")]
unsafe fn apply_radius_to_layer(layer: *mut AnyObject, radius: u8, depth: u8) -> bool {
    if layer.is_null() || depth > MAX_LAYER_DEPTH {
        return false;
    }
    unsafe {
        let mut applied = false;
        let filters: *mut AnyObject = msg_send![layer, filters];
        if !filters.is_null() {
            let count: NSUInteger = msg_send![filters, count];
            let value = NSNumber::new_f64(f64::from(radius));
            let key = NSString::from_str("inputRadius");
            let mut layer_updated = false;
            for index in 0..count {
                let filter: *mut AnyObject = msg_send![filters, objectAtIndex: index];
                if filter.is_null() || !is_gaussian_blur_filter(filter) {
                    continue;
                }
                let _: () = msg_send![filter, setValue: &*value, forKey: &*key];
                layer_updated = true;
            }
            if layer_updated {
                // Reassigning the filter array prompts CoreAnimation to commit
                // the updated `inputRadius` to WindowServer immediately.
                let _: () = msg_send![layer, setFilters: filters];
                applied = true;
            }
        }
        let sublayers: *mut AnyObject = msg_send![layer, sublayers];
        if !sublayers.is_null() {
            let count: NSUInteger = msg_send![sublayers, count];
            for index in 0..count {
                let sublayer: *mut AnyObject = msg_send![sublayers, objectAtIndex: index];
                applied |= apply_radius_to_layer(sublayer, radius, depth + 1);
            }
        }
        applied
    }
}

/// A no-op on platforms without the macOS visual-effect view.
#[cfg(not(target_os = "macos"))]
pub(crate) fn apply(_window: &Window, _window_blur: bool, _radius: u8) {}

/// A no-op on platforms that have no blur-radius cache to clear.
#[cfg(not(target_os = "macos"))]
pub(crate) fn reset() {}

#[cfg(test)]
mod tests {
    use super::clamp_radius;

    #[test]
    fn the_blur_radius_is_clamped_into_the_configuration_range() {
        assert_eq!(clamp_radius(0), 1);
        assert_eq!(clamp_radius(1), 1);
        assert_eq!(clamp_radius(24), 24);
        assert_eq!(clamp_radius(60), 60);
        assert_eq!(clamp_radius(u8::MAX), 60);
    }
}
