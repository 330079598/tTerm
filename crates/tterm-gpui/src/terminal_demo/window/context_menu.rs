//! The terminal pane's Copy/Paste and link context menu.
//!
//! The view only reports a right-click and the link under it. This controller
//! owns the menu entity, its localized labels and the activated actions, so
//! every menu acts on the pane that was clicked. Paste goes through the view's
//! shared clipboard path and therefore through the same confirmation gate as
//! the keyboard, while Copy refuses to replace the clipboard with an empty
//! selection. Open Link and Copy Link only appear over a link, and opening one
//! runs through the same platform opener as a modifier-click.

use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement, Render,
    SharedString, WeakEntity, Window, div,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_terminal_view::view::TerminalView;
use tterm_terminal_view::view::context_menu::{ContextMenuHandler, ContextMenuRequest};
use tterm_ui::components::context_menu::{ContextMenu, MenuAction};
use tterm_ui::tokens::theme::Theme;

use crate::locale::LocaleGlobal;
use crate::terminal_demo::window::Prototype;

#[cfg(test)]
mod tests;

/// The action id of the Open Link row.
const OPEN_LINK: &str = "open-link";
/// The action id of the Copy Link row.
const COPY_LINK: &str = "copy-link";
/// The action id of the Copy row.
const COPY: &str = "copy";
/// The action id of the Paste row.
const PASTE: &str = "paste";
/// The action id of the AI agent integration row.
const AGENT_INTEGRATION: &str = "agent-integration";

/// Opens one URI the user asked for from the menu.
///
/// The window supplies it, so a menu built in a test records the call instead
/// of launching a browser.
pub(super) type LinkOpener = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Opens the remote-agent dialog for the tab whose pane was clicked.
pub(super) type AgentIntegrationOpener = Rc<dyn Fn(&mut Window, &mut App)>;

/// One route the menu can run with the live window, such as the dialog's.
pub(super) type MenuRoute = dyn Fn(&mut Window, &mut App);

/// The tab an agent-integration row opens the dialog for, when it is SSH.
struct AgentIntegration {
    opener: AgentIntegrationOpener,
    is_ssh: bool,
}

/// One pane's open menu and the view its rows act on.
pub(super) struct PaneContextMenu {
    theme: Theme,
    /// The platform opener behind the Open Link row.
    open_link: LinkOpener,
    /// The remote-agent dialog route, on a tab that may be an SSH session.
    agent_integration: Option<AgentIntegration>,
    menu: Option<Entity<ContextMenu>>,
}

impl PaneContextMenu {
    /// Creates a closed menu for one pane.
    pub(super) fn new(theme: Theme, open_link: LinkOpener) -> Self {
        Self {
            theme,
            open_link,
            agent_integration: None,
            menu: None,
        }
    }

    /// Adds the row that installs tTerm's hooks on the tab's SSH host.
    pub(super) fn with_remote_agent_dialog(
        mut self,
        root: WeakEntity<Prototype>,
        tab: usize,
        is_ssh: bool,
    ) -> Self {
        self.agent_integration = Some(AgentIntegration {
            opener: Rc::new(move |window, cx| {
                let Some(root) = root.upgrade() else {
                    return;
                };
                root.update(cx, |prototype, cx| {
                    prototype.open_remote_agent_dialog(tab, window, cx);
                });
            }),
            is_ssh,
        });
        self
    }

    /// Follows a generation change, which may turn the tab into an SSH one or
    /// back into a local one.
    pub(super) fn set_agent_integration_ssh(&mut self, is_ssh: bool) {
        if let Some(route) = &mut self.agent_integration
            && route.is_ssh != is_ssh
        {
            route.is_ssh = is_ssh;
        }
    }

    /// Replaces the palette, including one menu that is already open.
    pub(super) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
        }
        cx.notify();
    }

    /// Opens the menu at the click and replaces one this pane already shows.
    ///
    /// A missing target means the pane closed between the click and the
    /// request, so there is nothing to act on and no menu to show.
    pub(super) fn open(
        &mut self,
        request: ContextMenuRequest,
        target: WeakEntity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = target.upgrade() else {
            return;
        };
        if let Some(previous) = self.menu.take() {
            previous.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
        let actions = actions(
            request.has_selection,
            request.link_uri.as_deref(),
            self.agent_integration
                .as_ref()
                .is_some_and(|route| route.is_ssh),
            cx,
        );
        let origin = (request.position.x.as_f32(), request.position.y.as_f32());
        let theme = self.theme;
        let id = format!("terminal-context-menu-{}", target.entity_id());
        let controller = cx.entity().downgrade();
        let target = target.downgrade();
        // The rows act on the link the click reported, which the view resolved
        // before the menu opened, so a later pointer move cannot retarget them.
        let link_uri = request.link_uri;
        let opener = Rc::clone(&self.open_link);
        let remote_agent = self
            .agent_integration
            .as_ref()
            .filter(|route| route.is_ssh)
            .map(|route| Rc::clone(&route.opener));
        let menu = cx.new(|cx| {
            ContextMenu::new(id, origin, actions, theme, window, cx)
                .on_action(move |action, window, cx| {
                    activate(
                        action,
                        &target,
                        opener.as_ref(),
                        link_uri.as_deref(),
                        remote_agent.as_deref(),
                        window,
                        cx,
                    )
                })
                .on_close(move |_, cx| {
                    let _ = controller.update(cx, |controller, cx| {
                        // A replacement menu may already be open; only clear
                        // the slot when the menu that closed is still ours.
                        if controller
                            .menu
                            .as_ref()
                            .is_some_and(|menu| !menu.read(cx).is_open())
                        {
                            controller.menu = None;
                            cx.notify();
                        }
                    });
                })
        });
        self.menu = Some(menu);
        cx.notify();
    }

    /// Whether this pane currently shows its menu.
    #[cfg(test)]
    pub(super) fn is_open(&self, cx: &App) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_open())
    }
}

impl Render for PaneContextMenu {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.menu.clone())
    }
}

/// Connects one view's right-click to its pane's menu.
pub(super) fn view_handler(menu: Entity<PaneContextMenu>) -> ContextMenuHandler {
    Rc::new(move |request, window, cx| {
        let target = cx.entity().downgrade();
        menu.update(cx, |menu, cx| menu.open(request, target, window, cx));
    })
}

/// Runs one enabled row against the pane that opened the menu.
fn activate(
    action: &str,
    target: &WeakEntity<TerminalView>,
    opener: &dyn Fn(String, &mut Window, &mut App),
    link_uri: Option<&str>,
    remote_agent: Option<&MenuRoute>,
    window: &mut Window,
    cx: &mut App,
) {
    if action == AGENT_INTEGRATION {
        if let Some(opener) = remote_agent {
            opener(window, cx);
        }
        return;
    }
    let Some(target) = target.upgrade() else {
        return;
    };
    match action {
        OPEN_LINK => {
            if let Some(uri) = link_uri {
                opener(uri.to_string(), window, cx);
            }
        }
        COPY_LINK => {
            if let Some(uri) = link_uri {
                cx.write_to_clipboard(ClipboardItem::new_string(uri.to_string()));
            }
        }
        COPY => {
            target.update(cx, |view, cx| {
                view.copy_selection(cx);
            });
        }
        PASTE => {
            target.update(cx, |view, cx| view.paste_from_clipboard(window, cx));
        }
        _ => {}
    }
}

/// Builds the rows this feature promises, in a stable order.
///
/// The two link rows only appear over a link, and one divider keeps them apart
/// from the clipboard rows. An SSH pane adds the agent-integration row last,
/// after a divider of its own. This menu draws a separator as its own row, so
/// a divider is an extra entry rather than a flag on another row.
fn actions(
    has_selection: bool,
    link_uri: Option<&str>,
    agent_integration: bool,
    cx: &App,
) -> Vec<MenuAction> {
    let mut rows = Vec::with_capacity(7);
    if link_uri.is_some() {
        rows.push(MenuAction {
            label: translated(keys::TERMINAL_CONTEXT_OPEN_LINK, cx),
            action: OPEN_LINK.into(),
            icon: None,
            separator: false,
            disabled: false,
            shortcut: None,
        });
        rows.push(MenuAction {
            label: translated(keys::TERMINAL_CONTEXT_COPY_LINK, cx),
            action: COPY_LINK.into(),
            icon: None,
            separator: false,
            disabled: false,
            shortcut: None,
        });
        rows.push(divider());
    }
    rows.push(MenuAction {
        label: translated(keys::TERMINAL_CONTEXT_COPY, cx),
        action: COPY.into(),
        icon: None,
        separator: false,
        disabled: !has_selection,
        shortcut: None,
    });
    rows.push(MenuAction {
        label: translated(keys::TERMINAL_CONTEXT_PASTE, cx),
        action: PASTE.into(),
        icon: None,
        separator: false,
        disabled: false,
        shortcut: None,
    });
    if agent_integration {
        rows.push(divider());
        rows.push(MenuAction {
            label: translated(
                keys::system_integration::TERMINAL_CONTEXT_AGENT_INTEGRATION,
                cx,
            ),
            action: AGENT_INTEGRATION.into(),
            icon: None,
            separator: false,
            disabled: false,
            shortcut: None,
        });
    }
    rows
}

/// The divider between the link rows and the clipboard rows.
fn divider() -> MenuAction {
    MenuAction {
        label: SharedString::default(),
        action: SharedString::default(),
        icon: None,
        separator: true,
        disabled: false,
        shortcut: None,
    }
}

/// Reads one label in the window's language, falling back to the key name so
/// a missing catalogue entry is visible instead of blank.
fn translated(key: TranslationKey, cx: &App) -> SharedString {
    LocaleGlobal::get(cx)
        .and_then(|locale| locale.read(cx).translate(TranslationRequest::new(key)).ok())
        .unwrap_or_else(|| key.as_str().to_string())
        .into()
}
