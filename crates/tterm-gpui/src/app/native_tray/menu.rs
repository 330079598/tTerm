//! Builds the native tray menu from the client-rendered menu model.
//!
//! The model is first planned into the item kinds the platform toolkit
//! exposes, so the complete tree, including separators and checked tunnel
//! rows, can be asserted without a running event loop.

use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tterm_platform::tray::MenuEntry;

/// One native menu row, mirroring the toolkit item it becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MenuNode {
    /// An ordinary row that sends its id when chosen.
    Item {
        id: String,
        label: String,
        enabled: bool,
    },
    /// A row with a check mark.
    Check {
        id: String,
        label: String,
        enabled: bool,
        checked: bool,
    },
    /// A visual separator.
    Separator,
    /// A nested menu group.
    Submenu {
        label: String,
        entries: Vec<MenuNode>,
    },
}

/// Plans every model row, keeping its order and nesting.
pub(super) fn plan(entries: &[MenuEntry]) -> Vec<MenuNode> {
    entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => MenuNode::Separator,
            MenuEntry::Item {
                id,
                label,
                enabled,
                checked: Some(checked),
            } => MenuNode::Check {
                id: id.clone(),
                label: label.clone(),
                enabled: *enabled,
                checked: *checked,
            },
            MenuEntry::Item {
                id,
                label,
                enabled,
                checked: None,
            } => MenuNode::Item {
                id: id.clone(),
                label: label.clone(),
                enabled: *enabled,
            },
            MenuEntry::Submenu { label, entries } => MenuNode::Submenu {
                label: label.clone(),
                entries: plan(entries),
            },
        })
        .collect()
}

/// The menu or submenu a set of rows is appended to.
enum MenuTarget<'a> {
    Menu(&'a Menu),
    Submenu(&'a Submenu),
}

impl MenuTarget<'_> {
    fn append(&self, item: &dyn IsMenuItem) -> Result<(), String> {
        let result = match self {
            Self::Menu(menu) => menu.append(item),
            Self::Submenu(submenu) => submenu.append(item),
        };
        result.map_err(|error| format!("Failed to add a tray menu entry: {error}"))
    }
}

/// Builds the native menu from the model, including every row.
pub(super) fn build_menu(entries: &[MenuEntry]) -> Result<Menu, String> {
    let menu = Menu::new();
    append(&MenuTarget::Menu(&menu), &plan(entries))?;
    Ok(menu)
}

fn append(target: &MenuTarget<'_>, nodes: &[MenuNode]) -> Result<(), String> {
    for node in nodes {
        let item: Box<dyn IsMenuItem> = match node {
            MenuNode::Item { id, label, enabled } => Box::new(MenuItem::with_id(
                id.as_str(),
                label.as_str(),
                *enabled,
                None,
            )),
            MenuNode::Check {
                id,
                label,
                enabled,
                checked,
            } => Box::new(CheckMenuItem::with_id(
                id.as_str(),
                label.as_str(),
                *enabled,
                *checked,
                None,
            )),
            MenuNode::Separator => Box::new(PredefinedMenuItem::separator()),
            MenuNode::Submenu { label, entries } => {
                let submenu = Submenu::new(label.as_str(), true);
                append(&MenuTarget::Submenu(&submenu), entries)?;
                Box::new(submenu)
            }
        };
        target.append(item.as_ref())?;
    }
    Ok(())
}
