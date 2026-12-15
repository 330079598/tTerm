//! Working as root, following the terminal and resizing the table's columns, from
//! `useSftpSudoMode.ts`, `useReloadOnSudoSwitch.ts` and
//! `useSftpTerminalFollow.ts`.
//!
//! Switching identity lists the folder on screen again, because the new
//! identity may see another listing. A switch the server refuses goes back to
//! the user and keeps the error in view, so the drawer never stays as root on
//! a host that would not have it. Following the terminal moves the drawer to
//! each directory the shell reports, remembering the one it tried last so a
//! repeated report does not list the same folder twice.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;

use super::super::loader::{SftpDirectoryLoader, SftpListRequest};
use super::{SftpDrawerController, Shared, apply_outcome};

/// Which directory load a switch between the user and root runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SwitchLoad {
    /// The drawer switched to root: a failure turns sudo back off.
    ToRoot,
    /// The drawer switched back to its user: a folder only root could read
    /// gives way to the drawer's own first folder.
    ToUser,
}

impl SftpDrawerController {
    /// Switches the drawer between working as the user and as root.
    ///
    /// Either way the folder on screen is listed again, so the table shows
    /// what the new identity sees. A switch to root that fails turns sudo
    /// back off with the server's message still in view, and a switch back to
    /// the user that fails, on a folder only root could read, falls back to
    /// the drawer's first folder. Returns whether a request was started.
    pub fn toggle_sudo_mode(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((enable, path)) = self.with_state_mut(tab_id, |state| {
            state.sudo_mode = !state.sudo_mode;
            (state.sudo_mode, state.current_path.clone())
        }) else {
            return false;
        };
        let kind = if enable {
            SwitchLoad::ToRoot
        } else {
            SwitchLoad::ToUser
        };
        let started = self.start_switch(tab_id, connection, Some(path), kind);
        (self.wake)();
        started
    }

    /// Switches the drawer to root and opens the folder that last failed, or
    /// the one on screen when no request failed.
    ///
    /// This is the action beside a refused listing: the folder is opened
    /// again, as root, instead of the user having to find it as one. Returns
    /// whether a request was started.
    pub fn open_as_root(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some(path) = self.with_state_mut(tab_id, |state| {
            state.sudo_mode = true;
            state
                .failed_path
                .clone()
                .unwrap_or_else(|| state.current_path.clone())
        }) else {
            return false;
        };
        let started = self.start_switch(tab_id, connection, Some(path), SwitchLoad::ToRoot);
        (self.wake)();
        started
    }

    /// Starts or stops following the directory the terminal's shell reports.
    ///
    /// Turning following on opens the terminal's directory right away when
    /// one is known, and remembers it so the next report of the same folder
    /// does not list it again.
    pub fn toggle_follow_terminal(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        terminal_cwd: Option<String>,
    ) {
        let Some(following) = self.with_state_mut(tab_id, |state| {
            state.follows_terminal = !state.follows_terminal;
            if state.follows_terminal {
                state.last_followed_cwd.clone_from(&terminal_cwd);
            }
            state.follows_terminal
        }) else {
            return;
        };
        if following && let Some(path) = terminal_cwd {
            self.start_load(tab_id, connection, Some(path), None);
        }
        (self.wake)();
    }

    /// Moves the drawer to the terminal's directory once the shell reports a
    /// new one, while following is on.
    ///
    /// Nothing is followed while the drawer is closed, has no listing, is
    /// loading, or already shows the reported folder. Returns whether a
    /// request was started.
    pub fn sync_terminal_cwd(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        terminal_cwd: Option<&str>,
    ) -> bool {
        let Some(cwd) = terminal_cwd else {
            return false;
        };
        let target = self
            .with_state_mut(tab_id, |state| {
                if !state.open
                    || state.loading
                    || state.history.index < 0
                    || !state.follows_terminal
                {
                    return None;
                }
                if state.last_followed_cwd.as_deref() == Some(cwd) || state.current_path == cwd {
                    return None;
                }
                state.last_followed_cwd = Some(cwd.to_owned());
                Some(cwd.to_owned())
            })
            .flatten();
        let Some(path) = target else {
            return false;
        };
        self.start_load(tab_id, connection, Some(path), None)
    }

    /// Drags the divider after the column at `index`, moving weight between
    /// it and its right neighbour.
    pub fn resize_column_pair(&self, tab_id: &str, index: usize, delta_weight: f32) {
        let (resized, widths) = {
            let mut shared = self.shared();
            let Some(state) = shared.tabs.get_mut(tab_id) else {
                return;
            };
            let before = state.column_widths.weights();
            state.column_widths.resize_pair(index, delta_weight);
            let resized = state.column_widths.weights() != before;
            let widths = state.column_widths;
            // A drawer opened later starts with the layout just sized.
            shared.column_widths = widths;
            (resized, widths)
        };
        if resized {
            (self.wake)();
            self.persist_column_widths(widths);
        }
    }

    /// Starts the load a switch between the user and root runs.
    fn start_switch(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        path: Option<String>,
        kind: SwitchLoad,
    ) -> bool {
        let generation = {
            let mut shared = self.shared();
            let Some(state) = shared.tabs.get_mut(tab_id) else {
                return false;
            };
            if !state.open {
                return false;
            }
            let generation = match kind {
                SwitchLoad::ToRoot => state.begin_sudo_load(path.clone()),
                SwitchLoad::ToUser => state.begin_load_at(None, path.clone()),
            };
            shared.next_generation = generation;
            generation
        };
        let connection = self.connection_for(tab_id, &connection);
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            run_switch(&loader, &shared, &tab, connection, generation, path, kind).await;
            (wake)();
        });
        true
    }
}

/// Lists the folder a switch asks for and applies its answer.
///
/// A switch back to the user that fails falls back to the drawer's first
/// folder, which is where the WebView opens when a folder only root could
/// read is no longer visible.
async fn run_switch(
    loader: &SftpDirectoryLoader,
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    connection: PtyConnectionOptions,
    generation: u64,
    path: Option<String>,
    kind: SwitchLoad,
) {
    let request = SftpListRequest {
        tab_id: tab_id.to_owned(),
        connection: connection.clone(),
        path,
    };
    let outcome = (loader)(request).await;
    apply_outcome(shared, tab_id, generation, outcome);
    if kind != SwitchLoad::ToUser || !listing_failed(shared, tab_id) {
        return;
    }
    let Some(generation) = begin_fallback(shared, tab_id) else {
        return;
    };
    let request = SftpListRequest {
        tab_id: tab_id.to_owned(),
        connection,
        path: None,
    };
    let outcome = (loader)(request).await;
    apply_outcome(shared, tab_id, generation, outcome);
}

/// Whether the newest request of `tab_id` failed.
fn listing_failed(shared: &Arc<Mutex<Shared>>, tab_id: &str) -> bool {
    let shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    shared
        .tabs
        .get(tab_id)
        .is_some_and(|state| !state.loading && state.error.is_some())
}

/// Starts the load of the drawer's first folder that a failed switch back to
/// the user falls back to.
fn begin_fallback(shared: &Arc<Mutex<Shared>>, tab_id: &str) -> Option<u64> {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let generation = shared.tabs.get_mut(tab_id)?.begin_load_at(None, None);
    shared.next_generation = generation;
    Some(generation)
}
