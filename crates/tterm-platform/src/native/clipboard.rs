//! The system clipboard through each platform's own text format, reusing the
//! existing file-list readers for copied files.

use crate::{PlatformFuture, clipboard::Clipboard, native::run_blocking};
use std::path::PathBuf;

/// Clipboard access through the operating system's text format and the existing
/// local file readers.
pub struct NativeClipboard;

impl Clipboard for NativeClipboard {
    fn read_text(&self) -> PlatformFuture<'_, String> {
        Box::pin(async { run_blocking(platform::read_text).await })
    }

    fn write_text(&self, text: String) -> PlatformFuture<'_, ()> {
        Box::pin(async move { run_blocking(move || platform::write_text(text)).await })
    }

    fn read_files(&self) -> PlatformFuture<'_, Vec<PathBuf>> {
        Box::pin(async {
            let paths =
                run_blocking(crate::native::clipboard_files::read_clipboard_file_paths).await?;
            Ok(paths.into_iter().map(PathBuf::from).collect())
        })
    }
}

/// Turns a clipboard tool's output into text, dropping the trailing nuls some
/// tools add and refusing anything that is not UTF-8.
#[cfg(unix)]
fn text_from_utf8(bytes: Vec<u8>) -> Result<String, String> {
    let end = bytes
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(0, |index| index + 1);
    String::from_utf8(bytes[..end].to_vec())
        .map_err(|error| format!("The clipboard does not contain text: {error}"))
}

#[cfg(target_os = "windows")]
mod platform {
    use std::time::Duration;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    /// `GetClipboardData` and `SetClipboardData` take the format as a `u32`.
    const CF_UNICODETEXT_FORMAT: u32 = CF_UNICODETEXT.0 as u32;
    const OPEN_ATTEMPTS: usize = 8;
    const OPEN_RETRY: Duration = Duration::from_millis(25);
    /// The most UTF-16 units read from a clipboard text, which bounds a corrupt block.
    const MAX_TEXT_UNITS: usize = 16 * 1024 * 1024;

    /// Closes the clipboard when the read or write finishes, even on an error path.
    struct ClipboardGuard;

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            // SAFETY: the clipboard was opened by this thread and is closed once.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn open_clipboard() -> Result<ClipboardGuard, String> {
        let mut last_error = None;
        for attempt in 0..OPEN_ATTEMPTS {
            // SAFETY: a null owner window opens the clipboard for this task.
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(ClipboardGuard),
                Err(error) => {
                    last_error = Some(error);
                    if attempt + 1 < OPEN_ATTEMPTS {
                        std::thread::sleep(OPEN_RETRY);
                    }
                }
            }
        }
        let last_error = last_error.map_or_else(|| "unknown error".to_string(), |e| e.to_string());
        Err(format!("Failed to open the clipboard: {last_error}"))
    }

    pub(super) fn read_text() -> Result<String, String> {
        let _guard = open_clipboard()?;
        // SAFETY: the clipboard is open, so its format list can be queried.
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT_FORMAT) }.is_err() {
            return Err("The clipboard does not contain text.".to_string());
        }
        // SAFETY: the clipboard is open and owns the returned handle.
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT_FORMAT) }
            .map_err(|error| format!("Failed to read the clipboard: {error}"))?;
        if handle.0.is_null() {
            return Err("The clipboard does not contain text.".to_string());
        }
        let global = HGLOBAL(handle.0);
        // SAFETY: the handle is the clipboard's memory block, locked while read.
        let pointer = unsafe { GlobalLock(global) };
        if pointer.is_null() {
            return Err("Failed to read the clipboard: it is locked.".to_string());
        }
        // SAFETY: the locked block holds a nul-terminated UTF-16 string.
        let text = decode_utf16_pointer(pointer.cast::<u16>());
        // SAFETY: the block was locked above; the lock count is released even on error.
        unsafe {
            let _ = GlobalUnlock(global);
        }
        text
    }

    pub(super) fn write_text(text: String) -> Result<(), String> {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = units.len() * size_of::<u16>();
        let _guard = open_clipboard()?;
        // SAFETY: the clipboard is open, so it can be emptied for this task.
        unsafe { EmptyClipboard() }
            .map_err(|error| format!("Failed to clear the clipboard: {error}"))?;
        // SAFETY: the clipboard takes ownership of a movable block of this size.
        let global = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }
            .map_err(|error| format!("Failed to allocate clipboard memory: {error}"))?;
        // SAFETY: the block was just allocated and is unlocked until the write below.
        let pointer = unsafe { GlobalLock(global) };
        if pointer.is_null() {
            // SAFETY: the block is still owned by this task, so it is freed once.
            unsafe {
                let _ = GlobalFree(Some(global));
            }
            return Err("Failed to write the clipboard: it could not be locked.".to_string());
        }
        // SAFETY: the block holds `bytes` bytes and the source slice fits in it.
        unsafe {
            std::ptr::copy_nonoverlapping(units.as_ptr(), pointer.cast::<u16>(), units.len());
            let _ = GlobalUnlock(global);
        }
        // SAFETY: the unlocked block is handed to the system, which owns it on success.
        if let Err(error) =
            unsafe { SetClipboardData(CF_UNICODETEXT_FORMAT, Some(HANDLE(global.0))) }
        {
            // SAFETY: the system refused it, so this task still owns the block.
            unsafe {
                let _ = GlobalFree(Some(global));
            }
            return Err(format!("Failed to write the clipboard: {error}"));
        }
        Ok(())
    }

    /// Decodes a nul-terminated UTF-16 string, refusing a block without a terminator.
    fn decode_utf16_pointer(pointer: *const u16) -> Result<String, String> {
        let mut length = 0;
        while length < MAX_TEXT_UNITS {
            // SAFETY: the caller holds the clipboard block and its text is terminated.
            if unsafe { *pointer.add(length) } == 0 {
                break;
            }
            length += 1;
        }
        if length == MAX_TEXT_UNITS {
            return Err("The clipboard text is too long.".to_string());
        }
        // SAFETY: the caller guarantees `length` initialised units before the nul.
        let units = unsafe { std::slice::from_raw_parts(pointer, length) };
        Ok(String::from_utf16_lossy(units))
    }

    /// Decodes units that may or may not carry their terminator.
    #[cfg(test)]
    fn decode_utf16(units: &[u16]) -> String {
        let end = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    #[cfg(test)]
    mod tests {
        use super::decode_utf16;

        #[test]
        fn clipboard_text_stops_at_the_nul() {
            let units: Vec<u16> = "hello 中文\0ignored".encode_utf16().collect();
            assert_eq!(decode_utf16(&units), "hello 中文");
            assert_eq!(decode_utf16(&[]), "");
            assert_eq!(decode_utf16(&[0x4e2d, 0x6587]), "中文");
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::text_from_utf8;
    use std::io::Write;
    use std::process::{Command, Stdio};

    const PASTE: &str = "/usr/bin/pbpaste";
    const COPY: &str = "/usr/bin/pbcopy";

    pub(super) fn read_text() -> Result<String, String> {
        let output = Command::new(PASTE)
            .output()
            .map_err(|error| format!("Failed to read the clipboard: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "Failed to read the clipboard: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        text_from_utf8(output.stdout)
    }

    pub(super) fn write_text(text: String) -> Result<(), String> {
        let mut child = Command::new(COPY)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Failed to write the clipboard: {error}"))?;
        let written = match child.stdin.take() {
            Some(mut stdin) => stdin.write_all(text.as_bytes()),
            None => Ok(()),
        };
        // The pipe closes here, which is what tells pbcopy the text is complete.
        written.map_err(|error| format!("Failed to write the clipboard: {error}"))?;
        let status = child
            .wait()
            .map_err(|error| format!("Failed to write the clipboard: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "Failed to write the clipboard: pbcopy exited with {status}"
            ))
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::text_from_utf8;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// The readers tried in order: Wayland first, then X11.
    const READERS: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    /// The writers tried in order, each fed the text on standard input.
    const WRITERS: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard", "-i"]),
        ("xsel", &["--clipboard", "--input"]),
    ];

    pub(super) fn read_text() -> Result<String, String> {
        let mut last_error = "no clipboard tool is installed".to_string();
        for (program, args) in READERS {
            match Command::new(program).args(*args).output() {
                Ok(output) if output.status.success() => return text_from_utf8(output.stdout),
                Ok(output) => {
                    last_error = format!(
                        "{program} exited with {}: {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                }
                Err(error) => last_error = format!("{program} could not run: {error}"),
            }
        }
        Err(format!("Failed to read the clipboard: {last_error}"))
    }

    pub(super) fn write_text(text: String) -> Result<(), String> {
        let mut last_error = "no clipboard tool is installed".to_string();
        for (program, args) in WRITERS {
            let child = Command::new(program)
                .args(*args)
                .stdin(Stdio::piped())
                .spawn();
            let Ok(mut child) = child else {
                last_error = format!("{program} could not run");
                continue;
            };
            let written = match child.stdin.take() {
                Some(mut stdin) => stdin.write_all(text.as_bytes()),
                None => Ok(()),
            };
            // Dropping the pipe here closes it, so the tool sees the end of input.
            written.map_err(|error| format!("Failed to write the clipboard: {error}"))?;
            match child.wait() {
                Ok(status) if status.success() => return Ok(()),
                Ok(status) => last_error = format!("{program} exited with {status}"),
                Err(error) => last_error = format!("{program} could not be waited for: {error}"),
            }
        }
        Err(format!("Failed to write the clipboard: {last_error}"))
    }
}

#[cfg(not(any(target_os = "windows", unix)))]
mod platform {
    pub(super) fn read_text() -> Result<String, String> {
        Err("Clipboard text is not supported on this platform.".to_string())
    }

    pub(super) fn write_text(_text: String) -> Result<(), String> {
        Err("Clipboard text is not supported on this platform.".to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::text_from_utf8;

    #[test]
    fn clipboard_text_keeps_unicode_and_drops_trailing_nuls() {
        assert_eq!(
            text_from_utf8("hello 中文\n".as_bytes().to_vec()).expect("valid UTF-8"),
            "hello 中文\n"
        );
        assert_eq!(
            text_from_utf8(b"trimmed\0\0".to_vec()).expect("valid UTF-8"),
            "trimmed"
        );
        assert!(text_from_utf8(vec![0xff, 0xfe]).is_err());
    }
}
