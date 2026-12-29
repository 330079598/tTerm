//! Best-effort parent process details for the bridge hello.
//!
//! The parent fields are shown to the user as "who is calling" and are never
//! used for authorization, because any local process can forge them.

/// Returns the parent process pid and name when the platform exposes them.
#[cfg(unix)]
pub(crate) fn detect_parent() -> (Option<u32>, Option<String>) {
    // SAFETY: `getppid` has no preconditions and cannot fail.
    let pid = unsafe { libc::getppid() };
    if pid <= 1 {
        return (None, None);
    }
    let Ok(pid) = u32::try_from(pid) else {
        return (None, None);
    };
    (Some(pid), process_name(pid))
}

/// Returns no parent details on platforms without a cheap process lookup.
#[cfg(not(unix))]
pub(crate) fn detect_parent() -> (Option<u32>, Option<String>) {
    (None, None)
}

#[cfg(target_os = "linux")]
fn process_name(pid: u32) -> Option<String> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = comm.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(target_os = "macos")]
fn process_name(pid: u32) -> Option<String> {
    let mut buffer = [0u8; 2 * libc::MAXCOMLEN + 1];
    // SAFETY: `proc_name` writes at most `buffer.len()` bytes into it.
    let written = unsafe {
        libc::proc_name(
            i32::try_from(pid).ok()?,
            buffer.as_mut_ptr().cast(),
            u32::try_from(buffer.len()).ok()?,
        )
    };
    let written = usize::try_from(written).ok().filter(|&len| len > 0)?;
    let name = String::from_utf8(buffer.get(..written)?.to_vec()).ok()?;
    (!name.is_empty()).then_some(name)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn process_name(_pid: u32) -> Option<String> {
    None
}
