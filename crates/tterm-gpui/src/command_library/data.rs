//! The command library's list logic and its SQLite-backed backend.
//!
//! The filters, the tag helpers and the selection fallback mirror
//! `src/components/CommandLibrary/commandLibraryUtils.ts` and
//! `src/lib/recentCommands.ts`. Everything here is synchronous: the library
//! works on the small local tables the saved commands live in, and the view
//! calls these helpers from the frame that shows its modal.

use tterm_core::command_library::models::{SaveCommandInput, SavedCommand};
use tterm_core::command_library::recent::RecentCommand;
use tterm_core::command_library::service;

use super::CommandLibraryBackend;
use super::CommandLibraryMode;

/// Splits a tags field on commas, the full-width comma or line breaks,
/// keeping the first spelling of every tag.
pub fn parse_command_tags(value: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in value.split([',', '，', '\n']).map(str::trim) {
        if tag.is_empty() {
            continue;
        }
        if tags
            .iter()
            .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            continue;
        }
        tags.push(tag.to_owned());
    }
    tags
}

/// `tags` with every tag in `value` appended unless its spelling is taken.
pub fn add_command_tags(tags: &[String], value: &str) -> Vec<String> {
    let mut next = tags.to_vec();
    for tag in parse_command_tags(value) {
        let normalized = tag.to_lowercase();
        if next
            .iter()
            .any(|existing| existing.to_lowercase() == normalized)
        {
            continue;
        }
        next.push(tag);
    }
    next
}

/// `tags` without the tag whose spelling matches `value`, ignoring case.
pub fn remove_command_tag(tags: &[String], value: &str) -> Vec<String> {
    let normalized = value.to_lowercase();
    tags.iter()
        .filter(|tag| tag.to_lowercase() != normalized)
        .cloned()
        .collect()
}

/// Every tag the saved commands carry, once, sorted the way the WebView sorts
/// them (case-insensitive, stable for equal spellings).
pub fn collect_command_tags(commands: &[SavedCommand]) -> Vec<String> {
    let mut tags = commands.iter().fold(Vec::new(), |current, command| {
        add_command_tags(&current, &command.tags.join("\n"))
    });
    tags.sort_by_key(|tag| tag.to_lowercase());
    tags
}

/// The saved commands matching `query` in `mode`.
///
/// The recent mode lists commands that were never saved, so it has none here;
/// [`filter_recent_commands`] handles that mode.
pub fn filter_saved_commands(
    commands: &[SavedCommand],
    query: &str,
    mode: CommandLibraryMode,
) -> Vec<SavedCommand> {
    if mode == CommandLibraryMode::Recent {
        return Vec::new();
    }
    let query = query.trim().to_lowercase();
    commands
        .iter()
        .filter(|command| {
            if mode == CommandLibraryMode::Favorites && !command.is_favorite {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            let mut haystack = [
                command.name.as_str(),
                command.command_text.as_str(),
                command.description.as_str(),
            ]
            .join("\n");
            haystack.push('\n');
            haystack.push_str(&command.tags.join("\n"));
            haystack.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// The recent commands matching `query` in their text or profile name.
pub fn filter_recent_commands(recent: &[RecentCommand], query: &str) -> Vec<RecentCommand> {
    let query = query.trim().to_lowercase();
    recent
        .iter()
        .filter(|command| {
            if query.is_empty() {
                return true;
            }
            let haystack = format!(
                "{}\n{}",
                command.command_text,
                command.profile_name.as_deref().unwrap_or_default()
            );
            haystack.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// The saved command the list highlights: the chosen one while it is still
/// visible, otherwise the first visible one.
pub fn resolve_selected_saved<'a>(
    visible: &'a [SavedCommand],
    selected: Option<&str>,
) -> Option<&'a SavedCommand> {
    let chosen = selected.and_then(|id| visible.iter().find(|command| command.id == id));
    chosen.or_else(|| visible.first())
}

/// The recent command the list highlights, with the same fallback.
pub fn resolve_selected_recent<'a>(
    visible: &'a [RecentCommand],
    selected: Option<&str>,
) -> Option<&'a RecentCommand> {
    let chosen = selected.and_then(|id| visible.iter().find(|command| command.id == id));
    chosen.or_else(|| visible.first())
}

/// The saved command a recent run already is, scoped to the same profile.
pub fn saved_command_for_recent<'a>(
    commands: &'a [SavedCommand],
    recent: &RecentCommand,
) -> Option<&'a SavedCommand> {
    commands.iter().find(|command| {
        command.command_text.trim() == recent.command_text.trim()
            && command.scope_id == recent.profile_id
    })
}

/// Sorts saved commands the way the WebView keeps them after a save: the
/// favorites first, then the most recently updated.
pub fn sort_saved_commands(commands: &mut [SavedCommand]) {
    commands.sort_by(|left, right| {
        right
            .is_favorite
            .cmp(&left.is_favorite)
            .then(right.updated_at.cmp(&left.updated_at))
    });
}

/// Replaces the command with the same id, or prepends a new one, then sorts.
pub fn apply_saved_command(commands: &mut Vec<SavedCommand>, saved: SavedCommand) {
    match commands.iter_mut().find(|command| command.id == saved.id) {
        Some(existing) => *existing = saved,
        None => commands.insert(0, saved),
    }
    sort_saved_commands(commands);
}

/// The library's production backend: the core service on a Tokio runtime.
///
/// `Handle::block_on` drives the future on the calling thread, so the backend
/// must not be used from inside a Tokio runtime. The app shell hands the
/// library a handle on the runtime the rest of the client already owns; the
/// queries read and write a few rows of the local SQLite database and complete
/// before the frame is laid out.
pub struct ServiceCommandLibraryBackend {
    runtime: tokio::runtime::Handle,
}

impl ServiceCommandLibraryBackend {
    /// Wraps `runtime`, which must outlive the backend.
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self { runtime }
    }
}

impl CommandLibraryBackend for ServiceCommandLibraryBackend {
    fn list_commands(&self) -> Result<Vec<SavedCommand>, String> {
        self.runtime.block_on(service::list_saved_commands())
    }

    fn list_tags(&self) -> Result<Vec<String>, String> {
        self.runtime.block_on(service::list_command_tags())
    }

    fn create_tag(&self, tag: &str) -> Result<String, String> {
        self.runtime
            .block_on(service::create_command_tag(tag.to_owned()))
    }

    fn rename_tag(&self, old_tag: &str, new_tag: &str) -> Result<Vec<String>, String> {
        self.runtime.block_on(service::rename_command_tag(
            old_tag.to_owned(),
            new_tag.to_owned(),
        ))
    }

    fn delete_tag(&self, tag: &str) -> Result<Vec<String>, String> {
        self.runtime
            .block_on(service::delete_command_tag(tag.to_owned()))
    }

    fn save_command(&self, input: SaveCommandInput) -> Result<SavedCommand, String> {
        self.runtime.block_on(service::save_saved_command(input))
    }

    fn delete_command(&self, id: &str) -> Result<bool, String> {
        self.runtime
            .block_on(service::delete_saved_command(id.to_owned()))
    }

    fn set_favorite(&self, id: &str, favorite: bool) -> Result<SavedCommand, String> {
        self.runtime
            .block_on(service::set_saved_command_favorite(id.to_owned(), favorite))
    }

    fn record_use(&self, id: &str) -> Result<(), String> {
        self.runtime
            .block_on(service::record_saved_command_use(id.to_owned()))
    }

    fn mcp_enabled_snippet_ids(&self) -> Result<Vec<String>, String> {
        self.runtime
            .block_on(service::list_mcp_enabled_snippet_ids())
    }

    fn set_mcp_enabled_snippet(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.runtime
            .block_on(service::set_mcp_enabled_snippet_id(id.to_owned(), enabled))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        add_command_tags, collect_command_tags, filter_recent_commands, filter_saved_commands,
        parse_command_tags, remove_command_tag, resolve_selected_recent, resolve_selected_saved,
        sort_saved_commands,
    };
    use crate::command_library::CommandLibraryMode;
    use tterm_core::command_library::models::SavedCommand;
    use tterm_core::command_library::recent::RecentCommand;

    fn command(id: &str, name: &str, text: &str) -> SavedCommand {
        SavedCommand {
            id: id.to_owned(),
            name: name.to_owned(),
            command_text: text.to_owned(),
            description: String::new(),
            scope_type: "global".to_owned(),
            scope_id: None,
            shell_type: "any".to_owned(),
            platform: "any".to_owned(),
            is_favorite: false,
            confirm_before_run: false,
            sort_order: 0,
            use_count: 0,
            last_used_at: None,
            created_at: 0,
            updated_at: 0,
            tags: Vec::new(),
            variables: Vec::new(),
        }
    }

    fn ids(commands: &[SavedCommand]) -> Vec<&str> {
        commands.iter().map(|command| command.id.as_str()).collect()
    }

    #[test]
    fn tags_split_on_commas_and_keep_their_first_spelling() {
        assert_eq!(
            parse_command_tags(" dev, prod\nstaging，DEV\n\n"),
            vec!["dev", "prod", "staging"]
        );
        assert_eq!(
            add_command_tags(&["dev".to_owned()], "Dev,QA"),
            vec!["dev", "QA"]
        );
        assert_eq!(
            remove_command_tag(&["dev".to_owned(), "QA".to_owned()], "DEV"),
            ["QA"]
        );
    }

    #[test]
    fn the_tag_catalog_is_the_union_sorted_without_regard_to_case() {
        let mut first = command("one", "Deploy", "kubectl apply");
        first.tags = vec!["Prod".to_owned(), "api".to_owned()];
        let mut second = command("two", "Logs", "tail");
        second.tags = vec!["prod".to_owned(), "Ops".to_owned()];

        assert_eq!(
            collect_command_tags(&[first, second]),
            vec!["api", "Ops", "Prod"]
        );
    }

    #[test]
    fn the_search_covers_name_text_description_and_tags() {
        let mut deploy = command("deploy", "Deploy API", "kubectl apply -f k8s.yaml");
        deploy.description = "rolls out the service".to_owned();
        deploy.tags = vec!["production".to_owned()];
        let logs = command("logs", "Tail logs", "kubectl logs -f api");
        let commands = vec![deploy, logs];

        for query in ["deploy", "kubectl apply", "rolls out", "production"] {
            assert_eq!(
                ids(&filter_saved_commands(
                    &commands,
                    query,
                    CommandLibraryMode::All
                )),
                ["deploy"],
                "{query}"
            );
        }
        assert_eq!(
            ids(&filter_saved_commands(
                &commands,
                "KUBECTL",
                CommandLibraryMode::All
            )),
            ["deploy", "logs"]
        );
        assert_eq!(
            filter_saved_commands(&commands, "", CommandLibraryMode::Favorites),
            Vec::new()
        );
        assert!(filter_saved_commands(&commands, "", CommandLibraryMode::Recent).is_empty());
    }

    #[test]
    fn favorites_keep_only_the_starred_commands() {
        let mut starred = command("starred", "Deploy", "kubectl apply");
        starred.is_favorite = true;
        let commands = vec![starred, command("plain", "Logs", "tail")];

        assert_eq!(
            ids(&filter_saved_commands(
                &commands,
                "",
                CommandLibraryMode::Favorites
            )),
            ["starred"]
        );
    }

    #[test]
    fn recent_commands_match_their_text_or_profile_name() {
        let recent = vec![
            RecentCommand {
                id: "one".to_owned(),
                command_text: "git status".to_owned(),
                profile_id: Some("p1".to_owned()),
                profile_name: Some("Office".to_owned()),
                last_used_at: 2,
                use_count: 2,
            },
            RecentCommand {
                id: "two".to_owned(),
                command_text: "uptime".to_owned(),
                profile_id: None,
                profile_name: None,
                last_used_at: 1,
                use_count: 1,
            },
        ];
        assert_eq!(
            filter_recent_commands(&recent, "office")
                .iter()
                .map(|command| command.id.as_str())
                .collect::<Vec<_>>(),
            ["one"]
        );
        assert_eq!(filter_recent_commands(&recent, "up").len(), 1);
        assert_eq!(filter_recent_commands(&recent, "").len(), 2);
    }

    #[test]
    fn the_selection_falls_back_to_the_first_visible_item() {
        let commands = vec![command("one", "One", "a"), command("two", "Two", "b")];
        assert_eq!(
            resolve_selected_saved(&commands, Some("two")).map(|command| command.id.as_str()),
            Some("two")
        );
        assert_eq!(
            resolve_selected_saved(&commands, Some("gone")).map(|command| command.id.as_str()),
            Some("one")
        );
        assert_eq!(
            resolve_selected_saved(&[], Some("gone")).map(|command| command.id.as_str()),
            None
        );

        let recent = vec![RecentCommand {
            id: "recent".to_owned(),
            command_text: "uptime".to_owned(),
            profile_id: None,
            profile_name: None,
            last_used_at: 0,
            use_count: 1,
        }];
        assert_eq!(
            resolve_selected_recent(&recent, None).map(|command| command.id.as_str()),
            Some("recent")
        );
    }

    #[test]
    fn sorting_puts_favorites_first_then_the_newest_edits() {
        let mut oldest = command("oldest", "Old", "a");
        oldest.updated_at = 1;
        let mut newest = command("newest", "New", "b");
        newest.updated_at = 3;
        let mut favorite = command("favorite", "Star", "c");
        favorite.updated_at = 2;
        favorite.is_favorite = true;
        let mut commands = vec![oldest, newest, favorite];

        sort_saved_commands(&mut commands);
        assert_eq!(ids(&commands), ["favorite", "newest", "oldest"]);
    }
}
