//! ZMODEM's place in the window.
//!
//! The backend drives both directions: a receive starts and finishes on its
//! own, and an `rz`-style invite asks the user which local files to send
//! through [`ZmodemEvent::SendRequested`]. These handlers answer that request
//! with the platform's file picker, arm one manual transfer from the pane
//! menu and the keymap, and cancel a row the transfer panel reports.
//!
//! Everything here mirrors `useZmodemTransfers.ts`, `useTerminalContextMenu.ts` and
//! `useTerminalShortcuts.ts`; the protocol itself never reached the frontend in
//! either client.

#[cfg(test)]
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Context, PathPromptOptions};
use tterm_core::events::zmodem::{TransferEvent, ZmodemEvent};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_ui::components::toast::ToastVariant;

use crate::app::window::Prototype;

/// Which manual ZMODEM action the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum ZmodemManualDirection {
    /// The next `rz` invite should upload the files the user picks.
    Send,
    /// The next `sz` invite should download into the configured directory.
    Receive,
}

impl ZmodemManualDirection {
    /// The banner announcing that this direction is armed.
    fn armed_keys(self) -> (TranslationKey, TranslationKey) {
        match self {
            Self::Send => (
                keys::zmodem::MANUAL_SEND_ARMED_TITLE,
                keys::zmodem::MANUAL_SEND_ARMED_DESC,
            ),
            Self::Receive => (
                keys::zmodem::MANUAL_RECEIVE_ARMED_TITLE,
                keys::zmodem::MANUAL_RECEIVE_ARMED_DESC,
            ),
        }
    }
}

/// Starts one send, once the user has answered the file picker.
///
/// It is a seam rather than a direct service call so the window tests can
/// record the paths a picked or cancelled dialog produces without arming a
/// real ZMODEM peer.
pub(in crate::app::window) type StartSend = Rc<dyn Fn(&Arc<AppServices>, &str, u32, Vec<String>)>;

/// One send this window started, for the tests.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::window) struct StartSendCall {
    /// The session the send belongs to.
    pub(in crate::app::window) tab_id: String,
    /// The generation of that session.
    pub(in crate::app::window) session_nonce: u32,
    /// The local files the user picked, empty when they cancelled.
    pub(in crate::app::window) paths: Vec<String>,
}

/// The ZMODEM state that outlives one event.
///
/// The service calls need the shared services, which the window only has
/// while it is handling an event, so they are reached through this seam.
#[derive(Clone)]
pub(in crate::app::window) struct ZmodemController {
    /// Starts the upload a send request asked for.
    start_send: StartSend,
    /// Every send this window started, in order.
    #[cfg(test)]
    starts: Rc<RefCell<Vec<StartSendCall>>>,
}

#[cfg(not(test))]
impl Default for ZmodemController {
    fn default() -> Self {
        Self {
            start_send: Rc::new(start_send_on_worker),
        }
    }
}

#[cfg(test)]
impl Default for ZmodemController {
    fn default() -> Self {
        let starts = Rc::new(RefCell::new(Vec::new()));
        let recorded = Rc::clone(&starts);
        Self {
            start_send: Rc::new(move |_, tab_id, session_nonce, paths| {
                recorded.borrow_mut().push(StartSendCall {
                    tab_id: tab_id.to_owned(),
                    session_nonce,
                    paths,
                });
            }),
            starts,
        }
    }
}

impl ZmodemController {
    /// Starts one send through the installed seam.
    fn start(
        &self,
        services: &Arc<AppServices>,
        tab_id: &str,
        session_nonce: u32,
        paths: Vec<String>,
    ) {
        (self.start_send)(services, tab_id, session_nonce, paths);
    }

    /// Every send this window started, in order.
    #[cfg(test)]
    pub(in crate::app::window) fn starts(&self) -> Vec<StartSendCall> {
        self.starts.borrow().clone()
    }
}

/// Starts one send on the shared runtime, since the service takes the
/// session map's blocking read.
#[cfg(not(test))]
fn start_send_on_worker(
    services: &Arc<AppServices>,
    tab_id: &str,
    session_nonce: u32,
    paths: Vec<String>,
) {
    let services = Arc::clone(services);
    let runtime = services.shared.runtime.clone();
    let tab_id = tab_id.to_owned();
    drop(runtime.spawn_blocking(move || {
        if let Err(error) = services.zmodem_start_send(&tab_id, session_nonce, paths) {
            eprintln!("tterm-gpui: failed to start a ZMODEM send: {error}");
        }
    }));
}

impl Prototype {
    /// Folds one ZMODEM event into the window and reports that it was taken.
    ///
    /// A send request opens the file picker; every other event only updates
    /// the transfer panel, which keeps the rows of this tab's transfer.
    pub(in crate::app::window) fn handle_zmodem_event(
        &mut self,
        event: &ZmodemEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            ZmodemEvent::SendRequested { tab_id } => self.pick_zmodem_files(tab_id, cx),
            ZmodemEvent::Transfer { tab_id, event } => {
                self.ui.transfer_manager.update(cx, |view, cx| {
                    view.handle_zmodem_event(tab_id, event, cx);
                });
                cx.notify();
            }
        }
        true
    }

    /// Folds one serial file-transfer update into the same panel ZMODEM uses.
    ///
    /// A serial tab's XMODEM/WXMODEM transfer reports through the shared
    /// transfer contract, so it shows the same progress, cancel and retry
    /// state as an SSH tab's ZMODEM transfer.
    pub(in crate::app::window) fn handle_serial_transfer_event(
        &mut self,
        tab_id: &str,
        event: &TransferEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui.transfer_manager.update(cx, |view, cx| {
            view.handle_zmodem_event(tab_id, event, cx);
        });
        cx.notify();
        true
    }

    /// Asks the user which local files to send, then starts the send.
    ///
    /// A cancelled or failed dialog still starts the send with no paths: the
    /// peer's `rz` is waiting, and the empty list is what makes the send side
    /// answer `ZFIN` and hand the terminal back instead of leaving it in
    /// protocol mode. Without a live session there is nothing to answer, so
    /// the request is dropped the way the WebView's best-effort invoke drops
    /// its error.
    fn pick_zmodem_files(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some((session_tab_id, session_nonce)) = self.zmodem_session(tab_id) else {
            return;
        };
        let prompt = self.zmodem_text(cx, keys::zmodem::SEND_FILES_DIALOG_TITLE);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        let services = self.factory.sessions.services();
        let controller = self.zmodem.clone();
        cx.spawn(async move |_, _| {
            let chosen = match receiver.await {
                Ok(Ok(paths)) => paths,
                _ => None,
            };
            controller.start(
                &services,
                &session_tab_id,
                session_nonce,
                picked_paths(chosen),
            );
        })
        .detach();
    }

    /// Arms ZMODEM detection for the tab's next `rz`/`sz` invite.
    ///
    /// The service takes the session map's blocking read, so it runs on the
    /// background executor; the announcement comes back on the foreground
    /// task, where the toast stack lives.
    pub(in crate::app::window) fn arm_zmodem_manual_detect(
        &mut self,
        tab_id: usize,
        direction: ZmodemManualDirection,
        cx: &mut Context<Self>,
    ) {
        let Some((session_tab_id, session_nonce)) = self.zmodem_tab_session(tab_id) else {
            let title = self.zmodem_text(cx, keys::zmodem::MANUAL_ARM_FAILED_TITLE);
            let description = self.zmodem_text(cx, keys::zmodem::MANUAL_ARM_NO_SESSION_DESC);
            self.push_toast(ToastVariant::Destructive, title, Some(description), cx);
            return;
        };
        let services = self.factory.sessions.services();
        let arming = cx.background_executor().spawn(async move {
            services.zmodem_arm_manual_detect(&session_tab_id, session_nonce)
        });
        cx.spawn(async move |this, cx| {
            let outcome = arming.await;
            let _ = this.update(cx, |prototype, cx| {
                let (variant, title, description) = match outcome {
                    Ok(()) => {
                        let (title, description) = direction.armed_keys();
                        (
                            ToastVariant::Default,
                            prototype.zmodem_text(cx, title),
                            prototype.zmodem_text(cx, description),
                        )
                    }
                    Err(error) => (
                        ToastVariant::Destructive,
                        prototype.zmodem_text(cx, keys::zmodem::MANUAL_ARM_FAILED_TITLE),
                        error,
                    ),
                };
                prototype.push_toast(variant, title, Some(description), cx);
            });
        })
        .detach();
    }

    /// Cancels the ZMODEM transfer running on `session_tab_id`.
    ///
    /// The panel already marked its row cancelled; this only tells the peer,
    /// because the service takes the session map's blocking read.
    pub(in crate::app::window) fn cancel_zmodem_transfer(
        &mut self,
        session_tab_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(session_nonce) = self
            .factory
            .sessions
            .tab(session_tab_id)
            .and_then(|binding| binding.session())
            .map(|session| session.session_nonce())
        else {
            return;
        };
        let services = self.factory.sessions.services();
        let session_tab_id = session_tab_id.to_owned();
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = services.zmodem_cancel(&session_tab_id, session_nonce) {
                    eprintln!("tterm-gpui: failed to cancel a ZMODEM transfer: {error}");
                }
            })
            .detach();
    }

    /// The session a tab-scoped ZMODEM event names, when it is still live.
    fn zmodem_session(&self, tab_id: &str) -> Option<(String, u32)> {
        let binding = self.factory.sessions.tab(tab_id)?;
        if !binding.capabilities().zmodem {
            return None;
        }
        let session_nonce = binding.session()?.session_nonce();
        Some((binding.tab_id().to_owned(), session_nonce))
    }

    /// The session the window tab `tab_id` currently runs, when it has one.
    fn zmodem_tab_session(&self, tab_id: usize) -> Option<(String, u32)> {
        let binding = self.tabs.get(tab_id)?.binding.clone()?;
        if !binding.capabilities().zmodem {
            return None;
        }
        let session_nonce = binding.session()?.session_nonce();
        Some((binding.tab_id().to_owned(), session_nonce))
    }

    /// Translates one ZMODEM label in the window's current language.
    fn zmodem_text(&self, cx: &gpui_kit::App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a ZMODEM label: {error}");
            key.as_str().to_owned()
        })
    }
}

/// The local paths a picker answer carries, in the order the user picked.
fn picked_paths(paths: Option<Vec<PathBuf>>) -> Vec<String> {
    paths
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
mod tests;
