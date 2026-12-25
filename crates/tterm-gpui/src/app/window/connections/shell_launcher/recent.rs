//! Recent saved and temporary connections for one opening of the new-tab menu.

use std::sync::Arc;

use std::collections::HashMap;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, Context, Entity, PromptLevel, Task, WeakEntity, Window};
use tterm_core::connections::profile_recents::RecentProfile;
use tterm_core::connections::quick_connect::{
    QUICK_CONNECT_RECENTS_LIMIT, QuickConnectEndpoint, format_endpoint,
};
use tterm_core::connections::quick_connect_recents::{
    RecentQuickConnectTarget, clear_recent_quick_connect_targets,
    forget_recent_quick_connect_target,
};
use tterm_core::i18n::{
    keys,
    translate::{TranslationKey, TranslationRequest},
};
use tterm_core::profiles::launch::SavedProfileSummary;
use tterm_core::services::AppServices;

use super::{Locale, Prototype};

type Profiles = Vec<SavedProfileSummary>;

/// How many recents the launcher lists, matching `RECENT_ITEMS_LIMIT` in
/// `src/components/NewTabLauncher/launcherItems.ts`.
const RECENT_ITEMS_LIMIT: usize = 8;

/// One row of the Recent submenu: a temporary or a saved connection.
#[derive(Debug, PartialEq, Eq)]
enum RecentEntry {
    Quick(RecentQuickConnectTarget),
    Saved(SavedProfileSummary),
}

/// What one opening of the Recent submenu shows: the merged rows, and the
/// temporary history its forget and clear actions manage. The actions cover
/// every stored target, including one the merged eight rows did not reach, so
/// the clear confirmation counts what it removes.
struct RecentMenuData {
    rows: Vec<RecentEntry>,
    quick: Vec<RecentQuickConnectTarget>,
}

/// Merges both histories, newest first and at most [`RECENT_ITEMS_LIMIT`]
/// rows. Quick entries come first before the stable sort, so a quick row and a
/// saved row used at the same millisecond keep the WebView's order.
fn recent_entries(
    profiles: Profiles,
    recents: Vec<RecentProfile>,
    quick: Vec<RecentQuickConnectTarget>,
) -> Vec<RecentEntry> {
    let mut profiles: HashMap<_, _> = profiles
        .into_iter()
        .map(|row| (row.id.clone(), row))
        .collect();
    // The storage already orders the file newest first, so this only enforces
    // the launcher's own limit on what it was handed.
    let quick = quick
        .into_iter()
        .take(QUICK_CONNECT_RECENTS_LIMIT)
        .map(|target| (target.last_used_at, RecentEntry::Quick(target)));
    // A recent whose profile was deleted since is left out.
    let saved = recents.into_iter().filter_map(|row| {
        profiles
            .remove(&row.profile_id)
            .map(|profile| (row.last_used_at, RecentEntry::Saved(profile)))
    });
    let mut entries: Vec<_> = quick.chain(saved).collect();
    entries.sort_by_key(|(last_used_at, _)| std::cmp::Reverse(*last_used_at));
    entries
        .into_iter()
        .take(RECENT_ITEMS_LIMIT)
        .map(|(_, entry)| entry)
        .collect()
}

fn recent_menu_data(
    profiles: Profiles,
    recents: Vec<RecentProfile>,
    quick: Vec<RecentQuickConnectTarget>,
) -> RecentMenuData {
    let managed = quick
        .iter()
        .take(QUICK_CONNECT_RECENTS_LIMIT)
        .cloned()
        .collect();
    RecentMenuData {
        rows: recent_entries(profiles, recents, quick),
        quick: managed,
    }
}

/// The quick row's endpoint chain: each jump host then the target, printed as
/// `format_endpoint` prints them. Forgetting and opening both name the whole
/// chain, never a label that a saved connection could share.
fn quick_endpoint(target: &RecentQuickConnectTarget) -> String {
    let endpoint = |username: &str, host: &str, port: u16| {
        format_endpoint(&QuickConnectEndpoint {
            username: Some(username.to_owned()),
            host: host.to_owned(),
            port: Some(port),
        })
    };
    let mut parts: Vec<String> = target
        .jump_hosts
        .iter()
        .map(|jump| endpoint(&jump.username, &jump.host, jump.port))
        .collect();
    parts.push(endpoint(&target.username, &target.host, target.port));
    parts.join(" → ")
}

/// The quick row's label: the endpoint chain and the localized kind that keeps
/// it distinct from a saved profile with the same name or endpoint.
fn quick_label(target: &RecentQuickConnectTarget, kind: &str) -> String {
    format!("{} · {kind}", quick_endpoint(target))
}

pub(super) fn text(locale: &Entity<Locale>, key: TranslationKey, cx: &App) -> String {
    locale
        .read(cx)
        .text(key)
        .unwrap_or_else(|_| key.as_str().to_owned())
}

/// Translates a key whose template counts its subjects, filling `{{count}}`.
fn counted_text(locale: &Entity<Locale>, key: TranslationKey, count: usize, cx: &App) -> String {
    locale
        .read(cx)
        .translate(TranslationRequest::new(key).count(count as f64))
        .unwrap_or_else(|_| key.as_str().to_owned())
}

/// The state the Recent submenu needs after a row is chosen: the owner that
/// opens a connection or shows a failure, and the locale and services the
/// writes use.
#[derive(Clone)]
struct MenuContext {
    owner: WeakEntity<Prototype>,
    locale: Entity<Locale>,
    services: Arc<AppServices>,
}

/// Rebuilds only the child menu when the read finishes, leaving the shell selection intact.
pub(super) fn submenu(
    menu: PopupMenu,
    owner: &WeakEntity<Prototype>,
    locale: &Entity<Locale>,
    services: &Arc<AppServices>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let label = text(locale, keys::QUICK_CONNECT_SECTIONS_RECENT, cx);
    let context = MenuContext {
        owner: owner.clone(),
        locale: locale.clone(),
        services: services.clone(),
    };
    menu.submenu(label, window, cx, move |menu, window, cx| {
        let loading = text(&context.locale, keys::SAVED_CONNECTIONS_LOADING, cx);
        let task = load(&context.services, cx);
        let context = context.clone();
        cx.spawn_in(window, async move |child, cx| {
            let result = task.await;
            let _ = child.update_in(cx, |child, window, cx| {
                child.rebuild(window, cx, |menu, _, cx| {
                    let data = match result {
                        Ok(data) => data,
                        Err(error) => {
                            eprintln!("tterm-gpui: failed to load recent connections: {error}");
                            return menu.label(text(
                                &context.locale,
                                keys::SAVED_CONNECTIONS_LOAD_FAILED,
                                cx,
                            ));
                        }
                    };
                    fill_recent_menu(menu, data, &context, cx)
                });
            });
        })
        .detach();
        menu.label(loading)
    })
}

/// Lists the merged rows, then the actions that only touch the temporary
/// quick history. A forget row names the endpoint and jump chain the file
/// stores, so a saved profile or another route with a similar label is never
/// touched.
fn fill_recent_menu(
    mut menu: PopupMenu,
    data: RecentMenuData,
    context: &MenuContext,
    cx: &App,
) -> PopupMenu {
    let RecentMenuData { rows, quick } = data;
    if rows.is_empty() && quick.is_empty() {
        return menu.label(text(&context.locale, keys::SAVED_CONNECTIONS_NO_RECENT, cx));
    }
    let quick_kind = text(&context.locale, keys::QUICK_CONNECT_RECENT_KIND, cx);
    for row in rows {
        menu = match row {
            // A stored target opens through the same path the
            // launcher's typed quick connection uses.
            RecentEntry::Quick(target) => {
                let owner = context.owner.clone();
                let item = PopupMenuItem::new(quick_label(&target, &quick_kind));
                menu.item(item.on_click(move |_, window, app| {
                    let _ =
                        owner.update(app, |this, cx| open_quick(this, target.clone(), window, cx));
                }))
            }
            RecentEntry::Saved(row) => {
                let owner = context.owner.clone();
                let item = PopupMenuItem::new(format!("{} · {}", row.name, row.endpoint()));
                menu.item(item.on_click(move |_, window, app| {
                    let _ = owner.update(app, |this, cx| confirm(this, row.id.clone(), window, cx));
                }))
            }
        };
    }
    let count = quick.len();
    if count == 0 {
        return menu;
    }
    // The actions can double an already full list, so the submenu scrolls
    // instead of clipping its last row on a short window.
    menu = menu.scrollable(true).separator();
    let forget = text(&context.locale, keys::QUICK_CONNECT_FORGET_RECENT, cx);
    for target in quick {
        let owner = context.owner.clone();
        // Each row names both the action and the endpoint, so it still reads
        // as a removal when a screen reader announces it on its own.
        let item = PopupMenuItem::new(format!("{forget} · {}", quick_endpoint(&target)));
        menu = menu.item(item.on_click(move |_, window, app| {
            let target = target.clone();
            let _ = owner.update(app, |this, cx| {
                forget_quick_recent(this, target, window, cx)
            });
        }));
    }
    menu = menu.separator();
    let clear = PopupMenuItem::new(text(
        &context.locale,
        keys::QUICK_CONNECT_CLEAR_QUICK_RECENTS,
        cx,
    ));
    let owner = context.owner.clone();
    menu.item(clear.on_click(move |_, window, app| {
        let _ = owner.update(app, |this, cx| clear_quick_recents(this, count, window, cx));
    }))
}

/// Forgets one temporary target without blocking the window. The menu closes
/// on the click, so the next opening reads the file again; a failed write is
/// shown instead of being reported as success.
fn forget_quick_recent(
    this: &mut Prototype,
    target: RecentQuickConnectTarget,
    window: &mut Window,
    cx: &mut Context<Prototype>,
) {
    let runtime = this.factory.sessions.services().shared.runtime.clone();
    let task = runtime.spawn_blocking(move || forget_recent_quick_connect_target(&target));
    cx.spawn_in(window, async move |this, cx| {
        let result = match task.await {
            Ok(result) => result,
            Err(error) => Err(format!("The quick history worker stopped: {error}")),
        };
        if let Err(error) = result {
            eprintln!("tterm-gpui: failed to forget a recent quick connection: {error}");
            let _ = this.update_in(cx, |this, window, cx| {
                show_mutation_failure(
                    this,
                    keys::QUICK_CONNECT_FORGET_QUICK_RECENT_FAILED,
                    &error,
                    window,
                    cx,
                )
            });
        }
    })
    .detach();
}

/// Asks before clearing, then removes every temporary target. Saved profiles
/// and saved recents are separate stores and keep their rows.
fn clear_quick_recents(
    this: &mut Prototype,
    count: usize,
    window: &mut Window,
    cx: &mut Context<Prototype>,
) {
    let title = text(
        &this.ui.locale,
        keys::QUICK_CONNECT_CLEAR_QUICK_RECENTS_TITLE,
        cx,
    );
    let description = counted_text(
        &this.ui.locale,
        keys::QUICK_CONNECT_CLEAR_QUICK_RECENTS_DESCRIPTION,
        count,
        cx,
    );
    let cancel = text(&this.ui.locale, keys::COMMON_CANCEL, cx);
    let clear = text(&this.ui.locale, keys::QUICK_CONNECT_CLEAR_RECENTS, cx);
    let answer = window.prompt(
        PromptLevel::Warning,
        &title,
        Some(&description),
        &[cancel.as_str(), clear.as_str()],
        cx,
    );
    let runtime = this.factory.sessions.services().shared.runtime.clone();
    cx.spawn_in(window, async move |this, cx| {
        if !matches!(answer.await, Ok(1)) {
            return;
        }
        let task = runtime.spawn_blocking(clear_recent_quick_connect_targets);
        let result = match task.await {
            Ok(result) => result,
            Err(error) => Err(format!("The quick history worker stopped: {error}")),
        };
        if let Err(error) = result {
            eprintln!("tterm-gpui: failed to clear the recent quick connections: {error}");
            let _ = this.update_in(cx, |this, window, cx| {
                show_mutation_failure(
                    this,
                    keys::QUICK_CONNECT_CLEAR_QUICK_RECENTS_FAILED,
                    &error,
                    window,
                    cx,
                )
            });
        }
    })
    .detach();
}

/// Tells the user the history was left as it was. The translated sentence is
/// the message and the store's own error is the detail, so the screen never
/// shows a removed row for a write that failed.
fn show_mutation_failure(
    this: &Prototype,
    key: TranslationKey,
    detail: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let message = text(&this.ui.locale, key, cx);
    let ok = text(&this.ui.locale, keys::COMMON_CLOSE, cx);
    drop(window.prompt(
        PromptLevel::Warning,
        &message,
        Some(detail),
        &[ok.as_str()],
        cx,
    ));
}

fn load(
    services: &AppServices,
    cx: &mut Context<PopupMenu>,
) -> Task<Result<RecentMenuData, String>> {
    #[cfg(test)]
    if cx.try_global::<ProductionHistory>().is_some() {
        return load_from_storage(services, cx);
    }
    #[cfg(test)]
    return Task::ready(Ok(cx
        .try_global::<Fixture>()
        .map(|data| recent_menu_data(data.rows.clone(), data.recents.clone(), data.quick.clone()))
        .unwrap_or_else(|| RecentMenuData {
            rows: Vec::new(),
            quick: Vec::new(),
        })));
    #[cfg(not(test))]
    load_from_storage(services, cx)
}

/// Reads both histories from the stores the app uses. The in-memory fixture
/// above only substitutes data a test installed; a disk regression that opts
/// into the production history reaches this same path.
fn load_from_storage(
    services: &AppServices,
    cx: &mut Context<PopupMenu>,
) -> Task<Result<RecentMenuData, String>> {
    use tterm_core::connections::profile_recents::read_recent_profiles;
    use tterm_core::connections::quick_connect_recents::load_recent_quick_connect_targets;
    use tterm_core::profiles::launch::load_saved_profile_summaries;

    let task = services.shared.runtime.spawn_blocking(|| {
        let recents = read_recent_profiles()?;
        // A history this file cannot read must not hide the saved recents, so
        // it is logged and read as empty rather than failing the whole list.
        let quick = load_recent_quick_connect_targets().unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to load recent quick connections: {error}");
            Vec::new()
        });
        Ok(recent_menu_data(
            load_saved_profile_summaries()?,
            recents,
            quick,
        ))
    });
    cx.spawn(async move |_, _| task.await.map_err(|error| error.to_string())?)
}

/// Opens a stored temporary target through the quick-connect path. The target
/// already carries the endpoint and the jump hosts, so the row's label is
/// never parsed, no saved profile is looked up, and nothing is written.
fn open_quick(
    this: &mut Prototype,
    target: RecentQuickConnectTarget,
    window: &mut Window,
    cx: &mut Context<Prototype>,
) {
    if this
        .open_quick_connection(target.connection(), window, cx)
        .is_none()
    {
        eprintln!("tterm-gpui: failed to open the recent quick connection");
    }
}

pub(super) fn confirm(
    this: &mut Prototype,
    id: String,
    window: &mut Window,
    cx: &mut Context<Prototype>,
) {
    #[cfg(test)]
    if cx.has_global::<Fixture>() {
        cx.global_mut::<Fixture>().confirmed = Some(id);
        return;
    }
    let task = this.open_saved_profile(id, window, cx);
    cx.spawn_in(window, async move |this, cx| {
        if let Err(error) = task.await {
            eprintln!("tterm-gpui: failed to open recent connection: {error}");
            let _ = this.update_in(cx, |this, window, cx| {
                let message = text(&this.ui.locale, keys::SAVED_CONNECTIONS_OPEN_FAILED, cx);
                let ok = text(&this.ui.locale, keys::COMMON_CLOSE, cx);
                drop(window.prompt(PromptLevel::Warning, &message, None, &[ok.as_str()], cx));
            });
        }
    })
    .detach();
}

#[cfg(test)]
struct ProductionHistory;

#[cfg(test)]
impl gpui_kit::Global for ProductionHistory {}

/// Reads the next Recent menu from the production database and histories
/// instead of the in-memory fixture. Only an isolated test process should use
/// this, because the config and database directories are process-global.
#[cfg(test)]
pub(in crate::app::window) fn use_production_history(cx: &mut App) {
    cx.set_global(ProductionHistory);
}

#[cfg(test)]
pub(in crate::app::window) struct Fixture {
    rows: Profiles,
    recents: Vec<RecentProfile>,
    quick: Vec<RecentQuickConnectTarget>,
    confirmed: Option<String>,
}

#[cfg(test)]
impl gpui_kit::Global for Fixture {}

#[cfg(test)]
impl Fixture {
    pub(super) fn profiles(cx: &App) -> Profiles {
        cx.try_global::<Self>()
            .map(|data| data.rows.clone())
            .unwrap_or_default()
    }
    pub(super) fn recents(cx: &App) -> Vec<RecentProfile> {
        cx.try_global::<Self>()
            .map(|data| data.recents.clone())
            .unwrap_or_default()
    }
    pub(in crate::app::window) fn install(cx: &mut App, rows: Profiles) {
        let recents = rows
            .iter()
            .map(|row| RecentProfile {
                profile_id: row.id.clone(),
                last_used_at: 1,
            })
            .collect();
        Self::install_with_quick(cx, rows, recents, Vec::new());
    }
    pub(in crate::app::window) fn install_with_recents(
        cx: &mut App,
        rows: Profiles,
        recents: Vec<RecentProfile>,
    ) {
        Self::install_with_quick(cx, rows, recents, Vec::new());
    }
    /// Installs both histories. A test that does not name the quick history
    /// gets an empty one, so it never reads the real file.
    pub(in crate::app::window) fn install_with_quick(
        cx: &mut App,
        rows: Profiles,
        recents: Vec<RecentProfile>,
        quick: Vec<RecentQuickConnectTarget>,
    ) {
        cx.set_global(Self {
            rows,
            recents,
            quick,
            confirmed: None,
        });
    }
    pub(in crate::app::window) fn confirmed(cx: &App) -> Option<String> {
        cx.try_global::<Self>()
            .and_then(|data| data.confirmed.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::connections::quick_connect_recents::RecentQuickConnectJump;
    use tterm_core::profiles::launch::SavedSshProfileSummary;

    fn saved(id: &str, name: &str, host: &str) -> SavedProfileSummary {
        SavedProfileSummary::from(SavedSshProfileSummary {
            id: id.into(),
            name: name.into(),
            username: Some("deploy".into()),
            host: Some(host.into()),
            port: Some(2222),
            group_path: None,
            auth_method: None,
            use_jump_host: None,
            jump_hosts: Vec::new(),
        })
    }

    fn quick(host: &str, last_used_at: i64) -> RecentQuickConnectTarget {
        RecentQuickConnectTarget::new("deploy", host, 2222, last_used_at)
    }

    /// Names each row by its source, so the merge order can be asserted.
    fn describe(entries: Vec<RecentEntry>) -> Vec<String> {
        entries
            .into_iter()
            .map(|entry| match entry {
                RecentEntry::Quick(target) => format!("quick:{}", target.host),
                RecentEntry::Saved(row) => format!("saved:{}", row.id),
            })
            .collect()
    }

    #[test]
    fn newest_eight_surviving_distinct_profiles_keep_their_stable_ids() {
        let profiles = (0..12)
            .map(|n| {
                SavedProfileSummary::from(SavedSshProfileSummary {
                    id: n.to_string(),
                    name: "same".into(),
                    host: None,
                    port: None,
                    username: None,
                    group_path: None,
                    auth_method: None,
                    use_jump_host: None,
                    jump_hosts: Vec::new(),
                })
            })
            .collect();
        let recent = |id: usize, time| RecentProfile {
            profile_id: id.to_string(),
            last_used_at: time,
        };
        let mut history = vec![recent(99, 200), recent(2, 90), recent(4, 90), recent(2, 89)];
        history.extend((0..10).map(|n| recent(n, n as i64)));
        let ids: Vec<_> = recent_entries(profiles, history, Vec::new())
            .into_iter()
            .map(|entry| match entry {
                RecentEntry::Saved(row) => row.id,
                RecentEntry::Quick(_) => panic!("the quick history is empty"),
            })
            .collect();
        assert_eq!(ids, ["2", "4", "9", "8", "7", "6", "5", "3"]);
    }

    #[test]
    fn recent_submenu_excludes_unused_saved_profiles() {
        let web = saved("web", "Production web", "web.example");
        let db = saved("db", "Database", "db.example");
        let recents = vec![RecentProfile {
            profile_id: "web".into(),
            last_used_at: 2,
        }];
        let rows = recent_entries(vec![web.clone(), db], recents, Vec::new());
        assert_eq!(rows, vec![RecentEntry::Saved(web)]);
    }

    #[test]
    fn a_stored_quick_target_is_a_typed_row_with_its_endpoint() {
        let target = quick("quick.example", 5);
        let rows = recent_entries(Vec::new(), Vec::new(), vec![target.clone()]);
        assert_eq!(rows, vec![RecentEntry::Quick(target.clone())]);
        assert_eq!(
            quick_label(&target, "Quick connection"),
            "deploy@quick.example:2222 · Quick connection"
        );
        let default_port = RecentQuickConnectTarget::new("deploy", "quick.example", 22, 5);
        assert_eq!(
            quick_label(&default_port, "Quick connection"),
            "deploy@quick.example · Quick connection"
        );
        let mut jumped = quick("inner.example", 5);
        jumped.jump_hosts.push(RecentQuickConnectJump {
            username: "bastion".into(),
            host: "jump.example".into(),
            port: 2222,
        });
        assert_eq!(
            quick_label(&jumped, "Quick connection"),
            "bastion@jump.example:2222 → deploy@inner.example:2222 · Quick connection"
        );
    }

    #[test]
    fn quick_and_saved_rows_interleave_by_last_use_with_quick_first_on_a_tie() {
        let profiles = vec![
            saved("new", "New", "new.example"),
            saved("old", "Old", "old.example"),
        ];
        let recents = vec![
            RecentProfile {
                profile_id: "new".into(),
                last_used_at: 10,
            },
            RecentProfile {
                profile_id: "old".into(),
                last_used_at: 5,
            },
        ];
        let rows = recent_entries(
            profiles,
            recents,
            vec![quick("tied.example", 10), quick("middle.example", 7)],
        );
        assert_eq!(
            describe(rows),
            [
                "quick:tied.example",
                "saved:new",
                "quick:middle.example",
                "saved:old"
            ]
        );
    }

    #[test]
    fn the_merged_list_keeps_at_most_eight_rows() {
        let profiles = (0..6)
            .map(|n| saved(&format!("s{n}"), "Saved", "saved.example"))
            .collect();
        let recents = (0..6)
            .map(|n| RecentProfile {
                profile_id: format!("s{n}"),
                last_used_at: 100 - n,
            })
            .collect();
        let quick = (0..6)
            .map(|n| quick(&format!("q{n}.example"), 200 - n))
            .collect();
        let rows = recent_entries(profiles, recents, quick);
        assert_eq!(
            describe(rows),
            [
                "quick:q0.example",
                "quick:q1.example",
                "quick:q2.example",
                "quick:q3.example",
                "quick:q4.example",
                "quick:q5.example",
                "saved:s0",
                "saved:s1"
            ]
        );
    }

    #[test]
    fn only_the_first_eight_quick_targets_reach_the_menu() {
        let quick = (0..12)
            .map(|n| quick(&format!("q{n}.example"), 100 - n))
            .collect();
        let rows = recent_entries(Vec::new(), Vec::new(), quick);
        assert_eq!(
            describe(rows),
            [
                "quick:q0.example",
                "quick:q1.example",
                "quick:q2.example",
                "quick:q3.example",
                "quick:q4.example",
                "quick:q5.example",
                "quick:q6.example",
                "quick:q7.example"
            ]
        );
    }

    #[test]
    fn an_empty_history_is_an_empty_menu() {
        assert!(recent_entries(Vec::new(), Vec::new(), Vec::new()).is_empty());
    }
}
