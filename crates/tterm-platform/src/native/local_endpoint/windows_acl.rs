//! Windows DACL helpers that keep a token file readable only by this user.

use std::path::Path;

use windows::Win32::Foundation::GetLastError;
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, DACL_SECURITY_INFORMATION,
    GetLengthSid, InitializeAcl, InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR,
    SE_DACL_PROTECTED, SECURITY_DESCRIPTOR, SetFileSecurityW, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
use windows::core::PCWSTR;

/// Applies a DACL with one full-access entry for the current process user.
pub(super) fn apply_owner_only_dacl(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    let buffer = current_user_sid_buffer()?;
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the aligned start of the buffer.
    let user = unsafe { (buffer.as_ptr() as *const TOKEN_USER).read() };
    let sid = user.User.Sid;
    // SAFETY: `sid` points into the still-live token buffer above.
    let sid_length = unsafe { GetLengthSid(sid) };
    let word_size = std::mem::size_of::<usize>();
    let acl_bytes_needed = std::mem::size_of::<ACL>()
        + std::mem::size_of::<ACCESS_ALLOWED_ACE>()
        + sid_length as usize;
    let acl_words = (acl_bytes_needed + 8).div_ceil(word_size).max(1);
    let mut acl_storage = vec![0usize; acl_words];
    let acl_size = (acl_words * word_size) as u32;
    let acl = acl_storage.as_mut_ptr().cast::<ACL>();
    // SAFETY: `acl_storage` is aligned for ACL and sized for the header, ACE and SID.
    unsafe { InitializeAcl(acl, acl_size, ACL_REVISION) }
        .map_err(|error| format!("Failed to initialize the token file ACL: {error}"))?;
    // SAFETY: `acl` was initialized and is large enough for one allowed ACE.
    unsafe { AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS.0, sid) }
        .map_err(|error| format!("Failed to add the token file ACL entry: {error}"))?;

    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor_pointer =
        PSECURITY_DESCRIPTOR(std::ptr::addr_of_mut!(descriptor).cast::<core::ffi::c_void>());
    // SAFETY: `descriptor_pointer` points to a live SECURITY_DESCRIPTOR.
    unsafe { InitializeSecurityDescriptor(descriptor_pointer, 1) }.map_err(|error| {
        format!("Failed to initialize the token file security descriptor: {error}")
    })?;
    // SAFETY: the descriptor is initialized and `acl` stays alive for the call.
    unsafe { SetSecurityDescriptorDacl(descriptor_pointer, true, Some(acl.cast_const()), false) }
        .map_err(|error| format!("Failed to attach the token file ACL: {error}"))?;
    // SAFETY: the descriptor is initialized and the protected bit keeps parent
    // directory ACEs from being inherited into the token file.
    unsafe {
        SetSecurityDescriptorControl(descriptor_pointer, SE_DACL_PROTECTED, SE_DACL_PROTECTED)
    }
    .map_err(|error| format!("Failed to protect the token file ACL: {error}"))?;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and `descriptor` holds the DACL above.
    let applied = unsafe {
        SetFileSecurityW(
            PCWSTR(wide.as_ptr()),
            DACL_SECURITY_INFORMATION,
            descriptor_pointer,
        )
    };
    if applied.as_bool() {
        Ok(())
    } else {
        // SAFETY: SetFileSecurityW just set the thread's last error.
        let error = unsafe { GetLastError() };
        Err(format!(
            "Failed to protect {}: Windows error {}",
            path.display(),
            error.0
        ))
    }
}

/// Reads the current process user's SID into an aligned `TOKEN_USER` buffer.
fn current_user_sid_buffer() -> Result<Vec<usize>, String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct TokenHandle(HANDLE);

    impl Drop for TokenHandle {
        fn drop(&mut self) {
            // SAFETY: the handle came from OpenProcessToken and is closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    let mut raw = HANDLE::default();
    // SAFETY: GetCurrentProcess returns a pseudo handle valid for the process lifetime.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) }
        .map_err(|error| format!("Failed to open the current process token: {error}"))?;
    let token = TokenHandle(raw);
    let mut needed = 0u32;
    // SAFETY: a zero-length query asks the API for the required buffer size.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err("Failed to size the current process user token.".to_string());
    }
    let word_size = std::mem::size_of::<usize>();
    let words = (needed as usize).div_ceil(word_size).max(1);
    let mut buffer = vec![0usize; words];
    let mut returned = 0u32;
    // SAFETY: `buffer` is aligned for TOKEN_USER and large enough for `needed` bytes.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            (words * word_size) as u32,
            &mut returned,
        )
    }
    .map_err(|error| format!("Failed to read the current process user token: {error}"))?;
    Ok(buffer)
}
