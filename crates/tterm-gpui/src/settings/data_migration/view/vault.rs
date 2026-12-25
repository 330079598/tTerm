//! The locked-vault warning at the top of the WebDAV server card.
//!
//! The banner follows the React panel: the title and description appear while
//! saved passwords are locked, the unlock affordance only when this device can
//! unlock them, and the Settings > Security hint otherwise. The password field
//! and its buttons appear only for an explicit prompt.

use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};

use super::common::*;
use super::*;
use crate::settings::data_migration::vault::{VaultRetry, VaultUiState};
use crate::settings::data_migration::{
    VAULT_BANNER_ID, VAULT_CANCEL_BUTTON_ID, VAULT_ERROR_ID, VAULT_PASSWORD_INPUT_ID,
    VAULT_UNLOCK_BUTTON_ID,
};

/// How the WebDAV card presents the vault, derived without touching it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VaultBannerState {
    pub(super) visible: bool,
    pub(super) can_unlock: bool,
    pub(super) settings_hint: bool,
}

/// The banner a vault status and the remote list's locked flag produce.
///
/// A status that says unlocked hides the banner even if an older observation
/// retained a retry. A locked remote list still shows it, because the list
/// itself was the passive work that found the lock.
pub(super) fn banner_state(vault: &VaultUiState, remote_list_locked: bool) -> VaultBannerState {
    let visible = !vault.is_unlocked()
        && (vault.is_locked() || vault.retry_target().is_some() || remote_list_locked);
    let can_unlock = vault.can_unlock();
    VaultBannerState {
        visible,
        can_unlock,
        // Before a status arrives, the list's lock is the only evidence and
        // this page cannot promise an unlock either.
        settings_hint: visible && (vault.needs_settings_hint() || vault.status().is_none()),
    }
}

/// The retry the banner's own Unlock button runs after a successful unlock.
///
/// Only a list that reported the lock needs reloading; any other lock just
/// opens the vault.
pub(super) fn banner_unlock_retry(remote_list_locked: bool) -> Option<VaultRetry> {
    remote_list_locked.then_some(VaultRetry::ListRemoteBackups)
}

impl DataMigrationSetting {
    /// The warning banner inside the WebDAV server card, when it applies.
    pub(super) fn vault_banner(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = banner_state(&self.vault, self.remote_vault_locked);
        if !state.visible {
            return None;
        }
        let colors = self.theme.colors;
        let warning = hsla(colors.warning, 1.0);
        let title = self.text(cx, keys::DATA_MIGRATION_WEBDAV_LOCKED_TITLE);
        let description = if state.settings_hint {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_LOCKED_SETTINGS_HINT)
        } else {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_LOCKED_DESCRIPTION)
        };
        let mut banner = div()
            .id(VAULT_BANNER_ID)
            .debug_selector(|| VAULT_BANNER_ID.to_string())
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.warning, 0.4))
            .bg(hsla(colors.warning, 0.1))
            .role(Role::Alert)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(icon(TRIANGLE_ALERT, warning, 16.0))
                    .child(
                        div()
                            .flex()
                            .min_w(px(0.0))
                            .flex_1()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .font_weight(FontWeight(600.0))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(hsla(colors.foreground, 1.0))
                                    .child(description),
                            ),
                    ),
            );
        if self.vault.prompt_visible() {
            banner = self.unlock_form(banner, cx);
        } else if state.can_unlock {
            banner = banner.child(action_button(
                self.theme,
                VAULT_UNLOCK_BUTTON_ID,
                self.text(cx, keys::SECRET_STORAGE_UNLOCK),
                Variant::Outline,
                self.busy.is_some(),
                cx,
                |this, window, cx| {
                    let retry = banner_unlock_retry(this.remote_vault_locked);
                    this.request_unlock(retry, window, cx);
                },
            ));
        }
        Some(banner)
    }

    /// The inline master-password field and the prompt's two buttons.
    fn unlock_form(&mut self, banner: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(input) = self
            .inputs
            .as_ref()
            .map(|inputs| inputs.vault_password.clone())
        else {
            return banner;
        };
        let colors = self.theme.colors;
        let busy = self.vault.busy() || self.busy.is_some();
        let empty = input.read(cx).value().is_empty();
        let error = self.vault.error().map(|error| {
            div()
                .id(VAULT_ERROR_ID)
                .debug_selector(|| VAULT_ERROR_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(error.to_string())
        });
        banner
            .child(
                div()
                    .id(VAULT_PASSWORD_INPUT_ID)
                    .debug_selector(|| VAULT_PASSWORD_INPUT_ID.to_string())
                    .child(field(
                        self.theme,
                        self.text(cx, keys::SECRET_STORAGE_MASTER_PASSWORD),
                        text_input(self.theme, &input, busy),
                    )),
            )
            .children(error)
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(action_button(
                        self.theme,
                        VAULT_CANCEL_BUTTON_ID,
                        self.text(cx, keys::COMMON_CANCEL),
                        Variant::Outline,
                        self.vault.busy(),
                        cx,
                        |this, window, cx| this.cancel_unlock(window, cx),
                    ))
                    .child(action_button(
                        self.theme,
                        VAULT_UNLOCK_BUTTON_ID,
                        self.text(cx, keys::SECRET_STORAGE_UNLOCK),
                        Variant::Default,
                        busy || empty,
                        cx,
                        |this, window, cx| this.submit_unlock(window, cx),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::ssh::secret_store::types::SecretBackendStatus;

    fn status(
        storage_mode: &str,
        unlocked: bool,
        has_master_password: bool,
        migration_pending: bool,
    ) -> SecretBackendStatus {
        SecretBackendStatus {
            storage_mode: storage_mode.to_string(),
            keyring_available: storage_mode == "system",
            unlocked,
            has_master_password,
            persistence_available: unlocked && storage_mode != "memory",
            migration_pending,
            verification_method: "none".to_string(),
            message: None,
        }
    }

    fn state(status: SecretBackendStatus) -> VaultUiState {
        let mut state = VaultUiState::default();
        state.apply_status(status);
        state
    }

    #[test]
    fn an_unlocked_vault_shows_no_banner() {
        let vault = state(status("password", true, true, false));

        let banner = banner_state(&vault, false);
        assert!(!banner.visible);
        assert!(!banner.settings_hint);

        // Even a stale remote lock cannot shadow a status that says unlocked.
        assert!(!banner_state(&vault, true).visible);
    }

    #[test]
    fn a_locked_vault_that_can_unlock_offers_the_button() {
        let vault = state(status("password", false, true, false));

        let banner = banner_state(&vault, false);
        assert!(banner.visible);
        assert!(banner.can_unlock);
        assert!(!banner.settings_hint);
        assert!(
            !vault.prompt_visible(),
            "loading the status must not open the prompt"
        );
    }

    #[test]
    fn a_locked_vault_that_cannot_unlock_shows_the_settings_hint() {
        let vault = state(status("system", false, false, false));

        let banner = banner_state(&vault, false);
        assert!(banner.visible);
        assert!(!banner.can_unlock);
        assert!(banner.settings_hint);
    }

    #[test]
    fn memory_mode_has_no_banner_of_its_own() {
        let vault = state(status("memory", false, true, true));

        assert!(!banner_state(&vault, false).visible);
        assert!(
            banner_state(&vault, true).settings_hint,
            "a locked list still points at Settings when this page cannot unlock"
        );
    }

    #[test]
    fn a_pending_migration_can_unlock_here() {
        let vault = state(status("system", false, false, true));

        let banner = banner_state(&vault, false);
        assert!(banner.visible);
        assert!(banner.can_unlock);
        assert!(!banner.settings_hint);
    }

    #[test]
    fn only_a_locked_remote_list_is_reloaded_after_the_banner_unlock() {
        assert_eq!(
            banner_unlock_retry(true),
            Some(VaultRetry::ListRemoteBackups)
        );
        assert_eq!(banner_unlock_retry(false), None);
    }

    #[test]
    fn a_passive_observation_keeps_the_banner_without_a_prompt() {
        let mut vault = state(status("password", false, true, false));

        assert!(vault.observe_locked_error(vault_error(), Some(VaultRetry::Sync)));

        let banner = banner_state(&vault, false);
        assert!(banner.visible);
        assert!(banner.can_unlock);
        assert!(!banner.settings_hint);
        assert!(!vault.prompt_visible());
    }

    fn vault_error() -> &'static str {
        "Saved passwords are locked. Unlock them first."
    }
}
