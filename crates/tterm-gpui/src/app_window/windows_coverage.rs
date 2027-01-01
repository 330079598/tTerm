//! A conservative hint for pacing an inactive terminal, never a reason to
//! stop drawing. The foreground window can itself have a translucent backdrop.

use gpui_kit::Window;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, WS_EX_LAYERED, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};

use super::windows_backdrop::window_hwnd;

/// Only reduce the rate when a single foreground frame covers the entire
/// terminal. A partially exposed pane on either monitor keeps its normal rate.
pub(crate) fn covered(window: &Window) -> bool {
    let Some(ours) = window_hwnd(window) else {
        return false;
    };
    // SAFETY: These queries borrow the handles only for the duration of each
    // call. A foreground window can disappear, in which case bounds fail.
    let front = unsafe { GetForegroundWindow() };
    if front.0.is_null() || front == ours {
        return false;
    }
    let above = unsafe { GetWindowLongW(ours, GWL_EXSTYLE) } as u32;
    let style = unsafe { GetWindowLongW(front, GWL_EXSTYLE) } as u32;
    if above & WS_EX_TOPMOST.0 != 0 || style & (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 != 0 {
        return false;
    }
    bounds(front)
        .zip(bounds(ours))
        .is_some_and(|(outer, inner)| contains(outer, inner))
}

fn bounds(hwnd: HWND) -> Option<RECT> {
    // DWM reports both frames in physical pixels without invisible resize
    // borders, even when the two windows have different DPI awareness.
    let mut rect = RECT::default();
    // SAFETY: The attribute writes one RECT to the supplied buffer.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(rect)
}

fn contains(outer: RECT, inner: RECT) -> bool {
    inner.right > inner.left
        && inner.bottom > inner.top
        && outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_one_exposed_edge_keeps_the_visible_rate() {
        let area = RECT {
            left: -120,
            top: -920,
            right: 2160,
            bottom: 2800,
        };
        assert!(contains(area, area));
        assert!(!contains(RECT { left: -119, ..area }, area));
        assert!(!contains(
            RECT {
                bottom: 2799,
                ..area
            },
            area
        ));
        assert!(!contains(area, RECT::default()));
    }
}
