//! A services fixture and a probe view for the security page's render tests.
//!
//! The page only needs its services when an action runs, so the fixture gives
//! it a live runtime over an isolated path set and a platform that answers
//! every capability with a no-op instead of touching the host.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, Entity, IntoElement, MouseButton, Render, TestAppContext, Window, div,
};
use tterm_core::events::EventSink;
use tterm_core::events::recording::RecordingEventSink;
use tterm_core::i18n::language::Language;
use tterm_core::identity::AppIdentity;
use tterm_core::paths::AppPaths;
use tterm_core::prompts::PromptBroker;
use tterm_core::services::AppServices;
use tterm_core::services::app::AppLevelServices;
use tterm_core::services::session::SessionServices;
use tterm_core::services::sftp::SftpServices;
use tterm_core::services::shared::{PlatformServices, SharedServices};
use tterm_core::ssh::secret_store::types::SecretStoreState;
use tterm_platform::PlatformFuture;
use tterm_platform::clipboard::Clipboard;
use tterm_platform::drag::{DragOutItem, DragOutResult, FileDrag};
use tterm_platform::notifications::{
    AppBadge, NotificationPermission, NotificationRequest, Notifications, RgbaImage,
};
use tterm_platform::open::{ApplicationChoice, OpenTargets};
use tterm_platform::process::ProcessControl;
use tterm_platform::tray::{Tray, TrayModel};
use tterm_platform::updates::{AvailableUpdate, Updates};
use tterm_platform::verification::UserVerification;
use tterm_platform::window::MainWindow;
use tterm_ui::tokens::palette::DARK;

use super::super::SecuritySetting;
use super::super::inputs::SecurityInputs;
use super::super::state::SecuritySettingState;
use crate::config_state::ConfigState;
use crate::locale::Locale;

/// The runtime and services a page entity holds during a render test.
pub(super) struct Fixture {
    pub(super) services: Arc<AppServices>,
    _runtime: tokio::runtime::Runtime,
}

/// Builds the page over isolated paths and a platform that does nothing.
pub(super) fn page(cx: &mut TestAppContext) -> (Fixture, Entity<SecuritySetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("build the security settings test runtime");
    let fixture = Fixture {
        services: services(runtime.handle().clone()),
        _runtime: runtime,
    };
    let config = fixture.services.shared.runtime.clone();
    let writer: crate::config_state::PromptUnlockVaultWriter = Arc::new(|_| Ok(()));
    let config = cx.new(move |_| {
        ConfigState::with_prompt_unlock_vault_writer(
            tterm_core::config::AppConfig::default(),
            &config,
            writer,
        )
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let page =
        cx.new(|cx| SecuritySetting::new(Arc::clone(&fixture.services), config, locale, DARK, cx));
    (fixture, page)
}

/// Gives the page its inputs and the state a scenario renders.
pub(super) fn open(
    page: &Entity<SecuritySetting>,
    state: SecuritySettingState,
    window: &mut Window,
    cx: &mut App,
) {
    page.update(cx, |page, cx| {
        page.open = true;
        page.state = state;
        page.inputs = Some(SecurityInputs::new(window, cx));
    });
}

/// A view that draws the page and the modal layer above it.
pub(super) struct Probe {
    pub(super) page: Entity<SecuritySetting>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.page.update(cx, |page, cx| page.render(window, cx));
        let dialog = self.page.update(cx, |page, cx| page.dialog(window, cx));
        div().relative().size_full().child(content).children(dialog)
    }
}

/// Draws the frame, then clicks the centre of the element with `id`.
pub(super) fn click(visual: &mut gpui_kit::VisualTestContext, id: &str) {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

/// Builds the shared services over a temporary path set.
fn services(runtime: tokio::runtime::Handle) -> Arc<AppServices> {
    let root = std::env::temp_dir().join(format!(
        "tterm-gpui-security-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let paths = Arc::new(AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: Some(root.join("downloads")),
        temp_dir: root.join("temp"),
    });
    let identity = Arc::new(AppIdentity {
        identifier: "test.security_setting".to_string(),
        name: "tTerm security test".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    });
    let events: Arc<dyn EventSink> = Arc::new(RecordingEventSink::default());
    let prompts = Arc::new(PromptBroker::new(Arc::clone(&events)));
    let noop = Arc::new(NoopCapability);
    Arc::new(AppServices {
        shared: SharedServices {
            paths,
            identity,
            prompts,
            events,
            secrets: SecretStoreState::with_keyring_available(false),
            runtime,
            platform: PlatformServices {
                notifications: noop.clone(),
                integration: Err("not available in tests".to_string()),
                badge: noop.clone(),
                tray: noop.clone(),
                file_drag: noop.clone(),
                main_window: noop.clone(),
                process: noop.clone(),
                verification: noop.clone(),
                updates: noop.clone(),
                open: noop.clone(),
                clipboard: noop,
            },
        },
        session: SessionServices {
            ptys: Default::default(),
            zmodem: Default::default(),
            zmodem_armed_send: Default::default(),
            zmodem_manual_detect: Default::default(),
            monitors: Default::default(),
            monitor_prompts: Arc::new(
                tterm_core::monitor::prompts::PendingMonitorPrompts::default(),
            ),
        },
        sftp: SftpServices {
            pool: Default::default(),
            transfer_cancel: Default::default(),
            external_edit: Arc::new(
                tterm_core::sftp::internal::api::external::ExternalEditState::default(),
            ),
        },
        app: AppLevelServices {
            tunnels: Arc::new(tterm_core::tunnel::manager::TunnelManager::default()),
            session_log: Arc::new(tterm_core::session_log::SessionLogState::default()),
            close_behavior: Arc::new(tterm_core::background::CloseBehaviorState::default()),
            quit: Arc::new(tterm_core::background::quit::QuitState::default()),
            exit_guard: Arc::new(tterm_core::background::exit_guard::ExitGuardState::default()),
            launch_dirs: Arc::new(tterm_core::launch_dir::LaunchDirs::default()),
            tray: Arc::new(tterm_core::background::tray::TrayState::default()),
            pending_updates: Arc::new(tterm_core::updater::PendingUpdateDownloads::default()),
        },
    })
}

/// Every platform capability the page holds, answering without the host.
struct NoopCapability;

impl Notifications for NoopCapability {
    fn show(&self, _: NotificationRequest) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn permission(&self) -> PlatformFuture<'_, NotificationPermission> {
        Box::pin(async { Ok(NotificationPermission::Granted) })
    }
}

impl AppBadge for NoopCapability {
    fn set_unseen(&self, _: u32, _: Option<RgbaImage>) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn restore(&self) -> Result<(), String> {
        Ok(())
    }
}

impl Tray for NoopCapability {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }

    fn present(&self, _: TrayModel) -> Result<(), String> {
        Ok(())
    }

    fn remove(&self) -> Result<(), String> {
        Ok(())
    }

    fn is_present(&self) -> bool {
        false
    }

    fn set_tooltip(&self, _: String) -> Result<(), String> {
        Ok(())
    }
}

impl MainWindow for NoopCapability {
    fn save_before_update(&self) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn send_to_background(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn show_and_focus(&self) -> Result<(), String> {
        Ok(())
    }

    fn reveal_for_prompt(&self) -> Result<(), String> {
        Ok(())
    }

    fn set_attention(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

impl ProcessControl for NoopCapability {
    fn exit(&self, _: i32) -> Result<(), String> {
        Ok(())
    }

    fn restart(&self) -> Result<(), String> {
        Ok(())
    }
}

impl UserVerification for NoopCapability {
    fn available(&self) -> bool {
        false
    }

    fn verify(&self, _: &str) -> Result<(), String> {
        Err("Verification is not available in tests.".to_string())
    }
}

impl Updates for NoopCapability {
    fn check(&self, _: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        Box::pin(async { Ok(None) })
    }
}

impl FileDrag for NoopCapability {
    fn start(&self, _: Vec<DragOutItem>) -> PlatformFuture<'_, DragOutResult> {
        Box::pin(async { Ok(DragOutResult::UnknownTarget) })
    }

    fn refresh_folder(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

impl Clipboard for NoopCapability {
    fn read_text(&self) -> PlatformFuture<'_, String> {
        Box::pin(async { Ok(String::new()) })
    }

    fn write_text(&self, _: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn read_files(&self) -> PlatformFuture<'_, Vec<PathBuf>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

impl OpenTargets for NoopCapability {
    fn open_url(&self, _: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_file(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn reveal(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_with(&self, _: String, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn choose_application(&self, _: PathBuf) -> PlatformFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn applications_for(&self, _: String) -> PlatformFuture<'_, Vec<ApplicationChoice>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn application_icons(
        &self,
        _: Vec<String>,
    ) -> PlatformFuture<'_, HashMap<String, Option<Vec<u8>>>> {
        Box::pin(async { Ok(HashMap::new()) })
    }
}
