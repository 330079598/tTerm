//! The drawer's search, from `src/components/SftpDrawer/sftpSearch.ts`,
//! `useSftpView.ts` and `useSftpRecursiveSearch.ts`.
//!
//! One search field does two jobs. While the user types, its query filters
//! the folder on screen, and the core compiles that query into the matcher.
//! With the subfolder option on, Enter sends the query to the server, which
//! walks the folders under the current one and streams matches back. Both
//! are pure state here, so a filter, and a search that starts, reports and
//! answers, can be tested without a server.

use serde::Deserialize;

use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::search::SearchSummary;
use tterm_core::sftp::search::SearchEvent;
use tterm_core::sftp::view::matcher::{
    MATCH_ALL, SftpSearchMatcher, SftpSearchOptions, create_sftp_search_matcher,
};

/// Why a finished search could not be read: the backend's answer did not
/// have the shape this window expects.
const UNREADABLE_SUMMARY: &str = "The finished search answered in a shape this window cannot read.";

/// Where `path` sits under `root`: its folder relative to it, empty at the
/// top. A path outside `root` keeps all of itself.
pub fn location_under(root: &str, path: &str) -> String {
    let prefix = if root == "/" {
        "/".to_owned()
    } else {
        format!("{root}/")
    };
    let relative = path.strip_prefix(prefix.as_str()).unwrap_or(path);
    match relative.rfind('/') {
        Some(slash) => relative[..slash].to_owned(),
        None => String::new(),
    }
}

/// How the server found the matches a search reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchMethod {
    /// The host's own `find` walked the folders.
    Find,
    /// The folders were read one by one over SFTP.
    Sftp,
}

/// What a search of subfolders found.
///
/// The core's `SearchSummary` keeps its fields to itself, so this is the
/// same answer read through the JSON it serializes to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpSearchSummary {
    /// How the server found the matches.
    pub method: SearchMethod,
    /// How many matches it reported.
    pub found: usize,
    /// Whether it stopped at the limit on matches.
    pub truncated: bool,
    /// Whether the user stopped it.
    pub cancelled: bool,
    /// How many folders it could not read.
    pub skipped_folders: usize,
}

impl SftpSearchSummary {
    /// Reads the core's answer through the JSON it serializes to. `None`
    /// means the answer did not have the shape this state expects.
    pub fn from_core(summary: &SearchSummary) -> Option<Self> {
        serde_json::to_value(summary)
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
    }
}

/// Where a search of subfolders is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecursiveSearchStatus {
    /// The server is walking the folders.
    Searching,
    /// The server answered with its summary.
    Done,
    /// The server refused, or the answer never came.
    Failed,
}

/// One search of every folder under the current one.
#[derive(Debug, Clone, PartialEq)]
pub struct RecursiveSearchState {
    /// The id the search is cancelled and answered under.
    pub search_id: String,
    /// The folder the search started from.
    pub root_path: String,
    /// The query the user submitted, trimmed.
    pub query: String,
    /// Where the search is in its life.
    pub status: RecursiveSearchStatus,
    /// The matches found so far, in the order the server sent them.
    pub entries: Vec<SftpDirectoryEntry>,
    /// How many folders the SFTP walk has read.
    pub scanned_folders: usize,
    /// The answer the server finished with.
    pub summary: Option<SftpSearchSummary>,
    /// Why the search failed.
    pub error: Option<String>,
}

impl RecursiveSearchState {
    /// Whether the server is still walking the folders.
    pub fn is_running(&self) -> bool {
        self.status == RecursiveSearchStatus::Searching
    }
}

/// The header's search field and what it shows: the current folder filtered
/// as the user types, and the results of a search of the folders below it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SftpSearchState {
    /// Whether the header's search field is open.
    pub open: bool,
    /// The text in the field.
    pub query: String,
    /// How the query is read, and what Enter does with it.
    pub options: SftpSearchOptions,
    /// Why the query does not compile, when it does not.
    pub error: Option<String>,
    /// The search of subfolders that stands in for the listing.
    pub recursive: Option<RecursiveSearchState>,
    /// The number [`Self::begin_recursive`] counts its ids from.
    pub next_search_id: u64,
}

impl SftpSearchState {
    /// The query compiled into the filter the current folder gets.
    ///
    /// While the subfolder option is on, the field stands in for a search the
    /// server runs on Enter, so every entry passes and the user's typing
    /// hides nothing.
    pub fn matcher(&self) -> SftpSearchMatcher {
        if self.options.recursive || self.recursive.is_some() {
            return MATCH_ALL;
        }
        create_sftp_search_matcher(&self.query, self.options)
    }

    /// The rows the table shows: the matches a search of subfolders found,
    /// or the entries that pass the query's filter.
    pub fn filter_entries(&self, entries: &[SftpDirectoryEntry]) -> Vec<SftpDirectoryEntry> {
        if let Some(recursive) = &self.recursive {
            return recursive.entries.clone();
        }
        let matcher = self.matcher();
        entries
            .iter()
            .filter(|entry| matcher.matches(entry))
            .cloned()
            .collect()
    }

    /// Changes the query. A new query drops the results the old one found,
    /// since they answer a question the user no longer asks.
    pub fn set_query(&mut self, query: String) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.recursive = None;
        self.refresh_error();
    }

    /// Reads the query as a regular expression, or as plain text again.
    pub fn toggle_regex(&mut self) {
        self.options.regex = !self.options.regex;
        self.refresh_error();
    }

    /// Makes Enter search the folders below the current one, or filter the
    /// current folder again.
    pub fn toggle_recursive(&mut self) {
        self.options.recursive = !self.options.recursive;
    }

    /// Opens the header's search field, or closes it.
    pub fn toggle_open(&mut self) {
        self.open = !self.open;
    }

    /// Closes the search field and forgets the query and its results, as the
    /// field's own close button does.
    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.error = None;
        self.recursive = None;
    }

    /// Starts a search of every folder under `root_path`. `None` means the
    /// query is empty, so there is nothing to look for.
    pub fn begin_recursive(&mut self, root_path: String) -> Option<String> {
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            return None;
        }
        self.next_search_id += 1;
        let search_id = format!("sftp-search-{}", self.next_search_id);
        self.recursive = Some(RecursiveSearchState {
            search_id: search_id.clone(),
            root_path,
            query,
            status: RecursiveSearchStatus::Searching,
            entries: Vec::new(),
            scanned_folders: 0,
            summary: None,
            error: None,
        });
        Some(search_id)
    }

    /// Applies one update the server streamed. `false` means the update
    /// belongs to a search this state has replaced or dropped, so it was
    /// ignored.
    pub fn push_recursive_event(&mut self, search_id: &str, event: SearchEvent) -> bool {
        let Some(recursive) = self.shown_search(search_id) else {
            return false;
        };
        match event {
            SearchEvent::Matches { entries } => recursive.entries.extend(entries),
            SearchEvent::Progress { scanned_folders } => {
                recursive.scanned_folders = scanned_folders;
            }
        }
        true
    }

    /// Applies the answer a search ended with. `false` means the answer
    /// belongs to a search this state has replaced or dropped.
    pub fn finish_recursive(
        &mut self,
        search_id: &str,
        result: Result<SearchSummary, String>,
    ) -> bool {
        match result {
            Ok(summary) => match SftpSearchSummary::from_core(&summary) {
                Some(summary) => self.apply_recursive_summary(search_id, summary),
                None => self.apply_recursive_error(search_id, UNREADABLE_SUMMARY.to_owned()),
            },
            Err(error) => self.apply_recursive_error(search_id, error),
        }
    }

    /// Applies an answer already read into this state's own summary.
    pub fn apply_recursive_summary(&mut self, search_id: &str, summary: SftpSearchSummary) -> bool {
        let Some(recursive) = self.shown_search(search_id) else {
            return false;
        };
        recursive.status = RecursiveSearchStatus::Done;
        recursive.summary = Some(summary);
        recursive.error = None;
        true
    }

    /// Records why a search failed. `false` means the search it names has
    /// been replaced or dropped.
    pub fn apply_recursive_error(&mut self, search_id: &str, error: String) -> bool {
        let Some(recursive) = self.shown_search(search_id) else {
            return false;
        };
        recursive.status = RecursiveSearchStatus::Failed;
        recursive.error = Some(error);
        true
    }

    /// The search `search_id` names, while it is still the one this state
    /// shows.
    fn shown_search(&mut self, search_id: &str) -> Option<&mut RecursiveSearchState> {
        self.recursive
            .as_mut()
            .filter(|recursive| recursive.search_id == search_id)
    }

    /// Recompiles the query so the field can say why it does not parse.
    fn refresh_error(&mut self) {
        self.error = create_sftp_search_matcher(&self.query, self.options).error;
    }
}
