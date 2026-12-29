//! The card's icon and mark rules, and the spinner the SSH strip shows while a
//! connection opens.
//!
//! The resolution rules are exercised through [`icon_for`] with tabs built by
//! hand, so a local, an SSH and a WSL tab are covered without opening a
//! socket. The window cases then prove the rules reach the strip: the saved
//! tab and the attention store decide the icon, the mark follows
//! `TabAttentionDot.tsx`'s order, and a connecting strip spins.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::agents::custom::CustomAgent;
use tterm_core::config::AppConfig;
use tterm_core::config::tab_icons::TabIconConfig as SavedTabIconConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::mcp::McpEvent;
use tterm_core::events::session_log::TerminalLogStatus;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_core::workspace::tab_attention::{
    AgentActivity as StoreAgentActivity, AgentStatus, TabAttentionLevel,
};
use tterm_core::workspace::tab_icons::{TabIconConfig, TabIconStyle};

use super::icon_for;
use crate::app::test_support::quiet_child;
use crate::app::window::connections::connection_header::SPINNER_ID;
use crate::app::window::session::reconnect_tests::{
    dispatch, mark_ssh, progress, selector, ssh_options, with_workspace,
};

/// The default settings, with no shell choice saved.
fn config() -> TabIconConfig {
    TabIconConfig::default()
}

/// A tab of one kind running `shell`, when it runs one.
fn tab(tab_type: TabType, shell: Option<&str>) -> Tab {
    let mut tab = Tab::new("tab", "Tab", tab_type);
    tab.set_shell_name(shell.map(str::to_string));
    tab
}

/// A chosen icon and color.
fn style(icon: &str, color: &str) -> TabIconStyle {
    TabIconStyle {
        icon: Some(icon.to_string()),
        color: Some(color.to_string()),
    }
}

/// A status naming `ids` as the sessions being logged.
fn recorded(ids: &[&str]) -> TerminalLogStatus {
    TerminalLogStatus {
        enabled: false,
        directory: String::new(),
        active_sessions: ids.len(),
        recording_tab_ids: ids.iter().map(|id| (*id).to_string()).collect(),
        total_size_bytes: 0,
        last_error: None,
    }
}

/// The resolved icon id, or `None` while nothing shows.
fn icon_id(tab: &Tab, config: &TabIconConfig, agent: Option<&str>) -> Option<String> {
    icon_for(tab, config, agent, &BTreeMap::new()).map(|(icon, _)| icon.icon)
}

/// The custom agent map for an icon case with no user-defined agents.
fn no_custom_agents() -> BTreeMap<String, CustomAgent> {
    BTreeMap::new()
}

#[test]
fn a_local_tab_shows_its_shells_icon() {
    let bash = tab(TabType::Terminal, Some("bash"));
    let (icon, local_badge) =
        icon_for(&bash, &config(), None, &no_custom_agents()).expect("a shell icon");
    assert_eq!(icon.icon, "logo:bash");
    assert_eq!(icon.color, "#4eaa25");
    assert!(!local_badge);

    // The shell key is trimmed and lowercased, so a found name still matches.
    let named = tab(TabType::Terminal, Some(" Zsh "));
    assert_eq!(
        icon_id(&named, &config(), None).as_deref(),
        Some("logo:zsh")
    );
}

#[test]
fn a_saved_shell_choice_wins_over_the_built_in_look() {
    let mut config = config();
    config
        .shells
        .insert("bash".to_string(), style("database", "#e5534b"));
    let bash = tab(TabType::Terminal, Some("bash"));
    let (icon, _) = icon_for(&bash, &config, None, &no_custom_agents()).expect("a chosen icon");
    assert_eq!(icon.icon, "database");
    assert_eq!(icon.color, "#e5534b");
}

#[test]
fn an_ssh_tab_shows_its_hosts_distribution_or_the_server_glyph() {
    let mut ssh = tab(TabType::Ssh, None);
    assert_eq!(icon_id(&ssh, &config(), None).as_deref(), Some("server"));

    ssh.set_distro_id(Some("ubuntu".to_string()));
    let (icon, local_badge) =
        icon_for(&ssh, &config(), None, &no_custom_agents()).expect("a host icon");
    assert_eq!(icon.icon, "distro:ubuntu");
    assert!(!local_badge, "a remote host carries no local badge");
}

#[test]
fn a_chosen_icon_and_color_override_the_inherited_ones() {
    let mut local = tab(TabType::Terminal, Some("bash"));
    assert_eq!(
        icon_id(&local, &config(), None).as_deref(),
        Some("logo:bash")
    );

    local.set_icon_style(Some(style("rocket", "#ff0000")));
    let (icon, _) =
        icon_for(&local, &config(), None, &no_custom_agents()).expect("the chosen icon");
    assert_eq!(icon.icon, "rocket");
    assert_eq!(icon.color, "#ff0000");
}

#[test]
fn a_running_agent_logo_takes_over_the_inherited_icon() {
    let local = tab(TabType::Terminal, Some("bash"));
    let (icon, _) =
        icon_for(&local, &config(), Some("claude"), &no_custom_agents()).expect("the agent logo");
    assert_eq!(icon.icon, "agent:claude");
    assert_eq!(icon.color, "#d97757");

    // The setting that turns agent logos off keeps the shell's icon.
    let mut without_agents = config();
    without_agents.agents = false;
    assert_eq!(
        icon_id(&local, &without_agents, Some("claude")).as_deref(),
        Some("logo:bash")
    );

    // A chosen icon still outranks the agent's logo.
    let mut chosen = tab(TabType::Terminal, Some("bash"));
    chosen.set_icon_style(Some(style("rocket", "")));
    assert_eq!(
        icon_id(&chosen, &config(), Some("claude")).as_deref(),
        Some("rocket")
    );
}

#[test]
fn a_wsl_tab_badges_its_distributions_logo_as_local() {
    let mut wsl = tab(TabType::Terminal, Some("wsl"));
    wsl.set_distro_id(Some("ubuntu".to_string()));
    let (icon, local_badge) =
        icon_for(&wsl, &config(), None, &no_custom_agents()).expect("a distro icon");
    assert_eq!(icon.icon, "distro:ubuntu");
    assert!(local_badge);
}

#[test]
fn turning_tab_icons_off_hides_every_icon() {
    let mut off = config();
    off.enabled = false;
    let local = tab(TabType::Terminal, Some("bash"));
    assert!(icon_for(&local, &off, None, &no_custom_agents()).is_none());
    let ssh = tab(TabType::Ssh, None);
    assert!(icon_for(&ssh, &off, None, &no_custom_agents()).is_none());
}

/// Renders a frame and answers whether `selector` was drawn.
fn drawn(visual: &mut gpui_kit::VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn a_recording_tab_carries_the_log_mark(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let mark = selector("tab-log-recording-1".to_string());
            assert!(
                !drawn(visual, mark),
                "a tab that is not logged carries no mark"
            );

            let status = recorded(&["gpui-1"]);
            visual.update(|_, cx| {
                root.update(cx, |workspace, _| {
                    assert!(workspace.ui.tab_log.apply(&status));
                });
            });
            assert!(
                drawn(visual, mark),
                "the mark follows the status the backend reported"
            );

            visual.update(|_, cx| {
                root.update(cx, |workspace, _| {
                    assert!(workspace.ui.tab_log.apply(&recorded(&[])));
                });
            });
            assert!(!drawn(visual, mark), "a log that stopped loses its mark");
        },
    );
}

#[gpui_kit::test]
fn a_card_draws_the_icons_the_tab_resolves(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            assert!(drawn(visual, "tab-card-icon-1"), "the local tab shows one");
            let local = visual.update(|_, cx| root.read(cx).resolved_tab_icon(1, &[1], cx));
            assert!(local.is_some(), "a local tab resolves a shell icon");

            // The store's running agent replaces the shell's icon.
            visual.update(|_, cx| {
                let store = root.read(cx).factory.sessions.attention();
                store
                    .borrow_mut()
                    .set_tab_running_agent("gpui-1", Some("claude"));
            });
            let agent = visual.update(|_, cx| root.read(cx).resolved_tab_icon(1, &[1], cx));
            assert_eq!(
                agent.map(|(icon, _)| icon.icon).as_deref(),
                Some("agent:claude")
            );

            // A chosen icon outranks the agent's logo, as in the WebView.
            visual.update(|_, cx| {
                root.update(cx, |workspace, _| {
                    workspace
                        .tabs
                        .get_mut(1)
                        .expect("the tab")
                        .saved
                        .set_icon_style(Some(style("rocket", "#ff0000")));
                });
            });
            let chosen = visual.update(|_, cx| root.read(cx).resolved_tab_icon(1, &[1], cx));
            assert_eq!(chosen.map(|(icon, _)| icon.icon).as_deref(), Some("rocket"));
        },
    );
}

#[gpui_kit::test]
fn turning_tab_icons_off_keeps_the_card_iconless(cx: &mut TestAppContext) {
    let config = AppConfig {
        tab_icons: SavedTabIconConfig {
            enabled: false,
            ..SavedTabIconConfig::default()
        },
        ..AppConfig::default()
    };
    with_workspace(cx, quiet_child(), config, |root, visual, _services| {
        assert!(!drawn(visual, "tab-card-icon-1"));
        let icon = visual.update(|_, cx| root.read(cx).resolved_tab_icon(1, &[1], cx));
        assert!(icon.is_none());
    });
}

#[gpui_kit::test]
fn the_agent_badge_outranks_the_news_dot(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let dot = selector("tab-attention-dot-gpui-1".to_string());
            let badge = selector("tab-agent-badge-1".to_string());
            visual.update(|_, cx| {
                let store = root.read(cx).factory.sessions.attention();
                store
                    .borrow_mut()
                    .mark_tab_attention("gpui-1", TabAttentionLevel::Bell);
            });
            assert!(drawn(visual, dot), "the bell leaves its dot");
            assert!(!drawn(visual, badge));

            visual.update(|_, cx| {
                let store = root.read(cx).factory.sessions.attention();
                store.borrow_mut().set_tab_agent_status(
                    "gpui-1",
                    Some(AgentStatus {
                        agent: "claude".to_string(),
                        activity: StoreAgentActivity::Waiting,
                    }),
                );
            });
            assert!(drawn(visual, badge), "the waiting agent takes the mark");
            assert!(!drawn(visual, dot), "the dot gives way to the badge");
        },
    );
}

#[gpui_kit::test]
fn the_password_prompt_outranks_the_agent_and_the_news_dot(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let dot = selector("tab-attention-dot-gpui-1".to_string());
            let agent = selector("tab-agent-badge-1".to_string());
            let key = selector("tab-password-prompt-badge-gpui-1".to_string());
            visual.update(|_, cx| {
                let store = root.read(cx).factory.sessions.attention();
                let mut store = store.borrow_mut();
                store.mark_tab_attention("gpui-1", TabAttentionLevel::Notification);
                store.set_tab_agent_status(
                    "gpui-1",
                    Some(AgentStatus {
                        agent: "codex".to_string(),
                        activity: StoreAgentActivity::Processing,
                    }),
                );
            });
            assert!(drawn(visual, agent), "the working agent shows first");
            assert!(!drawn(visual, dot));

            visual.update(|_, cx| {
                let binding = root
                    .read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.binding.clone())
                    .expect("the tab has a binding");
                binding.set_password_prompt(true);
            });
            assert!(drawn(visual, key), "the password prompt outranks all");
            assert!(!drawn(visual, agent), "the agent badge steps aside");
            assert!(!drawn(visual, dot));

            visual.update(|_, cx| {
                let binding = root
                    .read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.binding.clone())
                    .expect("the tab has a binding");
                binding.set_password_prompt(false);
                let store = root.read(cx).factory.sessions.attention();
                store.borrow_mut().set_tab_agent_status("gpui-1", None);
            });
            assert!(drawn(visual, dot), "the news dot returns last");
            assert!(!drawn(visual, key));
            assert!(!drawn(visual, agent));
        },
    );
}

#[gpui_kit::test]
fn the_connection_header_spins_while_the_connection_opens(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let spinner = selector(format!("{SPINNER_ID}-1"));
            assert!(
                drawn(visual, spinner),
                "a generation that is still connecting spins"
            );

            dispatch(
                visual,
                &root,
                &services,
                1,
                progress(SshConnectionProgressPayload::new("ready", "connected")),
            );
            assert!(
                !drawn(visual, spinner),
                "a connected strip returns to its dot"
            );

            dispatch(
                visual,
                &root,
                &services,
                1,
                progress(
                    SshConnectionProgressPayload::new("retrying", "Reconnecting")
                        .reason("connection reset")
                        .retry_attempt(2, 3.0)
                        .retry_max(5),
                ),
            );
            assert!(
                drawn(visual, spinner),
                "reconnecting draws the spinner again"
            );

            dispatch(
                visual,
                &root,
                &services,
                1,
                progress(SshConnectionProgressPayload::new("ready", "connected")),
            );
            assert!(
                !drawn(visual, spinner),
                "the re-established strip returns to its dot"
            );
        },
    );
}

#[gpui_kit::test]
fn a_successful_mcp_read_marks_the_tab_briefly(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |_root, visual, services| {
            let mark = selector("tab-mcp-read-mark-gpui-1".to_string());
            assert!(!drawn(visual, mark), "a tab starts without a read mark");

            services
                .shared
                .events
                .emit(AppEvent::Mcp(McpEvent::SessionRead {
                    tab_id: "gpui-1".to_string(),
                }))
                .expect("the window event loop accepts the read event");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !drawn(visual, mark) {
                visual.run_until_parked();
                assert!(Instant::now() < deadline, "the read mark did not appear");
                std::thread::sleep(Duration::from_millis(5));
            }

            visual.executor().advance_clock(Duration::from_millis(1500));
            visual.run_until_parked();
            services
                .shared
                .events
                .emit(AppEvent::Mcp(McpEvent::SessionRead {
                    tab_id: "gpui-1".to_string(),
                }))
                .expect("the window event loop accepts the repeated read");
            visual.run_until_parked();
            assert!(drawn(visual, mark), "the repeated read keeps the mark");

            visual.executor().advance_clock(Duration::from_millis(1000));
            visual.run_until_parked();
            assert!(
                drawn(visual, mark),
                "the repeated read restarted the two-second timer"
            );

            visual.executor().advance_clock(Duration::from_millis(1100));
            visual.run_until_parked();
            assert!(!drawn(visual, mark), "the read mark expires");
        },
    );
}
