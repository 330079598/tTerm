//! The tray icon (the menu bar on macOS) shown while closing the window can
//! leave tTerm running: it brings the window back, starts and stops tunnels,
//! and quits. It carries a red dot while system notifications wait unseen.

use crate::events::background::BackgroundEvent;
use crate::events::tunnel::TunnelState;
use crate::events::{AppEvent, EventSink};
use std::sync::Arc;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::state::PtyMap;
use crate::tunnel::manager::TunnelManager;

pub const TRAY_ID: &str = "main";
const MENU_SHOW: &str = "tray-show";
const MENU_QUIT: &str = "tray-quit";
const MENU_CHECK_UPDATES: &str = "tray-updates";
const MENU_TUNNELS_PAGE: &str = "tray-tunnels-page";
const MENU_TUNNEL_PREFIX: &str = "tray-tunnel:";
const MENU_MCP_DISCONNECT: &str = "tray-mcp-disconnect";

/// What the current tray menu shows, so an unchanged menu is not rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShownMenu {
    tunnels: Vec<MenuTunnel>,
    mcp_enabled: bool,
}

#[derive(Default)]
pub struct TrayState {
    pub language: Mutex<String>,
    /// What the current menu shows; it is rebuilt only when this changes.
    shown: Mutex<Option<ShownMenu>>,
    pub refresh_pending: AtomicBool,
    /// Whether the icon shows the dot for unseen notifications.
    pub attention: AtomicBool,
    /// Whether the MCP master switch is on, which adds the disconnect item.
    mcp_enabled: AtomicBool,
    /// An update check asked for from the tray that the UI has not taken yet.
    /// It is kept because a click before the UI listens would otherwise be lost.
    pub update_check_requested: AtomicBool,
}

impl TrayState {
    pub fn take_update_check(&self) -> bool {
        self.update_check_requested.swap(false, Ordering::SeqCst)
    }

    /// Updates whether the tray menu offers the MCP disconnect action.
    pub fn set_mcp_enabled(&self, enabled: bool) {
        self.mcp_enabled.store(enabled, Ordering::SeqCst);
    }

    /// Whether the MCP master switch is on for the tray menu.
    pub fn mcp_enabled(&self) -> bool {
        self.mcp_enabled.load(Ordering::SeqCst)
    }
}

/// A tunnel as one menu entry shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuTunnel {
    id: String,
    name: String,
    state: TunnelState,
}

#[derive(Clone, Copy)]
struct Labels {
    show: &'static str,
    check_updates: &'static str,
    quit: &'static str,
    tunnels: &'static str,
    no_tunnels: &'static str,
    open_tunnels: &'static str,
    connecting: &'static str,
    error: &'static str,
    needs_password: &'static str,
    mcp_disconnect: &'static str,
}

fn labels(language: &str) -> Labels {
    if language == "zh" {
        Labels {
            show: "显示 tTerm",
            check_updates: "检查更新…",
            quit: "退出",
            tunnels: "端口转发",
            no_tunnels: "没有端口转发规则",
            open_tunnels: "打开端口转发页面",
            connecting: "（连接中…）",
            error: "（出错）",
            needs_password: "（需要密码）",
            mcp_disconnect: "断开所有 AI 连接并关闭 MCP",
        }
    } else {
        Labels {
            show: "Show tTerm",
            check_updates: "Check for updates…",
            quit: "Quit",
            tunnels: "Port Forwarding",
            no_tunnels: "No tunnels",
            open_tunnels: "Open Port Forwarding",
            connecting: " (connecting…)",
            error: " (error)",
            needs_password: " (needs password)",
            mcp_disconnect: "Disconnect all AI clients and turn off MCP",
        }
    }
}

/// Dependencies used to rebuild tray policy without owning the tunnel manager.
#[derive(Clone)]
pub struct TrayContext {
    pub state: Arc<TrayState>,
    pub native: Arc<dyn tterm_platform::tray::Tray>,
    pub tunnels: std::sync::Weak<TunnelManager>,
}

/// Adds the tray icon, or rebuilds its menu in the saved language.
pub fn show(context: &TrayContext, language: &str) -> Result<(), String> {
    *context
        .state
        .language
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = language.to_string();
    let tunnels = context
        .tunnels
        .upgrade()
        .map(|manager| menu_tunnels(&manager))
        .unwrap_or_default();
    let mcp_enabled = context.state.mcp_enabled();
    *context
        .state
        .shown
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(ShownMenu {
        tunnels: tunnels.clone(),
        mcp_enabled,
    });
    context.native.present(tterm_platform::tray::TrayModel {
        entries: menu_model(labels(language), &tunnels, mcp_enabled),
    })
}

/// Coalesces refreshes and rebuilds the menu on the native owning thread.
pub fn refresh_tunnels(context: &TrayContext) {
    refresh_tunnels_with(&context.native, &context.state, &context.tunnels);
}

/// Rebuilds the tunnel menu through the platform tray capability.
pub(crate) fn refresh_tunnels_with(
    native: &Arc<dyn tterm_platform::tray::Tray>,
    state: &Arc<TrayState>,
    tunnels: &std::sync::Weak<TunnelManager>,
) {
    if !native.is_present() || state.refresh_pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let dispatch_native = native.clone();
    let dispatch_state = state.clone();
    let dispatch_tunnels = tunnels.clone();
    if native
        .dispatch(Box::new(move || {
            dispatch_state
                .refresh_pending
                .store(false, Ordering::SeqCst);
            let tunnels = dispatch_tunnels.upgrade();
            if let Err(error) =
                rebuild_if_changed(&dispatch_native, &dispatch_state, tunnels.as_deref())
            {
                eprintln!("Failed to update the tray menu: {error}");
            }
        }))
        .is_err()
    {
        state.refresh_pending.store(false, Ordering::SeqCst);
    }
}

fn rebuild_if_changed(
    native: &Arc<dyn tterm_platform::tray::Tray>,
    state: &Arc<TrayState>,
    tunnels: Option<&TunnelManager>,
) -> Result<(), String> {
    if !native.is_present() {
        return Ok(());
    }
    let tunnels = tunnels.map(menu_tunnels).unwrap_or_default();
    let mcp_enabled = state.mcp_enabled();
    let current = ShownMenu {
        tunnels: tunnels.clone(),
        mcp_enabled,
    };
    let mut shown = state.shown.lock().unwrap_or_else(|e| e.into_inner());
    if shown.as_ref() == Some(&current) {
        return Ok(());
    }
    let language = state
        .language
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    native.present(tterm_platform::tray::TrayModel {
        entries: menu_model(labels(&language), &tunnels, mcp_enabled),
    })?;
    *shown = Some(current);
    Ok(())
}

pub(crate) fn invalidate(context: &TrayContext) {
    *context
        .state
        .shown
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    refresh_tunnels(context);
}

fn menu_tunnels(manager: &TunnelManager) -> Vec<MenuTunnel> {
    crate::tunnel::storage::load_tunnels()
        .unwrap_or_else(|error| {
            eprintln!("Failed to list tunnels for the tray menu: {error}");
            Vec::new()
        })
        .into_iter()
        .map(|rule| MenuTunnel {
            state: manager.state_of(&rule.id),
            id: rule.id,
            name: rule.name,
        })
        .collect()
}

fn menu_model(
    labels: Labels,
    tunnels: &[MenuTunnel],
    mcp_enabled: bool,
) -> Vec<tterm_platform::tray::MenuEntry> {
    use tterm_platform::tray::MenuEntry;
    let item = |id: &str, label: &str| MenuEntry::Item {
        id: id.into(),
        label: label.into(),
        enabled: true,
        checked: None,
    };
    let mut tunnel_entries = Vec::new();
    if tunnels.is_empty() {
        tunnel_entries.push(MenuEntry::Item {
            id: String::new(),
            label: labels.no_tunnels.into(),
            enabled: false,
            checked: None,
        });
    }
    for tunnel in tunnels {
        tunnel_entries.push(MenuEntry::Item {
            id: format!("{MENU_TUNNEL_PREFIX}{}", tunnel.id),
            label: tunnel_label(labels, tunnel),
            enabled: true,
            checked: Some(tunnel.state.is_active()),
        });
    }
    tunnel_entries.extend([
        MenuEntry::Separator,
        item(MENU_TUNNELS_PAGE, labels.open_tunnels),
    ]);
    let mut entries = vec![
        item(MENU_SHOW, labels.show),
        MenuEntry::Separator,
        MenuEntry::Submenu {
            label: labels.tunnels.into(),
            entries: tunnel_entries,
        },
    ];
    if mcp_enabled {
        entries.push(MenuEntry::Separator);
        entries.push(item(MENU_MCP_DISCONNECT, labels.mcp_disconnect));
    }
    entries.extend([
        MenuEntry::Separator,
        item(MENU_CHECK_UPDATES, labels.check_updates),
        item(MENU_QUIT, labels.quit),
    ]);
    entries
}

fn tunnel_label(labels: Labels, tunnel: &MenuTunnel) -> String {
    // `&` marks a keyboard accelerator in Windows menus.
    let name = if cfg!(windows) {
        tunnel.name.replace('&', "&&")
    } else {
        tunnel.name.clone()
    };
    let suffix = match tunnel.state {
        TunnelState::Starting | TunnelState::Reconnecting => labels.connecting,
        TunnelState::Error => labels.error,
        TunnelState::NeedsCredentials => labels.needs_password,
        TunnelState::Running | TunnelState::Stopped => "",
    };
    format!("{name}{suffix}")
}

/// Applies a native menu action after the entry adapter resolves dependencies.
pub fn handle_action(
    context: super::BackgroundContext,
    tunnel: crate::tunnel::manager::TunnelContext,
    id: &str,
) {
    match id {
        MENU_SHOW => super::show_main_window(context.window.as_ref(), context.badge.as_ref()),
        MENU_QUIT => super::request_quit(&context),
        MENU_TUNNELS_PAGE => open_tunnels_page(
            context.window.as_ref(),
            context.badge.as_ref(),
            context.events.as_ref(),
        ),
        MENU_CHECK_UPDATES => check_updates(
            &context.tray.state,
            context.window.as_ref(),
            context.badge.as_ref(),
            context.events.as_ref(),
        ),
        MENU_MCP_DISCONNECT => {
            if let Err(error) = context
                .events
                .emit(AppEvent::Background(BackgroundEvent::McpDisconnectAll))
            {
                eprintln!("Failed to report the MCP disconnect action: {error}");
            }
        }
        id => {
            if let Some(id) = id.strip_prefix(MENU_TUNNEL_PREFIX) {
                let id = id.to_string();
                context.quit.runtime.clone().spawn(async move {
                    if context.tunnels.state_of(&id).is_active() {
                        context.tunnels.stop(&id).await;
                    } else if !crate::tunnel::manager::start_unattended(
                        &tunnel,
                        &context.tunnels,
                        &id,
                    )
                    .await
                    {
                        open_tunnels_page(
                            context.window.as_ref(),
                            context.badge.as_ref(),
                            context.events.as_ref(),
                        );
                    }
                    invalidate(&context.tray);
                });
            }
        }
    }
}

pub(crate) fn open_tunnels_page(
    window: &dyn tterm_platform::window::MainWindow,
    badge: &dyn tterm_platform::notifications::AppBadge,
    events: &dyn EventSink,
) {
    super::show_main_window(window, badge);
    let _ = events.emit(AppEvent::Background(BackgroundEvent::OpenTunnels));
}

pub(crate) fn check_updates(
    state: &TrayState,
    window: &dyn tterm_platform::window::MainWindow,
    badge: &dyn tterm_platform::notifications::AppBadge,
    events: &dyn EventSink,
) {
    super::show_main_window(window, badge);
    state.update_check_requested.store(true, Ordering::SeqCst);
    let _ = events.emit(AppEvent::Background(BackgroundEvent::CheckUpdates));
}

pub fn tooltip(ptys: &PtyMap, tunnels: &TunnelManager, state: &TrayState) -> String {
    let sessions = ptys.try_read().map(|sessions| sessions.len()).ok();
    let language = state
        .language
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    tooltip_text(&language, sessions, tunnels.active_count())
}

fn tooltip_text(language: &str, sessions: Option<usize>, tunnels: usize) -> String {
    let zh = language == "zh";
    let mut parts = vec!["tTerm".to_string()];
    if let Some(sessions) = sessions {
        parts.push(if zh {
            format!("{sessions} 个会话")
        } else if sessions == 1 {
            "1 session".to_string()
        } else {
            format!("{sessions} sessions")
        });
    }
    parts.push(if zh {
        format!("{tunnels} 个隧道运行中")
    } else if tunnels == 1 {
        "1 tunnel running".to_string()
    } else {
        format!("{tunnels} tunnels running")
    });
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel(name: &str, state: TunnelState) -> MenuTunnel {
        MenuTunnel {
            id: "t1".to_string(),
            name: name.to_string(),
            state,
        }
    }

    #[test]
    fn model_keeps_actions_and_tunnel_checked_state_across_rebuilds() {
        use tterm_platform::tray::MenuEntry;
        let model = menu_model(labels("en"), &[tunnel("db", TunnelState::Running)], false);
        assert!(matches!(&model[0], MenuEntry::Item { id, .. } if id == MENU_SHOW));
        assert!(matches!(&model[5], MenuEntry::Item { id, .. } if id == MENU_QUIT));
        let MenuEntry::Submenu { entries, .. } = &model[2] else {
            panic!("missing tunnel submenu");
        };
        assert!(
            matches!(&entries[0], MenuEntry::Item { id, checked: Some(true), .. } if id == "tray-tunnel:t1")
        );
        let stopped = menu_model(labels("zh"), &[tunnel("db", TunnelState::Stopped)], false);
        let MenuEntry::Submenu { entries, .. } = &stopped[2] else {
            panic!("missing tunnel submenu");
        };
        assert!(matches!(
            &entries[0],
            MenuEntry::Item {
                checked: Some(false),
                ..
            }
        ));
    }

    #[test]
    fn tunnel_labels_say_what_is_not_plainly_on_or_off() {
        let en = labels("en");
        assert_eq!(tunnel_label(en, &tunnel("db", TunnelState::Running)), "db");
        assert_eq!(tunnel_label(en, &tunnel("db", TunnelState::Stopped)), "db");
        assert_eq!(
            tunnel_label(en, &tunnel("db", TunnelState::Reconnecting)),
            "db (connecting…)"
        );
        assert_eq!(
            tunnel_label(labels("zh"), &tunnel("db", TunnelState::NeedsCredentials)),
            "db（需要密码）"
        );
    }

    #[test]
    fn ampersands_stay_literal_in_windows_menus() {
        let label = tunnel_label(labels("en"), &tunnel("a & b", TunnelState::Stopped));
        assert_eq!(label, if cfg!(windows) { "a && b" } else { "a & b" });
    }

    #[test]
    fn tooltip_counts_sessions_and_tunnels() {
        assert_eq!(
            tooltip_text("en", Some(1), 2),
            "tTerm · 1 session · 2 tunnels running"
        );
        assert_eq!(tooltip_text("en", None, 1), "tTerm · 1 tunnel running");
        assert_eq!(
            tooltip_text("zh", Some(3), 0),
            "tTerm · 3 个会话 · 0 个隧道运行中"
        );
    }

    #[derive(Default)]
    struct QueuedTray {
        tasks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
        models: Mutex<Vec<tterm_platform::tray::TrayModel>>,
    }

    impl tterm_platform::tray::Tray for QueuedTray {
        fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
            self.tasks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(task);
            Ok(())
        }

        fn present(&self, model: tterm_platform::tray::TrayModel) -> Result<(), String> {
            self.models
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(model);
            Ok(())
        }

        fn remove(&self) -> Result<(), String> {
            Ok(())
        }

        fn is_present(&self) -> bool {
            true
        }

        fn set_tooltip(&self, _: String) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn the_disconnect_item_appears_only_while_mcp_is_enabled_in_both_languages() {
        use tterm_platform::tray::MenuEntry;
        for (language, expected) in [
            ("en", "Disconnect all AI clients and turn off MCP"),
            ("zh", "断开所有 AI 连接并关闭 MCP"),
        ] {
            let off = menu_model(labels(language), &[], false);
            assert!(!off.iter().any(
                |entry| matches!(entry, MenuEntry::Item { id, .. } if id == MENU_MCP_DISCONNECT)
            ));
            let on = menu_model(labels(language), &[], true);
            assert!(on.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { id, label, .. }
                    if id == MENU_MCP_DISCONNECT && label == expected
            )));
        }
    }

    #[test]
    fn the_menu_cache_rebuilds_when_mcp_enabled_changes() {
        use tterm_platform::tray::MenuEntry;
        let native = Arc::new(QueuedTray::default());
        let tray: Arc<dyn tterm_platform::tray::Tray> = native.clone();
        let state = Arc::new(TrayState::default());
        let manager = Arc::new(TunnelManager::default());
        let tunnels = Arc::downgrade(&manager);
        let run_task = || {
            let task = native
                .tasks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop()
                .expect("a queued tray task");
            task();
        };
        let model_count = || {
            native
                .models
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len()
        };
        let latest_has_disconnect = || {
            let models = native.models.lock().unwrap_or_else(|e| e.into_inner());
            models.last().is_some_and(|model| {
                model.entries.iter().any(|entry| {
                        matches!(entry, MenuEntry::Item { id, .. } if id == MENU_MCP_DISCONNECT)
                    })
            })
        };

        refresh_tunnels_with(&tray, &state, &tunnels);
        run_task();
        assert_eq!(model_count(), 1);
        assert!(!latest_has_disconnect());

        refresh_tunnels_with(&tray, &state, &tunnels);
        run_task();
        assert_eq!(model_count(), 1, "an unchanged cache presents no menu");

        state.set_mcp_enabled(true);
        refresh_tunnels_with(&tray, &state, &tunnels);
        run_task();
        assert_eq!(model_count(), 2);
        assert!(latest_has_disconnect());

        refresh_tunnels_with(&tray, &state, &tunnels);
        run_task();
        assert_eq!(model_count(), 2);

        state.set_mcp_enabled(false);
        refresh_tunnels_with(&tray, &state, &tunnels);
        run_task();
        assert_eq!(model_count(), 3);
        assert!(!latest_has_disconnect());
    }

    #[test]
    fn refresh_keeps_the_manager_weak_and_rebuilds_after_it_is_dropped() {
        let native = Arc::new(QueuedTray::default());
        let tray: Arc<dyn tterm_platform::tray::Tray> = native.clone();
        let state = Arc::new(TrayState::default());
        let manager = Arc::new(TunnelManager::default());
        let tunnels = Arc::downgrade(&manager);

        refresh_tunnels_with(&tray, &state, &tunnels);
        drop(manager);

        assert!(tunnels.upgrade().is_none());
        let task = native
            .tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
            .unwrap();
        task();

        let models = native.models.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(models.len(), 1);
        let tterm_platform::tray::MenuEntry::Submenu { entries, .. } = &models[0].entries[2] else {
            panic!("missing tunnel submenu");
        };
        assert!(matches!(
            &entries[0],
            tterm_platform::tray::MenuEntry::Item { enabled: false, .. }
        ));
    }
}
