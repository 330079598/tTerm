//! The groups page over a fake backend.
//!
//! Every storage call the page makes is recorded, so each test asserts both
//! what the page shows and what it asked the backend to do. A gate can hold
//! one call open, which is how the busy states and the route's close guard are
//! exercised without a real database or a real tunnel manager.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, IntoElement, MouseButton, Render, Subscription, TestAppContext,
    VisualTestContext, Window, div,
};
use tterm_core::i18n::language::Language;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_ui::tokens::palette::DARK;

use super::backend::{BackendFuture, ProfileGroupsBackend};
use super::dialog;
use super::state::{
    NameProblem, PendingDelete, ProfileGroupsState, move_profiles_in_list, summarize_names,
};
use super::*;
use crate::locale::Locale;

// ---------------------------------------------------------------------------
// Fixtures

fn group(id: &str, name: &str, parent_id: Option<&str>) -> ProfileGroup {
    ProfileGroup {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: parent_id.map(str::to_owned),
    }
}

fn profile(id: &str, name: &str, group_id: Option<&str>) -> SavedProfile {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "group_id": group_id,
        "connection_type": "ssh",
        "host": "10.0.0.5",
        "port": 22,
        "username": "root",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("a test profile")
}

fn tunnel(id: &str, name: &str, profile_id: &str) -> TunnelRule {
    TunnelRule {
        id: id.to_owned(),
        name: name.to_owned(),
        profile_id: profile_id.to_owned(),
        kind: TunnelKind::Local,
        bind_host: "127.0.0.1".to_owned(),
        bind_port: 8080,
        dest_host: "localhost".to_owned(),
        dest_port: 80,
        auto_start: false,
    }
}

fn parent_label(parent: Option<&str>) -> &str {
    parent.unwrap_or("none")
}

fn ids_label(ids: &[String]) -> String {
    ids.join(",")
}

// ---------------------------------------------------------------------------
// The fake backend

#[derive(Default)]
struct FakeData {
    groups: Vec<ProfileGroup>,
    profiles: Vec<SavedProfile>,
    tunnels: Vec<TunnelRule>,
    collapsed: Vec<String>,
    calls: Vec<String>,
    failures: HashMap<String, String>,
    gates: HashMap<String, tokio::sync::oneshot::Receiver<()>>,
}

struct FakeBackend {
    data: Mutex<FakeData>,
}

impl FakeBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            data: Mutex::new(FakeData::default()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, FakeData> {
        self.data.lock().expect("the fake backend lock")
    }

    fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    fn fail(&self, operation: &str, message: &str) {
        self.lock()
            .failures
            .insert(operation.to_owned(), message.to_owned());
    }

    fn gate(&self, operation: &str) -> tokio::sync::oneshot::Sender<()> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.lock().gates.insert(operation.to_owned(), receiver);
        sender
    }
}

fn note(data: &mut FakeData, operation: &str, call: String) -> Result<(), String> {
    data.calls.push(call);
    match data.failures.get(operation) {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

fn take_gate(data: &mut FakeData, operation: &str) -> Option<tokio::sync::oneshot::Receiver<()>> {
    data.gates.remove(operation)
}

fn ready<T: Send + 'static>(
    gate: Option<tokio::sync::oneshot::Receiver<()>>,
    result: Result<T, String>,
) -> BackendFuture<'static, T> {
    Box::pin(async move {
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        result
    })
}

impl ProfileGroupsBackend for FakeBackend {
    fn list_groups(&self) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "list_groups");
            let result = note(&mut data, "list_groups", "list_groups".to_owned())
                .map(|_| data.groups.clone());
            (gate, result)
        };
        ready(gate, result)
    }

    fn list_profiles(&self) -> BackendFuture<'_, Vec<SavedProfile>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "list_profiles");
            let result = note(&mut data, "list_profiles", "list_profiles".to_owned())
                .map(|_| data.profiles.clone());
            (gate, result)
        };
        ready(gate, result)
    }

    fn create_group(
        &self,
        name: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "create_group");
            let call = format!("create:{name}:{}", parent_label(parent_id.as_deref()));
            let result = note(&mut data, "create_group", call).map(|_| {
                let id = format!("g{}", data.groups.len() + 1);
                data.groups.push(ProfileGroup {
                    id,
                    name: name.clone(),
                    parent_id: parent_id.clone(),
                });
                data.groups.clone()
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn rename_group(&self, id: String, name: String) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "rename_group");
            let call = format!("rename:{id}:{name}");
            let result = note(&mut data, "rename_group", call).map(|_| {
                if let Some(group) = data.groups.iter_mut().find(|group| group.id == id) {
                    group.name = name.clone();
                }
                data.groups.clone()
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn move_group(
        &self,
        id: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "move_group");
            let call = format!("move_group:{id}:{}", parent_label(parent_id.as_deref()));
            let result = note(&mut data, "move_group", call).map(|_| {
                if let Some(group) = data.groups.iter_mut().find(|group| group.id == id) {
                    group.parent_id = parent_id.clone();
                }
                data.groups.clone()
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn delete_group(&self, id: String) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "delete_group");
            let call = format!("delete_group:{id}");
            let result = note(&mut data, "delete_group", call).map(|_| {
                let parent = data
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .and_then(|group| group.parent_id.clone());
                data.groups.retain(|group| group.id != id);
                for profile in &mut data.profiles {
                    if profile.group_id.as_deref() == Some(id.as_str()) {
                        profile.group_id = parent.clone();
                    }
                }
                data.groups.clone()
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn move_profiles(
        &self,
        ids: Vec<String>,
        group_id: Option<String>,
        target_id: Option<String>,
    ) -> BackendFuture<'_, ()> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "move_profiles");
            let call = format!(
                "move_profiles:{}:{}:{}",
                ids_label(&ids),
                parent_label(group_id.as_deref()),
                target_id.as_deref().unwrap_or("none")
            );
            let result = note(&mut data, "move_profiles", call).map(|_| {
                data.profiles = move_profiles_in_list(
                    &data.profiles,
                    &ids,
                    group_id.as_deref(),
                    target_id.as_deref(),
                );
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn delete_profile(&self, id: String) -> BackendFuture<'_, ()> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "delete_profile");
            let call = format!("delete_profile:{id}");
            let result = note(&mut data, "delete_profile", call).map(|_| {
                data.profiles.retain(|profile| profile.id != id);
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn delete_profiles(&self, ids: Vec<String>) -> BackendFuture<'_, ()> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "delete_profiles");
            let call = format!("delete_profiles:{}", ids_label(&ids));
            let result = note(&mut data, "delete_profiles", call).map(|_| {
                let deleted: HashSet<&str> = ids.iter().map(String::as_str).collect();
                data.profiles
                    .retain(|profile| !deleted.contains(profile.id.as_str()));
            });
            (gate, result)
        };
        ready(gate, result)
    }

    fn list_tunnels(&self) -> BackendFuture<'_, Vec<TunnelRule>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "list_tunnels");
            let result = note(&mut data, "list_tunnels", "list_tunnels".to_owned())
                .map(|_| data.tunnels.clone());
            (gate, result)
        };
        ready(gate, result)
    }

    fn load_collapsed_keys(&self) -> BackendFuture<'_, Vec<String>> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "load_collapsed_keys");
            let result = note(
                &mut data,
                "load_collapsed_keys",
                "load_collapsed_keys".to_owned(),
            )
            .map(|_| data.collapsed.clone());
            (gate, result)
        };
        ready(gate, result)
    }

    fn save_collapsed_keys(&self, keys: Vec<String>) -> BackendFuture<'_, ()> {
        let (gate, result) = {
            let mut data = self.lock();
            let gate = take_gate(&mut data, "save_collapsed_keys");
            let call = format!("save_collapsed:{}", ids_label(&keys));
            let result = note(&mut data, "save_collapsed_keys", call).map(|_| {
                data.collapsed = keys.clone();
            });
            (gate, result)
        };
        ready(gate, result)
    }
}

fn seeded(groups: &[ProfileGroup], profiles: &[SavedProfile]) -> Arc<FakeBackend> {
    let backend = FakeBackend::new();
    {
        let mut data = backend.lock();
        data.groups = groups.to_vec();
        data.profiles = profiles.to_vec();
    }
    backend
}

// ---------------------------------------------------------------------------
// The harness

struct Probe {
    setting: Entity<ProfileGroupsSetting>,
    _events: Subscription,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.setting.update(cx, |setting, cx| setting.render(cx));
        let dialog = self.setting.update(cx, |setting, cx| setting.dialog(cx));
        div().relative().size_full().child(section).children(dialog)
    }
}

struct Harness<'a> {
    setting: Entity<ProfileGroupsSetting>,
    backend: Arc<FakeBackend>,
    events: Rc<RefCell<Vec<ProfileGroupsEvent>>>,
    visual: &'a mut VisualTestContext,
}

fn harness<'a>(cx: &'a mut TestAppContext, backend: Arc<FakeBackend>) -> Harness<'a> {
    cx.update(gpui_kit::init);
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorder = Rc::clone(&events);
    let window_backend = Arc::clone(&backend);
    let (root, visual) = cx.add_window_view(move |window, cx| {
        let locale = cx.new(|_| Locale::new(Language::En));
        let setting = cx.new(|cx| ProfileGroupsSetting::new(window_backend, locale, DARK, cx));
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
        cx.observe(&setting, |_, _, cx| cx.notify()).detach();
        let subscription = cx.subscribe(&setting, move |_, _, event: &ProfileGroupsEvent, _| {
            recorder.borrow_mut().push(event.clone());
        });
        Probe {
            setting,
            _events: subscription,
        }
    });
    let setting = visual.update(|_, cx| root.read(cx).setting.clone());
    Harness {
        setting,
        backend,
        events,
        visual,
    }
}

impl Harness<'_> {
    fn settle(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn read<R>(&mut self, f: impl FnOnce(&ProfileGroupsSetting, &App) -> R) -> R {
        let setting = self.setting.clone();
        self.visual.update(|_, cx| f(setting.read(cx), cx))
    }

    fn edit<R>(
        &mut self,
        f: impl FnOnce(&mut ProfileGroupsSetting, &mut Window, &mut Context<ProfileGroupsSetting>) -> R,
    ) -> R {
        let setting = self.setting.clone();
        self.visual
            .update(|window, cx| setting.update(cx, |setting, cx| f(setting, window, cx)))
    }

    fn state(&mut self) -> ProfileGroupsState {
        self.read(|setting, _| setting.state.clone())
    }

    fn wait(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.settle();
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_loaded(&mut self) {
        self.wait("the groups to load", |harness| {
            harness.read(|setting, _| setting.state.loaded)
        });
    }

    fn click(&mut self, id: &str) {
        click(self.visual, id);
    }

    fn calls(&self) -> Vec<String> {
        self.backend.calls()
    }
}

fn click(visual: &mut VisualTestContext, id: &str) {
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

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.update(|window, cx| window.render_frame(cx));
}

fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn replace_focused_text(harness: &mut Harness<'_>, text: &str) {
    press(harness.visual, &format!("{}-a", modifier()));
    harness.visual.simulate_input(text);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn type_into(harness: &mut Harness<'_>, id: &str, text: &str) {
    harness.click(id);
    harness.visual.simulate_input(text);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

// ---------------------------------------------------------------------------
// Loading, creating and editing groups

#[gpui_kit::test]
fn opening_loads_groups_profiles_and_saved_folds(cx: &mut TestAppContext) {
    let backend = seeded(
        &[group("p", "prod", None), group("w", "web", Some("p"))],
        &[profile("1", "alpha", Some("w")), profile("2", "beta", None)],
    );
    backend.lock().collapsed = vec!["p".to_owned()];
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    let state = harness.state();
    assert_eq!(state.groups.len(), 2);
    assert_eq!(state.profiles.len(), 2);
    assert!(state.collapsed_keys.contains("p"));
    let tree = harness.read(|setting, _| setting.state.tree());
    assert_eq!(tree.nodes["p"].total, 1);
    assert_eq!(tree.ungrouped[0].id, "2");

    let calls = harness.calls();
    assert!(calls.contains(&"list_groups".to_owned()));
    assert!(calls.contains(&"list_profiles".to_owned()));
    assert!(calls.contains(&"load_collapsed_keys".to_owned()));

    harness.click(&group_toggle_id("p"));
    harness.wait("the fold to save", |harness| {
        harness.calls().iter().any(|call| call == "save_collapsed:")
    });
    assert!(!harness.state().collapsed_keys.contains("p"));
}

#[gpui_kit::test]
fn creates_a_top_level_group_and_clears_the_field(cx: &mut TestAppContext) {
    let mut harness = harness(cx, FakeBackend::new());
    harness.wait_loaded();

    type_into(&mut harness, NEW_GROUP_INPUT_ID, "Prod");
    harness.click(ADD_GROUP_ID);
    harness.wait("the group to be created", |harness| {
        harness.calls().contains(&"create:Prod:none".to_owned())
    });
    harness.wait("the field to clear", |harness| {
        harness.read(|setting, cx| {
            setting
                .new_group_input
                .as_ref()
                .is_some_and(|field| field.read(cx).value().is_empty())
        })
    });
    let state = harness.state();
    assert!(
        state
            .groups
            .iter()
            .any(|group| group.name == "Prod" && group.parent_id.is_none())
    );
    assert!(state.status.is_none());
}

#[gpui_kit::test]
fn the_new_group_clear_button_empties_the_field(cx: &mut TestAppContext) {
    let mut harness = harness(cx, FakeBackend::new());
    harness.wait_loaded();
    harness.settle();
    assert!(harness.visual.debug_bounds(NEW_GROUP_CLEAR_ID).is_none());

    type_into(&mut harness, NEW_GROUP_INPUT_ID, "Prod");
    harness.settle();
    assert!(
        harness.visual.debug_bounds(NEW_GROUP_CLEAR_ID).is_some(),
        "a filled field shows its clear button"
    );

    harness.click(NEW_GROUP_CLEAR_ID);
    harness.settle();
    assert!(harness.read(|setting, cx| {
        setting
            .new_group_input
            .as_ref()
            .is_some_and(|field| field.read(cx).value().is_empty())
    }));
    assert!(
        harness.visual.debug_bounds(NEW_GROUP_CLEAR_ID).is_none(),
        "the clear button hides once the field is empty"
    );
}

#[gpui_kit::test]
fn creates_a_subgroup_and_expands_its_parent(cx: &mut TestAppContext) {
    let backend = seeded(&[group("p", "prod", None)], &[]);
    backend.lock().collapsed = vec!["p".to_owned()];
    let mut harness = harness(cx, backend);
    harness.wait_loaded();
    assert!(harness.state().collapsed_keys.contains("p"));

    harness.edit(|setting, window, cx| {
        setting.start_subgroup("p", window, cx);
    });
    harness.settle();
    let state = harness.state();
    assert_eq!(state.subgroup_parent.as_deref(), Some("p"));
    assert!(!state.collapsed_keys.contains("p"), "the parent expands");

    type_into(&mut harness, &group_subgroup_input_id("p"), "web");
    harness.click(&group_subgroup_add_id("p"));
    harness.wait("the subgroup to be created", |harness| {
        harness.calls().contains(&"create:web:p".to_owned())
    });
    harness.wait("the subgroup draft to close", |harness| {
        harness.read(|setting, _| setting.state.subgroup_parent.is_none())
    });
    let state = harness.state();
    assert!(
        state
            .groups
            .iter()
            .any(|group| group.name == "web" && group.parent_id.as_deref() == Some("p"))
    );
}

#[gpui_kit::test]
fn rejects_a_separator_and_a_duplicate_sibling(cx: &mut TestAppContext) {
    let backend = seeded(
        &[group("p", "prod", None), group("w", "web", Some("p"))],
        &[],
    );
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    let started = harness.edit(|setting, window, cx| setting.add_group("a/b", None, window, cx));
    assert!(!started);
    let status = harness.state().status.expect("a validation message");
    assert!(status.destructive);
    assert!(status.message.contains('/'), "{}", status.message);
    assert!(
        !harness
            .calls()
            .iter()
            .any(|call| call.starts_with("create:"))
    );

    let started = harness.edit(|setting, window, cx| setting.add_group("prod", None, window, cx));
    assert!(!started);
    assert_eq!(
        harness.state().status.expect("a duplicate message").message,
        "Group already exists"
    );

    let started = harness
        .edit(|setting, window, cx| setting.add_group("web", Some("p".to_owned()), window, cx));
    assert!(!started);
    assert!(
        !harness
            .calls()
            .iter()
            .any(|call| call.starts_with("create:"))
    );

    assert_eq!(
        harness.read(|setting, _| {
            setting
                .state
                .name_problem(&setting.state.tree(), "web", Some("p"), Some("w"))
        }),
        None
    );
    assert_eq!(
        harness.read(|setting, _| setting.state.name_problem(
            &setting.state.tree(),
            "x/y",
            None,
            None
        )),
        Some(NameProblem::Separator)
    );
}

#[gpui_kit::test]
fn renames_inline_and_cancels_without_saving(cx: &mut TestAppContext) {
    let mut harness = harness(cx, seeded(&[group("p", "prod", None)], &[]));
    harness.wait_loaded();

    harness.edit(|setting, window, cx| setting.start_rename("p", window, cx));
    harness.settle();
    assert_eq!(harness.state().rename_group.as_deref(), Some("p"));
    replace_focused_text(&mut harness, "Production");
    harness.click(&group_rename_save_id("p"));
    harness.wait("the rename to save", |harness| {
        harness.calls().contains(&"rename:p:Production".to_owned())
    });
    let state = harness.state();
    assert_eq!(state.groups[0].name, "Production");
    assert!(state.rename_group.is_none());

    harness.edit(|setting, window, cx| setting.start_rename("p", window, cx));
    harness.settle();
    press(harness.visual, "escape");
    harness.settle();
    assert!(harness.state().rename_group.is_none());
    assert_eq!(
        harness
            .calls()
            .iter()
            .filter(|call| call.starts_with("rename:"))
            .count(),
        1,
        "Escape must not save the rename"
    );

    harness.edit(|setting, window, cx| setting.start_rename("p", window, cx));
    harness.settle();
    replace_focused_text(&mut harness, "");
    press(harness.visual, "enter");
    harness.settle();
    assert!(
        harness.state().rename_group.is_none(),
        "a blank name closes the draft"
    );
    assert_eq!(
        harness
            .calls()
            .iter()
            .filter(|call| call.starts_with("rename:"))
            .count(),
        1
    );
}

// ---------------------------------------------------------------------------
// Deleting

#[gpui_kit::test]
fn deletes_a_group_with_its_unfiltered_count(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None), group("w", "web", Some("p"))],
            &[
                profile("1", "alpha", Some("w")),
                profile("2", "beta", Some("w")),
                profile("3", "gamma", Some("p")),
            ],
        ),
    );
    harness.wait_loaded();
    harness.edit(|setting, _, cx| setting.set_query("alpha".to_owned(), cx));
    harness.settle();

    harness.edit(|setting, _, cx| setting.request_delete_group("w", cx));
    harness.wait("the delete confirmation", |harness| {
        harness.read(|setting, _| setting.state.pending_delete.is_some())
    });
    match harness.state().pending_delete.expect("a pending delete") {
        PendingDelete::Group(pending) => {
            assert_eq!(pending.id, "w");
            assert_eq!(pending.parent_path.as_deref(), Some("prod"));
            assert_eq!(
                pending.count, 2,
                "the count comes from the whole tree, not the search"
            );
        }
        other => panic!("expected a group delete, found {other:?}"),
    }
    harness.settle();
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_some());
    let description = harness.read(dialog::description);
    assert!(description.contains("2 saved connections"), "{description}");
    assert!(description.contains("prod"), "{description}");

    harness.click(DELETE_CONFIRM_ID);
    harness.wait("the group to be deleted", |harness| {
        harness.calls().contains(&"delete_group:w".to_owned())
    });
    harness.wait("the tree to update", |harness| {
        !harness.state().groups.iter().any(|group| group.id == "w")
    });
    let state = harness.state();
    assert!(
        state
            .profiles
            .iter()
            .filter(|profile| ["1", "2"].contains(&profile.id.as_str()))
            .all(|profile| profile.group_id.as_deref() == Some("p")),
        "the deleted group's profiles move to its parent"
    );
    assert!(state.pending_delete.is_none());
}

#[gpui_kit::test]
fn deletes_a_top_level_group_with_its_own_count(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None)],
            &[profile("1", "alpha", Some("p"))],
        ),
    );
    harness.wait_loaded();
    harness.edit(|setting, _, cx| setting.request_delete_group("p", cx));
    match harness.state().pending_delete.expect("a pending delete") {
        PendingDelete::Group(pending) => {
            assert!(pending.parent_path.is_none());
            assert_eq!(pending.count, 1);
        }
        other => panic!("expected a group delete, found {other:?}"),
    }
    let description = harness.read(dialog::description);
    assert!(description.contains("Ungrouped"), "{description}");
}

#[gpui_kit::test]
fn deletes_one_profile_and_warns_about_its_tunnel(cx: &mut TestAppContext) {
    let backend = seeded(
        &[group("p", "prod", None)],
        &[profile("1", "alpha", Some("p"))],
    );
    backend.lock().tunnels = vec![
        tunnel("t1", "Web tunnel", "1"),
        tunnel("t2", "Other tunnel", "2"),
    ];
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    harness.click(&profile_delete_id("1"));
    harness.wait("the delete confirmation", |harness| {
        harness.read(|setting, _| setting.state.pending_delete.is_some())
    });
    harness.settle();
    match harness.state().pending_delete.expect("a pending delete") {
        PendingDelete::Profiles(pending) => {
            assert_eq!(pending.ids, vec!["1".to_owned()]);
            assert!(pending.single());
            assert_eq!(pending.tunnel_count, 1);
            assert_eq!(pending.tunnel_names, vec!["Web tunnel".to_owned()]);
        }
        other => panic!("expected a profile delete, found {other:?}"),
    }
    let description = harness.read(dialog::description);
    assert!(description.contains("alpha"), "{description}");
    assert!(description.contains("Web tunnel"), "{description}");
    assert!(!description.contains("Other tunnel"), "{description}");

    harness.click(DELETE_CONFIRM_ID);
    harness.wait("the profile to be deleted", |harness| {
        harness.calls().contains(&"delete_profile:1".to_owned())
    });
    harness.wait("the row to leave", |harness| {
        harness.read(|setting, _| setting.state.profiles.is_empty())
    });
    assert!(harness.state().pending_delete.is_none());
}

#[gpui_kit::test]
fn a_successful_profile_delete_emits_profiles_deleted(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[],
            &[profile("1", "alpha", None), profile("2", "beta", None)],
        ),
    );
    harness.wait_loaded();

    harness.click(&profile_delete_id("1"));
    harness.wait("the delete confirmation", |harness| {
        harness.read(|setting, _| setting.state.pending_delete.is_some())
    });
    harness.click(DELETE_CONFIRM_ID);
    harness.wait("the profile to be deleted", |harness| {
        harness.read(|setting, _| setting.state.profiles.len() == 1)
    });
    assert!(
        harness
            .events
            .borrow()
            .contains(&ProfileGroupsEvent::ProfilesDeleted(vec!["1".to_owned()])),
        "the window must learn which profiles were deleted"
    );
    assert_eq!(harness.state().profiles[0].id, "2");
}

#[gpui_kit::test]
fn deletes_the_selected_profiles_in_one_batch(cx: &mut TestAppContext) {
    let backend = seeded(
        &[group("p", "prod", None)],
        &[
            profile("1", "alpha", Some("p")),
            profile("2", "beta", Some("p")),
            profile("3", "gamma", None),
        ],
    );
    backend.lock().tunnels = vec![tunnel("t1", "A tunnel", "1"), tunnel("t2", "B tunnel", "2")];
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    harness.click(&profile_select_id("1"));
    harness.click(&profile_select_id("2"));
    harness.settle();
    assert_eq!(harness.state().selected_ids.len(), 2);
    assert!(harness.visual.debug_bounds(SELECTION_BAR_ID).is_some());

    harness.click(DELETE_SELECTED_ID);
    harness.wait("the batch confirmation", |harness| {
        harness.read(|setting, _| setting.state.pending_delete.is_some())
    });
    match harness.state().pending_delete.expect("a pending delete") {
        PendingDelete::Profiles(pending) => {
            assert_eq!(pending.ids, vec!["1".to_owned(), "2".to_owned()]);
            assert!(!pending.single());
            assert_eq!(pending.tunnel_count, 2);
            let summary = summarize_names(&pending.tunnel_names);
            assert_eq!(summary, "A tunnel, B tunnel");
        }
        other => panic!("expected a profile delete, found {other:?}"),
    }
    let description = harness.read(dialog::description);
    assert!(description.contains("2 connections"), "{description}");
    assert!(description.contains("A tunnel, B tunnel"), "{description}");

    harness.click(DELETE_CONFIRM_ID);
    harness.wait("the batch delete", |harness| {
        harness.calls().contains(&"delete_profiles:1,2".to_owned())
    });
    harness.wait("the rows to leave", |harness| {
        harness.read(|setting, _| setting.state.profiles.len() == 1)
    });
    let state = harness.state();
    assert!(state.selected_ids.is_empty());
    assert_eq!(state.profiles[0].id, "3");
}

// ---------------------------------------------------------------------------
// Search, selection and collapse

#[gpui_kit::test]
fn search_folds_empty_groups_and_restores_the_saved_folds(cx: &mut TestAppContext) {
    let backend = seeded(
        &[group("p", "prod", None), group("d", "dev", None)],
        &[
            profile("1", "alpha", Some("p")),
            profile("2", "gamma", None),
        ],
    );
    backend.lock().collapsed = vec!["d".to_owned()];
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    harness.edit(|setting, _, cx| setting.set_query("alpha".to_owned(), cx));
    harness.settle();
    let state = harness.state();
    let folded = state.collapsed();
    assert!(!folded.contains("p"), "the matching group stays open");
    assert!(folded.contains("d"), "a group with no match folds");
    assert!(
        folded.contains(UNGROUPED_KEY),
        "the empty ungrouped card folds"
    );
    assert!(harness.visual.debug_bounds(EMPTY_SEARCH_ID).is_none());

    harness.edit(|setting, _, cx| setting.toggle_collapsed("p", cx));
    harness.settle();
    assert!(harness.state().collapsed().contains("p"));
    assert!(
        !harness
            .calls()
            .iter()
            .any(|call| call.starts_with("save_collapsed:")),
        "a fold during a search is not saved"
    );

    harness.edit(|setting, _, cx| setting.set_query(String::new(), cx));
    harness.settle();
    let saved = harness.state().collapsed();
    assert_eq!(saved, ["d".to_owned()].into_iter().collect::<HashSet<_>>());

    harness.edit(|setting, _, cx| setting.set_query("zzz".to_owned(), cx));
    harness.settle();
    assert!(harness.state().matched_profiles().is_empty());
    assert!(harness.visual.debug_bounds(EMPTY_SEARCH_ID).is_some());

    harness.edit(|setting, _, cx| setting.set_query(String::new(), cx));
    harness.click(&group_toggle_id("d"));
    harness.wait("the fold to save", |harness| {
        harness.calls().contains(&"save_collapsed:".to_owned())
    });
}

#[gpui_kit::test]
fn the_search_clear_button_empties_the_query(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None)],
            &[profile("1", "alpha", Some("p"))],
        ),
    );
    harness.wait_loaded();

    type_into(&mut harness, SEARCH_FIELD_ID, "alp");
    harness.settle();
    assert_eq!(harness.state().query, "alp");
    assert!(harness.visual.debug_bounds(SEARCH_CLEAR_ID).is_some());

    harness.click(SEARCH_CLEAR_ID);
    harness.settle();
    assert!(harness.state().query.is_empty());
    assert!(harness.read(|setting, cx| {
        setting
            .search_input
            .as_ref()
            .is_some_and(|field| field.read(cx).value().is_empty())
    }));
    assert!(harness.visual.debug_bounds(SEARCH_CLEAR_ID).is_none());
}

#[gpui_kit::test]
fn selects_every_match_and_prunes_the_selection_on_filter_change(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None)],
            &[
                profile("1", "alpha", Some("p")),
                profile("2", "alpine", Some("p")),
                profile("3", "beta", None),
            ],
        ),
    );
    harness.wait_loaded();

    type_into(&mut harness, SEARCH_FIELD_ID, "alp");
    harness.settle();
    assert_eq!(
        harness.state().unselected_match_ids(),
        vec!["1".to_owned(), "2".to_owned()]
    );
    harness.click(SELECT_MATCHES_ID);
    harness.settle();
    assert_eq!(harness.state().selected_ids.len(), 2);
    assert!(
        harness.state().unselected_match_ids().is_empty(),
        "selecting every match disables the button"
    );

    harness.edit(|setting, _, cx| setting.set_query("alpha".to_owned(), cx));
    harness.settle();
    assert_eq!(
        harness.state().selected_ids,
        ["1".to_owned()].into_iter().collect::<HashSet<_>>()
    );

    harness.click(CLEAR_SELECTION_ID);
    harness.settle();
    assert!(harness.state().selected_ids.is_empty());
}

// ---------------------------------------------------------------------------
// Moves

#[gpui_kit::test]
fn moves_profiles_before_a_target_and_to_the_end_of_a_group(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None), group("d", "dev", None)],
            &[
                profile("1", "alpha", Some("p")),
                profile("2", "beta", Some("p")),
                profile("3", "gamma", Some("d")),
            ],
        ),
    );
    harness.wait_loaded();

    harness.edit(|setting, _, cx| {
        setting.move_profiles_drop(
            &["3".to_owned()],
            ProfileGroupsDropTarget::Profile("2".to_owned()),
            cx,
        );
    });
    harness.wait("the move to be saved", |harness| {
        harness.calls().contains(&"move_profiles:3:p:2".to_owned())
    });
    let ids = harness.read(|setting, _| {
        setting
            .state
            .profiles
            .iter()
            .map(|profile| (profile.id.clone(), profile.group_id.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        ids,
        vec![
            ("1".to_owned(), Some("p".to_owned())),
            ("3".to_owned(), Some("p".to_owned())),
            ("2".to_owned(), Some("p".to_owned())),
        ]
    );

    harness.edit(|setting, _, cx| {
        setting.move_profiles_drop(
            &["1".to_owned()],
            ProfileGroupsDropTarget::Group("d".to_owned()),
            cx,
        );
    });
    harness.wait("the second move", |harness| {
        harness
            .calls()
            .contains(&"move_profiles:1:d:none".to_owned())
    });
    let ids = harness.read(|setting, _| {
        setting
            .state
            .profiles
            .iter()
            .map(|profile| profile.id.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(ids, vec!["3", "2", "1"]);
}

#[gpui_kit::test]
fn moves_the_selected_profiles_together(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None), group("d", "dev", None)],
            &[
                profile("1", "alpha", Some("p")),
                profile("2", "beta", Some("p")),
                profile("3", "gamma", Some("d")),
            ],
        ),
    );
    harness.wait_loaded();
    harness.click(&profile_select_id("1"));
    harness.click(&profile_select_id("2"));
    harness.settle();

    let selected = harness.read(|setting, _| setting.state.selected_in_list_order());
    assert_eq!(selected, vec!["1".to_owned(), "2".to_owned()]);
    harness.edit(|setting, _, cx| {
        setting.move_profiles_drop(
            &selected,
            ProfileGroupsDropTarget::Group("d".to_owned()),
            cx,
        );
    });
    harness.wait("the batch move", |harness| {
        harness
            .calls()
            .contains(&"move_profiles:1,2:d:none".to_owned())
    });
    let ids = harness.read(|setting, _| {
        setting
            .state
            .profiles
            .iter()
            .map(|profile| (profile.id.clone(), profile.group_id.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        ids,
        vec![
            ("3".to_owned(), Some("d".to_owned())),
            ("1".to_owned(), Some("d".to_owned())),
            ("2".to_owned(), Some("d".to_owned())),
        ]
    );
}

#[gpui_kit::test]
fn skips_a_move_that_changes_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None)],
            &[
                profile("1", "alpha", Some("p")),
                profile("2", "beta", Some("p")),
            ],
        ),
    );
    harness.wait_loaded();

    harness.edit(|setting, _, cx| {
        setting.move_profiles_drop(
            &["2".to_owned()],
            ProfileGroupsDropTarget::Group("p".to_owned()),
            cx,
        );
    });
    harness.edit(|setting, _, cx| {
        setting.move_profiles_drop(
            &["1".to_owned()],
            ProfileGroupsDropTarget::Profile("1".to_owned()),
            cx,
        );
    });
    harness.settle();
    assert!(
        !harness
            .calls()
            .iter()
            .any(|call| call.starts_with("move_profiles:")),
        "neither move should reach the backend: {:?}",
        harness.calls()
    );
}

#[gpui_kit::test]
fn moves_a_group_under_another_and_back_to_the_top(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(&[group("p", "prod", None), group("d", "dev", None)], &[]),
    );
    harness.wait_loaded();

    harness.edit(|setting, window, cx| {
        setting.move_group_drop(
            "d",
            ProfileGroupsDropTarget::Group("p".to_owned()),
            window,
            cx,
        );
    });
    harness.wait("the group to move", |harness| {
        harness.calls().contains(&"move_group:d:p".to_owned())
    });
    assert_eq!(
        harness
            .state()
            .groups
            .iter()
            .find(|group| group.id == "d")
            .and_then(|group| group.parent_id.clone()),
        Some("p".to_owned())
    );

    harness.edit(|setting, window, cx| {
        setting.move_group_drop("d", ProfileGroupsDropTarget::Root, window, cx);
    });
    harness.wait("the group to return to the top", |harness| {
        harness.calls().contains(&"move_group:d:none".to_owned())
    });
    assert_eq!(
        harness
            .state()
            .groups
            .iter()
            .find(|group| group.id == "d")
            .and_then(|group| group.parent_id.clone()),
        None
    );
}

#[gpui_kit::test]
fn rejects_a_group_cycle_and_a_sibling_duplicate(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[
                group("p", "prod", None),
                group("d", "dev", Some("p")),
                group("x", "web", None),
                group("w", "web", Some("p")),
            ],
            &[],
        ),
    );
    harness.wait_loaded();

    harness.edit(|setting, window, cx| {
        setting.move_group_drop(
            "p",
            ProfileGroupsDropTarget::Group("d".to_owned()),
            window,
            cx,
        );
    });
    harness.edit(|setting, window, cx| {
        setting.move_group_drop(
            "x",
            ProfileGroupsDropTarget::Group("p".to_owned()),
            window,
            cx,
        );
    });
    harness.settle();
    assert!(
        !harness
            .calls()
            .iter()
            .any(|call| call.starts_with("move_group:")),
        "a cycle and a duplicate must not reach the backend: {:?}",
        harness.calls()
    );
    assert_eq!(
        harness.state().status.expect("a duplicate message").message,
        "Group already exists"
    );
}

// ---------------------------------------------------------------------------
// Busy states, Escape and events

#[gpui_kit::test]
fn a_group_command_holds_the_page_open_until_it_answers(cx: &mut TestAppContext) {
    let mut harness = harness(cx, seeded(&[group("p", "prod", None)], &[]));
    harness.wait_loaded();
    let gate = harness.backend.gate("create_group");

    harness.edit(|setting, window, cx| {
        setting.add_group("Prod", None, window, cx);
    });
    let state = harness.state();
    assert!(state.group_busy);
    assert!(!harness.read(|setting, _| setting.can_close()));

    let started = harness.edit(|setting, window, cx| setting.add_group("Other", None, window, cx));
    assert!(!started, "a second group command is refused while busy");
    harness.click(&group_add_subgroup_id("p"));
    harness.click(&group_rename_id("p"));
    harness.click(&group_delete_id("p"));
    let state = harness.state();
    assert!(
        state.subgroup_parent.is_none() && state.rename_group.is_none(),
        "the group actions are disabled while a command runs"
    );
    assert!(
        state.pending_delete.is_none(),
        "the delete action is disabled while a command runs"
    );
    harness.settle();
    assert_eq!(
        harness
            .calls()
            .iter()
            .filter(|call| call.starts_with("create:"))
            .count(),
        1
    );

    gate.send(()).expect("the gate sender");
    harness.wait("the group command to finish", |harness| {
        !harness.state().group_busy
    });
    assert!(harness.read(|setting, _| setting.can_close()));
}

#[gpui_kit::test]
fn a_batch_delete_holds_the_page_open_until_it_answers(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[],
            &[profile("1", "alpha", None), profile("2", "beta", None)],
        ),
    );
    harness.wait_loaded();
    harness.click(&profile_select_id("1"));
    harness.click(&profile_select_id("2"));
    harness.settle();
    harness.edit(|setting, _, cx| setting.request_delete_selected(cx));
    harness.wait("the batch confirmation", |harness| {
        harness.read(|setting, _| setting.state.pending_delete.is_some())
    });
    let gate = harness.backend.gate("delete_profiles");
    harness.edit(|setting, window, cx| setting.confirm_delete(window, cx));
    assert!(harness.state().selection_busy);
    assert!(!harness.read(|setting, _| setting.can_close()));
    gate.send(()).expect("the gate sender");
    harness.wait("the batch to finish", |harness| {
        !harness.state().selection_busy
    });
    assert!(harness.read(|setting, _| setting.can_close()));
}

#[gpui_kit::test]
fn escape_dismisses_the_dialog_and_inline_drafts_first(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        seeded(
            &[group("p", "prod", None)],
            &[profile("1", "alpha", Some("p"))],
        ),
    );
    harness.wait_loaded();

    harness.edit(|setting, _, cx| setting.request_delete_group("p", cx));
    assert!(harness.read(|setting, _| setting.dialog_open()));
    assert!(harness.edit(|setting, window, cx| { setting.dismiss_dialog(window, cx) }));
    assert!(!harness.read(|setting, _| setting.dialog_open()));

    harness.edit(|setting, window, cx| setting.start_rename("p", window, cx));
    assert!(harness.read(|setting, _| setting.dialog_open()));
    press(harness.visual, "escape");
    harness.settle();
    assert!(harness.state().rename_group.is_none());
    assert!(!harness.read(|setting, _| setting.dialog_open()));
    assert!(harness.read(|setting, _| setting.open));

    harness.edit(|setting, window, cx| setting.start_subgroup("p", window, cx));
    assert!(harness.edit(|setting, window, cx| { setting.dismiss_dialog(window, cx) }));
    assert!(harness.state().subgroup_parent.is_none());
    assert!(!harness.edit(|setting, window, cx| { setting.dismiss_dialog(window, cx) }));
}

#[gpui_kit::test]
fn emits_connect_and_edit_events_for_a_profile_row(cx: &mut TestAppContext) {
    let mut harness = harness(cx, seeded(&[], &[profile("1", "alpha", None)]));
    harness.wait_loaded();

    harness.click(&profile_connect_id("1"));
    harness.click(&profile_edit_id("1"));
    harness.settle();
    assert_eq!(
        *harness.events.borrow(),
        vec![
            ProfileGroupsEvent::ConnectProfile("1".to_owned()),
            ProfileGroupsEvent::EditProfile("1".to_owned()),
        ]
    );
}

#[gpui_kit::test]
fn reports_a_failed_load(cx: &mut TestAppContext) {
    let backend = seeded(&[group("p", "prod", None)], &[]);
    backend.fail("list_groups", "the database is locked");
    let mut harness = harness(cx, backend);
    harness.wait_loaded();
    let state = harness.state();
    assert_eq!(state.load_error.as_deref(), Some("the database is locked"));
    harness.settle();
    assert!(harness.visual.debug_bounds(LOAD_ERROR_ID).is_some());
}

#[gpui_kit::test]
fn reports_a_failed_fold_save_as_a_toast(cx: &mut TestAppContext) {
    let backend = seeded(&[group("p", "prod", None)], &[]);
    backend.fail("save_collapsed_keys", "the disk is full");
    let mut harness = harness(cx, backend);
    harness.wait_loaded();

    harness.click(&group_toggle_id("p"));
    harness.wait("the fold save to fail", |harness| {
        harness.read(|setting, _| {
            setting
                .state
                .status
                .as_ref()
                .is_some_and(|status| status.message.contains("the disk is full"))
        })
    });
    let status = harness.state().status.expect("a save failure");
    assert!(status.destructive);
    assert!(
        harness.events.borrow().iter().any(|event| matches!(
            event,
            ProfileGroupsEvent::Toast {
                destructive: true,
                ..
            }
        )),
        "the failure is forwarded as a toast"
    );
}
