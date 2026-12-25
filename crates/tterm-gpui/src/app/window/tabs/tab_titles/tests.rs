//! The titles a card shows, the command an automatic tab runs, and the hover
//! tooltip, following `src/lib/localTabTitle.ts` and `TabTooltip.tsx`.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType, TerminalShellType};
use tterm_terminal::session_reports::SessionReport;

use super::*;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::{CommandSpec, Prototype, TabLaunch};

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn local_connection(cwd: Option<&str>) -> TabConnection {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Terminal));
    connection.set_cwd(cwd.map(str::to_string));
    connection
}

/// An automatically named local tab, as the launcher opens it.
fn automatic(id: &str, title: &str) -> Tab {
    let mut tab = Tab::new(id, title, TabType::Terminal);
    tab.set_auto_title(Some(true));
    tab.set_connection(Some(local_connection(None)));
    tab
}

fn ssh_tab(id: &str, title: &str, host: &str) -> Tab {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_host(Some(host.to_string()));
    let mut tab = Tab::new(id, title, TabType::Ssh);
    tab.set_connection(Some(connection));
    tab
}

fn english() -> Locale {
    Locale::new(Language::En)
}

#[test]
fn a_directory_names_an_automatic_local_tab() {
    let home = "/Users/stone";
    let tab = named_local_tab(automatic("1", ""), false);
    assert_eq!(tab.auto_title, Some(true), "a fresh local tab is automatic");

    let folder = with_local_cwd(&tab, "/Users/stone/Code/rust/tTerm", Some(home));
    assert_eq!(folder.title, "tTerm");
    assert_eq!(
        tab_title(&folder, false, keys::TAB_TERMINAL, &english()),
        "tTerm"
    );

    assert_eq!(with_local_cwd(&tab, "/Users/stone", Some(home)).title, "~");
    assert_eq!(with_local_cwd(&tab, "/", Some(home)).title, "/");
}

#[test]
fn a_shell_names_a_tab_until_its_directory_arrives() {
    let mut tab = automatic("1", "");
    tab.set_shell_name(Some("zsh".to_string()));
    let named = named_local_tab(tab, false);
    assert_eq!(named.title, "zsh");
    assert_eq!(
        tab_title(&named, false, keys::TAB_TERMINAL, &english()),
        "zsh"
    );

    // A WSL tab takes its distribution's name in place of `WSL`.
    let mut wsl = automatic("2", "");
    wsl.set_shell_name(Some("WSL".to_string()));
    let mut connection = local_connection(None);
    connection.set_terminal_shell(Some(TerminalShellType::Wsl));
    connection.set_terminal_shell_wsl_distro(Some("Ubuntu".to_string()));
    wsl.set_connection(Some(connection));
    assert_eq!(named_local_tab(wsl, false).title, "Ubuntu");
}

#[test]
fn two_shells_in_directories_of_the_same_name_are_set_apart() {
    let home = Some("/home/me");
    let web = with_local_cwd(&automatic("1", "web"), "/a/web/src", home);
    let api = with_local_cwd(&automatic("2", "api"), "/b/api/src", home);
    assert_eq!(web.title, "src");
    assert_eq!(api.title, "src");

    let titled = distinct_local_titles(&[web.clone(), api.clone()], home);
    assert_eq!(titled[0].title, "web/src");
    assert_eq!(titled[1].title, "api/src");

    // A path no other shell shares keeps its last part alone.
    let single = distinct_local_titles(std::slice::from_ref(&web), home);
    assert_eq!(single[0].title, "src");
}

#[test]
fn a_running_command_names_an_automatic_local_tab() {
    let web = automatic("1", "web");
    let api = automatic("2", "api");
    let mut running = RunningCommands::default();

    // A reported command line shows nothing until the shell starts it.
    assert!(!running.set_command_line("1", "cargo test"));
    assert!(running.commands().is_empty());
    assert!(running.start("1"));
    assert_eq!(
        running_title(&web, running.commands()).as_deref(),
        Some("cargo test")
    );

    // A command too long for a card shows only its program.
    assert!(running.set_command_line("1", "cargo build --release --all-targets"));
    assert_eq!(
        running_title(&web, running.commands()).as_deref(),
        Some("cargo")
    );

    // Two tabs running the same program are told apart by their own titles.
    assert!(running.set_command_line("1", "claude --resume --continue"));
    assert!(!running.set_command_line("2", "claude --resume --continue"));
    assert!(running.start("2"));
    assert_eq!(
        running_title(&web, running.commands()).as_deref(),
        Some("claude · web")
    );
    assert_eq!(
        running_title(&api, running.commands()).as_deref(),
        Some("claude · api")
    );

    // A prompt ends it, and nothing is shown for that tab any more.
    assert!(running.clear("1"));
    assert_eq!(running_title(&web, running.commands()), None);
    assert!(running.commands().contains_key("2"));
    running.forget("2");
    assert!(running.commands().is_empty());
}

#[test]
fn only_an_automatically_named_tab_shows_a_running_command() {
    let mut named = automatic("1", "web");
    named.set_auto_title(Some(false));
    let mut running = RunningCommands::default();
    running.set_command_line("1", "claude");
    running.start("1");
    assert_eq!(running_title(&named, running.commands()), None);

    let ssh = ssh_tab("2", "Production", "example.com");
    running.set_command_line("2", "claude");
    running.start("2");
    assert_eq!(running_title(&ssh, running.commands()), None);
}

#[test]
fn a_name_the_user_gave_a_tab_outranks_its_shell() {
    let mut named = automatic("1", "work");
    named.set_auto_title(Some(false));
    assert!(starts_named(&named));
    assert_eq!(
        tab_title(&named, true, keys::TAB_TERMINAL, &english()),
        "work"
    );

    // A restored tab named by hand keeps its name even as a shell name is
    // known, because nobody marked it automatic.
    let mut restored = Tab::new("2", "  Work  ", TabType::Terminal);
    restored.set_shell_name(Some("zsh".to_string()));
    assert!(starts_named(&restored));
    assert_eq!(
        tab_title(&restored, true, keys::TAB_TERMINAL, &english()),
        "Work"
    );

    // The old default names were nobody's choice, so they are named again.
    let legacy = Tab::new("3", "Terminal", TabType::Terminal);
    let legacy_again = legacy.clone();
    assert!(!starts_named(&named_local_tab(legacy, true)));
    assert!(
        starts_named(&named_local_tab(legacy_again, false)),
        "a fresh launcher label is not an old default name"
    );
}

#[test]
fn restored_numbered_shell_titles_follow_the_directory_again() {
    let mut saved = Tab::new("1", "zsh-2", TabType::Terminal);
    saved.set_connection(Some(local_connection(Some("/work/web"))));
    saved.set_shell_name(Some("zsh".into()));
    assert_eq!(named_local_tab(saved.clone(), true).title, "zsh-2");
    saved.set_duplicate_base_title(Some("zsh".into()));
    let restored = named_local_tab(saved.clone(), true);
    assert_eq!(restored.title, "web");
    assert_eq!(restored.auto_title, Some(true));
    assert_eq!(restored.duplicate_base_title, None);
    saved.set_title("zsh-dev".into());
    assert_eq!(named_local_tab(saved, true).title, "zsh-dev");
}

#[test]
fn a_tooltip_names_what_a_tab_reaches() {
    let mut local = named_local_tab(automatic("1", ""), false);
    local.set_shell_name(Some("zsh".to_string()));
    let local = with_local_cwd(&local, "/Users/stone/Code/rust/tTerm", Some("/Users/stone"));
    assert_eq!(
        card_tooltip_lines([&local]),
        "tTerm (/Users/stone/Code/rust/tTerm · zsh)"
    );

    let ssh = ssh_tab("2", "Production", "example.com");
    assert_eq!(card_tooltip_lines([&ssh]), "Production (example.com)");

    // A split card names every pane on a line of its own.
    let other = ssh_tab("3", "Staging", "staging.example.com");
    assert_eq!(
        card_tooltip_lines([&ssh, &other]),
        "Production (example.com)\nStaging (staging.example.com)"
    );
}

/// Opens a workspace over a real shell, with the event loop the tests drive.
fn open<'a>(
    runtime: &mut GpuiRuntime,
    cx: &'a mut TestAppContext,
) -> (Entity<Prototype>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let events: UnboundedReceiver<AppEvent> = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(runtime, events, shell(), AppConfig::default(), cx)
    });
    (root, visual)
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

/// Adds a card that runs no process, so no report can rename it later.
fn add_placeholder(
    workspace: &mut Prototype,
    saved: Tab,
    cx: &mut gpui_kit::Context<Prototype>,
) -> usize {
    let launch = TabLaunch::unsupported(saved, "A test card with no session.".into());
    workspace.tabs.push(|id| {
        workspace
            .factory
            .open_launch(id, launch, &workspace.ui.locale, cx)
    });
    let id = workspace.tabs.active_id();
    workspace.splits.open(id);
    id
}

#[gpui_kit::test]
fn adaptive_session_cards_fit_long_titles(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open(&mut runtime, cx);
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let tab = Tab::new(
                "named",
                "production-database-migration-workspace",
                TabType::Terminal,
            );
            assert_eq!(add_placeholder(workspace, tab, cx), 2);
        });
    });
    render(visual);
    let card = visual
        .debug_bounds("session-tab-2")
        .expect("long session tab");
    assert!(card.size.width.as_f32() > 220., "{card:?}");
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_program_title_never_names_a_card(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open(&mut runtime, cx);
    let mut cards = Vec::new();
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            // A name the user gave.
            let mut named = Tab::new("tab-named", "web", TabType::Terminal);
            named.set_auto_title(Some(false));
            named.set_connection(Some(local_connection(Some("/a/web"))));
            let named_id = add_placeholder(workspace, named, cx);
            // An automatic tab named after its directory.
            let followed = with_local_cwd(
                &automatic("tab-followed", ""),
                "/Users/stone/Code/rust/tTerm",
                Some("/Users/stone"),
            );
            let followed_id = add_placeholder(workspace, followed, cx);
            // An SSH tab named after its connection.
            let ssh_id = add_placeholder(
                workspace,
                ssh_tab("tab-remote", "Production", "example.com"),
                cx,
            );
            cards = vec![
                (named_id, "web", "vim"),
                (followed_id, "tTerm", "cargo test"),
                (ssh_id, "Production", "deploy@example"),
            ];
            for (id, _, program_title) in &cards {
                let tab = workspace.tabs.get_mut(*id).expect("the card stays");
                if let Ok(mut pending) = tab.title.lock() {
                    *pending = Some((*program_title).to_string());
                }
            }
        });
    });
    // Drawing the cards takes and drops each program's title.
    render(visual);
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let locale = workspace.ui.locale.read(cx);
            for (id, title, _) in &cards {
                let tab = workspace.tabs.get(*id).expect("the card stays");
                assert_eq!(tab.display_title(locale), *title);
                assert!(
                    tab.title.lock().is_ok_and(|pending| pending.is_none()),
                    "the program's own title is taken and never shown"
                );
            }
        });
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_local_tabs_card_follows_its_directory_and_sets_tabs_apart(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open(&mut runtime, cx);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            let shell = workspace.tabs.active_id();
            let web = add_placeholder(workspace, automatic("tab-web", "web"), cx);
            let api = add_placeholder(workspace, automatic("tab-api", "api"), cx);

            assert!(workspace.apply_local_cwd(web, "/a/web/src", cx));
            assert!(workspace.apply_local_cwd(api, "/b/api/src", cx));
            assert_eq!(workspace.tabs.get(web).expect("web").saved.title, "web/src");
            assert_eq!(workspace.tabs.get(api).expect("api").saved.title, "api/src");
            assert!(!workspace.apply_local_cwd(api, "/b/api/src", cx));

            // An automatic card shows the command its shell runs until the
            // prompt comes back.
            let binding = workspace
                .tabs
                .get(shell)
                .and_then(|tab| tab.binding.as_ref())
                .map(|binding| binding.tab_id().to_string())
                .expect("the first card runs a shell");
            let own = workspace
                .tabs
                .get(shell)
                .expect("the first card stays")
                .display_title(workspace.ui.locale.read(cx));
            workspace.notify_session_report(
                &binding,
                SessionReport::CommandLine("cargo test".to_string()),
                cx,
            );
            workspace.notify_session_report(&binding, SessionReport::CommandStarted, cx);
            assert_eq!(
                workspace.tab_label(
                    workspace.tabs.get(shell).expect("shell"),
                    workspace.ui.locale.read(cx)
                ),
                "cargo test"
            );
            workspace.notify_session_report(&binding, SessionReport::Prompt, cx);
            assert_eq!(
                workspace.tab_label(
                    workspace.tabs.get(shell).expect("shell"),
                    workspace.ui.locale.read(cx)
                ),
                own
            );

            // Closing the other shell leaves the first with its plain name.
            workspace.close_tab(api, window, cx);
            assert_eq!(workspace.tabs.get(web).expect("web").saved.title, "src");
        });
    });
    visual.update(|window, _| window.remove_window());
}
