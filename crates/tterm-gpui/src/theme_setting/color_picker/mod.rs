//! The theme editor's colour input: a compact row and its picker panel.
//!
//! The row shows a swatch, the localized label and token name, the hex
//! readout and an editable token field. Opening the picker adds hue,
//! saturation and lightness sliders, a `#rrggbb` field, the theme's own
//! colours as suggestions and a readable-text badge. Every edit commits as it
//! happens so the editor's live preview follows the draft; Done keeps the
//! value, while Cancel or Escape puts back the value the picker opened on.
//!
//! The panel is drawn inside the row, absolutely positioned, so the editor
//! only has to lay the rows out and subscribe to [`ColorChanged`].

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, FocusHandle, Subscription, Window};
use tterm_core::theme::editor_colors::{
    HslParts, color_to_hex, create_terminal_suggestions, create_theme_suggestions,
    hex_to_hsl_parts, hex_to_hsl_token, hsl_to_hex, is_hsl_value,
};
use tterm_terminal::theme::{PaletteText, ThemeColors};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

mod view;

#[cfg(test)]
mod tests;

/// The suggestion grid never draws more than twenty swatches, like the
/// reference picker's `grid-cols-10` two rows.
pub(crate) const SUGGESTION_LIMIT: usize = 20;

/// How one colour is spelled in the editor's draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorValueMode {
    /// An interface colour, stored as the bare `h s% l%` token.
    UiHsl,
    /// A term colour, stored as `#rrggbb`.
    TininalHex,
}

impl ColorValueMode {
    /// Whether `value` is spelled the way this mode's field accepts it.
    pub(crate) fn accepts(self, value: &str) -> bool {
        match self {
            Self::UiHsl => is_hsl_value(value),
            Self::TininalHex => is_hex_color(value),
        }
    }

    /// The stored token for a typed value, or `None` while it is invalid.
    pub(crate) fn normalize(self, value: &str) -> Option<String> {
        if !self.accepts(value) {
            return None;
        }
        match self {
            // The token keeps the user's own text; the core parsers accept
            // the whitespace the mode allows.
            Self::UiHsl => Some(value.to_string()),
            Self::TininalHex => color_to_hex(value),
        }
    }

    /// The stored token for `value`, already known to be a colour.
    pub(crate) fn format_hex(self, value: &str) -> Option<String> {
        match self {
            Self::UiHsl => hex_to_hsl_token(value),
            Self::TininalHex => color_to_hex(value),
        }
    }

    /// The stored token for an HSL position, rounded like the sliders.
    pub(crate) fn format_hsl(self, parts: HslParts) -> String {
        match self {
            Self::UiHsl => format!(
                "{} {}% {}%",
                parts.h.round(),
                parts.s.round(),
                parts.l.round()
            ),
            Self::TininalHex => hsl_to_hex(parts),
        }
    }
}

/// Whether `value` is a `#rgb` or `#rrggbb` colour, the shape the term
/// field accepts.
pub(crate) fn is_hex_color(value: &str) -> bool {
    let trimmed = value.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    matches!(digits.len(), 3 | 6) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Which slider of the picker reported a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HslPart {
    Hue,
    Saturation,
    Lightness,
}

impl HslPart {
    /// The slider's selector. Only one panel is open at a time, so the shared
    /// ids never collide.
    pub(crate) fn slider_id(self) -> &'static str {
        match self {
            Self::Hue => "theme-editor-hue-slider",
            Self::Saturation => "theme-editor-saturation-slider",
            Self::Lightness => "theme-editor-lightness-slider",
        }
    }

    /// The highest value the slider offers.
    pub(crate) fn max(self) -> i32 {
        if self == Self::Hue { 360 } else { 100 }
    }

    /// The position this part holds in `parts`, rounded for the slider.
    pub(crate) fn of(self, parts: HslParts) -> i32 {
        let value = match self {
            Self::Hue => parts.h,
            Self::Saturation => parts.s,
            Self::Lightness => parts.l,
        };
        value.round() as i32
    }

    /// Stores `value` in `parts`, clamped to this part's range.
    pub(crate) fn store(self, parts: &mut HslParts, value: i32) {
        let value = f64::from(value.clamp(0, self.max()));
        match self {
            Self::Hue => parts.h = value,
            Self::Saturation => parts.s = value,
            Self::Lightness => parts.l = value,
        }
    }
}

/// The strings the row and panel show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColorPickerLabels {
    /// Names the swatch that opens and closes the picker.
    pub(crate) open: String,
    pub(crate) hue: String,
    pub(crate) saturation: String,
    pub(crate) lightness: String,
    pub(crate) theme_colors: String,
    pub(crate) text_on_color: String,
    pub(crate) done: String,
    pub(crate) cancel: String,
}

/// Everything a colour row paints and reads, except its value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ColorPickerProps {
    /// The row's identity and the prefix of every debug selector it paints.
    pub(crate) id: String,
    pub(crate) label: String,
    /// The CSS variable the colour is stored in, such as `--background`.
    pub(crate) token: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) mode: ColorValueMode,
    pub(crate) labels: ColorPickerLabels,
    /// The theme's colours as `#rrggbb`, from `create_theme_suggestions` or
    /// `create_terminal_suggestions`.
    pub(crate) suggestions: Vec<String>,
    pub(crate) theme: Theme,
    pub(crate) typography: UiTypography,
    pub(crate) disabled: bool,
}

/// Reports the colour the row now holds, in the mode's spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColorChanged(pub(crate) String);

/// The suggestions one colour row offers.
pub(crate) fn suggestions_for(
    mode: ColorValueMode,
    colors: &ThemeColors,
    terminal: &PaletteText,
) -> Vec<String> {
    match mode {
        ColorValueMode::UiHsl => create_theme_suggestions(colors),
        ColorValueMode::TininalHex => create_terminal_suggestions(colors, terminal),
    }
}

/// One colour row with its picker panel.
pub(crate) struct ColorPicker {
    props: ColorPickerProps,
    /// The committed token.
    value: String,
    /// The text in the row's token field, which may be an invalid draft.
    draft: String,
    /// The value the open picker restores when it is cancelled.
    baseline: String,
    /// The picker's HSL position, which the sliders drive.
    hsl: HslParts,
    open: bool,
    invalid: bool,
    focus: FocusHandle,
    token_input: Entity<InputState>,
    hex_input: Entity<InputState>,
    _token_events: Subscription,
    _hex_events: Subscription,
}

impl EventEmitter<ColorChanged> for ColorPicker {}

impl ColorPicker {
    /// Creates a row for `value`, with its picker closed.
    pub(crate) fn new(
        props: ColorPickerProps,
        value: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = value.into();
        let draft = value.clone();
        let hex = hex_of(&value);
        let token_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(draft.clone(), window, cx);
            input
        });
        let hex_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(hex, window, cx);
            input
        });
        let token_events = cx.subscribe_in(
            &token_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = this.token_input.read(cx).value().to_string();
                    this.accept_token(&text, cx);
                }
            },
        );
        let hex_events =
            cx.subscribe_in(&hex_input, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = this.hex_input.read(cx).value().to_string();
                    this.accept_hex(&text, cx);
                }
            });
        Self {
            baseline: value.clone(),
            hsl: hsl_of(&value),
            props,
            value,
            draft,
            open: false,
            invalid: false,
            focus: cx.focus_handle(),
            token_input,
            hex_input,
            _token_events: token_events,
            _hex_events: hex_events,
        }
    }

    /// The committed token.
    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    /// The committed token as `#rrggbb`, when it is a colour.
    pub(crate) fn hex(&self) -> Option<String> {
        color_to_hex(&self.value)
    }

    /// The text in the row's token field.
    pub(crate) fn draft(&self) -> &str {
        &self.draft
    }

    /// The picker's HSL position.
    pub(crate) fn hsl(&self) -> HslParts {
        self.hsl
    }

    /// Whether the picker panel is open.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the token field holds text the mode rejects.
    pub(crate) fn is_invalid(&self) -> bool {
        self.invalid
    }

    /// The props the row paints with.
    pub(crate) fn props(&self) -> &ColorPickerProps {
        &self.props
    }

    /// Replaces the theme, scale, labels or suggestions the row paints.
    pub(crate) fn set_props(&mut self, props: ColorPickerProps, cx: &mut Context<Self>) {
        if self.props == props {
            return;
        }
        self.props = props;
        cx.notify();
    }

    /// Replaces the committed value without reporting it back.
    ///
    /// The editor calls this when it reloads the saved theme or switches to
    /// another one; it is not a user edit, so no [`ColorChanged`] is emitted.
    pub(crate) fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        let value = value.into();
        if value == self.value {
            return;
        }
        self.value = value;
        self.draft = self.value.clone();
        self.hsl = hsl_of(&self.value);
        self.invalid = false;
        cx.notify();
    }

    /// Opens the picker and remembers the value Cancel should restore.
    pub(crate) fn open_picker(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.baseline = self.value.clone();
        self.draft = self.value.clone();
        self.hsl = hsl_of(&self.value);
        self.invalid = false;
        self.open = true;
        cx.notify();
    }

    /// Closes the picker, or opens it when it is already showing.
    pub(crate) fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.cancel(cx);
        } else {
            self.open_picker(cx);
        }
    }

    /// Closes the picker and restores the value it opened on.
    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        let changed = self.value != self.baseline;
        self.value.clone_from(&self.baseline);
        self.draft.clone_from(&self.baseline);
        self.hsl = hsl_of(&self.value);
        self.invalid = false;
        if changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    /// Closes the picker, keeping the value in the mode's canonical spelling.
    pub(crate) fn done(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        if let Some(token) = self.props.mode.format_hex(&hex_of(&self.value)) {
            let changed = token != self.value;
            self.value = token;
            self.draft = self.value.clone();
            if changed {
                self.emit_changed(cx);
            }
        }
        self.invalid = false;
        cx.notify();
    }

    /// Applies a suggestion swatch, keeping the panel open to compare more.
    pub(crate) fn select_hex(&mut self, hex: &str, cx: &mut Context<Self>) {
        let Some(token) = self.props.mode.format_hex(hex) else {
            return;
        };
        self.value = token.clone();
        self.draft = token;
        self.hsl = hsl_of(&self.value);
        self.invalid = false;
        self.emit_changed(cx);
        cx.notify();
    }

    /// Moves one slider and rebuilds the token from the new position.
    pub(crate) fn set_hsl_part(&mut self, part: HslPart, value: i32, cx: &mut Context<Self>) {
        let mut parts = self.hsl;
        part.store(&mut parts, value);
        let token = self.props.mode.format_hsl(parts);
        self.hsl = parts;
        self.value = token.clone();
        self.draft = token;
        self.invalid = false;
        self.emit_changed(cx);
        cx.notify();
    }

    /// Takes the text of the row's token field.
    fn accept_token(&mut self, text: &str, cx: &mut Context<Self>) {
        self.draft = text.to_string();
        let Some(token) = self.props.mode.normalize(text) else {
            self.invalid = true;
            cx.notify();
            return;
        };
        self.invalid = false;
        self.hsl = hsl_of(&token);
        if token != self.value {
            self.value = token;
            self.emit_changed(cx);
        }
        cx.notify();
    }

    /// Takes the text of the panel's `#rrggbb` field; partial input is
    /// ignored so the swatch keeps the last complete colour.
    fn accept_hex(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(token) = self.props.mode.format_hex(text) else {
            return;
        };
        self.value = token.clone();
        self.draft = token;
        self.hsl = hsl_of(&self.value);
        self.invalid = false;
        self.emit_changed(cx);
        cx.notify();
    }

    /// Pushes the state's text into the two fields when they drifted.
    ///
    /// The render path owns this because only a [`Window`] can write an
    /// [`InputState`], and the caller may change the value from a slider, a
    /// swatch or a restored draft.
    fn flush_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.token_input.read(cx).value().as_ref() != self.draft.as_str() {
            let text = self.draft.clone();
            self.token_input
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let hex = hex_of(&self.value);
        if self.hex_input.read(cx).value().as_ref() != hex.as_str() {
            self.hex_input
                .update(cx, |state, cx| state.set_value(hex, window, cx));
        }
    }

    fn emit_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(ColorChanged(self.value.clone()));
    }

    /// The row's element identity.
    pub(crate) fn row_id(&self) -> String {
        self.props.id.clone()
    }

    /// The debug selector of the swatch button.
    pub(crate) fn swatch_id(&self) -> String {
        format!("{}-swatch", self.props.id)
    }

    /// The debug selector of the picker panel.
    pub(crate) fn panel_id(&self) -> String {
        format!("{}-picker", self.props.id)
    }

    /// The debug selector of the row's token field.
    pub(crate) fn token_input_id(&self) -> String {
        format!("{}-token-input", self.props.id)
    }

    /// The debug selector of the panel's hex field.
    pub(crate) fn hex_input_id(&self) -> String {
        format!("{}-hex-input", self.props.id)
    }

    /// The debug selector of one suggestion swatch.
    pub(crate) fn suggestion_id(&self, hex: &str) -> String {
        format!(
            "{}-suggestion-{}",
            self.props.id,
            hex.trim_start_matches('#')
        )
    }

    /// The debug selector of the Done button.
    pub(crate) fn done_id(&self) -> String {
        format!("{}-done", self.props.id)
    }

    /// The debug selector of the Cancel button.
    pub(crate) fn cancel_id(&self) -> String {
        format!("{}-cancel", self.props.id)
    }
}

/// The `#rrggbb` form the hex field shows, or black when the value is not a
/// colour the editor can read.
fn hex_of(value: &str) -> String {
    color_to_hex(value).unwrap_or_else(|| "#000000".to_string())
}

/// The picker's position for a stored colour.
fn hsl_of(value: &str) -> HslParts {
    color_to_hex(value)
        .and_then(|hex| hex_to_hsl_parts(&hex))
        .unwrap_or(HslParts {
            h: 0.0,
            s: 0.0,
            l: 0.0,
        })
}
