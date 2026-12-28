//! The Windows taskbar's colour mode, which tray artwork has to stand out on.

/// Whether the taskbar, and the notification area on it, is light.
///
/// This is "Choose your default Windows mode" under Settings >
/// Personalization > Colors, which can differ from the app mode. Windows
/// starts with a dark taskbar, and versions before the light one existed have
/// no value at all, so anything but a stored non-zero value counts as dark.
pub fn uses_light_theme() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    let mut light: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `light` and `size` outlive the call, which writes at most `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut light).cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && light != 0
}
