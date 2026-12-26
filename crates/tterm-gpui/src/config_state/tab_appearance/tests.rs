//! Tab Appearance save tests: the snapshot each save publishes, the edit that
//! changes none of the page's fields and the refusals around both.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::tab_agent_indicator::TabAgentIndicatorConfig;
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::config::tab_icons::{TabIconConfig, TabIconStyle};

use super::{ConfigState, TabAppearanceWriter};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn values(cx: &TestAppContext, state: &Entity<ConfigState>) -> (String, u16, bool) {
    cx.read(|app| {
        let config = state.read(app).config();
        (
            config.tab_width_mode.clone(),
            config.tab_standard_width,
            config.tab_icons.enabled,
        )
    })
}

fn icons(cx: &TestAppContext, state: &Entity<ConfigState>) -> TabIconConfig {
    cx.read(|app| state.read(app).config().tab_icons.clone())
}

fn indicator(cx: &TestAppContext, state: &Entity<ConfigState>) -> TabAgentIndicatorConfig {
    cx.read(|app| state.read(app).config().tab_agent_indicator.clone())
}

fn save_pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
    cx.read(|app| state.read(app).is_save_pending())
}

fn edit(mode: &str, width: u16, icons: bool) -> TabAppearanceEdit {
    TabAppearanceEdit {
        tab_width_mode: Some(mode.to_string()),
        tab_standard_width: Some(width),
        tab_icons_enabled: Some(icons),
        ..TabAppearanceEdit::default()
    }
}

fn shell_edit(key: &str, style: Option<TabIconStyle>) -> TabAppearanceEdit {
    TabAppearanceEdit {
        tab_icons_shells: Some(BTreeMap::from([(key.to_string(), style)])),
        ..TabAppearanceEdit::default()
    }
}

fn recording_writer(writes: Arc<Mutex<Vec<TabAppearanceEdit>>>) -> TabAppearanceWriter {
    Arc::new(move |edit| {
        writes
            .lock()
            .expect("tab appearance writes")
            .push(edit.clone());
        Ok(())
    })
}

fn save(
    cx: &mut TestAppContext,
    state: &Entity<ConfigState>,
    edit: TabAppearanceEdit,
) -> gpui_kit::Task<Result<(), String>> {
    cx.update(|cx| state.update(cx, |state, cx| state.save_tab_appearance(edit, cx)))
}

type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

/// Releases a blocked writer when it drops, so a failed assertion cannot
/// hang the Tokio runtime while it waits for blocking tasks to finish.
struct ReleaseOnDrop(WriterLatch);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        release(&self.0);
    }
}

fn release(latch: &WriterLatch) {
    let (lock, condvar) = &**latch;
    *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    condvar.notify_all();
}

fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> TabAppearanceWriter {
    Arc::new(move |_| {
        let _ = entered.send(());
        let (lock, condvar) = &*latch;
        let mut released = lock
            .lock()
            .map_err(|_| "the writer latch was poisoned".to_string())?;
        while !*released {
            released = condvar
                .wait(released)
                .map_err(|_| "the writer latch was poisoned".to_string())?;
        }
        Ok(())
    })
}

async fn wait_until(cx: &TestAppContext, mut condition: impl FnMut(&TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for the save");
        cx.executor().timer(Duration::from_millis(10)).await;
    }
}

#[gpui_kit::test]
async fn saving_mode_width_and_icons_updates_the_snapshot(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, edit("standard", 180, false)).await;

    assert_eq!(result, Ok(()));
    assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
    let writes = writes.lock().expect("tab appearance writes");
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].tab_width_mode.as_deref(), Some("standard"));
    assert_eq!(writes[0].tab_standard_width, Some(180));
    assert_eq!(writes[0].tab_icons_enabled, Some(false));
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
        })
    });
    cx.update(|cx| {
        state.update(cx, |state, _| {
            state.set_tab_appearance_writer(recording_writer(Arc::clone(&writes)));
        });
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, edit("standard", 180, false)).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "the injected writer records the edit"
    );
    assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
}

#[gpui_kit::test]
async fn saving_the_stored_choices_skips_the_write(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, edit("  Adaptive ", 120, true)).await;

    assert_eq!(result, Ok(()));
    assert!(
        writes.lock().expect("tab appearance writes").is_empty(),
        "an unchanged edit must not write"
    );
    assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn saving_the_agent_logo_choice_updates_the_snapshot(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let setting = TabAppearanceEdit {
        tab_icons_agents: Some(false),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, setting.clone()).await;

    assert_eq!(result, Ok(()));
    assert!(
        !icons(cx, &state).agents,
        "the saved agent logo choice applies"
    );
    {
        let writes = writes.lock().expect("tab appearance writes");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].tab_icons_agents, Some(false));
    }
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, setting).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "saving the stored agent logo choice must not write"
    );
    assert!(!icons(cx, &state).agents);
}

#[gpui_kit::test]
async fn saving_only_the_hover_tooltip_persists_and_notifies(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&notifications);
    let _observer = cx.update(|app| {
        app.observe(&state, move |_, _| {
            observed.fetch_add(1, Ordering::SeqCst);
        })
    });
    cx.executor().allow_parking();
    assert!(
        !cx.read(|app| state.read(app).config().tab_hover_tooltip),
        "the default hides the tooltip"
    );

    let edit = TabAppearanceEdit {
        tab_hover_tooltip: Some(true),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, edit.clone()).await;

    assert_eq!(result, Ok(()));
    assert!(
        cx.read(|app| state.read(app).config().tab_hover_tooltip),
        "the saved hover tooltip applies to the snapshot"
    );
    {
        let writes = writes.lock().expect("tab appearance writes");
        assert_eq!(
            writes.len(),
            1,
            "the hover tooltip alone reaches the writer"
        );
        assert_eq!(writes[0].tab_hover_tooltip, Some(true));
        assert_eq!(writes[0].tab_width_mode, None);
    }
    assert!(
        notifications.load(Ordering::SeqCst) >= 1,
        "an accepted edit notifies the window that draws the tab strip"
    );
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, edit).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "saving the stored hover tooltip choice must not write"
    );
}

#[gpui_kit::test]
async fn saving_the_active_indicator_updates_the_snapshot_and_skips_no_ops(
    cx: &mut TestAppContext,
) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&notifications);
    let _observer = cx.update(|app| {
        app.observe(&state, move |_, _| {
            observed.fetch_add(1, Ordering::SeqCst);
        })
    });
    cx.executor().allow_parking();
    assert!(
        cx.read(|app| state.read(app).config().tab_active_indicator),
        "the default shows the active tab indicator"
    );

    let edit = TabAppearanceEdit {
        tab_active_indicator: Some(false),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, edit.clone()).await;

    assert_eq!(result, Ok(()));
    assert!(
        !cx.read(|app| state.read(app).config().tab_active_indicator),
        "the hidden active indicator applies to the snapshot"
    );
    {
        let writes = writes.lock().expect("tab appearance writes");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].tab_active_indicator, Some(false));
        assert_eq!(writes[0].tab_width_mode, None);
    }
    assert!(notifications.load(Ordering::SeqCst) >= 1);
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, edit).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "saving the stored active indicator choice must not write"
    );
}

#[gpui_kit::test]
async fn saving_a_shell_icon_sets_updates_and_removes_the_entry(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let setting = shell_edit(
        " Git Bash ",
        Some(TabIconStyle {
            icon: Some("code".to_string()),
            color: Some("#ABCDEF".to_string()),
        }),
    );
    let result = save(cx, &state, setting.clone()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        icons(cx, &state).shells,
        BTreeMap::from([(
            "git bash".to_string(),
            TabIconStyle {
                icon: Some("code".to_string()),
                color: Some("#abcdef".to_string()),
            },
        )]),
        "the shell key and the color are stored normalized"
    );
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "the first choice writes the shell entry"
    );
    assert!(!save_pending(cx, &state));

    let updating = shell_edit(
        "git bash",
        Some(TabIconStyle {
            icon: Some("braces".to_string()),
            color: Some("#abcdef".to_string()),
        }),
    );
    let result = save(cx, &state, updating.clone()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        icons(cx, &state).shells,
        BTreeMap::from([(
            "git bash".to_string(),
            TabIconStyle {
                icon: Some("braces".to_string()),
                color: Some("#abcdef".to_string()),
            },
        )]),
        "the update replaces the shell's entry"
    );
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        2,
        "the changed look writes the shell entry"
    );

    let result = save(cx, &state, updating).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        2,
        "saving the stored look must not write"
    );

    let removing = shell_edit("git bash", None);
    let result = save(cx, &state, removing.clone()).await;

    assert_eq!(result, Ok(()));
    assert!(
        icons(cx, &state).shells.is_empty(),
        "an explicit None forgets the shell's entry"
    );
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        3,
        "forgetting the shell writes the edit"
    );

    let result = save(cx, &state, removing).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        3,
        "forgetting the removed shell again must not write"
    );
}

#[gpui_kit::test]
async fn saving_the_agent_indicator_normalizes_and_updates_the_snapshot(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let setting = TabAppearanceEdit {
        tab_agent_indicator: Some(TabAgentIndicatorConfig {
            working: "pulse".to_string(),
            waiting: "crab".to_string(),
            working_color: "#AABBCC".to_string(),
            waiting_color: "not a color".to_string(),
        }),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, setting.clone()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        indicator(cx, &state),
        TabAgentIndicatorConfig {
            working: "pulse".to_string(),
            waiting: "crab".to_string(),
            working_color: "#aabbcc".to_string(),
            waiting_color: String::new(),
        },
        "the saved indicator is stored normalized"
    );
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "the changed indicator writes the edit"
    );
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, setting).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "an indicator that normalizes to the stored one must not write"
    );
}

#[gpui_kit::test]
async fn an_unknown_mode_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let writer: TabAppearanceWriter = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, edit("wide", 200, false)).await;

    let error = result.expect_err("an unknown width mode is refused");
    assert!(error.contains("wide"), "{error}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn a_failed_write_keeps_the_snapshot_and_remains_usable(cx: &mut TestAppContext) {
    let runtime = runtime();
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    let writer: TabAppearanceWriter = Arc::new(move |_| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("disk is full".to_string())
        } else {
            Ok(())
        }
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, edit("standard", 180, false)).await;

    assert_eq!(result, Err("disk is full".to_string()));
    assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, edit("standard", 180, false)).await;

    assert_eq!(result, Ok(()));
    assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[gpui_kit::test]
async fn refuses_an_overlapping_save_without_changing_the_choices(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocking_writer(entered_tx, Arc::clone(&latch));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let first = save(cx, &state, edit("standard", 180, false));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the writer entered its blocking section");

    let second = save(cx, &state, edit("adaptive", 200, true)).await;

    assert!(second.is_err(), "a second edit waits for the first save");
    assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));

    release(&latch);
    assert_eq!(first.await, Ok(()));
    wait_until(cx, |cx| !save_pending(cx, &state)).await;
    assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));

    drop(release_on_drop);
}

#[gpui_kit::test]
async fn saving_titlebar_buttons_updates_the_snapshot_and_skips_no_ops(cx: &mut TestAppContext) {
    use tterm_core::config::titlebar_buttons::{
        TitleBarButtonId, default_titlebar_buttons, toggle_titlebar_button,
    };

    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_tab_appearance_writer(AppConfig::default(), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let stored = cx.read(|app| state.read(app).config().titlebar_buttons.clone());
    assert_eq!(stored, default_titlebar_buttons());

    let no_op = TabAppearanceEdit {
        titlebar_buttons: Some(default_titlebar_buttons()),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, no_op).await;
    assert_eq!(result, Ok(()));
    assert!(
        writes.lock().expect("tab appearance writes").is_empty(),
        "an unchanged title bar button list must not write"
    );

    let changed = toggle_titlebar_button(&stored, TitleBarButtonId::CommandLibrary);
    let edit = TabAppearanceEdit {
        titlebar_buttons: Some(changed.clone()),
        ..TabAppearanceEdit::default()
    };
    let result = save(cx, &state, edit.clone()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        cx.read(|app| state.read(app).config().titlebar_buttons.clone()),
        changed,
        "the saved title bar buttons apply to the snapshot"
    );
    {
        let writes = writes.lock().expect("tab appearance writes");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].titlebar_buttons, Some(changed.clone()));
    }
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, edit).await;
    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("tab appearance writes").len(),
        1,
        "saving the stored title bar buttons must not write"
    );
}
