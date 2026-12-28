use super::*;

#[test]
fn typed_colours_normalize_to_lowercase_rrggbb() {
    assert_eq!(normalize_hex("#A371F7"), Some("#a371f7".to_string()));
    assert_eq!(normalize_hex("a371f7"), Some("#a371f7".to_string()));
    assert_eq!(normalize_hex("  #abc "), Some("#aabbcc".to_string()));
    assert_eq!(normalize_hex(""), None);
    assert_eq!(normalize_hex("#"), None);
    assert_eq!(normalize_hex("#a371f"), None);
    assert_eq!(normalize_hex("#gggggg"), None);
    assert_eq!(normalize_hex("#a371f7a"), None);
}

#[test]
fn the_area_holds_saturated_and_grey_colours() {
    for hex in [
        "#ff0000", "#00ff00", "#0000ff", "#ffffff", "#000000", "#808080",
    ] {
        let position = hsl_of_hex(hex).unwrap_or_else(|| panic!("{hex} has a position"));
        assert_eq!(hex_of_hsl(position), hex, "{hex} drifts through the area");
    }
}

#[test]
fn a_shorthand_colour_has_the_position_of_its_long_form() {
    assert_eq!(hsl_of_hex("f60"), hsl_of_hex("#ff6600"));
    assert_eq!(hsl_of_hex("not a colour"), None);
}

#[test]
fn positions_clamp_to_their_ranges() {
    assert_eq!(clamp([-5, 120, -1]), [0, 100, 0]);
    assert_eq!(clamp([400, 50, 101]), [360, 50, 100]);
    assert_eq!(hex_of_hsl([360, 100, 50]), hex_of_hsl([0, 100, 50]));
}

#[test]
fn ink_reads_on_light_and_dark_fills() {
    assert_eq!(readable_ink(color_of_hsl([0, 0, 100])).l, 0.0);
    assert_eq!(readable_ink(color_of_hsl([0, 0, 0])).l, 1.0);
}
