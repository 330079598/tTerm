//! The unseen-notification count on the app's icon: the Dock tile badge on
//! macOS, the launcher count on docks that follow the Unity protocol, and the
//! taskbar overlay icon on Windows.

use crate::{
    PlatformFuture,
    notifications::{AppBadge, RgbaImage},
    window::WindowHost,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The count shown on the app's icon, with the Windows overlay that carries it.
pub struct NativeAppBadge {
    /// The desktop file name Linux docks look the launcher up by.
    app_name: String,
    /// The client's dispatcher for its main window, absent in headless runs and tests.
    ///
    /// Only the Dock tile and the taskbar overlay reach into the window; the
    /// launcher count is a bus message, so Linux does not keep the dispatcher.
    #[cfg(any(windows, target_os = "macos"))]
    host: Option<Arc<dyn WindowHost>>,
    /// The overlay Windows shows now, kept to put back when the taskbar button is
    /// recreated, as it is when the window returns from the tray.
    shown: Mutex<Option<RgbaImage>>,
    /// The count the other platforms show now, kept for `restore`.
    count: AtomicU32,
}

impl NativeAppBadge {
    /// Binds the launcher name and the dispatcher for the window the badge belongs to.
    pub fn new(app_name: impl Into<String>, host: Option<Arc<dyn WindowHost>>) -> Self {
        // Linux shows the count from the bus, so it takes the dispatcher for
        // symmetry with the other platforms and drops it.
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = host;
        Self {
            app_name: app_name.into(),
            #[cfg(any(windows, target_os = "macos"))]
            host,
            shown: Mutex::new(None),
            count: AtomicU32::new(0),
        }
    }

    /// The desktop file name the launcher count is shown for.
    pub fn app_name(&self) -> &str {
        &self.app_name
    }

    /// Records the count and the overlay that belongs to it; zero hides both.
    fn remember(&self, count: u32, overlay: Option<RgbaImage>) -> Option<RgbaImage> {
        let overlay = overlay.filter(|_| count > 0);
        self.count.store(count, Ordering::SeqCst);
        let mut shown = self
            .shown
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *shown = overlay;
        shown.clone()
    }

    /// The overlay remembered now, cloned so the lock is never held across a dispatch.
    #[cfg(any(windows, test))]
    fn shown_image(&self) -> Option<RgbaImage> {
        self.shown
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl AppBadge for NativeAppBadge {
    fn set_unseen(&self, count: u32, overlay: Option<RgbaImage>) -> PlatformFuture<'_, ()> {
        Box::pin(async move {
            #[cfg(windows)]
            {
                windows::set_overlay(self.host.clone(), self.remember(count, overlay)).await
            }
            #[cfg(target_os = "macos")]
            {
                self.remember(count, overlay);
                macos::set_badge(self.host.clone(), count).await
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                self.remember(count, overlay);
                crate::native::notification::launcher_entry::set_count(&self.app_name, count).await
            }
            #[cfg(not(any(windows, unix)))]
            {
                self.remember(count, overlay);
                Ok(())
            }
        })
    }

    fn restore(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            windows::restore_overlay(self.host.clone(), self.shown_image())
        }
        #[cfg(target_os = "macos")]
        {
            macos::restore_badge(self.host.clone(), self.count.load(Ordering::SeqCst))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Ok(())
        }
        #[cfg(not(any(windows, unix)))]
        {
            Ok(())
        }
    }
}

/// The text a Dock tile badge or a taskbar description shows for `count`; zero
/// hides it and long counts are shortened.
#[cfg(any(target_os = "macos", test))]
fn badge_text(count: u32) -> Option<String> {
    (count > 0).then(|| {
        if count > 99 {
            "99+".to_string()
        } else {
            count.to_string()
        }
    })
}

/// Converts validated RGBA pixels to the premultiplied BGRA order Windows
/// reads from a 32-bit bitmap.
#[cfg(any(windows, test))]
fn premultiplied_bgra(image: &RgbaImage) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(image.rgba.len());
    for pixel in image.rgba.as_chunks::<4>().0 {
        let alpha = u16::from(pixel[3]);
        let channel = |value: u8| ((u16::from(value) * alpha + 127) / 255) as u8;
        pixels.extend_from_slice(&[
            channel(pixel[2]),
            channel(pixel[1]),
            channel(pixel[0]),
            pixel[3],
        ]);
    }
    pixels
}

#[cfg(target_os = "windows")]
mod windows {
    use super::premultiplied_bgra;
    use crate::{
        notifications::RgbaImage,
        window::{NativeHandles, WindowHost},
    };
    use std::sync::Arc;
    use tokio::sync::oneshot;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HGDIOBJ};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, HICON, ICONINFO,
    };
    use windows::core::{HSTRING, IUnknown};

    pub(super) async fn set_overlay(
        host: Option<Arc<dyn WindowHost>>,
        overlay: Option<RgbaImage>,
    ) -> Result<(), String> {
        let (sender, receiver) = oneshot::channel();
        dispatch(
            host,
            Box::new(move |handles| {
                let _ =
                    sender.send(handles.and_then(|handles| apply(handles.hwnd, overlay.as_ref())));
            }),
        )?;
        receiver
            .await
            .map_err(|_| "The window closed before the count was shown.".to_string())?
    }

    pub(super) fn restore_overlay(
        host: Option<Arc<dyn WindowHost>>,
        overlay: Option<RgbaImage>,
    ) -> Result<(), String> {
        // Tray actions can run on the UI thread that drains this queue.
        // Waiting for the overlay here would also hold up the queued window reveal.
        dispatch(
            host,
            Box::new(move |handles| {
                if let Err(error) =
                    handles.and_then(|handles| apply(handles.hwnd, overlay.as_ref()))
                {
                    eprintln!("Failed to restore the taskbar overlay: {error}");
                }
            }),
        )
    }

    fn dispatch(
        host: Option<Arc<dyn WindowHost>>,
        task: Box<dyn FnOnce(Result<NativeHandles, String>) + Send>,
    ) -> Result<(), String> {
        let host = host.ok_or("The main window is not available.")?;
        host.dispatch(task)
            .map_err(|error| format!("Failed to reach the main window: {error}"))
    }

    /// Applies the overlay on the UI thread, which owns the taskbar object.
    fn apply(hwnd: isize, overlay: Option<&RgbaImage>) -> Result<(), String> {
        if hwnd == 0 {
            return Err("The main window is not available.".to_string());
        }
        let icon = overlay.map(create_icon).transpose()?;
        let taskbar = taskbar()?;
        let description = HSTRING::from(match overlay {
            Some(_) => "Unseen notifications",
            None => "",
        });
        let handle = icon.unwrap_or_default();
        // SAFETY: the window handle is live for this callback, and the icon lives
        // until the call has copied it.
        let result = unsafe { taskbar.SetOverlayIcon(HWND(hwnd as _), handle, &description) };
        if let Some(icon) = icon {
            // SAFETY: the icon was created here and is destroyed exactly once.
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
        result.map_err(|error| format!("Failed to show the notification count: {error}"))
    }

    fn taskbar() -> Result<ITaskbarList3, String> {
        // SAFETY: the shell's taskbar object is created on the UI thread, which
        // becomes an apartment-threaded COM apartment here or already was one.
        unsafe {
            // A different apartment model is still a usable apartment.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let taskbar: ITaskbarList3 =
                CoCreateInstance(&TaskbarList, None::<&IUnknown>, CLSCTX_ALL)
                    .map_err(|error| format!("Failed to reach the taskbar: {error}"))?;
            taskbar
                .HrInit()
                .map_err(|error| format!("Failed to reach the taskbar: {error}"))?;
            Ok(taskbar)
        }
    }

    /// Builds the taskbar icon from the overlay pixels.
    fn create_icon(image: &RgbaImage) -> Result<HICON, String> {
        let pixels = premultiplied_bgra(image);
        let width = i32::try_from(image.width)
            .map_err(|_| "The notification count image is too wide.".to_string())?;
        let height = i32::try_from(image.height)
            .map_err(|_| "The notification count image is too tall.".to_string())?;
        // SAFETY: the pixel buffer outlives the call, which copies it into the bitmap.
        let color = unsafe { CreateBitmap(width, height, 1, 32, Some(pixels.as_ptr().cast())) };
        if color.is_invalid() {
            return Err("Failed to build the notification count image.".to_string());
        }
        // SAFETY: a one-bit mask of the same size; an empty one keeps the alpha channel.
        let mask = unsafe { CreateBitmap(width, height, 1, 1, None) };
        if mask.is_invalid() {
            // SAFETY: the colour bitmap was created above and is deleted once.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(color.0));
            }
            return Err("Failed to build the notification count image.".to_string());
        }
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        // SAFETY: both bitmaps are live for the call, which copies them into the icon.
        let icon = unsafe { CreateIconIndirect(&info) };
        // SAFETY: the icon owns its copies, so both bitmaps are deleted exactly once.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(color.0));
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
        icon.map_err(|error| format!("Failed to build the notification count image: {error}"))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use crate::window::WindowHost;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::oneshot;

    /// How long a blocking caller waits for the main thread to apply the badge.
    const RESTORE_TIMEOUT: Duration = Duration::from_secs(2);

    pub(super) async fn set_badge(
        host: Option<Arc<dyn WindowHost>>,
        count: u32,
    ) -> Result<(), String> {
        match host {
            Some(host) => {
                let (sender, receiver) = oneshot::channel();
                host.dispatch(Box::new(move |_| {
                    let _ = sender.send(apply(count));
                }))
                .map_err(|error| format!("Failed to show the notification count: {error}"))?;
                receiver
                    .await
                    .map_err(|_| "The window closed before the count was shown.".to_string())?
            }
            None => apply(count),
        }
    }

    pub(super) fn restore_badge(
        host: Option<Arc<dyn WindowHost>>,
        count: u32,
    ) -> Result<(), String> {
        match host {
            // A caller on the main thread can apply the badge itself; dispatching
            // would wait for a task that cannot run until it returns.
            Some(host) if MainThreadMarker::new().is_none() => {
                let (sender, receiver) = std::sync::mpsc::channel();
                host.dispatch(Box::new(move |_| {
                    let _ = sender.send(apply(count));
                }))
                .map_err(|error| format!("Failed to show the notification count: {error}"))?;
                receiver
                    .recv_timeout(RESTORE_TIMEOUT)
                    .map_err(|_| "The main window did not answer in time.".to_string())?
            }
            _ => apply(count),
        }
    }

    /// Sets the Dock tile badge, which AppKit only allows on the main thread.
    fn apply(count: u32) -> Result<(), String> {
        let main_thread = MainThreadMarker::new()
            .ok_or("The notification count must change on the main thread.")?;
        let application = NSApplication::sharedApplication(main_thread);
        let label = super::badge_text(count).map(|text| NSString::from_str(&text));
        application.dockTile().setBadgeLabel(label.as_deref());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(rgba: [u8; 4]) -> RgbaImage {
        RgbaImage {
            rgba: rgba.to_vec(),
            width: 1,
            height: 1,
        }
    }

    #[test]
    fn zero_hides_the_count_and_the_overlay() {
        let badge = NativeAppBadge::new("tTerm", None);
        assert_eq!(badge.app_name(), "tTerm");
        assert!(badge.remember(0, Some(image([255, 0, 0, 255]))).is_none());
        assert!(badge.shown_image().is_none());
        assert_eq!(badge.count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_positive_count_keeps_the_last_overlay_for_restore() {
        let badge = NativeAppBadge::new("tTerm", None);
        let first = image([1, 2, 3, 255]);
        assert_eq!(
            badge.remember(2, Some(first.clone())).expect("shown").rgba,
            first.rgba
        );
        let second = image([4, 5, 6, 128]);
        assert_eq!(
            badge.remember(5, Some(second.clone())).expect("shown").rgba,
            second.rgba
        );
        assert_eq!(badge.shown_image().expect("remembered").rgba, second.rgba);
        assert_eq!(badge.count.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn the_label_shortens_long_counts() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(3).as_deref(), Some("3"));
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
    }

    #[test]
    fn bgra_pixels_are_premultiplied_and_reordered() {
        let pixels = premultiplied_bgra(&image([255, 128, 0, 128]));
        assert_eq!(pixels, [0, 64, 128, 128]);
    }

    #[test]
    fn a_transparent_overlay_stays_transparent() {
        let pixels = premultiplied_bgra(&image([255, 255, 255, 0]));
        assert_eq!(pixels, [0, 0, 0, 0]);
        let opaque = premultiplied_bgra(&image([10, 20, 30, 255]));
        assert_eq!(opaque, [30, 20, 10, 255]);
    }
}
