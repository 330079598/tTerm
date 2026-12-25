//! The icon metadata a tab takes from its connection and from its shell.
//!
//! The window tests open a real workspace with no SSH server: a saved tab
//! carries the connection and icon fields the assertions read, and nothing in
//! these paths needs a live session.

use gpui_kit::{Context, Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::distro::DistroId;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{
    LinuxDistributionInfo, RemoteOsPayload, SshConnectionProgressPayload, SshEvent,
};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};
use tterm_core::workspace::tab_icons::TabIconStyle;

use super::{reported_local_distro, shell_named};
use crate::app::command::{CommandSpec, TabLaunch};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

// --- Fixtures -------------------------------------------------------------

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

fn local_options(shell: &str, custom_path: Option<&str>) -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("terminal".to_string()),
        terminal_shell: Some(shell.to_string()),
        terminal_shell_custom_path: custom_path.map(str::to_string),
        ..PtyConnectionOptions::default()
    }
}

fn local_tab(id: &str) -> Tab {
    Tab::new(id, "Local", TabType::Terminal)
}

fn wsl_tab(id: &str) -> Tab {
    let mut tab = local_tab(id);
    tab.set_shell_name(Some("wsl".to_string()));
    tab
}

fn ssh_tab(id: &str, profile_id: Option<&str>) -> Tab {
    let mut tab = Tab::new(id, "Production", TabType::Ssh);
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(profile_id.map(str::to_string));
    connection.set_host(Some("example.com".to_string()));
    connection.set_username(Some("deploy".to_string()));
    tab.set_connection(Some(connection));
    tab
}

fn ubuntu() -> LinuxDistributionInfo {
    LinuxDistributionInfo {
        id: "ubuntu".to_string(),
        id_like: vec!["debian".to_string()],
        name: "Ubuntu".to_string(),
        pretty_name: "Ubuntu 24.04 LTS".to_string(),
        version_id: Some("24.04".to_string()),
    }
}

const UBUNTU_REPORT: &str = "tterm-os;ubuntu;debian;Ubuntu";

// --- Harness --------------------------------------------------------------

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

impl Harness<'_> {
    fn update<R>(&mut self, f: impl FnOnce(&mut Prototype, &mut Context<Prototype>) -> R) -> R {
        let root = self.root.clone();
        self.visual
            .update(|_, cx| root.update(cx, |workspace, cx| f(workspace, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype) -> R) -> R {
        let root = self.root.clone();
        self.visual.update(|_, cx| f(root.read(cx)))
    }

    /// Adds a card that runs no process, for a test that only needs its saved
    /// fields.
    fn add_tab(&mut self, saved: Tab) -> usize {
        self.update(|workspace, cx| {
            let previous = workspace.tabs.active_id();
            let launch = TabLaunch::unsupported(saved, "A test card with no session.".to_string());
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open_launch(id, launch, &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }

    fn tab(&mut self, id: usize) -> WindowTabSnapshot {
        self.read(|workspace| {
            let tab = workspace.tabs.get(id).expect("the tab exists");
            WindowTabSnapshot {
                shell_name: tab.saved.shell_name.clone(),
                distro_id: tab.saved.distro_id.clone(),
                icon_style: tab.saved.icon_style.clone(),
            }
        })
    }
}

/// The saved fields these tests assert on, read while the window is borrowed.
struct WindowTabSnapshot {
    shell_name: Option<String>,
    distro_id: Option<String>,
    icon_style: Option<TabIconStyle>,
}

// --- Shell name -----------------------------------------------------------

#[test]
fn a_local_tab_gains_the_name_of_the_shell_it_launches() {
    let saved = shell_named(
        local_tab("tab-1"),
        Some(&local_options("custom", Some("/opt/homebrew/bin/fish"))),
    );
    assert_eq!(saved.shell_name.as_deref(), Some("fish"));
}

#[test]
fn a_restored_tab_keeps_the_shell_it_already_saved() {
    let mut saved = local_tab("tab-1");
    saved.set_shell_name(Some("zsh".to_string()));
    let kept = shell_named(saved, Some(&local_options("custom", Some("/bin/fish"))));
    assert_eq!(kept.shell_name.as_deref(), Some("zsh"));

    let mut blank = local_tab("tab-2");
    blank.set_shell_name(Some("  ".to_string()));
    let named = shell_named(blank, Some(&local_options("custom", Some("/bin/fish"))));
    assert_eq!(named.shell_name.as_deref(), Some("fish"));
}

#[test]
fn a_remote_tab_or_a_failed_launch_takes_no_shell_name() {
    let remote = shell_named(
        ssh_tab("tab-1", Some("profile-1")),
        Some(&local_options("custom", Some("/bin/fish"))),
    );
    assert_eq!(remote.shell_name, None);

    let failed = shell_named(local_tab("tab-2"), None);
    assert_eq!(failed.shell_name, None);
}

#[gpui_kit::test]
fn opening_a_local_tab_starts_it_knowing_its_shell(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.update(|workspace, _| workspace.tabs.active_id());
    let name = harness.tab(active).shell_name;
    let expected = if cfg!(windows) { "cmd" } else { "sh" };
    assert_eq!(name.as_deref(), Some(expected));
}

// --- Host distribution ----------------------------------------------------

#[gpui_kit::test]
fn a_hosts_distribution_reaches_every_tab_of_its_connection(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.add_tab(ssh_tab("tab-2", Some("profile-1")));
    let second = harness.add_tab(ssh_tab("tab-3", Some("profile-1")));
    let other = harness.add_tab(ssh_tab("tab-4", Some("profile-2")));
    let local = harness.add_tab(local_tab("tab-5"));
    let services = harness.read(|workspace| workspace.factory.sessions.services());

    harness.update(|workspace, cx| {
        workspace.set_connection_distro(first, Some(&ubuntu()), &services, cx);
    });

    assert_eq!(harness.tab(first).distro_id.as_deref(), Some("ubuntu"));
    assert_eq!(harness.tab(second).distro_id.as_deref(), Some("ubuntu"));
    assert_eq!(harness.tab(other).distro_id, None);
    assert_eq!(harness.tab(local).distro_id, None);
}

#[gpui_kit::test]
fn a_distribution_report_from_a_local_tab_changes_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let local = harness.add_tab(local_tab("tab-2"));
    let services = harness.read(|workspace| workspace.factory.sessions.services());

    harness.update(|workspace, cx| {
        workspace.set_connection_distro(local, Some(&ubuntu()), &services, cx);
    });

    assert_eq!(harness.tab(local).distro_id, None);
}

#[gpui_kit::test]
fn a_host_distribution_event_is_applied_before_the_tab_lookup(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let services = harness.read(|workspace| workspace.factory.sessions.services());
    let os = AppEvent::Ssh(SshEvent::RemoteOs(RemoteOsPayload {
        tab_id: "gpui-404".to_string(),
        distribution: Some(ubuntu()),
    }));
    let progress = AppEvent::Ssh(SshEvent::ConnectionProgress {
        tab_id: "gpui-404".to_string(),
        payload: SshConnectionProgressPayload::new("ready", "ready"),
    });

    harness.update(|workspace, cx| {
        assert!(
            workspace.handle_tab_icon_event(&os, &services, cx),
            "a host's distribution is not tab-scoped, so the window takes it"
        );
        assert!(
            !workspace.handle_tab_icon_event(&progress, &services, cx),
            "the ordinary progress path is left to the tab dispatch"
        );
    });
}

// --- WSL distribution -----------------------------------------------------

#[test]
fn a_report_is_read_for_a_local_tab_and_ignored_for_a_remote_one() {
    assert_eq!(
        reported_local_distro(&wsl_tab("tab-1"), UBUNTU_REPORT),
        Some(DistroId::Ubuntu)
    );
    assert_eq!(
        reported_local_distro(&ssh_tab("tab-2", Some("profile-1")), UBUNTU_REPORT),
        None
    );
    assert_eq!(
        reported_local_distro(&wsl_tab("tab-3"), "not an os report"),
        None
    );
}

#[gpui_kit::test]
fn a_wsl_report_names_the_distribution_of_a_local_tab_only(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let wsl = harness.add_tab(wsl_tab("tab-2"));
    let remote = harness.add_tab(ssh_tab("tab-3", Some("profile-1")));

    harness.update(|workspace, cx| workspace.set_local_distro(wsl, DistroId::Ubuntu, cx));
    assert_eq!(harness.tab(wsl).distro_id.as_deref(), Some("ubuntu"));
    assert_eq!(harness.tab(remote).distro_id, None);

    harness.update(|workspace, cx| workspace.set_local_distro(remote, DistroId::Arch, cx));
    assert_eq!(
        harness.tab(remote).distro_id,
        None,
        "a remote tab reads its host's own channel"
    );
}

// --- Chosen icon ----------------------------------------------------------

fn arch_icon() -> TabIconStyle {
    TabIconStyle {
        icon: Some("distro:arch".to_string()),
        color: Some("#7aa2f7".to_string()),
    }
}

#[gpui_kit::test]
fn a_connection_icon_reaches_every_tab_of_its_profile(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.add_tab(ssh_tab("tab-2", Some("profile-1")));
    let second = harness.add_tab(ssh_tab("tab-3", Some("profile-1")));
    let other = harness.add_tab(ssh_tab("tab-4", Some("profile-2")));

    harness.update(|workspace, cx| {
        workspace.set_tab_icon_style(first, Some(arch_icon()), cx);
    });
    assert_eq!(harness.tab(first).icon_style, Some(arch_icon()));
    assert_eq!(harness.tab(second).icon_style, Some(arch_icon()));
    assert_eq!(harness.tab(other).icon_style, None);

    harness.update(|workspace, cx| workspace.set_tab_icon_style(second, None, cx));
    assert_eq!(harness.tab(first).icon_style, None);
    assert_eq!(harness.tab(second).icon_style, None);
}

#[gpui_kit::test]
fn a_local_or_quick_connect_tab_keeps_a_choice_to_itself(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let local = harness.add_tab(local_tab("tab-2"));
    let other_local = harness.add_tab(local_tab("tab-3"));
    let first_quick = harness.add_tab(ssh_tab("tab-4", None));
    let second_quick = harness.add_tab(ssh_tab("tab-5", None));

    harness.update(|workspace, cx| {
        workspace.set_tab_icon_style(local, Some(arch_icon()), cx);
        workspace.set_tab_icon_style(first_quick, Some(arch_icon()), cx);
    });
    assert_eq!(harness.tab(local).icon_style, Some(arch_icon()));
    assert_eq!(harness.tab(other_local).icon_style, None);
    assert_eq!(harness.tab(first_quick).icon_style, Some(arch_icon()));
    assert_eq!(harness.tab(second_quick).icon_style, None);
}

#[gpui_kit::test]
fn an_unknown_icon_or_color_is_dropped_instead_of_saved(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let tab = harness.add_tab(local_tab("tab-2"));

    harness.update(|workspace, cx| {
        workspace.set_tab_icon_style(
            tab,
            Some(TabIconStyle {
                icon: Some("not-an-icon".to_string()),
                color: Some("sky".to_string()),
            }),
            cx,
        );
    });
    assert_eq!(harness.tab(tab).icon_style, None);

    harness.update(|workspace, cx| {
        workspace.set_tab_icon_style(
            tab,
            Some(TabIconStyle {
                icon: Some("server".to_string()),
                color: Some("#7AA2F7".to_string()),
            }),
            cx,
        );
    });
    assert_eq!(
        harness.tab(tab).icon_style,
        Some(TabIconStyle {
            icon: Some("server".to_string()),
            color: Some("#7aa2f7".to_string()),
        })
    );
}
