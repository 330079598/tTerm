//! The operating system's own check that the person at the keyboard is the
//! signed-in user (Windows Hello: PIN, fingerprint or face; macOS: Touch ID
//! or the login password). Linux has none tTerm can rely on, so it falls back
//! to the master password.

use crate::window::WindowHost;
use std::sync::Arc;

#[cfg(target_os = "macos")]
pub mod platform {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAError, LAPolicy};
    use std::sync::mpsc;

    /// Touch ID when the Mac has it set up, else the login password.
    const POLICY: LAPolicy = LAPolicy::DeviceOwnerAuthentication;

    pub fn available() -> bool {
        let context = unsafe { LAContext::new() };
        unsafe { context.canEvaluatePolicy_error(POLICY) }.is_ok()
    }

    /// Shows the system prompt and waits for it. Blocks, so it must not run
    /// on the main thread.
    pub fn verify(message: &str) -> Result<(), String> {
        let context = unsafe { LAContext::new() };
        let (sender, receiver) = mpsc::channel();
        let reply = RcBlock::new(move |success: Bool, error: *mut NSError| {
            let code = unsafe { error.as_ref() }.map(|error| error.code());
            let _ = sender.send((success.as_bool(), code));
        });
        unsafe {
            context.evaluatePolicy_localizedReason_reply(
                POLICY,
                &NSString::from_str(message),
                &reply,
            )
        };
        let (success, code) = receiver
            .recv()
            .map_err(|_| "Touch ID did not answer.".to_string())?;
        if success {
            return Ok(());
        }
        match code.map(LAError) {
            Some(LAError::UserCancel | LAError::SystemCancel | LAError::AppCancel) => {
                Err(crate::verification::CANCELED.to_string())
            }
            Some(LAError::PasscodeNotSet) => Err("This Mac has no login password set.".to_string()),
            Some(LAError::BiometryLockout) => {
                Err("Too many failed attempts. Try again later.".to_string())
            }
            _ => Err("macOS could not verify you.".to_string()),
        }
    }
}

#[cfg(target_os = "windows")]
pub mod platform {
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows::core::HSTRING;
    use windows_future::IAsyncOperation;

    pub fn available() -> bool {
        UserConsentVerifier::CheckAvailabilityAsync()
            .and_then(|operation| operation.join())
            .is_ok_and(|availability| availability == UserConsentVerifierAvailability::Available)
    }

    /// Shows the Windows Hello prompt over the main window and waits for it.
    /// Blocks, so it must not run on the main thread.
    pub fn verify(hwnd: isize, message: &str) -> Result<(), String> {
        let hwnd = HWND(hwnd as _);
        let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
            .map_err(|e| format!("Windows Hello is unavailable: {e}"))?;
        let operation: IAsyncOperation<UserConsentVerificationResult> =
            unsafe { interop.RequestVerificationForWindowAsync(hwnd, &HSTRING::from(message)) }
                .map_err(|e| format!("Failed to start Windows Hello: {e}"))?;
        let result = operation
            .join()
            .map_err(|e| format!("Windows Hello failed: {e}"))?;
        match result {
            UserConsentVerificationResult::Verified => Ok(()),
            UserConsentVerificationResult::Canceled => {
                Err(crate::verification::CANCELED.to_string())
            }
            UserConsentVerificationResult::DeviceNotPresent
            | UserConsentVerificationResult::NotConfiguredForUser
            | UserConsentVerificationResult::DisabledByPolicy => {
                Err("Windows Hello is not set up on this device.".to_string())
            }
            UserConsentVerificationResult::DeviceBusy => {
                Err("Windows Hello is busy. Try again.".to_string())
            }
            UserConsentVerificationResult::RetriesExhausted => {
                Err("Too many failed attempts. Try again later.".to_string())
            }
            _ => Err("Windows Hello could not verify you.".to_string()),
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub mod platform {

    pub fn available() -> bool {
        false
    }

    pub fn verify(_message: &str) -> Result<(), String> {
        Err("System verification is not supported on this platform.".to_string())
    }
}

/// How long a blocking caller waits for the UI thread to hand over its window.
#[cfg(any(windows, test))]
const DISPATCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Verification through the window the client bound, so the system prompt
/// appears over it.
pub struct NativeVerification {
    host: Arc<dyn WindowHost>,
}

impl NativeVerification {
    /// Binds the client's dispatcher, which supplies the live native handles.
    pub fn new(host: Arc<dyn WindowHost>) -> Self {
        Self { host }
    }
}

impl crate::verification::UserVerification for NativeVerification {
    fn available(&self) -> bool {
        platform::available()
    }

    fn verify(&self, message: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        return verify_over_window(&self.host, message);
        #[cfg(not(target_os = "windows"))]
        {
            let _ = &self.host;
            platform::verify(message)
        }
    }
}

/// Asks the UI thread for the live window, then prompts on this blocking worker
/// so the UI thread is never waiting on itself.
#[cfg(target_os = "windows")]
fn verify_over_window(host: &Arc<dyn WindowHost>, message: &str) -> Result<(), String> {
    let handles = dispatch_handles(host)?;
    if handles.hwnd == 0 {
        return Err("The main window is not available.".to_string());
    }
    platform::verify(handles.hwnd, message)
}

/// Reads the live native handles without holding up the UI thread; the blocking
/// caller waits here instead.
#[cfg(any(target_os = "windows", test))]
fn dispatch_handles(host: &Arc<dyn WindowHost>) -> Result<crate::window::NativeHandles, String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    host.dispatch(Box::new(move |handles| {
        let _ = sender.send(handles);
    }))
    .map_err(|error| format!("Failed to reach the main window: {error}"))?;
    receiver
        .recv_timeout(DISPATCH_TIMEOUT)
        .map_err(|_| "The main window did not answer in time.".to_string())?
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::NativeVerification;
    use super::dispatch_handles;
    #[cfg(target_os = "windows")]
    use crate::verification::UserVerification;
    use crate::window::{NativeHandles, WindowHost};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    /// Reports the handles it was given, counting the dispatches it receives.
    struct FakeHost {
        handles: Result<NativeHandles, String>,
        dispatches: AtomicUsize,
    }

    impl FakeHost {
        fn shared(handles: Result<NativeHandles, String>) -> Arc<dyn WindowHost> {
            Arc::new(Self {
                handles,
                dispatches: AtomicUsize::new(0),
            })
        }
    }

    // SAFETY: the fake runs the task on the calling thread and never hands out live handles.
    unsafe impl WindowHost for FakeHost {
        fn dispatch(
            &self,
            task: Box<dyn FnOnce(Result<NativeHandles, String>) + Send>,
        ) -> Result<(), String> {
            self.dispatches.fetch_add(1, Ordering::SeqCst);
            task(self.handles.clone());
            Ok(())
        }
    }

    /// Refuses every dispatch, as a window that is already gone does.
    struct ClosedHost;

    // SAFETY: the fake never runs the task, so no native handle is used at all.
    unsafe impl WindowHost for ClosedHost {
        fn dispatch(
            &self,
            _task: Box<dyn FnOnce(Result<NativeHandles, String>) + Send>,
        ) -> Result<(), String> {
            Err("the window is closed".to_string())
        }
    }

    #[test]
    fn the_handles_come_from_the_clients_dispatch() {
        let host = Arc::new(FakeHost {
            handles: Ok(NativeHandles { view: 7, hwnd: 42 }),
            dispatches: AtomicUsize::new(0),
        });
        let handle = host.clone() as Arc<dyn WindowHost>;
        let handles = dispatch_handles(&handle).expect("the window answers");
        assert_eq!(handles.hwnd, 42);
        assert_eq!(handles.view, 7);
        assert_eq!(host.dispatches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_closed_or_unavailable_window_is_reported() {
        let unavailable = FakeHost::shared(Err("the window is gone".to_string()));
        assert!(dispatch_handles(&unavailable).is_err());
        let closed: Arc<dyn WindowHost> = Arc::new(ClosedHost);
        assert!(dispatch_handles(&closed).is_err());
    }

    /// The prompt itself is not started, so the test never asks for a PIN.
    #[cfg(target_os = "windows")]
    #[test]
    fn verification_without_a_window_fails_before_prompting() {
        let host = FakeHost::shared(Ok(NativeHandles { view: 0, hwnd: 0 }));
        let verification = NativeVerification::new(host);
        let error = verification
            .verify("Unlock tTerm")
            .expect_err("a missing window must fail");
        assert!(
            error.contains("main window"),
            "the failure must name the window: {error}"
        );
    }
}
