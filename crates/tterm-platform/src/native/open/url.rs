//! Opening links and revealing files with the system's own handlers.
//!
//! The Tauri client lets its opener plugin do this; the GPUI client has no
//! plugin, so the three operating systems' calls live here behind the same
//! [`OpenTargets`] trait the rest of the application already uses. A link
//! printed by a remote program is not proof of where it goes, so
//! [`validate_open_url`] admits only the three schemes that cannot run a
//! command by themselves.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::PlatformFuture;
use crate::native::open::launch;
use crate::native::run_blocking;
use crate::open::{ApplicationChoice, OpenTargets};

/// The schemes a link may use, with the name each one reports.
const SAFE_SCHEMES: [(&str, &str); 3] = [
    ("https://", "https"),
    ("http://", "http"),
    ("mailto:", "mailto"),
];

/// Refuses a URI the operating system must not be asked to open.
///
/// Only `http`, `https` and `mailto` are allowed, matched case-insensitively
/// because programs print `HTTPS://` too. Everything else — `javascript:`,
/// `file:`, `data:`, `vbscript:`, `cmd:`, `ssh:`, `ftp:` — is refused.
/// Control characters and whitespace are refused anywhere in the URI so it
/// cannot smuggle a second argument to the handler, and a leading `-` is
/// refused so `open` or `xdg-open` cannot read the URI as one of its own
/// flags. A URL also needs a host, because `https://` and `http:///path`
/// would open a blank window at best.
pub fn validate_open_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("The link is empty".to_string());
    }
    if url.starts_with('-') {
        return Err("A link cannot start with '-'".to_string());
    }
    if url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("A link cannot contain spaces or control characters".to_string());
    }
    let Some((scheme, rest)) = split_scheme(url) else {
        return Err("Only http://, https:// and mailto: links can be opened".to_string());
    };
    // A mail address is the whole remainder; a URL needs a host to reach.
    let addressed = if scheme == "mailto" {
        !rest.is_empty()
    } else {
        !host(rest).is_empty()
    };
    if !addressed {
        return Err("The link has no address to open".to_string());
    }
    Ok(())
}

/// Opens `url` in the system's default browser or mail program.
pub fn open_url(url: &str) -> Result<(), String> {
    validate_open_url(url)?;
    open_target(OsStr::new(url))
}

/// Opens `path` in the application the system associates with it.
pub fn open_file(path: &Path) -> Result<(), String> {
    open_target(path.as_os_str())
}

/// Shows `path` in the system's file manager.
pub fn reveal(path: &Path) -> Result<(), String> {
    reveal_target(path)
}

/// Splits a whitelisted scheme off the front of `uri`.
///
/// The comparison is case-insensitive and works on a byte prefix, which is
/// why it goes through [`str::get`]: a non-ASCII URI must not panic here.
fn split_scheme(uri: &str) -> Option<(&'static str, &str)> {
    for (prefix, name) in SAFE_SCHEMES {
        let Some(candidate) = uri.get(..prefix.len()) else {
            continue;
        };
        if candidate.eq_ignore_ascii_case(prefix) {
            return Some((name, uri.get(prefix.len()..)?));
        }
    }
    None
}

/// The authority part of a URL: everything before the path, query or
/// fragment.
fn host(rest: &str) -> &str {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest.get(..end).unwrap_or_default()
}

/// Hands one target to the handler the system has for it.
#[cfg(windows)]
fn open_target(target: &OsStr) -> Result<(), String> {
    shell_execute("open", target)
}

/// Hands one target to the handler the system has for it.
#[cfg(target_os = "macos")]
fn open_target(target: &OsStr) -> Result<(), String> {
    open_macos(target, false)
}

/// Hands one target to the handler the system has for it.
#[cfg(all(unix, not(target_os = "macos")))]
fn open_target(target: &OsStr) -> Result<(), String> {
    spawn_detached("xdg-open", target)
}

/// Shows a path in the system's file manager with the item selected.
#[cfg(windows)]
fn reveal_target(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    // `explorer.exe` takes `/select,<path>` as one raw argument; quoting it
    // would leave the quotes in the path it selects.
    let mut child = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,{}", path.display()))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Failed to reveal the file: {error}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Shows a path in the system's file manager with the item selected.
#[cfg(target_os = "macos")]
fn reveal_target(path: &Path) -> Result<(), String> {
    open_macos(path.as_os_str(), true)
}

/// Shows a path in the system's file manager with the item selected.
#[cfg(all(unix, not(target_os = "macos")))]
fn reveal_target(path: &Path) -> Result<(), String> {
    // `xdg-open` cannot select an item, so open the folder that holds it.
    let folder = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    spawn_detached("xdg-open", folder.as_os_str())
}

/// Runs `ShellExecuteW`, the call Windows' `start` uses.
#[cfg(windows)]
fn shell_execute(operation: &str, target: &OsStr) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let operation: Vec<u16> = operation.encode_utf16().chain([0]).collect();
    let target: Vec<u16> = target.encode_wide().chain([0]).collect();
    // SAFETY: COM is initialized for this thread for the call's lifetime and
    // released after; both buffers are NUL-terminated and outlive it, and the
    // shell API only reads them.
    let code = unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let instance = ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if initialized.is_ok() {
            CoUninitialize();
        }
        instance.0 as isize
    };
    // The return value is an `HINSTANCE` whose value above 32 means success;
    // anything lower is one of the shell's own error codes.
    if code > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not open it (code {code})"))
    }
}

/// Runs macOS' `open(1)`: `-R` reveals the path in Finder instead of opening
/// it.
#[cfg(target_os = "macos")]
fn open_macos(target: &OsStr, reveal: bool) -> Result<(), String> {
    let mut command = std::process::Command::new("/usr/bin/open");
    if reveal {
        command.arg("-R");
    }
    // `--` stops `open` from reading a leading `-` in the target as one of
    // its own flags.
    let output = command
        .arg("--")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("Failed to run open: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if message.is_empty() {
        "The system could not open it".to_string()
    } else {
        message
    })
}

/// Starts `program` with `target` and reaps it in the background, so a browser
/// that keeps running never blocks the caller.
#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_detached(program: &str, target: &OsStr) -> Result<(), String> {
    let mut child = std::process::Command::new(program)
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                format!("The system has no '{program}' command to open this with")
            } else {
                format!("Failed to start '{program}': {error}")
            }
        })?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The GPUI client's [`OpenTargets`]: the system's own handlers, run off the
/// calling thread so a slow one cannot stall a frame.
pub struct NativeOpenTargets;

impl OpenTargets for NativeOpenTargets {
    fn open_url(&self, url: String) -> PlatformFuture<'_, ()> {
        Box::pin(async move { run_blocking(move || open_url(&url)).await })
    }

    fn open_file(&self, path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async move { run_blocking(move || open_file(&path)).await })
    }

    fn reveal(&self, path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async move { run_blocking(move || reveal(&path)).await })
    }

    fn open_with(&self, program: String, path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async move { run_blocking(move || launch::open_with(&program, &path)).await })
    }

    fn choose_application(&self, path: PathBuf) -> PlatformFuture<'_, bool> {
        Box::pin(async move { run_blocking(move || launch::open_with_system_chooser(&path)).await })
    }

    fn applications_for(&self, file_name: String) -> PlatformFuture<'_, Vec<ApplicationChoice>> {
        Box::pin(async move {
            run_blocking(move || {
                #[cfg(target_os = "macos")]
                return Ok(crate::native::open::apps::apps_for(&file_name));
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = file_name;
                    Ok(Vec::new())
                }
            })
            .await
        })
    }

    fn application_icons(
        &self,
        programs: Vec<String>,
    ) -> PlatformFuture<'_, HashMap<String, Option<Vec<u8>>>> {
        Box::pin(async move {
            run_blocking(move || {
                #[cfg(target_os = "macos")]
                return Ok(crate::native::open::apps::icons_for(programs));
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = programs;
                    Ok(HashMap::new())
                }
            })
            .await
        })
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    use super::*;

    /// Wakes the parked test thread when the blocking task finishes.
    struct Unpark(std::thread::Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    /// Polls `future` to completion on this thread without a Tokio runtime,
    /// the way GPUI's executor polls the opener.
    fn block_on<F: Future>(future: F) -> F::Output {
        let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    #[test]
    fn opening_a_link_needs_no_tokio_runtime() {
        assert!(
            tokio::runtime::Handle::try_current().is_err(),
            "the test thread must have no Tokio runtime"
        );
        let targets = NativeOpenTargets;
        // The refused scheme keeps the test offline while still running the
        // opener through the platform's blocking executor.
        let error = block_on(targets.open_url("javascript:alert(1)".to_string()))
            .expect_err("a refused scheme must report an error");
        assert!(error.contains("http://"), "{error}");
    }

    #[test]
    fn safe_urls_are_accepted() {
        for url in [
            "https://example.com",
            "http://example.com/a?b=c#d",
            "HTTPS://Example.COM/path",
            "http://127.0.0.1:8080/x",
            "mailto:user@example.com",
            "MAILTO:user@example.com",
        ] {
            assert_eq!(validate_open_url(url), Ok(()), "refused {url}");
        }
    }

    #[test]
    fn unsafe_urls_are_refused() {
        for url in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<b>x</b>",
            "vbscript:msgbox(1)",
            "cmd:calc",
            "ssh:git@example.com",
            "ftp://example.com/x",
            "https://",
            "http://",
            "http:///path",
            "http://?q",
            "mailto:",
            "-https://example.com",
            " https://example.com",
            "https://example.com ",
            "https://exa\u{1}mple.com",
            "https://example.com/a b",
            "https://example.com/a\nb",
        ] {
            assert!(
                validate_open_url(url).is_err(),
                "accepted {url:?} as openable"
            );
        }
    }

    #[test]
    fn a_refusal_says_what_is_allowed() {
        let message = validate_open_url("javascript:alert(1)").unwrap_err();
        assert!(message.contains("http"), "{message}");
        let message = validate_open_url("https://").unwrap_err();
        assert!(message.contains("address"), "{message}");
    }
}
