//! What the groups page drags and where a drop files it.
//!
//! The dragged value is the payload GPUI hands to a drop target. A target is
//! the element the pointer is over, which knows its own group, profile or the
//! top-level zone; the page turns that pair into one move.

use gpui_kit::prelude::*;
use gpui_kit::{Context, FontWeight, Render, Window, div, px};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::state::group_id_from_key;

/// The value a drag carries: one group, or the profiles a drag moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileGroupsDrag {
    Group {
        id: String,
        name: String,
    },
    Profiles {
        /// The profiles in saved order; the first one was grabbed.
        ids: Vec<String>,
        name: String,
    },
}

impl ProfileGroupsDrag {
    /// The dragged group's id, when a group is what is dragged.
    pub(crate) fn group_id(&self) -> Option<&str> {
        match self {
            Self::Group { id, .. } => Some(id),
            Self::Profiles { .. } => None,
        }
    }

    /// The dragged profiles' ids, when profiles are what is dragged.
    pub(crate) fn profile_ids(&self) -> &[String] {
        match self {
            Self::Profiles { ids, .. } => ids,
            Self::Group { .. } => &[],
        }
    }

    /// The text a drag preview shows.
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Group { name, .. } | Self::Profiles { name, .. } => name,
        }
    }
}

/// Where a drop lands: a group's card key, a profile row, or the top level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileGroupsDropTarget {
    /// The zone above the tree that moves a dragged group to the top.
    Root,
    /// A group's header or empty hint; the ungrouped key files at the top.
    Group(String),
    /// A profile row; the drop inserts before this profile in its group.
    Profile(String),
}

impl ProfileGroupsDropTarget {
    /// The group a drop files into, or none at the top.
    pub(crate) fn parent_id(
        &self,
        profile_group: impl FnOnce(&str) -> Option<String>,
    ) -> Option<String> {
        match self {
            Self::Root => None,
            Self::Group(key) => group_id_from_key(key),
            Self::Profile(id) => profile_group(id),
        }
    }
}

/// The floating label a drag carries, matching React's drag overlay.
pub(crate) struct DragPreview {
    pub(crate) label: String,
    pub(crate) theme: Theme,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        div()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.card, 0.96))
            .text_color(hsla(colors.foreground, 1.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(FontWeight(500.0))
            .child(self.label.clone())
    }
}
