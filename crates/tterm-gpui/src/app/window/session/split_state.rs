//! Nested split cards in the shared pane-tree model; tab ids stay opaque and stable.

use tterm_core::keymap::actions::KeymapActionId;
#[cfg(test)]
use tterm_core::workspace::pane_layout::get_split_at;
use tterm_core::workspace::pane_layout::{PaneBox, layout_pane_tree};
use tterm_core::workspace::pane_navigation::{
    PaneDirection, PaneRect, find_pane_in_direction, get_sibling_pane_id,
};
use tterm_core::workspace::pane_templates::{
    LayoutShape, apply_template_to_groups, count_template_panes,
};
use tterm_core::workspace::tab_groups::{
    PaneNode, SplitDirection, TabGroup, break_out_pane, find_group_of_tab, focus_pane_in_groups,
    get_fallback_tab_id, get_pane_ids, get_visible_pane_ids, pane_leaf, place_pane,
    remove_tabs_from_groups, resize_split, toggle_zoom, ungroup_panes,
};
use tterm_core::workspace::tab_groups_persistence::RestoredTabGroup;
#[cfg(test)]
use tterm_core::workspace::tab_navigation::get_tab_id_at_position;
use tterm_core::workspace::tabs_state::reopen::{ClosedLayout, place_reopened_tabs};

pub(in crate::app::window) const FOCUS_ACTIONS: [KeymapActionId; 6] = [
    KeymapActionId::WorkspaceFocusNextPane,
    KeymapActionId::WorkspaceFocusPrevPane,
    KeymapActionId::WorkspaceFocusPaneLeft,
    KeymapActionId::WorkspaceFocusPaneRight,
    KeymapActionId::WorkspaceFocusPaneUp,
    KeymapActionId::WorkspaceFocusPaneDown,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub(in crate::app::window) fn direction(self) -> SplitDirection {
        match self {
            Edge::Left => SplitDirection::Left,
            Edge::Right => SplitDirection::Right,
            Edge::Top => SplitDirection::Above,
            Edge::Bottom => SplitDirection::Below,
        }
    }
}

/// One card per tab group; all panes refer to their owning tab by stable id.
#[derive(Default)]
pub(in crate::app::window) struct SplitState {
    groups: Vec<TabGroup>,
    last_group: u64,
}

impl SplitState {
    pub(in crate::app::window) fn new(first: usize) -> Self {
        let mut state = Self::default();
        state.open(first);
        state
    }

    /// Restores saved cards, translating every persisted pane id to the
    /// session's internal key. Cards whose panes no longer exist are dropped.
    pub(in crate::app::window) fn restore(
        groups: &[RestoredTabGroup],
        resolve: impl Fn(&str) -> Option<usize>,
    ) -> Self {
        let mut state = Self::default();
        for group in groups {
            let Some(root) = remap_saved_tree(&group.root, &resolve) else {
                continue;
            };
            let pane_ids = get_pane_ids(&root);
            let active = resolve(&group.active_tab_id)
                .filter(|id| pane_ids.iter().any(|pane| *pane == id.to_string()))
                .or_else(|| pane_ids.first().and_then(|id| parse_tab_id(id)));
            let Some(active) = active else {
                continue;
            };
            let zoomed = group
                .zoomed_tab_id
                .as_deref()
                .and_then(&resolve)
                .filter(|id| pane_ids.iter().any(|pane| *pane == id.to_string()));
            let id = state.next_group_id();
            state.groups.push(TabGroup {
                id,
                root,
                active_tab_id: active.to_string(),
                zoomed_tab_id: zoomed.map(|id| id.to_string()),
            });
        }
        state
    }

    /// The cards translated back to the ids saved with their tabs.
    pub(in crate::app::window) fn saved_groups(
        &self,
        resolve: impl Fn(usize) -> Option<String>,
    ) -> Vec<RestoredTabGroup> {
        self.groups
            .iter()
            .filter_map(|group| {
                let root = remap_internal_tree(&group.root, &resolve)?;
                let active = parse_tab_id(&group.active_tab_id)
                    .and_then(&resolve)
                    .unwrap_or_default();
                let zoomed = group
                    .zoomed_tab_id
                    .as_deref()
                    .and_then(parse_tab_id)
                    .and_then(&resolve);
                Some(RestoredTabGroup {
                    root,
                    active_tab_id: active,
                    zoomed_tab_id: zoomed,
                })
            })
            .collect()
    }

    /// Gives a tab that no card holds a card of its own.
    pub(in crate::app::window) fn open(&mut self, tab: usize) {
        if self.group_for(tab).is_some() {
            return;
        }
        let id = self.next_group_id();
        self.groups.push(TabGroup {
            id,
            root: pane_leaf(tab.to_string()),
            active_tab_id: tab.to_string(),
            zoomed_tab_id: None,
        });
    }

    pub(in crate::app::window) fn group_for(&self, tab: usize) -> Option<&TabGroup> {
        find_group_of_tab(&self.groups, &tab.to_string())
    }

    /// The pane each displayed card shows, in the order the strip displays
    /// the cards.
    pub(in crate::app::window) fn card_active_ids(&self) -> Vec<usize> {
        self.groups
            .iter()
            .filter_map(|group| parse_tab_id(&group.active_tab_id))
            .collect()
    }

    /// Every pane of the card holding `tab`, in the order its split lists them.
    pub(in crate::app::window) fn card_panes(&self, tab: usize) -> Vec<usize> {
        self.group_for(tab)
            .map(|group| {
                get_pane_ids(&group.root)
                    .iter()
                    .filter_map(|id| parse_tab_id(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The strip position of the card holding `tab`.
    pub(in crate::app::window) fn card_index(&self, tab: usize) -> Option<usize> {
        let key = tab.to_string();
        self.groups
            .iter()
            .position(|group| get_pane_ids(&group.root).contains(&key))
    }

    /// Every pane in card order, group by group.
    ///
    /// The tab collection follows this order so saved tabs and saved cards
    /// describe the same strip.
    pub(in crate::app::window) fn tab_order(&self) -> Vec<usize> {
        self.groups
            .iter()
            .flat_map(|group| get_pane_ids(&group.root))
            .filter_map(|id| parse_tab_id(&id))
            .collect()
    }

    /// Moves the whole card holding `source` to the position of the card
    /// holding `target`.
    pub(in crate::app::window) fn move_card(&mut self, source: usize, target: usize) -> bool {
        let (Some(from), Some(to)) = (self.card_index(source), self.card_index(target)) else {
            return false;
        };
        if from == to {
            return false;
        }
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        true
    }

    /// The pane a switch-to-nth position names: the card sitting at that
    /// position in the tab bar, showing the pane it focused last.
    ///
    /// Position nine names the last card, however many there are.
    #[cfg(test)]
    pub(in crate::app::window) fn active_id_at_position(&self, position: usize) -> Option<usize> {
        let cards = self
            .card_active_ids()
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>();
        get_tab_id_at_position(&cards, i64::try_from(position).ok()?)
            .as_deref()
            .and_then(parse_tab_id)
    }

    /// The full tree of the card holding `tab`, including panes hidden by a zoom.
    pub(in crate::app::window) fn root(&self, tab: usize) -> Option<&PaneNode> {
        self.group_for(tab).map(|group| &group.root)
    }

    pub(in crate::app::window) fn zoomed(&self, tab: usize) -> Option<usize> {
        self.group_for(tab)
            .and_then(|group| group.zoomed_tab_id.as_deref())
            .and_then(parse_tab_id)
    }

    pub(in crate::app::window) fn visible_ids(&self, active: usize) -> Vec<usize> {
        let active_key = active.to_string();
        let visible: Vec<usize> = get_visible_pane_ids(&self.groups, Some(&active_key))
            .iter()
            .filter_map(|id| parse_tab_id(id))
            .collect();
        if visible.is_empty() {
            vec![active]
        } else {
            visible
        }
    }

    pub(in crate::app::window) fn is_split(&self, tab: usize) -> bool {
        self.group_for(tab)
            .is_some_and(|group| get_pane_ids(&group.root).len() > 1)
    }

    pub(in crate::app::window) fn can_split(&self, source: usize, target: usize) -> bool {
        source != target && self.group_for(target).is_some()
    }

    /// Moves the existing view beside `target`; a card left without panes goes.
    pub(in crate::app::window) fn split(
        &mut self,
        source: usize,
        target: usize,
        edge: Edge,
    ) -> bool {
        let next = place_pane(
            &self.groups,
            &source.to_string(),
            &target.to_string(),
            edge.direction(),
        );
        if next == self.groups {
            return false;
        }
        self.groups = next;
        true
    }

    /// Every card as the core's tab-group model describes it.
    ///
    /// Closing panes snapshots the cards before they change, so the reopen
    /// history can put a whole card back as it was.
    pub(in crate::app::window) fn groups(&self) -> &[TabGroup] {
        &self.groups
    }

    /// Moves `tab` out of its split into a card of its own beside it.
    ///
    /// The panes keep their live sessions: only the card layout changes.
    pub(in crate::app::window) fn break_out(&mut self, tab: usize) -> bool {
        if !self.is_split(tab) {
            return false;
        }
        let next = break_out_pane(
            &self.groups,
            &tab.to_string(),
            &format!("group-{}", self.last_group.saturating_add(1)),
            None,
        );
        if next == self.groups {
            return false;
        }
        self.groups = next;
        self.last_group = self.last_group.saturating_add(1);
        true
    }

    /// Puts reopened panes back where the closing recorded them.
    ///
    /// A whole card returns to its place with its split; a single pane
    /// returns into its anchor's card beside the pane it was next to.
    /// `open` then gives a card to a pane whose anchor is gone.
    pub(in crate::app::window) fn place_reopened(
        &mut self,
        layout: &ClosedLayout,
        new_ids: &[usize],
    ) -> bool {
        if new_ids.is_empty() {
            return false;
        }
        let mut next_id = self.last_group;
        let ids = new_ids.iter().map(usize::to_string).collect::<Vec<_>>();
        let next = place_reopened_tabs(&self.groups, layout, &ids, &mut || {
            next_id = next_id.saturating_add(1);
            format!("group-{next_id}")
        });
        self.last_group = next_id;
        if next == self.groups {
            return false;
        }
        self.groups = next;
        true
    }

    /// Gives every pane of the card its own card, keeping the sessions running.
    pub(in crate::app::window) fn ungroup(&mut self, tab: usize) -> bool {
        let mut next_id = self.last_group;
        let next = ungroup_panes(&self.groups, &tab.to_string(), &mut || {
            next_id = next_id.saturating_add(1);
            format!("group-{next_id}")
        });
        self.last_group = next_id;
        if next == self.groups {
            return false;
        }
        self.groups = next;
        true
    }

    /// Lays the card holding `tab` out as `shape`; new panes take the leftover
    /// slots and panes the shape cannot hold move into cards of their own.
    pub(in crate::app::window) fn apply_template(
        &mut self,
        tab: usize,
        shape: &LayoutShape,
        new_tabs: &[usize],
    ) -> bool {
        let Some(group) = self.group_for(tab) else {
            return false;
        };
        if get_pane_ids(&group.root).len() + new_tabs.len() < count_template_panes(shape) {
            return false;
        }
        let mut next_id = self.last_group;
        let new_ids = new_tabs.iter().map(usize::to_string).collect::<Vec<_>>();
        let next =
            apply_template_to_groups(&self.groups, &tab.to_string(), shape, &new_ids, &mut || {
                next_id = next_id.saturating_add(1);
                format!("group-{next_id}")
            });
        self.last_group = next_id;
        self.groups = next;
        true
    }

    pub(in crate::app::window) fn toggle_zoom(&mut self, tab: usize) -> bool {
        let next = toggle_zoom(&self.groups, &tab.to_string());
        if next == self.groups {
            return false;
        }
        self.groups = next;
        true
    }

    /// Focuses a pane, ending a zoom that hid it.
    pub(in crate::app::window) fn focus(&mut self, tab: usize) -> bool {
        let next = focus_pane_in_groups(&self.groups, &tab.to_string());
        if next == self.groups {
            return false;
        }
        self.groups = next;
        true
    }

    /// Sets the sizes of the split found by following child indexes from the root.
    pub(in crate::app::window) fn resize(
        &mut self,
        tab: usize,
        path: &[usize],
        sizes: &[f64],
    ) -> bool {
        let tab_key = tab.to_string();
        let Some(group) = self
            .groups
            .iter_mut()
            .find(|group| get_pane_ids(&group.root).iter().any(|id| id == &tab_key))
        else {
            return false;
        };
        let path = path.iter().map(|index| *index as i64).collect::<Vec<_>>();
        let next = resize_split(&group.root, &path, sizes);
        if next == group.root {
            return false;
        }
        group.root = next;
        true
    }

    #[cfg(test)]
    pub(in crate::app::window) fn split_sizes(
        &self,
        tab: usize,
        path: &[usize],
    ) -> Option<Vec<f64>> {
        let group = self.group_for(tab)?;
        match get_split_at(&group.root, path)? {
            PaneNode::Split { sizes, .. } => Some(sizes.clone()),
            PaneNode::Pane { .. } => None,
        }
    }

    /// Removes a pane and returns the tab to select after an active close.
    pub(in crate::app::window) fn close(&mut self, tab: usize) -> Option<usize> {
        let previous = self.groups.clone();
        let key = tab.to_string();
        find_group_of_tab(&previous, &key)?;
        self.groups = remove_tabs_from_groups(&previous, std::slice::from_ref(&key));
        get_fallback_tab_id(&previous, &self.groups, Some(&key)).and_then(|id| parse_tab_id(&id))
    }

    /// The pane a focus shortcut moves to, or `None` at an edge or while zoomed.
    pub(in crate::app::window) fn focus_target(
        &self,
        active: usize,
        action: KeymapActionId,
    ) -> Option<usize> {
        if !FOCUS_ACTIONS.contains(&action) {
            return None;
        }
        let group = self.group_for(active)?;
        if group.zoomed_tab_id.is_some() {
            return None;
        }
        let active_key = active.to_string();
        let rects = pane_rects(&group.root);
        let recent = get_pane_ids(&group.root);
        use KeymapActionId::*;
        let target = match action {
            WorkspaceFocusNextPane => get_sibling_pane_id(&rects, Some(&active_key), 1),
            WorkspaceFocusPrevPane => get_sibling_pane_id(&rects, Some(&active_key), -1),
            WorkspaceFocusPaneLeft => {
                find_pane_in_direction(&rects, Some(&active_key), PaneDirection::Left, &recent)
            }
            WorkspaceFocusPaneRight => {
                find_pane_in_direction(&rects, Some(&active_key), PaneDirection::Right, &recent)
            }
            WorkspaceFocusPaneUp => {
                find_pane_in_direction(&rects, Some(&active_key), PaneDirection::Up, &recent)
            }
            WorkspaceFocusPaneDown => {
                find_pane_in_direction(&rects, Some(&active_key), PaneDirection::Down, &recent)
            }
            _ => None,
        };
        target.and_then(|id| parse_tab_id(&id))
    }

    fn next_group_id(&mut self) -> String {
        self.last_group = self.last_group.saturating_add(1);
        format!("group-{}", self.last_group)
    }
}

fn parse_tab_id(id: &str) -> Option<usize> {
    id.parse().ok()
}

fn remap_saved_tree(node: &PaneNode, resolve: &impl Fn(&str) -> Option<usize>) -> Option<PaneNode> {
    match node {
        PaneNode::Pane { tab_id } => resolve(tab_id).map(|id| pane_leaf(id.to_string())),
        PaneNode::Split {
            orientation,
            children,
            sizes,
        } => Some(PaneNode::Split {
            orientation: *orientation,
            children: children
                .iter()
                .map(|child| remap_saved_tree(child, resolve))
                .collect::<Option<Vec<_>>>()?,
            sizes: sizes.clone(),
        }),
    }
}

fn remap_internal_tree(
    node: &PaneNode,
    resolve: &impl Fn(usize) -> Option<String>,
) -> Option<PaneNode> {
    match node {
        PaneNode::Pane { tab_id } => parse_tab_id(tab_id).and_then(resolve).map(pane_leaf),
        PaneNode::Split {
            orientation,
            children,
            sizes,
        } => Some(PaneNode::Split {
            orientation: *orientation,
            children: children
                .iter()
                .map(|child| remap_internal_tree(child, resolve))
                .collect::<Option<Vec<_>>>()?,
            sizes: sizes.clone(),
        }),
    }
}

fn pane_rects(root: &PaneNode) -> Vec<PaneRect> {
    let layout = layout_pane_tree(
        root,
        PaneBox {
            left: 0.,
            top: 0.,
            width: 1000.,
            height: 1000.,
        },
        0.,
    );
    layout
        .panes
        .into_iter()
        .map(|(id, area)| PaneRect {
            id,
            left: area.left,
            top: area.top,
            right: area.left + area.width,
            bottom: area.top + area.height,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::workspace::tab_groups::SplitOrientation;

    fn split_node(orientation: SplitOrientation, ids: &[usize], sizes: &[f64]) -> PaneNode {
        PaneNode::Split {
            orientation,
            children: ids
                .iter()
                .map(|id| PaneNode::Pane {
                    tab_id: id.to_string(),
                })
                .collect(),
            sizes: sizes.to_vec(),
        }
    }

    #[test]
    fn new_tabs_open_independent_cards_and_splitting_moves_the_view() {
        let mut state = SplitState::new(1);
        state.open(2);
        assert_eq!(state.visible_ids(1), vec![1]);
        assert_eq!(state.visible_ids(2), vec![2]);
        state.open(2);
        assert_eq!(state.groups.len(), 2);

        assert!(state.split(2, 1, Edge::Right));
        assert_eq!(state.visible_ids(1), vec![1, 2]);
        assert_eq!(state.visible_ids(2), vec![1, 2]);
        assert!(state.is_split(1));
        assert!(state.is_split(2));
        assert_eq!(
            state.root(1),
            Some(&split_node(
                SplitOrientation::Horizontal,
                &[1, 2],
                &[0.5, 0.5]
            ))
        );
    }

    #[test]
    fn splitting_a_child_nests_without_flattening_and_close_keeps_root_sizes() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        assert!(state.split(2, 1, Edge::Right));
        assert!(state.split(3, 2, Edge::Bottom));
        assert!(state.resize(1, &[], &[0.3, 0.7]));

        let Some(PaneNode::Split {
            orientation,
            children,
            sizes,
        }) = state.root(1)
        else {
            panic!("expected a horizontal root");
        };
        assert_eq!(*orientation, SplitOrientation::Horizontal);
        assert_eq!(sizes, &[0.3, 0.7]);
        assert_eq!(
            children[1],
            split_node(SplitOrientation::Vertical, &[2, 3], &[0.5, 0.5])
        );

        assert_eq!(state.close(3), Some(2));
        assert_eq!(state.split_sizes(2, &[]), Some(vec![0.3, 0.7]));
        assert_eq!(
            state.root(1),
            Some(&split_node(
                SplitOrientation::Horizontal,
                &[1, 2],
                &[0.3, 0.7]
            ))
        );
    }

    #[test]
    fn switch_positions_name_cards_and_target_the_last_focused_pane() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        assert!(state.split(2, 1, Edge::Right));

        assert_eq!(state.active_id_at_position(1), Some(2));
        assert_eq!(state.active_id_at_position(2), Some(3));
        assert_eq!(state.active_id_at_position(3), None);
        assert_eq!(state.active_id_at_position(9), Some(3));

        // Focusing the split's other pane renames the target, not the slot.
        assert!(state.focus(1));
        assert_eq!(state.active_id_at_position(1), Some(1));
        assert_eq!(state.active_id_at_position(2), Some(3));
    }

    #[test]
    fn moving_a_card_reorders_tabs_and_survives_saved_restore() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        assert!(state.split(2, 1, Edge::Right));
        assert_eq!(state.tab_order(), vec![1, 2, 3]);

        // Moving the standalone card before the split keeps both panes of the
        // split together and makes the tab order follow the card order.
        assert!(state.move_card(3, 2));
        assert_eq!(state.tab_order(), vec![3, 1, 2]);
        assert_eq!(state.card_active_ids(), vec![3, 2]);
        assert!(!state.move_card(1, 2));

        let saved = state.saved_groups(|id| Some(format!("tab-{id}")));
        let mut restored = SplitState::restore(&saved, |id| {
            id.strip_prefix("tab-").and_then(|id| id.parse().ok())
        });
        for id in state.tab_order() {
            restored.open(id);
        }
        assert_eq!(restored.tab_order(), vec![3, 1, 2]);
        assert_eq!(restored.card_active_ids(), vec![3, 2]);
    }

    #[test]
    fn zoom_hides_other_panes_and_focusing_them_reveals_the_card() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.split(2, 1, Edge::Right);

        assert!(state.toggle_zoom(1));
        assert_eq!(state.zoomed(1), Some(1));
        assert_eq!(state.visible_ids(1), vec![1]);
        assert_eq!(
            state.focus_target(1, KeymapActionId::WorkspaceFocusPaneRight),
            None
        );

        assert!(state.focus(2));
        assert_eq!(state.zoomed(1), None);
        assert_eq!(state.visible_ids(2), vec![1, 2]);
        assert!(!state.toggle_zoom(3));
    }

    #[test]
    fn ungroup_gives_each_pane_its_own_card_and_close_returns_the_survivor() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.split(2, 1, Edge::Top);

        assert_eq!(state.close(2), Some(1));
        assert_eq!(state.visible_ids(1), vec![1]);
        assert!(!state.is_split(1));
        assert_eq!(state.close(1), None);

        let mut state = SplitState::new(1);
        state.open(2);
        state.split(2, 1, Edge::Left);
        assert!(state.ungroup(2));
        assert_eq!(state.visible_ids(1), vec![1]);
        assert_eq!(state.visible_ids(2), vec![2]);
        assert!(!state.is_split(2));
    }

    #[test]
    fn breaking_a_pane_out_gives_it_a_card_right_after_its_old_one() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        assert!(state.split(2, 1, Edge::Right));
        assert_eq!(state.tab_order(), vec![1, 2, 3]);

        assert!(state.break_out(2));
        assert_eq!(
            state.tab_order(),
            vec![1, 2, 3],
            "the broken-out pane keeps its place in the bar"
        );
        assert_eq!(state.card_panes(1), vec![1]);
        assert_eq!(state.card_panes(2), vec![2]);
        assert!(!state.is_split(1));
        assert!(!state.is_split(2));
        assert_eq!(state.card_active_ids(), vec![1, 2, 3]);

        // A pane that is alone already has nowhere to move.
        assert!(!state.break_out(2));
        assert!(!state.break_out(9));
    }

    #[test]
    fn a_reopened_card_returns_to_its_index_and_a_reopened_pane_to_its_anchor() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        assert!(state.split(2, 1, Edge::Right));
        let card = {
            let group = state.group_for(1).expect("the split card exists");
            ClosedLayout::Group {
                shape: tterm_core::workspace::pane_templates::shape_of_tree(&group.root),
                active_index: 1,
                index: 2,
            }
        };
        assert!(state.place_reopened(&card, &[4, 5]));
        assert_eq!(state.card_active_ids(), vec![2, 3, 5]);
        assert_eq!(state.card_panes(5), vec![4, 5]);

        // A single pane goes back beside the pane it was next to, and the
        // split it shared does not line up with the card as it is now.
        let pane = ClosedLayout::Pane {
            closed_id: "7".to_string(),
            previous_root: split_node(SplitOrientation::Horizontal, &[1, 7], &[0.5, 0.5]),
            anchor: Some(tterm_core::workspace::tabs_state::reopen::PaneAnchor {
                tab_id: "1".to_string(),
                direction: SplitDirection::Right,
            }),
        };
        assert!(state.place_reopened(&pane, &[6]));
        let panes = state.card_panes(1);
        assert_eq!(panes[0], 1);
        assert_eq!(panes[1], 6, "the pane returns beside its anchor");
        assert!(panes.contains(&2));
    }

    #[test]
    fn directional_focus_follows_the_nested_geometry_and_cycles_in_reading_order() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.open(3);
        state.split(2, 1, Edge::Right);
        state.split(3, 2, Edge::Bottom);

        use KeymapActionId::*;
        assert_eq!(state.focus_target(1, WorkspaceFocusPaneRight), Some(2));
        // 3 is below 2, not below 1, so 1 has no downward neighbour.
        assert_eq!(state.focus_target(1, WorkspaceFocusPaneDown), None);
        assert_eq!(state.focus_target(2, WorkspaceFocusPaneDown), Some(3));
        assert_eq!(state.focus_target(3, WorkspaceFocusPaneUp), Some(2));
        assert_eq!(state.focus_target(1, WorkspaceFocusNextPane), Some(2));
        assert_eq!(state.focus_target(3, WorkspaceFocusNextPane), Some(1));
        assert_eq!(state.focus_target(3, WorkspaceFocusPrevPane), Some(2));
    }

    #[test]
    fn resize_rejects_stale_paths_and_mismatched_sizes() {
        let mut state = SplitState::new(1);
        state.open(2);
        state.split(2, 1, Edge::Right);
        assert!(!state.resize(3, &[], &[0.25, 0.75]));
        assert!(!state.resize(1, &[], &[0.25]));
        assert!(!state.resize(1, &[4], &[0.25, 0.75]));
        assert_eq!(state.split_sizes(1, &[]), Some(vec![0.5, 0.5]));
        assert!(state.resize(1, &[], &[0.25, 0.75]));
        assert_eq!(state.split_sizes(1, &[]), Some(vec![0.25, 0.75]));
        let ids = get_pane_ids(state.root(1).unwrap());
        assert_eq!(ids, vec!["1".to_string(), "2".to_string()]);
    }
}
