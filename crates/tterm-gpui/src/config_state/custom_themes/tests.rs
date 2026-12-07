//! Custom-theme CRUD on the live configuration state.

use std::sync::{Arc, Mutex};

use gpui_kit::prelude::*;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::theme::types::{CustomTheme, NewCustomTheme};
use tterm_core::theme::utils::create_custom_theme_from_preset;
use tterm_core::themes::service::CustomThemeUpdates;

use super::super::{ConfigState, ThemeChanged};
use super::CustomThemeStore;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn new_theme(name: &str) -> NewCustomTheme {
    create_custom_theme_from_preset("ocean", name, Some("A copy"), 100)
}

fn saved_theme(id: &str) -> CustomTheme {
    create_custom_theme_from_preset("ocean", "Mine", Some("Mine"), 100).with_id(id.to_string())
}

type SavedThemes = Arc<Mutex<Vec<CustomTheme>>>;
type FailingFlag = Arc<Mutex<bool>>;

/// A store whose list a test can inspect, with a save that a test can fail.
fn store(initial: Vec<CustomTheme>) -> (CustomThemeStore, SavedThemes, FailingFlag) {
    let saved = Arc::new(Mutex::new(initial));
    let failing = Arc::new(Mutex::new(false));
    let loader = Arc::clone(&saved);
    let saver = Arc::clone(&saved);
    let fail = Arc::clone(&failing);
    let store = CustomThemeStore::new(
        Arc::new(move || {
            loader
                .lock()
                .map(|themes| themes.clone())
                .map_err(|_| "the test store was poisoned".to_string())
        }),
        Arc::new(move |themes| {
            if *fail.lock().map_err(|_| "the test store was poisoned")? {
                return Err("the test store refused the write".to_string());
            }
            *saver.lock().map_err(|_| "the test store was poisoned")? = themes;
            Ok(())
        }),
    );
    (store, saved, failing)
}

fn state(
    cx: &mut TestAppContext,
    runtime: &tokio::runtime::Runtime,
    config: AppConfig,
    store: CustomThemeStore,
) -> Entity<ConfigState> {
    cx.executor().allow_parking();
    cx.update(|cx| {
        cx.new(|_| ConfigState::with_custom_theme_store(config, runtime.handle(), store))
    })
}

fn subscribe_theme(cx: &mut TestAppContext, state: &Entity<ConfigState>) -> Arc<Mutex<usize>> {
    let events = Arc::new(Mutex::new(0));
    let recorded = Arc::clone(&events);
    cx.update(|cx| {
        cx.subscribe(state, move |_, _: &ThemeChanged, _| {
            *recorded.lock().expect("theme events") += 1;
        })
        .detach();
    });
    events
}

fn themes(cx: &TestAppContext, state: &Entity<ConfigState>) -> Vec<CustomTheme> {
    cx.read(|app| state.read(app).custom_themes().to_vec())
}

/// Puts the saved list in the state, the way startup loads it.
fn seed(cx: &TestAppContext, state: &Entity<ConfigState>, themes: Vec<CustomTheme>) {
    cx.update(|cx| state.update(cx, |state, _| state.set_custom_themes_for_test(themes)));
}

#[gpui_kit::test]
async fn creating_a_theme_assigns_an_id_and_publishes_the_list(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (store, saved, _) = store(Vec::new());
    let state = state(cx, &runtime, AppConfig::default(), store);
    let events = subscribe_theme(cx, &state);

    let created = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.create_custom_themes(vec![new_theme("Mine")], cx)
            })
        })
        .await
        .expect("the theme is saved");

    assert_eq!(created.len(), 1);
    assert_eq!(created[0].name, "Mine");
    assert!(created[0].id.starts_with("custom-"), "{}", created[0].id);
    assert_eq!(themes(cx, &state), created);
    assert_eq!(
        cx.read(|app| state.read(app).standalone_custom_themes()),
        created
    );
    assert!(cx.read(|app| state.read(app).preset_overrides()).is_empty());
    assert_eq!(*saved.lock().expect("saved themes"), created);
    assert_eq!(*events.lock().expect("theme events"), 1);
    assert!(!cx.read(|app| state.read(app).is_custom_themes_pending()));
}

#[gpui_kit::test]
async fn editing_a_preset_saves_an_override_and_repaints(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (store, saved, _) = store(Vec::new());
    let state = state(cx, &runtime, AppConfig::default(), store);
    let events = subscribe_theme(cx, &state);

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.update_custom_theme(
                "ocean".to_string(),
                CustomThemeUpdates {
                    name: Some("Deep".to_string()),
                    ..CustomThemeUpdates::default()
                },
                cx,
            )
        })
    })
    .await
    .expect("the preset override is saved");

    let overrides = cx.read(|app| state.read(app).preset_overrides());
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0].id, "ocean");
    assert_eq!(overrides[0].name, "Deep");
    assert!(
        cx.read(|app| state.read(app).standalone_custom_themes())
            .is_empty()
    );
    assert_eq!(*saved.lock().expect("saved themes"), overrides);
    assert_eq!(*events.lock().expect("theme events"), 1);
}

#[gpui_kit::test]
async fn an_unknown_theme_cannot_be_updated(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (store, saved, _) = store(Vec::new());
    let state = state(cx, &runtime, AppConfig::default(), store);

    let error = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.update_custom_theme(
                    "custom-missing".to_string(),
                    CustomThemeUpdates::default(),
                    cx,
                )
            })
        })
        .await
        .expect_err("an unknown id is refused");

    assert!(error.contains("custom-missing"), "{error}");
    assert!(saved.lock().expect("saved themes").is_empty());
    assert!(themes(cx, &state).is_empty());
}

#[gpui_kit::test]
async fn a_failed_store_keeps_the_previous_list_and_reports_the_error(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (store, saved, failing) = store(Vec::new());
    let state = state(cx, &runtime, AppConfig::default(), store);
    let events = subscribe_theme(cx, &state);
    *failing.lock().expect("the failing flag") = true;

    let error = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.create_custom_themes(vec![new_theme("Mine")], cx)
            })
        })
        .await
        .expect_err("the failed write is reported");

    assert!(error.contains("refused the write"), "{error}");
    assert!(themes(cx, &state).is_empty(), "the list is unchanged");
    assert!(saved.lock().expect("saved themes").is_empty());
    assert_eq!(*events.lock().expect("theme events"), 0);
    assert!(!cx.read(|app| state.read(app).is_custom_themes_pending()));
}

#[gpui_kit::test]
async fn deleting_a_theme_resets_the_slots_and_drops_the_favorite(cx: &mut TestAppContext) {
    let runtime = runtime();
    let theme = saved_theme("custom-1-abc");
    let config = AppConfig {
        theme: theme.id.clone(),
        theme_follow_system: true,
        theme_light: theme.id.clone(),
        theme_dark: theme.id.clone(),
        favorite_themes: vec![theme.id.clone(), "ocean".to_string()],
        ..AppConfig::default()
    };
    let (store, saved, _) = store(vec![theme.clone()]);
    let state = state(cx, &runtime, config, store);
    seed(cx, &state, vec![theme.clone()]);
    let events = subscribe_theme(cx, &state);

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.delete_custom_theme(theme.id.clone(), cx)
        })
    })
    .await
    .expect("the theme is deleted");

    assert!(themes(cx, &state).is_empty());
    assert!(saved.lock().expect("saved themes").is_empty());
    let reloaded = cx.read(|app| state.read(app).config().clone());
    assert_eq!(reloaded.theme, "default");
    assert!(reloaded.theme_follow_system);
    assert_eq!(reloaded.theme_light, "light");
    assert_eq!(reloaded.theme_dark, "default");
    assert_eq!(reloaded.favorite_themes, ["ocean"]);
    assert_eq!(*events.lock().expect("theme events"), 1);
}

#[gpui_kit::test]
async fn deleting_a_theme_leaves_other_slots_and_names_alone(cx: &mut TestAppContext) {
    let runtime = runtime();
    let theme = saved_theme("custom-1-abc");
    let config = AppConfig {
        theme: "ocean".to_string(),
        theme_light: "light".to_string(),
        theme_dark: theme.id.clone(),
        favorite_themes: vec!["ocean".to_string()],
        ..AppConfig::default()
    };
    let (store, saved, _) = store(vec![theme.clone()]);
    let state = state(cx, &runtime, config, store);
    seed(cx, &state, vec![theme.clone()]);

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.delete_custom_theme(theme.id.clone(), cx)
        })
    })
    .await
    .expect("the theme is deleted");

    let reloaded = cx.read(|app| state.read(app).config().clone());
    assert_eq!(reloaded.theme, "ocean");
    assert_eq!(reloaded.theme_light, "light");
    assert_eq!(reloaded.theme_dark, "default");
    assert_eq!(reloaded.favorite_themes, ["ocean"]);
    assert!(saved.lock().expect("saved themes").is_empty());
}

#[gpui_kit::test]
async fn resetting_a_preset_override_keeps_the_other_themes(cx: &mut TestAppContext) {
    let runtime = runtime();
    let custom = saved_theme("custom-2-def");
    let override_theme = saved_theme("ocean");
    let (store, saved, _) = store(vec![override_theme.clone(), custom.clone()]);
    let state = state(cx, &runtime, AppConfig::default(), store);
    seed(cx, &state, vec![override_theme, custom.clone()]);
    let events = subscribe_theme(cx, &state);

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.reset_preset_theme("ocean".to_string(), cx)
        })
    })
    .await
    .expect("the override is reset");

    assert_eq!(themes(cx, &state), vec![custom.clone()]);
    assert_eq!(*saved.lock().expect("saved themes"), vec![custom]);
    assert_eq!(*events.lock().expect("theme events"), 1);
}

#[gpui_kit::test]
async fn duplicating_a_theme_appends_a_copy_and_returns_it(cx: &mut TestAppContext) {
    let runtime = runtime();
    let source = saved_theme("custom-3-ghi");
    let (store, saved, _) = store(vec![source.clone()]);
    let state = state(cx, &runtime, AppConfig::default(), store);
    seed(cx, &state, vec![source.clone()]);

    let copy = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.duplicate_theme(source.id.clone(), "Copy".to_string(), cx)
            })
        })
        .await
        .expect("the copy is saved");

    assert_eq!(copy.name, "Copy");
    assert_ne!(copy.id, source.id);
    assert_eq!(copy.colors, source.colors);
    assert_eq!(themes(cx, &state), vec![source, copy.clone()]);
    assert_eq!(*saved.lock().expect("saved themes"), themes(cx, &state));
}

#[gpui_kit::test]
async fn a_favorite_toggles_on_and_off(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (store, _, _) = store(Vec::new());
    let state = state(cx, &runtime, AppConfig::default(), store);

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.toggle_favorite_theme("catalog:nord".to_string(), cx)
        })
    })
    .await
    .expect("the favorite is saved");
    assert_eq!(
        cx.read(|app| state.read(app).config().favorite_themes.clone()),
        ["catalog:nord"]
    );

    cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.toggle_favorite_theme("catalog:nord".to_string(), cx)
        })
    })
    .await
    .expect("the favorite is removed");
    assert!(
        cx.read(|app| state.read(app).config().favorite_themes.is_empty()),
        "the second toggle removes the id"
    );
}

#[gpui_kit::test]
async fn reloading_replaces_the_list_from_the_store(cx: &mut TestAppContext) {
    let runtime = runtime();
    let first = saved_theme("custom-4-jkl");
    let second = saved_theme("custom-5-mno");
    let (store, _, _) = store(vec![first.clone(), second.clone()]);
    let state = state(cx, &runtime, AppConfig::default(), store);
    let events = subscribe_theme(cx, &state);

    cx.update(|cx| state.update(cx, |state, cx| state.reload_custom_themes(cx)))
        .await
        .expect("the list reloads");

    assert_eq!(themes(cx, &state), vec![first, second]);
    assert_eq!(*events.lock().expect("theme events"), 1);
}
