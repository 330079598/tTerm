//! The colour math of the theme editor, ported from
//! `src/components/ThemeEditor/colorUtils.ts`.
//!
//! The editor shows one HSL token per interface colour, suggestions built from
//! the current theme, and a readable text colour for a swatch. The web view
//! parses hex, `rgb()` and `hsl()` through the same helpers, so a colour a user
//! pastes previews here exactly as it does in the Tauri client.

use tterm_terminal::theme::{PaletteText, ThemeColors};

/// The three parts of an HSL colour, as whole degrees and percentages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HslParts {
    /// The hue in degrees, `0..=360`.
    pub h: f64,
    /// The saturation percentage, `0..=100`.
    pub s: f64,
    /// The lightness percentage, `0..=100`.
    pub l: f64,
}

/// Whether `value` is a bare `h s% l%` token, the shape the colour inputs use.
pub fn is_hsl_value(value: &str) -> bool {
    hsl_token_parts(value).is_some()
}

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.min(max).max(min)
}

fn component_to_hex(value: f64) -> String {
    let rounded = clamp(value, 0.0, 255.0).round();
    format!("{:02x}", rounded as u8)
}

/// Builds a lowercase `#rrggbb` string from three components, clamping each.
pub fn rgb_to_hex(r: f64, g: f64, b: f64) -> String {
    format!(
        "#{}{}{}",
        component_to_hex(r),
        component_to_hex(g),
        component_to_hex(b)
    )
}

/// Reads a `#rgb`, `#rrggbb` or bare `rrggbb` colour.
fn hex_to_rgb(hex: &str) -> Option<(f64, f64, f64)> {
    let trimmed = hex.trim();
    let normalized = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let expanded = if normalized.len() == 3 {
        normalized
            .chars()
            .flat_map(|character| [character, character])
            .collect()
    } else {
        normalized.to_string()
    };
    if expanded.len() != 6 || !expanded.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |start: usize| -> Option<f64> {
        u8::from_str_radix(expanded.get(start..start + 2)?, 16)
            .ok()
            .map(f64::from)
    };
    Some((channel(0)?, channel(2)?, channel(4)?))
}

/// Converts an HSL colour to its RGB components, each `0.0..=255.0`.
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let hue = (((h % 360.0) + 360.0) % 360.0) / 360.0;
    let saturation = clamp(s, 0.0, 100.0) / 100.0;
    let lightness = clamp(l, 0.0, 100.0) / 100.0;

    if saturation == 0.0 {
        let gray = lightness * 255.0;
        return (gray, gray, gray);
    }

    let q = if lightness < 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let p = 2.0 * lightness - q;
    let hue_to_rgb = |t: f64| -> f64 {
        let mut shifted = t;
        if shifted < 0.0 {
            shifted += 1.0;
        }
        if shifted > 1.0 {
            shifted -= 1.0;
        }
        if shifted < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * shifted;
        }
        if shifted < 1.0 / 2.0 {
            return q;
        }
        if shifted < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - shifted) * 6.0;
        }
        p
    };

    (
        hue_to_rgb(hue + 1.0 / 3.0) * 255.0,
        hue_to_rgb(hue) * 255.0,
        hue_to_rgb(hue - 1.0 / 3.0) * 255.0,
    )
}

/// Converts HSL parts to lowercase `#rrggbb`, clamping each component.
///
/// This is the inverse of [`hex_to_hsl_parts`] for the picker sliders, which
/// choose hue, saturation and lightness rather than typing a colour.
pub fn hsl_to_hex(parts: HslParts) -> String {
    let (r, g, b) = hsl_to_rgb(parts.h, parts.s, parts.l);
    rgb_to_hex(r, g, b)
}

/// Converts RGB components to whole HSL parts, rounding like `rgbToHsl`.
pub fn rgb_to_hsl(r: f64, g: f64, b: f64) -> HslParts {
    let red = clamp(r, 0.0, 255.0) / 255.0;
    let green = clamp(g, 0.0, 255.0) / 255.0;
    let blue = clamp(b, 0.0, 255.0) / 255.0;
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.0;

    if max == min {
        return HslParts {
            h: 0.0,
            s: 0.0,
            l: (lightness * 100.0).round(),
        };
    }

    let delta = max - min;
    let saturation = if lightness > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let hue = if max == red {
        (green - blue) / delta + if green < blue { 6.0 } else { 0.0 }
    } else if max == green {
        (blue - red) / delta + 2.0
    } else {
        (red - green) / delta + 4.0
    };

    HslParts {
        h: (hue * 60.0).round(),
        s: (saturation * 100.0).round(),
        l: (lightness * 100.0).round(),
    }
}

/// Reads the HSL parts of a hex colour, or `None` when it is not hex.
pub fn hex_to_hsl_parts(hex: &str) -> Option<HslParts> {
    let (r, g, b) = hex_to_rgb(hex)?;
    Some(rgb_to_hsl(r, g, b))
}

fn rgb_to_hsl_token(r: f64, g: f64, b: f64) -> String {
    let parts = rgb_to_hsl(r, g, b);
    format!("{} {}% {}%", parts.h, parts.s, parts.l)
}

/// Reads a hex colour as the bare `h s% l%` token the inputs store.
pub fn hex_to_hsl_token(hex: &str) -> Option<String> {
    let (r, g, b) = hex_to_rgb(hex)?;
    Some(rgb_to_hsl_token(r, g, b))
}

fn parse_unsigned_number(input: &str) -> Option<(f64, usize)> {
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == 0 {
        return None;
    }
    if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit() {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    }
    let number = input.get(..index)?.parse::<f64>().ok()?;
    Some((number, index))
}

/// Skips the whitespace JavaScript's `\s` matches at a token boundary.
fn skip_js_whitespace(input: &str) -> &str {
    input.trim_start_matches(char::is_whitespace)
}

/// Skips one or more whitespace or comma characters, the `[\s,]+` separator.
fn skip_separators(input: &str) -> Option<&str> {
    let rest =
        input.trim_start_matches(|character: char| character.is_whitespace() || character == ',');
    (rest.len() < input.len()).then_some(rest)
}

fn strip_prefix_ignore_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let candidate = input.get(..prefix.len())?;
    candidate
        .eq_ignore_ascii_case(prefix)
        .then(|| input.get(prefix.len()..))
        .flatten()
}

fn hsl_token_parts(value: &str) -> Option<HslParts> {
    let trimmed = value.trim();
    let (h, length) = parse_unsigned_number(trimmed)?;
    let rest = trimmed.get(length..)?;
    let rest = skip_whitespace_separator(rest)?;
    let (s, length) = parse_unsigned_number(rest)?;
    let rest = rest.get(length..)?.strip_prefix('%')?;
    let rest = skip_whitespace_separator(rest)?;
    let (l, length) = parse_unsigned_number(rest)?;
    let rest = rest.get(length..)?.strip_prefix('%')?;
    rest.is_empty().then_some(HslParts { h, s, l })
}

/// The token form separates its numbers with whitespace only, not commas.
fn skip_whitespace_separator(input: &str) -> Option<&str> {
    let rest = skip_js_whitespace(input);
    (rest.len() < input.len()).then_some(rest)
}

fn hsl_function_parts(value: &str) -> Option<HslParts> {
    let rest = strip_prefix_ignore_case(value, "hsla(")
        .or_else(|| strip_prefix_ignore_case(value, "hsl("))?;
    let rest = skip_js_whitespace(rest);
    let (h, length) = parse_unsigned_number(rest)?;
    let rest = rest.get(length..)?;
    let rest = match strip_prefix_ignore_case(rest, "deg") {
        Some(rest) => rest,
        None => rest,
    };
    let rest = skip_separators(rest)?;
    let (s, length) = parse_unsigned_number(rest)?;
    let rest = rest.get(length..)?.strip_prefix('%')?;
    let rest = skip_separators(rest)?;
    let (l, length) = parse_unsigned_number(rest)?;
    let _rest = rest.get(length..)?.strip_prefix('%')?;
    Some(HslParts { h, s, l })
}

fn parse_hsl_parts(value: &str) -> Option<HslParts> {
    hsl_token_parts(value).or_else(|| hsl_function_parts(value))
}

fn rgb_function_parts(value: &str) -> Option<(f64, f64, f64)> {
    let rest = strip_prefix_ignore_case(value, "rgba(")
        .or_else(|| strip_prefix_ignore_case(value, "rgb("))?;
    let rest = skip_js_whitespace(rest);
    let (r, length) = parse_unsigned_number(rest)?;
    let rest = skip_separators(rest.get(length..)?)?;
    let (g, length) = parse_unsigned_number(rest)?;
    let rest = skip_separators(rest.get(length..)?)?;
    let (b, _length) = parse_unsigned_number(rest)?;
    Some((r, g, b))
}

fn is_hash_hex(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('#') else {
        return false;
    };
    matches!(digits.len(), 3 | 6) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Reads a hex, `rgb()` or `hsl()` colour as lowercase `#rrggbb`.
pub fn color_to_hex(value: &str) -> Option<String> {
    let normalized = value.trim();
    if is_hash_hex(normalized) {
        let (r, g, b) = hex_to_rgb(normalized)?;
        return Some(rgb_to_hex(r, g, b));
    }
    if let Some((r, g, b)) = rgb_function_parts(normalized) {
        return Some(rgb_to_hex(r, g, b));
    }
    let parts = parse_hsl_parts(normalized)?;
    let (r, g, b) = hsl_to_rgb(parts.h, parts.s, parts.l);
    Some(rgb_to_hex(r, g, b))
}

/// The text colour a swatch with `background_hex` can show, like
/// `readableTextHex`.
pub fn readable_text_hex(background_hex: &str) -> String {
    let Some((r, g, b)) = hex_to_rgb(background_hex) else {
        return "#ffffff".to_string();
    };
    let luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
    if luminance > 0.58 {
        "#111827".to_string()
    } else {
        "#ffffff".to_string()
    }
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

/// The suggested swatches for an interface colour, deduplicated in order.
pub fn create_theme_suggestions(colors: &ThemeColors) -> Vec<String> {
    let values = [
        &colors.primary,
        &colors.accent,
        &colors.success,
        &colors.warning,
        &colors.destructive,
        &colors.background,
        &colors.foreground,
        &colors.card,
        &colors.muted,
        &colors.border,
    ];
    let mut suggestions = Vec::with_capacity(values.len());
    for value in values {
        if let Some(hex) = color_to_hex(value) {
            push_unique(&mut suggestions, hex);
        }
    }
    suggestions
}

/// The suggested swatches for a terminal colour: the palette's own colours first,
/// then the interface suggestions.
pub fn create_terminal_suggestions(colors: &ThemeColors, terminal: &PaletteText) -> Vec<String> {
    let values = [
        &terminal.background,
        &terminal.foreground,
        &terminal.blue,
        &terminal.green,
        &terminal.red,
        &terminal.yellow,
        &terminal.magenta,
        &terminal.cyan,
    ];
    let mut suggestions = Vec::with_capacity(values.len() + 10);
    for value in values {
        if let Some(hex) = color_to_hex(value) {
            push_unique(&mut suggestions, hex);
        }
    }
    for hex in create_theme_suggestions(colors) {
        push_unique(&mut suggestions, hex);
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_tokens_need_three_whole_or_decimal_percentages() {
        for value in [
            "220 13% 12%",
            " 0 0% 100% ",
            "222.2 84% 4.9%",
            "360 100% 50%",
        ] {
            assert!(is_hsl_value(value), "{value:?}");
        }
        for value in [
            "",
            "220 13 12",
            "#220 13% 12%",
            "hsl(220 13% 12%)",
            "220 13% 12% extra",
            "220, 13%, 12%",
            "-220 13% 12%",
            "220 13% 12",
        ] {
            assert!(!is_hsl_value(value), "{value:?}");
        }
    }

    #[test]
    fn hex_colours_round_trip_like_the_frontend() {
        assert_eq!(
            hex_to_hsl_parts("#79d8ff"),
            Some(HslParts {
                h: 197.0,
                s: 100.0,
                l: 74.0
            })
        );
        assert_eq!(
            hex_to_hsl_parts("#fff"),
            Some(HslParts {
                h: 0.0,
                s: 0.0,
                l: 100.0
            })
        );
        assert_eq!(
            hex_to_hsl_parts("#000"),
            Some(HslParts {
                h: 0.0,
                s: 0.0,
                l: 0.0
            })
        );
        assert_eq!(
            hex_to_hsl_parts("79d8ff"),
            Some(HslParts {
                h: 197.0,
                s: 100.0,
                l: 74.0
            })
        );
        assert_eq!(hex_to_hsl_parts("#12345"), None);
        assert_eq!(hex_to_hsl_parts("#gggggg"), None);
        assert_eq!(hex_to_hsl_parts("not a colour"), None);
    }

    #[test]
    fn hsl_tokens_keep_the_frontend_rounding() {
        assert_eq!(hex_to_hsl_token("#79d8ff").as_deref(), Some("197 100% 74%"));
        assert_eq!(hex_to_hsl_token("#161b22").as_deref(), Some("215 21% 11%"));
        assert_eq!(hex_to_hsl_token("#d7dde8").as_deref(), Some("219 27% 88%"));
        assert_eq!(hex_to_hsl_token("#c8d2dc").as_deref(), Some("210 22% 82%"));
        assert_eq!(hex_to_hsl_token("rgba(77, 182, 255, 0.22)"), None);
        assert_eq!(hex_to_hsl_token("hsl(210 40% 50%)"), None);
    }

    #[test]
    fn a_pasted_colour_becomes_lowercase_hex() {
        for (input, expected) in [
            ("#abc", "#aabbcc"),
            ("#ABC", "#aabbcc"),
            (" #79D8FF ", "#79d8ff"),
            ("rgb(1, 2, 3)", "#010203"),
            ("rgba(255, 0, 16, 0.5)", "#ff0010"),
            ("RGB( 12 , 34 , 56 )", "#0c2238"),
            ("rgb(300, 1, 0)", "#ff0100"),
            ("hsl(210 40% 50%)", "#4d7fb3"),
            ("hsl(210deg, 40%, 50%)", "#4d7fb3"),
            ("hsla(0, 100%, 50%, 0.5)", "#ff0000"),
            ("HSL(0 0% 100%)", "#ffffff"),
        ] {
            assert_eq!(color_to_hex(input).as_deref(), Some(expected), "{input:?}");
        }
        for input in [
            "",
            "#12",
            "#1234567",
            "123456",
            "rgb()",
            "rgb(1 2)",
            "hsl(210 40 50)",
            "not a colour",
        ] {
            assert_eq!(color_to_hex(input), None, "{input:?}");
        }
    }

    #[test]
    fn readable_text_picks_the_dark_or_light_label() {
        assert_eq!(readable_text_hex("#d7dde8"), "#111827");
        assert_eq!(readable_text_hex("#ffffff"), "#111827");
        assert_eq!(readable_text_hex("#111827"), "#ffffff");
        assert_eq!(readable_text_hex("hsl(0 0% 100%)"), "#ffffff");
        assert_eq!(readable_text_hex("#a0a0a0"), "#111827");
    }

    fn colored_theme() -> ThemeColors {
        ThemeColors {
            background: "220 13% 12%".to_string(),
            foreground: "#d7dde8".to_string(),
            primary: "#79d8ff".to_string(),
            accent: "#79d8ff".to_string(),
            success: "142 72% 42%".to_string(),
            warning: "38 92% 52%".to_string(),
            destructive: "0 84% 60%".to_string(),
            card: "220 13% 18%".to_string(),
            muted: "not a colour".to_string(),
            border: "0 0% 24%".to_string(),
            ..ThemeColors::dark_default()
        }
    }

    #[test]
    fn theme_suggestions_deduplicate_and_skip_unreadable_values() {
        assert_eq!(
            create_theme_suggestions(&colored_theme()),
            [
                "#79d8ff", "#1eb857", "#f5a314", "#ef4343", "#1b1d23", "#d7dde8", "#282c34",
                "#3d3d3d",
            ]
        );
    }

    #[test]
    fn terminal_suggestions_put_the_palette_first_then_the_interface_colors() {
        let terminal = PaletteText {
            background: "hsl(220 13% 12%)".to_string(),
            foreground: "#d7dde8".to_string(),
            blue: "#6aaeff".to_string(),
            green: "#7bd88f".to_string(),
            red: "#f16c75".to_string(),
            yellow: "#e6c16a".to_string(),
            magenta: "#c792ea".to_string(),
            cyan: "#66d9ef".to_string(),
            ..PaletteText::default()
        };

        assert_eq!(
            create_terminal_suggestions(&colored_theme(), &terminal),
            [
                "#1b1d23", "#d7dde8", "#6aaeff", "#7bd88f", "#f16c75", "#e6c16a", "#c792ea",
                "#66d9ef", "#79d8ff", "#1eb857", "#f5a314", "#ef4343", "#282c34", "#3d3d3d",
            ]
        );
    }

    #[test]
    fn the_builtin_theme_gives_the_frontend_suggestion_list() {
        let preset =
            crate::theme::definitions::get_preset_theme("default").expect("the default preset");
        assert_eq!(
            create_theme_suggestions(&preset.colors),
            [
                "#0070cc", "#1eb857", "#f5a314", "#ef4343", "#1b1d23", "#cccccc", "#282c34",
                "#333842", "#3d3d3d",
            ]
        );
        let suggestions = create_terminal_suggestions(&preset.colors, &preset.terminal);
        assert_eq!(suggestions.len(), 16);
        assert_eq!(suggestions.first().map(String::as_str), Some("#1b1d23"));
    }
}
