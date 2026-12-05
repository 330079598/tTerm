//! The one input path a tab offers to composers, broadcasts and the drawer.
//!
//! Every caller encodes its payload in `injection` and hands it to
//! [`TabBinding::inject_input`], so typing, a composed command, a command
//! library insert and the SFTP drawer's `cd` cannot take different routes to
//! the same PTY. The methods live beside [`TabBinding`] rather than in
//! `binding.rs` to keep that file from growing with the input interface.

use tokio::sync::broadcast;

use super::TabBinding;
use crate::terminal_demo::injection::{
    ComposerPromptEvent, InjectionPayload, InjectionScope, InputInterceptor,
};

impl TabBinding {
    /// Encodes `payload` and sends it to this tab's current generation.
    ///
    /// `InjectionScope::Interactive` input may be taken over by an installed
    /// live-broadcast interceptor; `InjectionScope::LocalOnly` input always
    /// stays with this session. Returns an error when the session is gone.
    pub fn inject_input(
        &self,
        payload: InjectionPayload<'_>,
        scope: InjectionScope,
    ) -> Result<(), String> {
        let session = self
            .session()
            .ok_or_else(|| "The terminal session is no longer running".to_string())?;
        session.inject(payload, scope)
    }

    /// Installs the interceptor that may deliver interactive input itself.
    ///
    /// Live broadcast installs one so it can write the source and every
    /// target in lockstep. Returns an error when the session is gone, so a
    /// caller never believes a closed tab is broadcasting.
    pub fn set_input_interceptor(&self, interceptor: InputInterceptor) -> Result<(), String> {
        let session = self
            .session()
            .ok_or_else(|| "The terminal session is no longer running".to_string())?;
        session.set_input_interceptor(interceptor);
        Ok(())
    }

    /// Removes the interceptor, so the session writes its own input again.
    pub fn clear_input_interceptor(&self) -> Result<(), String> {
        let session = self
            .session()
            .ok_or_else(|| "The terminal session is no longer running".to_string())?;
        session.clear_input_interceptor();
        Ok(())
    }

    /// Whether the program in this tab asked for bracketed paste.
    ///
    /// A tab whose session is gone reports `false`, which encodes a
    /// multiline command the way a shell without the mode reads it.
    pub fn bracketed_paste_mode(&self) -> bool {
        self.session()
            .is_some_and(|session| session.bracketed_paste_mode())
    }

    /// Subscribes to prompt and command-start marks for the command composer.
    ///
    /// The subscription never takes the reports the agent-resume controller
    /// reads; both see every mark. Returns `None` when the session is gone.
    pub fn subscribe_composer_prompts(&self) -> Option<broadcast::Receiver<ComposerPromptEvent>> {
        self.session()
            .map(|session| session.reports().subscribe_prompts())
    }

    /// Whether the shell has reported at least one prompt mark.
    ///
    /// A composer that runs a script line by line needs the marks to know
    /// when the previous line finished; a shell without shell integration
    /// never reports one.
    pub fn has_command_marks(&self) -> bool {
        self.session()
            .is_some_and(|session| session.reports().has_command_marks())
    }
}
