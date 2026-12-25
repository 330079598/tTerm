//! The replay tab of the log library: playback controls and styled terminal output.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Hsla, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_terminal::palette::Rgba;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PAUSE, PLAY, ROTATE_CCW, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::slider::{SliderSpec, slider};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::model::ReplayState;
use super::{
    LogLibrary, REPLAY_END_ID, REPLAY_ERROR_ID, REPLAY_FASTER_ID, REPLAY_FONT_LARGER_ID,
    REPLAY_FONT_SMALLER_ID, REPLAY_ID, REPLAY_LOADING_ID, REPLAY_PLAY_ID, REPLAY_RESTART_ID,
    REPLAY_RETRY_ID, REPLAY_SCRUBBER_ID, REPLAY_SKIP_IDLE_ID, REPLAY_SLOWER_ID,
};
use crate::logs_panel::{ReplayRow, ReplayRun};

/// Renders the replay pane for the currently selected session's raw recording.
pub(super) fn render(library: &mut LogLibrary, cx: &mut Context<LogLibrary>) -> Stateful<Div> {
    let colors = library.theme.colors;
    let snapshot_kind = match library.replay_snapshot() {
        None | Some((_, ReplayState::Loading)) => Err(None),
        Some((_, ReplayState::Failed(error))) => Err(Some(error.clone())),
        Some((_, ReplayState::Ready(bytes))) => Ok(bytes.is_empty()),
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
        Ok(false) => render_player(library, cx),
    }
}

/// Renders the playback toolbar, timeline scrubber, and ANSI-styled terminal rows.
fn render_player(library: &mut LogLibrary, cx: &mut Context<LogLibrary>) -> Stateful<Div> {
    let theme = library.theme;
    let palette = library.palette.clone();
    let (playing, progress, position_label, duration_label, speed, font_size, skip_idle, rows) = {
        let Some(player) = library.replay.player_mut() else {
            return status_box(
                REPLAY_ID,
                library.text(cx, keys::log_library::REPLAY_MISSING),
                theme.colors.muted_foreground,
            );
        };
        let playing = player.is_playing();
        let progress = player.progress();
        let position_label = player.position_label();
        let duration_label = player.duration_label();
        let speed = player.speed();
        let font_size = player.font_size();
        let skip_idle = player.skip_idle();
        let rows = player.styled_rows(&palette);
        (
            playing,
            progress,
            position_label,
            duration_label,
            speed,
            font_size,
            skip_idle,
            rows,
        )
    };
    let line_px = (font_size * 1.35).round() as f32;
    let controls = replay_controls(
        library,
        ReplayControlState {
            playing,
            progress,
            position_label,
            duration_label,
            speed,
            font_size,
            skip_idle,
        },
        cx,
    );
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
        .font_family("monospace")
        .text_size(px(font_size as f32))
        .line_height(px(line_px))
        .flex()
        .flex_col();
    for row in rows {
        screen = screen.child(render_row(row, line_px));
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
    skip_idle: bool,
}

/// Builds the localized transport, scrubber, speed, font-size, and skip-idle controls.
fn replay_controls(
    library: &LogLibrary,
    state: ReplayControlState,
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
    let font_smaller = library.text(cx, keys::log_library::FONT_SMALLER);
    let font_larger = library.text(cx, keys::log_library::FONT_LARGER);
    let skip_idle_label = library.text(cx, keys::log_library::SKIP_IDLE);
    let speed = state.speed;
    let font_size = state.font_size;
    let transport = div()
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
        .child(plain_button(
            REPLAY_FONT_SMALLER_ID,
            "A-".to_string(),
            font_smaller,
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_font_size(font_size - 1.0);
                cx.notify();
            },
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .px(px(2.0))
                .child(format!("{font_size:.0}px")),
        )
        .child(plain_button(
            REPLAY_FONT_LARGER_ID,
            "A+".to_string(),
            font_larger,
            Variant::Outline,
            theme,
            cx,
            move |library, cx| {
                library.replay_set_font_size(font_size + 1.0);
                cx.notify();
            },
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
        ));
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(transport)
        .child(replay_scrubber(library, &state, cx))
}

/// Builds the timeline scrubber slider with localized position/duration readout.
fn replay_scrubber(
    library: &LogLibrary,
    state: &ReplayControlState,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let scrubber_entity = cx.entity().downgrade();
    slider(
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
                library.replay_seek_fraction(f64::from(value) / 1000.0);
                cx.notify();
            });
        },
    )
}

/// Renders one terminal row from its styled character runs.
fn render_row(row: ReplayRow, line_px: f32) -> Div {
    let mut line = div()
        .flex()
        .items_center()
        .min_h(px(line_px))
        .whitespace_nowrap();
    if row.runs.is_empty() {
        return line.child(" ");
    }
    for run in row.runs {
        line = line.child(render_run(run));
    }
    line
}

/// Renders one styled run within a terminal row.
fn render_run(run: ReplayRun) -> Div {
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
    span.child(run.text)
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
    .child(icon(leading, hsla(theme.colors.foreground, 1.0), 14.0))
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
