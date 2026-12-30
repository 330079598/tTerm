//! Session-log search behavior and recording helpers for `FakeBackend`.

use tterm_core::session_log::search::{SessionLogMatch, SessionLogSearchOutcome};

use super::super::{CancelToken, ConnectionInfo};
use super::{FakeBackend, lock};
use crate::tools::session_logs::{SearchSessionLogsRequest, SearchSessionLogsResult};

/// Configurable session-log search state for the fake backend.
#[derive(Default)]
pub(super) struct SessionLogFakeState {
    matches: Vec<SessionLogMatch>,
    searched_sessions: usize,
    truncated: bool,
    error: Option<String>,
    requests: Vec<SearchSessionLogsRequest>,
}

impl FakeBackend {
    /// Sets the outcome returned by `search_session_logs`.
    pub fn set_session_log_search_outcome(&self, outcome: SessionLogSearchOutcome) {
        let mut state = lock(&self.inner.state);
        state.session_logs.matches = outcome.matches;
        state.session_logs.searched_sessions = outcome.searched_sessions;
        state.session_logs.truncated = outcome.truncated;
    }

    /// Makes `search_session_logs` fail with the given error.
    pub fn set_session_log_search_error(&self, error: Option<String>) {
        lock(&self.inner.state).session_logs.error = error;
    }

    /// The `search_session_logs` requests recorded so far.
    pub fn session_log_search_requests(&self) -> Vec<SearchSessionLogsRequest> {
        lock(&self.inner.state).session_logs.requests.clone()
    }

    pub(super) fn handle_search_session_logs(
        &self,
        request: SearchSessionLogsRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SearchSessionLogsResult, String> {
        crate::backend::fake::support::check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.session_logs.requests.push(request);
        if let Some(error) = &state.session_logs.error {
            return Err(error.clone());
        }
        Ok(SearchSessionLogsResult {
            matches: state.session_logs.matches.clone(),
            searched_sessions: state.session_logs.searched_sessions,
            truncated: state.session_logs.truncated,
        })
    }
}
