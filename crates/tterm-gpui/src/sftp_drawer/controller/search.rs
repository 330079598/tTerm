//! The drawer's search: the field that filters the folder on screen and the
//! search of every folder below it, from `useSftpView.ts` and
//! `useSftpRecursiveSearch.ts`.
//!
//! A query typed into the field filters the listing as it changes. The
//! subfolder option makes Enter send the query to the server, whose matches
//! stream back and stand in for the listing until the query is cleared or
//! another folder is opened.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::internal::api::search::SearchRequest;
use tterm_core::sftp::search::{SearchEvent, SearchResultSink};
use tterm_core::sftp::view::paths::parent_remote_path;

use super::super::operations::extra::{SftpCancelRemoteOperationRequest, SftpSearchEntriesRequest};
use super::super::state::SftpStatusNotice;
use super::{SftpDrawerController, SftpWake, Shared};

impl SftpDrawerController {
    /// Opens the header's search field, or closes it.
    ///
    /// Closing the field drops the query and the matches a search of
    /// subfolders found, so the table shows the folder on screen again.
    pub fn toggle_search_open(&self, tab_id: &str) {
        let changed = self
            .with_state_mut(tab_id, |state| {
                if state.search.open {
                    state.search.close();
                } else {
                    state.search.toggle_open();
                }
                state.recompute_visible();
            })
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Closes the search field and forgets its query and matches.
    pub fn close_search(&self, tab_id: &str) {
        let changed = self
            .with_state_mut(tab_id, |state| {
                state.search.close();
                state.recompute_visible();
            })
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Replaces the query and filters the folder on screen again.
    ///
    /// A new query drops the matches the previous one found, since they
    /// answer a question the user no longer asks.
    pub fn set_search_query(&self, tab_id: &str, query: String) {
        let changed = self
            .with_state_mut(tab_id, |state| {
                state.search.set_query(query);
                state.recompute_visible();
            })
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Reads the query as a regular expression, or as plain text again.
    pub fn toggle_search_regex(&self, tab_id: &str) {
        let changed = self
            .with_state_mut(tab_id, |state| {
                state.search.toggle_regex();
                state.recompute_visible();
            })
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Makes Enter search the folders below the current one, or filter the
    /// current folder again.
    pub fn toggle_search_recursive(&self, tab_id: &str) {
        let changed = self
            .with_state_mut(tab_id, |state| {
                state.search.toggle_recursive();
                state.recompute_visible();
            })
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Sends the query to the server, which walks the folders under the one
    /// on screen and streams its matches back.
    ///
    /// Returns whether a search was started; an empty query starts nothing.
    pub fn start_recursive_search(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some(started) = self
            .with_state_mut(tab_id, |state| {
                let root = state.current_path.clone();
                let search_id = state.search.begin_recursive(root.clone())?;
                let query = state.search.recursive.as_ref()?.query.clone();
                let regex = state.search.options.regex;
                let include_hidden = state.preferences.show_hidden;
                state.recompute_visible();
                Some((search_id, root, query, regex, include_hidden))
            })
            .flatten()
        else {
            return false;
        };
        let (search_id, root, query, regex, include_hidden) = started;
        let request = match search_request(&root, &query, regex, include_hidden) {
            Ok(request) => request,
            Err(error) => {
                self.with_state_mut(tab_id, |state| {
                    state
                        .search
                        .apply_recursive_error(&search_id, error.clone());
                    state.recompute_visible();
                });
                (self.wake)();
                return false;
            }
        };
        let connection = self.connection_for(tab_id, &connection);
        let search = self.operations_snapshot().extra.search_entries;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let id = search_id.clone();
        self.runtime.spawn(async move {
            let sink = Arc::new(DrawerSearchSink {
                shared: Arc::clone(&shared),
                tab_id: tab.clone(),
                search_id: id.clone(),
                wake: Arc::clone(&wake),
            });
            let outcome = (search)(SftpSearchEntriesRequest {
                tab_id: tab.clone(),
                connection,
                search_id: id.clone(),
                request,
                on_event: sink,
            })
            .await;
            let applied = {
                let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                match shared.tabs.get_mut(&tab) {
                    Some(state) => {
                        let applied = state.search.finish_recursive(&id, outcome);
                        if applied {
                            state.recompute_visible();
                        }
                        applied
                    }
                    None => false,
                }
            };
            if applied {
                (wake)();
            }
        });
        (self.wake)();
        true
    }

    /// Asks the service to stop the search of subfolders the drawer shows.
    ///
    /// Returns whether there was a search to stop.
    pub fn stop_recursive_search(&self, tab_id: &str) -> bool {
        let Some(search_id) = self
            .with_state(tab_id, |state| {
                state
                    .search
                    .recursive
                    .as_ref()
                    .map(|recursive| recursive.search_id.clone())
            })
            .flatten()
        else {
            return false;
        };
        let cancel = self.operations_snapshot().extra.cancel_remote_operation;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpCancelRemoteOperationRequest {
                operation_id: search_id,
            };
            if let Err(error) = (cancel)(request).await {
                let failed = {
                    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                    match shared.tabs.get_mut(&tab) {
                        Some(state) => {
                            state.error = Some(error.clone());
                            state.status_notice = Some(SftpStatusNotice::error(error));
                            true
                        }
                        None => false,
                    }
                };
                if failed {
                    (wake)();
                }
            }
        });
        true
    }

    /// Closes the search and opens the folder holding `entry_path`, with the
    /// entry highlighted once the listing arrives.
    ///
    /// Returns whether a request was started.
    pub fn reveal_entry(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entry_path: &str,
    ) -> bool {
        let prepared = self
            .with_state_mut(tab_id, |state| {
                state.search.close();
                state.reveal_on_next_listing(entry_path);
                state.recompute_visible();
            })
            .is_some();
        if !prepared {
            return false;
        }
        let parent = parent_remote_path(entry_path);
        let started = self.start_load(tab_id, connection, Some(parent), None);
        (self.wake)();
        started
    }
}

/// Reads the search a query asks for, in the shape the backend expects.
fn search_request(
    root: &str,
    query: &str,
    regex: bool,
    include_hidden: bool,
) -> Result<SearchRequest, String> {
    serde_json::from_value(serde_json::json!({
        "root": root,
        "query": query,
        "regex": regex,
        "includeHidden": include_hidden,
    }))
    .map_err(|error| format!("The search could not be sent: {error}"))
}

/// Sends a search's matches straight into the drawer that asked for them,
/// which repaints on every batch.
struct DrawerSearchSink {
    /// The state every drawer of the window shares.
    shared: Arc<Mutex<Shared>>,
    /// The tab whose drawer shows the matches.
    tab_id: String,
    /// The search the matches belong to.
    search_id: String,
    /// Notifies the view that a batch is ready to draw.
    wake: SftpWake,
}

impl SearchResultSink for DrawerSearchSink {
    fn send(&self, event: SearchEvent) -> Result<(), String> {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = shared.tabs.get_mut(&self.tab_id) else {
            return Ok(());
        };
        if !state.search.push_recursive_event(&self.search_id, event) {
            return Ok(());
        }
        state.recompute_visible();
        drop(shared);
        (self.wake)();
        Ok(())
    }
}
