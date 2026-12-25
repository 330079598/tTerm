//! Tab titles, from `src/lib/localTabTitle.ts`, `TabTitle.tsx` and
//! `TabTooltip.tsx`.
//!
//! A card shows the tab's own name, except that an automatically named local
//! tab shows the command its shell runs while it runs. The name itself follows
//! Tauri's rules: an automatically named local tab is called after the
//! directory its shell sits in (or after its shell until the directory
//! arrives), and two shells in different directories of the same name are set
//! apart (`web/src` and `api/src`). A title a program sets over OSC 0/2 never
//! reaches a card, because Tauri never wires it to the tab bar.
//!
//! The window applies the shell's reports to the saved tab here, so a saved
//! workspace carries the clean title rather than a transient command or a
//! program's own title.

use std::collections::{HashMap, HashSet};

use gpui_kit::{App, Context};
use tterm_core::events::AppEvent;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::local_tab_title::{
    command_title, distinct_local_titles, has_legacy_local_title, local_shell_title, tab_tooltip,
    with_local_cwd,
};
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_terminal::session_reports::SessionReport;

use crate::app::binding::TabBinding;
use crate::app::window::{Locale, Prototype, WindowTab};

/// The user's home directory, which an automatically named local tab shows as
/// `~`.
///
/// The core already resolves it for every platform the application runs on, so
/// the window does not need its own copy of those rules.
pub(in crate::app::window) fn home_directory() -> Option<String> {
    tterm_core::profiles::parser::paths::home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .filter(|path| !path.trim().is_empty())
}

/// Whether a launch starts with a name the user gave the tab.
///
/// An automatically named tab carries `autoTitle` and follows its shell; a tab
/// with a saved title and no mark was named by hand (or is an SSH tab named
/// after its connection).
pub(in crate::app::window) fn starts_named(tab: &Tab) -> bool {
    !tab.title.trim().is_empty() && tab.auto_title != Some(true)
}

/// Older versions numbered automatic tabs after their shell. A manual rename
/// cleared the duplicate base, so a matching name alone is insufficient.
fn has_shell_generated_title(tab: &Tab) -> bool {
    let Some(base) = tab
        .duplicate_base_title
        .as_deref()
        .filter(|base| !base.is_empty())
    else {
        return false;
    };
    if tab.shell_name.as_deref() != Some(base) {
        return false;
    }
    tab.title == base
        || tab
            .title
            .strip_prefix(base)
            .and_then(|suffix| suffix.strip_prefix('-'))
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// The saved tab a launch opens, named the way Tauri names it.
///
/// A local tab nobody named follows its shell: it takes the directory it
/// starts in, or the shell's own name until the directory arrives. A restored
/// tab saved with one of the old default names is named again the same way,
/// because nobody chose that name; a fresh tab's title is the label the
/// launcher showed and no legacy name at all.
pub(in crate::app::window) fn named_local_tab(mut tab: Tab, restored: bool) -> Tab {
    if tab.tab_type != TabType::Terminal {
        return tab;
    }
    let legacy = restored
        && tab.auto_title != Some(true)
        && (has_legacy_local_title(&tab) || has_shell_generated_title(&tab));
    if !tab.title.trim().is_empty() && !legacy {
        return tab;
    }
    tab.set_title(String::new());
    tab.set_auto_title(Some(true));
    tab.set_duplicate_base_title(None);
    automatic_title(tab)
}

/// The saved tab a launch opens and whether its title is one the user gave.
///
/// The two answers belong together: naming the tab is what decides whether the
/// name was the user's or the shell's.
pub(in crate::app::window) fn named_launch_tab(saved: Tab, restored: bool) -> (Tab, bool) {
    let saved = named_local_tab(saved, restored);
    let named = starts_named(&saved);
    (saved, named)
}

/// The title an automatically named local tab starts with: the directory its
/// connection names, else its shell's name.
fn automatic_title(mut tab: Tab) -> Tab {
    let cwd = tab
        .connection
        .as_ref()
        .and_then(|connection| connection.cwd.clone())
        .filter(|cwd| !cwd.trim().is_empty());
    if let Some(cwd) = cwd {
        let home = home_directory();
        return with_local_cwd(&tab, &cwd, home.as_deref());
    }
    if let Some(title) = local_shell_title(tab.shell_name.as_deref(), tab.connection.as_ref()) {
        let title = title.trim();
        if !title.is_empty() {
            tab.set_title(title.to_string());
        }
    }
    tab
}

/// The localized kind of session a tab falls back to.
fn fallback_title(key: TranslationKey, locale: &Locale) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a tab title: {error}");
        key.as_str().to_owned()
    })
}

/// A tab's own title, without the command it may be running.
///
/// A name the user gave the tab wins. An automatically named local tab shows
/// its shell's name until the shell reports a directory, then that directory's
/// name. Any other tab keeps its saved name, and a tab with none falls back to
/// the localized kind of session.
pub(in crate::app::window) fn tab_title(
    tab: &Tab,
    custom_title: bool,
    fallback_key: TranslationKey,
    locale: &Locale,
) -> String {
    if custom_title {
        let named = tab.title.trim();
        if !named.is_empty() {
            return named.to_owned();
        }
    }
    let cwd_known = tab
        .connection
        .as_ref()
        .and_then(|connection| connection.cwd.as_deref())
        .is_some_and(|cwd| !cwd.trim().is_empty());
    if tab.tab_type == TabType::Terminal
        && !cwd_known
        && let Some(shell) = local_shell_title(tab.shell_name.as_deref(), tab.connection.as_ref())
        && !shell.trim().is_empty()
    {
        return shell.trim().to_owned();
    }
    let saved = tab.title.trim();
    if !saved.is_empty() {
        return saved.to_owned();
    }
    fallback_title(fallback_key, locale)
}

/// What an automatically named local tab shows while its shell runs a command.
///
/// This mirrors `local_tab_title::running_command_title`, which takes an
/// `IndexMap` the window crate has no dependency for; the rule is the same: the
/// command's title, followed by the tab's own title while another tab runs a
/// command of the same title, as several agents at once do (`claude · web`).
pub(in crate::app::window) fn running_title(
    tab: &Tab,
    commands: &HashMap<String, String>,
) -> Option<String> {
    if tab.tab_type != TabType::Terminal || tab.auto_title != Some(true) {
        return None;
    }
    let title = command_title(commands.get(&tab.id)?)?;
    let shared = commands.iter().any(|(tab_id, other)| {
        tab_id != &tab.id && command_title(other).as_deref() == Some(title.as_str())
    });
    Some(if shared {
        format!("{title} · {}", tab.title)
    } else {
        title
    })
}

/// All running commands participate in disambiguation, including those in named tabs.
///
/// A shell reports its command line (OSC 633 E) before the mark that starts the
/// command, and both must arrive before a card changes its title; a prompt or a
/// done mark ends it. The maps are keyed by the tab's saved id, the id the
/// saved tab carries.
#[derive(Default)]
pub(in crate::app::window) struct RunningCommands {
    /// The command line each tab's shell last reported.
    reported: HashMap<String, String>,
    /// Whether each tab's shell has begun a command since its last prompt.
    started: HashSet<String>,
    /// The command each tab shows while it runs.
    running: HashMap<String, String>,
}

impl RunningCommands {
    /// The command each tab runs, for [`running_title`].
    pub(in crate::app::window) fn commands(&self) -> &HashMap<String, String> {
        &self.running
    }

    /// Takes the command line a shell reports it runs. Returns whether a card's
    /// title changed.
    pub(in crate::app::window) fn set_command_line(&mut self, tab_id: &str, line: &str) -> bool {
        let line = line.trim();
        if line.is_empty() {
            return false;
        }
        self.reported.insert(tab_id.to_owned(), line.to_owned());
        // A shell that has not started the command yet names nothing yet.
        if !self.started.contains(tab_id) {
            return false;
        }
        self.show(tab_id, line)
    }

    /// Shows the reported command once its shell starts it.
    pub(in crate::app::window) fn start(&mut self, tab_id: &str) -> bool {
        self.started.insert(tab_id.to_owned());
        let Some(line) = self.reported.get(tab_id).cloned() else {
            return false;
        };
        self.show(tab_id, &line)
    }

    /// Ends the running command of a tab whose shell is back at its prompt, or
    /// whose command is done. Returns whether a card's title changed.
    pub(in crate::app::window) fn clear(&mut self, tab_id: &str) -> bool {
        self.started.remove(tab_id);
        self.reported.remove(tab_id);
        self.running.remove(tab_id).is_some()
    }

    /// Drops everything known about a tab that closed.
    pub(in crate::app::window) fn forget(&mut self, tab_id: &str) {
        self.clear(tab_id);
    }

    fn show(&mut self, tab_id: &str, line: &str) -> bool {
        if self.running.get(tab_id).map(String::as_str) == Some(line) {
            return false;
        }
        self.running.insert(tab_id.to_owned(), line.to_owned());
        true
    }
}

/// A card's hover tooltip: one line for a single pane, one line per pane for a
/// split card, as `TabTooltip.tsx` draws it.
pub(in crate::app::window) fn card_tooltip_lines<'a>(
    panes: impl IntoIterator<Item = &'a Tab>,
) -> String {
    panes
        .into_iter()
        .map(tab_tooltip)
        .collect::<Vec<_>>()
        .join("\n")
}

impl Prototype {
    /// The label a card shows: the running command of an automatically named
    /// local tab, else the tab's own title.
    pub(in crate::app::window) fn tab_label(&self, tab: &WindowTab, locale: &Locale) -> String {
        running_title(&tab.saved, self.running_commands.commands())
            .unwrap_or_else(|| tab.display_title(locale))
    }

    /// The hover tooltip a session card shows, while the setting turns it on.
    ///
    /// A split card names every pane on a line of its own, matching
    /// `TabTooltip.tsx`; anything else would hide one of the panes.
    pub(in crate::app::window) fn card_tooltip(
        &self,
        tab: usize,
        panes: &[usize],
        cx: &App,
    ) -> Option<String> {
        if !self.factory.config.read(cx).config().tab_hover_tooltip {
            return None;
        }
        let entries: Vec<&Tab> = if panes.len() > 1 {
            panes
                .iter()
                .filter_map(|pane| self.tabs.get(*pane))
                .map(WindowTab::saved)
                .collect()
        } else {
            self.tabs
                .get(tab)
                .map(WindowTab::saved)
                .into_iter()
                .collect()
        };
        (!entries.is_empty()).then(|| card_tooltip_lines(entries))
    }

    /// Applies a shell's directory report to a tab, then sets the automatic
    /// titles of every tab apart again.
    ///
    /// Returns whether anything changed. A non-local tab keeps its connection
    /// data: a remote directory belongs to the server, not to the saved tab.
    pub(in crate::app::window) fn apply_local_cwd(
        &mut self,
        tab: usize,
        cwd: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.tabs.get(tab) else {
            return false;
        };
        if entry.saved.tab_type != TabType::Terminal || cwd.trim().is_empty() {
            return false;
        }
        if saved_cwd(&entry.saved) == Some(cwd) {
            return false;
        }
        let updated = with_local_cwd(&entry.saved, cwd, self.home_directory.as_deref());
        if let Some(entry) = self.tabs.get_mut(tab) {
            entry.saved = updated;
        }
        self.refresh_local_titles(cx);
        self.mark_workspace_dirty(cx);
        true
    }

    /// Applies a session's directory report to the tab whose session reports
    /// it. The report names no generation, so the tab it belongs to is the one
    /// carrying its id.
    pub(in crate::app::window) fn apply_local_cwd_report(
        &mut self,
        tab_id: &str,
        cwd: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tab_index_for(tab_id) else {
            return false;
        };
        self.apply_local_cwd(tab, cwd, cx)
    }

    /// Applies a `pty-cwd` event for a tab, when it names the current
    /// generation.
    ///
    /// The watcher keeps polling after a restart, so an event from a generation
    /// that ended must not rename the new one.
    pub(in crate::app::window) fn apply_tab_cwd_event(
        &mut self,
        binding: &TabBinding,
        event: &AppEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let AppEvent::Terminal(TerminalEvent::Cwd { tab_id, payload }) = event else {
            return false;
        };
        if tab_id != binding.tab_id() {
            return false;
        }
        let current = binding
            .session()
            .is_some_and(|session| session.session_nonce() == payload.session_nonce);
        if !current {
            return false;
        }
        // Once a local shell has exited, its last directory is frozen so a
        // late watcher tick cannot overwrite it or shift the ended-shell bar
        // under the user's cursor.
        if binding.local_has_exited() {
            return false;
        }
        if self.apply_local_cwd_report(tab_id, &payload.cwd, cx) {
            cx.notify();
        }
        true
    }

    /// Sets apart the automatically named local tabs that sit in directories of
    /// the same name, and returns whether any title changed.
    pub(in crate::app::window) fn refresh_local_titles(&mut self, cx: &mut Context<Self>) -> bool {
        let current = self
            .tabs
            .ordered()
            .map(|(id, tab)| (id, tab.saved.clone()))
            .collect::<Vec<_>>();
        if current.is_empty() {
            return false;
        }
        let tabs = current
            .iter()
            .map(|(_, tab)| tab.clone())
            .collect::<Vec<_>>();
        let titled = distinct_local_titles(&tabs, self.home_directory.as_deref());
        let mut changed = false;
        for ((id, tab), next) in current.into_iter().zip(titled) {
            if next.title == tab.title {
                continue;
            }
            if let Some(entry) = self.tabs.get_mut(id) {
                entry.saved.set_title(next.title.clone());
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
        changed
    }

    /// Names an automatically titled local tab again from its directory, once
    /// the user dropped the name they gave it.
    pub(in crate::app::window) fn reset_local_tab_title(
        &mut self,
        tab: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.tabs.get(tab) else {
            return;
        };
        let named = automatic_title(entry.saved.clone());
        if let Some(entry) = self.tabs.get_mut(tab) {
            entry.saved = named;
        }
        self.refresh_local_titles(cx);
    }

    /// Forgets the command state of a tab that closed.
    pub(in crate::app::window) fn forget_tab_title_state(&mut self, saved_id: &str) {
        self.running_commands.forget(saved_id);
    }

    /// Applies the reports that name a tab: its shell's directory, the command
    /// it runs, and the prompt that ends it.
    ///
    /// Returns whether a card's title changed. A remote tab reports its
    /// directory too, but only a local tab is named after it.
    pub(in crate::app::window) fn apply_tab_title_report(
        &mut self,
        tab_id: &str,
        report: &SessionReport,
        cx: &mut Context<Self>,
    ) -> bool {
        match report {
            SessionReport::Cwd(cwd) => self.apply_local_cwd_report(tab_id, cwd, cx),
            SessionReport::CommandLine(_)
            | SessionReport::CommandStarted
            | SessionReport::CommandDone { .. }
            | SessionReport::Prompt => self.apply_running_command(tab_id, report),
            _ => false,
        }
    }

    /// Applies a command mark to the command its tab shows.
    fn apply_running_command(&mut self, tab_id: &str, report: &SessionReport) -> bool {
        let Some(tab) = self.tab_index_for(tab_id) else {
            return false;
        };
        let Some(entry) = self.tabs.get(tab) else {
            return false;
        };
        // A rename can happen midway through a command. Keep tracking it so
        // returning to automatic naming always uses the current command.
        let saved_id = entry.saved.id.as_str();
        match report {
            SessionReport::CommandLine(line) => {
                self.running_commands.set_command_line(saved_id, line)
            }
            SessionReport::CommandStarted => self.running_commands.start(saved_id),
            SessionReport::CommandDone { .. } | SessionReport::Prompt => {
                self.running_commands.clear(saved_id)
            }
            _ => false,
        }
    }
}

/// The directory a tab's connection last reported.
fn saved_cwd(tab: &Tab) -> Option<&str> {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.cwd.as_deref())
}

#[cfg(test)]
mod tests;
