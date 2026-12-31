//! The replay tab of the log library: playback controls and styled terminal output.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Hsla, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::session_log::replay::ReplayBox;
use tterm_terminal::palette::Rgba;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{COPY, PAUSE, PLAY, ROTATE_CCW};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::slider::{SliderSpec, immediate_slider};
use tterm_ui::components::surface::modal_panel_size;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::modal::list_width;
use super::model::ReplayState;
use super::{
    LogLibrary, REPLAY_COPY_ID, REPLAY_END_ID, REPLAY_ERROR_ID, REPLAY_FASTER_ID, REPLAY_FIT_ID,
    REPLAY_FONT_LARGER_ID, REPLAY_FONT_SMALLER_ID, REPLAY_ID, REPLAY_LOADING_ID, REPLAY_PLAY_ID,
    REPLAY_RESTART_ID, REPLAY_RETRY_ID, REPLAY_SCRUBBER_ID, REPLAY_SKIP_IDLE_ID, REPLAY_SLOWER_ID,
};
use crate::logs_panel::{ReplayRow, ReplayRun};

/// Vertical space the detail header and the replay toolbar take above the screen.
const REPLAY_HEADER_AND_TOOLBAR: f32 = 196.0;
/// Horizontal padding of the replay pane on both sides.
const REPLAY_HORIZONTAL_PADDING: f32 = 32.0;

/// The replay screen's available box inside the modal panel.
pub(super) fn replay_available(window: &Window) -> ReplayBox {
    let (width, height) = modal_panel_size(window.viewport_size(), 1240.0, 860.0, 24.0);
    let available_width =
        (f32::from(width) - list_width(width) - REPLAY_HORIZONTAL_PADDING).max(0.0);
    let available_height = (f32::from(height) - REPLAY_HEADER_AND_TOOLBAR).max(0.0);
    ReplayBox {
        width: f64::from(available_width),
        height: f64::from(available_height),
    }
}

/// Renders the replay pane for the currently selected session's raw recording.
pub(super) fn render(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let colors = library.theme.colors;
    let snapshot_kind = match library.replay_snapshot() {
        None | Some((_, ReplayState::Loading)) => Err(None),
        Some((_, ReplayState::Failed(error))) => Err(Some(error.clone())),
        Some((_, ReplayState::Ready { byte_len })) => Ok(*byte_len == 0),
    };
    match snapshot_kind {
        Err(None) => status_box(
            REPLAY_LOADING_ID,
            library.text(cx, keys::log_library::LOADING),
            colors.muted_foreground,
        ),
        Err(Some(error)) => {
            let retry = library.text(cx, keys::log_library::RETRY);
            status_box(REPLAY_ERROR_ID, error, colors.destructive).child(
                button(
                    REPLAY_RETRY_ID,
                    retry.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    library.theme,
                )
                .debug_selector(|| REPLAY_RETRY_ID.to_string())
                .role(Role::Button)
                .aria_label(retry)
                .on_click(cx.listener(|library, _, _, cx| library.retry_replay(cx))),
            )
        }
        Ok(true) => status_box(
            REPLAY_ID,
            library.text(cx, keys::log_library::REPLAY_MISSING),
            colors.muted_foreground,
        ),
        Ok(false) => render_player(library, window, cx),
    }
}

/// Renders the playback toolbar, timeline scrubber, and ANSI-styled terminal rows.
fn render_player(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let theme = library.theme;
    let palette = library.palette.clone();
    let fit_panel = library.replay_view.fit_panel;
    let font_family = library.font_family.clone();
    let line_height = library.line_height;
    let available = replay_available(window);
    let control_state = {
        let Some(player) = library.replay.player_mut() else {
            return status_box(
                REPLAY_ID,
                library.text(cx, keys::log_library::REPLAY_MISSING),
                theme.colors.muted_foreground,
            );
        };
        let display_font_size = if fit_panel {
            player
                .effective_font_size_with_line_height(true, available, f64::from(line_height))
                .font_size
        } else {
            player.font_size()
        };
        ReplayControlState {
            playing: player.is_playing(),
            progress: player.progress(),
            position_label: player.position_label(),
            duration_label: player.duration_label(),
            speed: player.speed(),
            font_size: player.font_size(),
            display_font_size,
            skip_idle: player.skip_idle(),
            fit_panel,
        }
    };
    let font_size = control_state.display_font_size;
    let line_px = (font_size * f64::from(line_height)).round() as f32;
    let controls = replay_controls(library, control_state, cx);
    let mut screen = div()
        .id("log-library-replay-screen")
        .flex_1()
        .min_h(px(0.0))
        .p(px(12.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 0.8))
        .bg(terminal_hsla(palette.background))
        .text_color(terminal_hsla(palette.foreground))
        .font_family(font_family)
        .text_size(px(font_size as f32))
        .line_height(px(line_px))
        .flex()
        .flex_col();
    if let Some(player) = library.replay.player_mut() {
        for row in player.styled_rows_cached(&palette) {
            screen = screen.child(render_row(row, line_px));
        }
    }
    let screen = ScrollContainer::with_both_scrollbars("log-library-replay-screen", screen);
    div()
        .id(REPLAY_ID)
        .debug_selector(|| REPLAY_ID.to_string())
        .flex_1()
        .min_h(px(0.0))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(controls)
        .child(screen)
}

/// Snapshot of player state used to build the control bar.
struct ReplayControlState {
    playing: bool,
    progress: f64,
    position_label: String,
    duration_label: String,
    speed: f64,
    font_size: f64,
    display_font_size: f64,
    skip_idle: bool,
    fit_panel: bool,
}

/// Builds the localized transport, scrubber, speed, font-size, and skip-idle controls.
fn replay_controls(
    library: &LogLibrary,
    state: ReplayControlState,
    cx: &mut Context<LogLibrary>,
) -> Div {
    let transport = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(playback_controls(library, &state, cx))
        .child(display_controls(library, &state, cx));
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(6.0))
        .child(transport)
        .child(replay_scrubber(library, &state, cx))
}

/// Builds the play, restart, end and speed controls.
fn playback_controls(
    library: &LogLibrary,
    state: &ReplayControlState,
    cx: &mut Context<LogLibrary>,
) -> Div {
    let theme = library.theme;
    let colors = theme.colors;
    let play_label = library.text(
        cx,
        if state.playing {
            keys::log_library::PAUSE
        } else {
            keys::log_library::PLAY
        },
    );
    let restart_label = library.text(cx, keys::log_library::RESTART);
    let end_label = library.text(cx, keys::log_library::SKIP_TO_END);
    let speed_title = library.text(cx, keys::log_library::SPEED);
    let speed = state.speed;
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(icon_labeled_button(
            REPLAY_PLAY_ID,
            play_label,
            if state.playing { PAUSE } else { PLAY },
            Variant::Outline,
            theme,
            cx,
            |library, cx| {
                library.replay_toggle_playing();
                library.replay_sync_timer(cx);
                cx.notify();
            },
        ))
        .child(icon_labeled_button(
            REPLAY_RESTART_ID,
            restart_label,
            ROTATE_CCW,
            Variant::Outline,
            theme,
            cx,
            |library, cx| library.replay_restart(cx),
        ))
        .child(plain_button(
            REPLAY_END_ID,
            end_label.clone(),
            end_label,
            Variant::Outline,
            theme,
            cx,
            |library, cx| library.replay_skip_to_end(cx),
        ))
        .child(plain_button(
            REPLAY_SLOWER_ID,
            "-".to_string(),
            format!("{speed_title} -"),
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_speed(speed / 2.0);
                cx.notify();
            },
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .px(px(2.0))
                .child(format!("{speed}×")),
        )
        .child(plain_button(
            REPLAY_FASTER_ID,
            "+".to_string(),
            format!("{speed_title} +"),
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_speed(speed * 2.0);
                cx.notify();
            },
        ))
}

/// Builds the font size, fit to panel, copy screen and skip idle controls.
fn display_controls(
    library: &LogLibrary,
    state: &ReplayControlState,
    cx: &mut Context<LogLibrary>,
) -> Div {
    let theme = library.theme;
    let colors = theme.colors;
    let font_smaller = library.text(cx, keys::log_library::FONT_SMALLER);
    let font_larger = library.text(cx, keys::log_library::FONT_LARGER);
    let skip_idle_label = library.text(cx, keys::log_library::SKIP_IDLE);
    let copy_screen_label = library.text(cx, keys::log_library::COPY_SCREEN);
    let fit_panel_label = library.text(cx, keys::log_library::FIT_PANEL);
    let display_font_size = state.display_font_size;
    let step_base = if state.fit_panel {
        display_font_size.round()
    } else {
        state.font_size
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(plain_button(
            REPLAY_FONT_SMALLER_ID,
            "A-".to_string(),
            font_smaller,
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_font_size(step_base - 1.0);
                cx.notify();
            },
        ))
        .child(
            div()
                .id("log-library-replay-font-size")
                .debug_selector(|| "log-library-replay-font-size".to_string())
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .px(px(2.0))
                .child(format!("{display_font_size:.0}px")),
        )
        .child(plain_button(
            REPLAY_FONT_LARGER_ID,
            "A+".to_string(),
            font_larger,
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_font_size(step_base + 1.0);
                cx.notify();
            },
        ))
        .child(plain_button(
            REPLAY_FIT_ID,
            fit_panel_label.clone(),
            fit_panel_label,
            if state.fit_panel {
                Variant::Secondary
            } else {
                Variant::Outline
            },
            theme,
            cx,
            |library, cx| library.replay_toggle_fit_panel(cx),
        ))
        .child(icon_labeled_button(
            REPLAY_COPY_ID,
            copy_screen_label,
            COPY,
            Variant::Outline,
            theme,
            cx,
            |library, cx| library.copy_replay_screen(cx),
        ))
        .child(plain_button(
            REPLAY_SKIP_IDLE_ID,
            skip_idle_label.clone(),
            skip_idle_label,
            if state.skip_idle {
                Variant::Secondary
            } else {
                Variant::Outline
            },
            theme,
            cx,
            |library, cx| library.replay_toggle_skip_idle(cx),
        ))
}

/// Builds the timeline scrubber slider with localized position/duration readout.
fn replay_scrubber(
    library: &LogLibrary,
    state: &ReplayControlState,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let scrubber_entity = cx.entity().downgrade();
    immediate_slider(
        SliderSpec {
            id: REPLAY_SCRUBBER_ID,
            label: library.text(cx, keys::log_library::POSITION),
            min: 0,
            max: 1000,
            step: 10,
            value: (state.progress * 1000.0).round() as i32,
            disabled: false,
            value_text: format!("{} / {}", state.position_label, state.duration_label),
            theme: library.theme,
            typography: UiTypography::for_scale(100),
        },
        move |value, _, app| {
            let _ = scrubber_entity.update(app, |library, cx| {
                library.replay_scrub_fraction(f64::from(value) / 1000.0, cx);
            });
        },
    )
}

/// Renders one terminal row from its styled character runs.
fn render_row(row: &ReplayRow, line_px: f32) -> Div {
    let mut line = div()
        .flex()
        .items_center()
        .min_h(px(line_px))
        .whitespace_nowrap();
    if row.runs.is_empty() {
        return line.child(" ");
    }
    for run in &row.runs {
        line = line.child(render_run(run));
    }
    line
}

/// Renders one styled run within a terminal row.
fn render_run(run: &ReplayRun) -> Div {
    let mut span = div()
        .whitespace_nowrap()
        .text_color(terminal_hsla(run.foreground));
    if let Some(bg) = run.background {
        span = span.bg(terminal_hsla(bg));
    }
    if run.bold {
        span = span.font_weight(FontWeight::BOLD);
    }
    if run.italic {
        span = span.italic();
    }
    if run.underline {
        span = span.underline();
    }
    if run.strikeout {
        span = span.line_through();
    }
    span.child(run.text.clone())
}

fn icon_labeled_button(
    id: &'static str,
    label: String,
    leading: &'static [u8],
    variant: Variant,
    theme: Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    button(
        id,
        "",
        variant,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.clone())
    .on_click(cx.listener(move |library, _, _, cx| on_click(library, cx)))
    .action_icon(leading, hsla(theme.colors.foreground, 1.0), 14.0)
    .child(label)
}

fn plain_button(
    id: &'static str,
    text: String,
    aria_label: String,
    variant: Variant,
    theme: Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    button(
        id,
        text,
        variant,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(aria_label)
    .on_click(cx.listener(move |library, _, _, cx| on_click(library, cx)))
}

fn terminal_hsla(color: Rgba) -> Hsla {
    Hsla::from(gpui_kit::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    })
}

fn status_box(
    id: &'static str,
    text: String,
    color: tterm_ui::tokens::color::Hsl,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .p(px(24.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(color, 1.0))
        .child(text)
}
