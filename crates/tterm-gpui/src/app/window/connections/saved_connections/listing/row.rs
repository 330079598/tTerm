//! One saved connection's row: its identity, metadata and quick actions.
//!
//! The row mirrors the Tauri `ProfileRow`: one click selects, a double click
//! connects, and the selected or hovered row shows Connect, Edit, Copy and
//! Delete actions. The metadata line repeats the same items Tauri builds, in
//! the same order.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, FontWeight, MouseButton, Role, SharedString, Stateful,
    Transformation, div, px, size, svg,
};
use tterm_core::distro::{DistroId, distro_name};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::profiles::launch::SavedProfileSummary;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{COPY, PENCIL, PLUG_ZAP, SERVER, TRASH_2, USB, icon};
use tterm_ui::components::tab_icons::scaled_distro_icon;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::super::move_to_group::ROW_TOGGLE_PREFIX;
use super::super::{
    ROW_CONNECT_PREFIX, ROW_DELETE_PREFIX, ROW_DUPLICATE_PREFIX, ROW_EDIT_PREFIX, ROW_ID_PREFIX,
    SavedConnectionsUi,
};

/// The metadata line of a row, identified by the profile it describes.
pub(super) const ROW_METADATA_PREFIX: &str = "saved-connections-row-meta-";

/// Distribution logos keep their colors while connection glyphs use the theme.
#[derive(Debug, PartialEq)]
pub(super) enum RowIcon {
    Distro(DistroId),
    Glyph(&'static [u8]),
}

pub(super) fn row_icon(summary: &SavedProfileSummary) -> RowIcon {
    if summary.is_serial() {
        RowIcon::Glyph(USB)
    } else {
        summary
            .distro
            .map_or(RowIcon::Glyph(SERVER), RowIcon::Distro)
    }
}

/// Only the contents move, so the tile, action buttons and scroll measurements stay fixed.
fn row_identity(mark: RowIcon, details: Div, colors: Colors, index: usize, pulse: f32) -> Div {
    let tint = hsla(colors.muted_foreground, 1.0);
    let scale = 1.0 + 0.14 * pulse;
    let glyph = div()
        .id("profile-icon")
        .debug_selector(move || format!("saved-connections-row-icon-{index}"))
        .flex()
        .text_color(tint);
    let glyph = match mark {
        RowIcon::Distro(distro) => glyph
            .role(Role::Image)
            .aria_label(distro_name(distro))
            .child(scaled_distro_icon(distro.as_str(), 20.0, scale)),
        RowIcon::Glyph(data) => glyph.child(
            icon(data, tint, 16.0).with_transformation(Transformation::scale(size(scale, scale))),
        ),
    };
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(36.0))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, 1.0))
        .child(glyph);
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(tile)
        .child(details.relative().left(px(3.0 * pulse)))
}

impl SavedConnectionsUi {
    /// One profile row; the index is its position in the visible order so the
    /// row selectors and keyboard navigation agree.
    pub(super) fn listing_row(
        &self,
        id: &str,
        show_group: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = self.theme.colors;
        let profile = self.listing.profile(id)?;
        let index = profile.row_index?;
        let summary = profile.summary();
        let selector = format!("{ROW_ID_PREFIX}{index}");
        let selected = self.selected_id.as_deref() == Some(id);
        let select_label = self.select_label(&summary.name, cx);
        let row_id = id.to_string();
        let measurement = self.navigation.row_measurement(id, &self.scroll_handle);
        let selected_border = hsla(colors.border, 1.0);
        let idle_border = hsla(colors.border, 0.6);
        let selected_fill = hsla(colors.muted, 0.55);
        let hover_fill = hsla(colors.muted, 0.3);
        // Keep playback with its profile when filtering or reordering the list.
        let row_group = SharedString::from(format!("saved-connections-row-group-{id}"));
        let mut row = div()
            .id(row_group.clone())
            .debug_selector(move || selector)
            .group(row_group.clone())
            .role(Role::ListBoxOption)
            .aria_label(select_label)
            .aria_selected(selected)
            .relative()
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .border(px(1.0))
            .cursor_pointer()
            .when(selected, |row| {
                row.bg(selected_fill).border_color(selected_border)
            })
            .when(!selected, |row| {
                row.border_color(idle_border)
                    .hover(|style| style.bg(hover_fill))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select_profile(&row_id, cx);
                if event.click_count() >= 2 {
                    this.confirm_selection(window, cx);
                }
            }));
        if selected {
            // The production row marks the selected side with a short inset
            // bar rather than filling the whole row with the accent colour.
            row = row.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(8.0))
                    .bottom(px(8.0))
                    .w(px(2.0))
                    .rounded_full()
                    .bg(hsla(colors.foreground, 0.28)),
            );
        }
        let mark = row_icon(summary);
        let details = self.row_details(summary, show_group, profile.group_path(), cx);
        let toggle_selector = format!("{ROW_TOGGLE_PREFIX}{index}");
        row = row
            .child(self.row_toggle(toggle_selector, id, &summary.name, cx))
            .hover_pulse(move |pulse| row_identity(mark, details, colors, index, pulse));
        if !self.opening {
            let mut actions = self.row_actions(index, id, &summary.name, cx);
            if !selected {
                actions = actions
                    .opacity(0.0)
                    .group_hover(row_group, |style| style.opacity(1.0));
            }
            row = row.child(actions);
        }
        Some(div().on_children_prepainted(measurement).child(row))
    }

    /// The actions the selected row offers: connect, edit, copy and delete.
    fn row_actions(&self, index: usize, id: &str, name: &str, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .child(self.row_connect_button(format!("{ROW_CONNECT_PREFIX}{index}"), id, cx))
            .child(self.row_edit_button(format!("{ROW_EDIT_PREFIX}{index}"), id, name, cx))
            .child(self.row_duplicate_button(format!("{ROW_DUPLICATE_PREFIX}{index}"), id, cx))
            .child(self.row_delete_button(format!("{ROW_DELETE_PREFIX}{index}"), id, cx))
    }

    /// Connects the row's profile without a second confirmation step. The
    /// press and the click both stop here, so the row neither re-selects nor
    /// counts the click towards a double click.
    fn row_connect_button(
        &self,
        selector: String,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let debug_selector = selector.clone();
        let label = self.text(cx, keys::connection::PROFILES_CONNECT);
        let tooltip_label = label.clone();
        let id = profile_id.to_string();
        button(
            selector,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .action_icon(PLUG_ZAP, hsla(self.theme.colors.foreground, 1.0), 13.0)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.select_profile(&id, cx);
            this.confirm_selection(window, cx);
        }))
    }

    /// Opens the editor for the row's profile. It sits inside the row's
    /// selectable area, so it stops the click before the row handles it.
    fn row_edit_button(
        &self,
        selector: String,
        profile_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let debug_selector = selector.clone();
        let aria_label = self.edit_label(name, cx);
        let tooltip_label = aria_label.clone();
        let id = profile_id.to_string();
        button(
            selector,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .action_icon(PENCIL, hsla(self.theme.colors.foreground, 1.0), 13.0)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_edit_editor_for(id.clone(), window, cx);
        }))
    }

    /// Opens the editor as a copy of the row's profile, which saving creates
    /// as a new profile rather than overwriting the source.
    fn row_duplicate_button(
        &self,
        selector: String,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let debug_selector = selector.clone();
        let label = self.text(cx, keys::connection::PROFILES_COPY);
        let tooltip_label = label.clone();
        let id = profile_id.to_string();
        button(
            selector,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .action_icon(COPY, hsla(self.theme.colors.foreground, 1.0), 13.0)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_duplicate_editor_for(id.clone(), window, cx);
        }))
    }

    /// Asks for one confirmation covering just this row, leaving the checked
    /// rows alone.
    fn row_delete_button(
        &self,
        selector: String,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let debug_selector = selector.clone();
        let label = self.text(cx, keys::connection::PROFILES_DELETE);
        let tooltip_label = label.clone();
        let colors = self.theme.colors;
        let group = format!("saved-connections-row-delete-hover-{selector}");
        let icon_group = group.clone();
        let id = profile_id.to_string();
        button(
            selector,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState::default(),
            self.theme,
        )
        .group(group)
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .hover(move |style| style.bg(hsla(colors.accent, 1.0)))
        .action_glyph(
            svg()
                .data(TRASH_2)
                .size(px(13.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .group_hover(icon_group, move |style| {
                    style.text_color(hsla(colors.destructive, 1.0))
                }),
            TRASH_2,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_single_delete_confirm(id.clone(), cx);
        }))
    }

    /// The identity, address and metadata block shared by every row shape.
    fn row_details(
        &self,
        summary: &SavedProfileSummary,
        show_group: bool,
        group_path: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let serial = summary.is_serial();
        let endpoint = if summary.is_local() {
            self.text(cx, keys::profile_groups::LOCAL_TERMINAL)
        } else {
            summary.endpoint()
        };
        // React omits the default port from the address line while the core
        // endpoint formatter always appends the stored port. A serial profile
        // shows its port path as it is.
        let endpoint = if !serial && summary.connection_type == "ssh" && summary.port == Some(22) {
            endpoint
                .strip_suffix(":22")
                .unwrap_or(&endpoint)
                .to_string()
        } else {
            endpoint
        };
        let subtitle = match (show_group, group_path) {
            (true, Some(group_path)) if !group_path.is_empty() => {
                format!("{group_path} · {endpoint}")
            }
            _ => endpoint,
        };
        let badge = div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(20.0))
            .px(px(8.0))
            .rounded_full()
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .text_size(px(12.0))
            .line_height(px(14.0))
            .font_weight(FontWeight(500.0))
            .child(self.type_badge(summary, cx));
        let mut details = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .line_height(px(17.5))
                            .font_weight(FontWeight(500.0))
                            .child(summary.name.clone()),
                    )
                    .child(badge),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .truncate()
                    .text_size(px(14.0))
                    .line_height(px(17.5))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(subtitle),
            );
        // The badge already names the connection type, so the metadata line
        // only appears when it adds something the address does not.
        let items = self.metadata_items(summary, cx);
        if items.len() > 1 {
            let selector = format!("{ROW_METADATA_PREFIX}{}", summary.id);
            let debug_selector = selector.clone();
            let mut line = div()
                .id(selector)
                .debug_selector(move || debug_selector.clone())
                .mt(px(8.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.0))
                .gap_y(px(4.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0));
            for (index, item) in items.into_iter().enumerate() {
                if index > 0 {
                    line = line.child(div().text_color(hsla(colors.border, 1.0)).child("•"));
                }
                line = line.child(item);
            }
            details = details.child(line);
        }
        details
    }

    /// The metadata items Tauri's `buildMetaItems` produces, in the same order:
    /// the connection type, the auth method, a non-default port and the jumps.
    /// A serial row names its framing where an SSH row names its sign-in.
    pub(super) fn metadata_items(&self, summary: &SavedProfileSummary, cx: &App) -> Vec<String> {
        let mut items = vec![self.type_badge(summary, cx)];
        if summary.is_local() || matches!(summary.connection_type.as_str(), "tcp" | "telnet") {
            return items;
        }
        if summary.is_serial() {
            if let Some(framing) = summary
                .serial_summary
                .as_deref()
                .map(str::trim)
                .filter(|framing| !framing.is_empty())
            {
                items.push(framing.to_string());
            }
            return items;
        }
        let auth_key = match summary.auth_method.as_deref() {
            Some("key") => Some(keys::connection::PROFILES_AUTH_METHOD_KEY),
            Some("agent") => Some(keys::connection::PROFILES_AUTH_METHOD_AGENT),
            Some("interactive") => Some(keys::connection::PROFILES_AUTH_METHOD_INTERACTIVE),
            Some("password") => Some(keys::connection::PROFILES_AUTH_METHOD_PASSWORD),
            _ => None,
        };
        if let Some(key) = auth_key {
            items.push(self.text(cx, key));
        }
        if let Some(port) = summary.port.filter(|port| *port != 22) {
            items.push(self.port_label(port, cx));
        }
        let jumps = &summary.jump_hosts;
        if summary.use_jump_host.unwrap_or(!jumps.is_empty()) && !jumps.is_empty() {
            match jumps.as_slice() {
                [host] => items.push(self.jump_host_label(host, cx)),
                hosts => items.push(self.jump_count_label(hosts.len(), cx)),
            }
        }
        items
    }

    /// The badge a row shows for its connection type.
    fn type_badge(&self, summary: &SavedProfileSummary, cx: &App) -> String {
        if summary.is_local() {
            self.text(cx, keys::serial::CONNECTION_TYPE_TERMINAL)
        } else if summary.is_serial() {
            self.text(cx, keys::profile_groups::SERIAL_BADGE)
        } else {
            match summary.connection_type.as_str() {
                "telnet" => "Telnet",
                "tcp" => "Raw TCP",
                _ => "SSH",
            }
            .to_string()
        }
    }

    /// The translated port label shown in a row's metadata line.
    fn port_label(&self, port: u16, cx: &App) -> String {
        let arguments = [("port", ArgumentValue::Number(f64::from(port)))];
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(keys::PROFILES_PORT_DISPLAY).arguments(&arguments))
            .unwrap_or_else(|_| port.to_string())
    }

    fn jump_host_label(&self, host: &str, cx: &App) -> String {
        let arguments = [("host", ArgumentValue::Text(host))];
        self.locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::connection::JUMP_HOST_VIA).arguments(&arguments),
            )
            .unwrap_or_else(|_| host.to_string())
    }

    fn jump_count_label(&self, count: usize, cx: &App) -> String {
        let arguments = [("count", ArgumentValue::Number(count as f64))];
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(keys::JUMP_HOST_VIA_COUNT).arguments(&arguments))
            .unwrap_or_else(|_| count.to_string())
    }

    fn edit_label(&self, name: &str, cx: &App) -> String {
        self.named_label(keys::SAVED_CONNECTIONS_EDIT_NAMED, name, cx)
    }

    /// The accessible name of a row: selecting it names the profile.
    fn select_label(&self, name: &str, cx: &App) -> String {
        self.named_label(keys::SAVED_CONNECTIONS_SELECT, name, cx)
    }

    fn named_label(&self, key: TranslationKey, name: &str, cx: &App) -> String {
        let arguments = [("name", ArgumentValue::Text(name))];
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(&arguments))
            .unwrap_or_else(|_| name.to_string())
    }
}
