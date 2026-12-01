use gpui_kit::{Context, Window};
use zeroize::Zeroizing;

use tterm_core::core::blocking::run_blocking;
use tterm_core::ssh::secret_store::verification::{VERIFICATION_REQUIRED, VerificationPurpose};
use tterm_platform::verification::CANCELED;

use super::super::{
    BusyAction, DataMigrationSetting, PendingVerification, VerificationMethod, VerificationRetry,
};

impl DataMigrationSetting {
    /// Starts verification when the shared secret store rejected `error`.
    ///
    /// System verification runs immediately. A master password opens the
    /// page's verification card and retries the same action after submission.
    pub(crate) fn handle_verification_error(
        &mut self,
        error: &str,
        retry: VerificationRetry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(method) = verification_method(error) else {
            return false;
        };
        match method {
            VerificationMethod::System => {
                self.verify_and_retry(VerificationPurpose::Sensitive, None, retry, window, cx);
            }
            VerificationMethod::MasterPassword => {
                if let Some(inputs) = &self.inputs {
                    inputs.verification_password.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                }
                self.pending_verification = Some(PendingVerification {
                    method,
                    purpose: VerificationPurpose::Sensitive,
                    retry,
                });
                self.error = None;
                self.notice = None;
                cx.notify();
            }
        }
        true
    }

    pub(crate) fn submit_verification(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(pending) = self.pending_verification.clone() else {
            return;
        };
        if pending.method != VerificationMethod::MasterPassword {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.verification_password.read(cx).value().to_string();
        if password.is_empty() {
            return;
        }
        self.verify_and_retry(pending.purpose, Some(password), pending.retry, window, cx);
    }

    pub(crate) fn cancel_verification(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(inputs) = &self.inputs {
            inputs
                .verification_password
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.pending_verification = None;
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn verify_and_retry(
        &mut self,
        purpose: VerificationPurpose,
        password: Option<String>,
        retry: VerificationRetry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(BusyAction::Verify);
        self.error = None;
        self.notice = None;
        cx.notify();
        let secrets = self.services.shared.secrets.clone();
        let verifier = self.services.shared.platform.verification.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            let password = password.map(Zeroizing::new);
            run_blocking(move || {
                secrets.verify_user(
                    verifier.as_ref(),
                    purpose,
                    password.as_deref().map(String::as_str),
                )
            })
            .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(()) => {
                            this.pending_verification = None;
                            if let Some(inputs) = &this.inputs {
                                inputs.verification_password.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                            }
                            this.retry_after_verification(retry, window, cx);
                        }
                        Err(error) if error == CANCELED => {
                            this.pending_verification = None;
                            this.error = None;
                            this.notice = None;
                            cx.notify();
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    fn retry_after_verification(
        &mut self,
        retry: VerificationRetry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match retry {
            VerificationRetry::Export(path) => self.export_backup(path, window, cx),
            VerificationRetry::Import => self.import_backup(window, cx),
            VerificationRetry::SaveWebDav => self.save_webdav(window, cx),
            VerificationRetry::UploadWebDav => self.upload_webdav(window, cx),
        }
    }
}

fn verification_method(error: &str) -> Option<VerificationMethod> {
    match error.strip_prefix(VERIFICATION_REQUIRED)? {
        "system" => Some(VerificationMethod::System),
        "masterPassword" => Some(VerificationMethod::MasterPassword),
        _ => None,
    }
}
