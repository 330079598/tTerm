use super::{
    LINUX_FONT_FAMILY, MACOS_FONT_FAMILY, WINDOWS_FONT_FAMILY, default_font_family,
    detected_font_family, first_installed_font,
};

fn fonts(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn puts_a_nerd_font_before_each_systems_monospace_font() {
    assert!(
        MACOS_FONT_FAMILY.starts_with("\"JetBrains Mono Nerd Font\", ")
            && MACOS_FONT_FAMILY.contains("Menlo")
    );
    assert!(
        WINDOWS_FONT_FAMILY.starts_with("\"JetBrains Mono Nerd Font\", ")
            && WINDOWS_FONT_FAMILY.contains("Consolas")
    );
    assert!(
        LINUX_FONT_FAMILY.starts_with("\"JetBrains Mono Nerd Font\", ")
            && LINUX_FONT_FAMILY.contains("DejaVu")
    );
}

#[test]
fn detects_the_build_platforms_font_chain() {
    assert_eq!(default_font_family("macos"), MACOS_FONT_FAMILY);
    assert_eq!(default_font_family("windows"), WINDOWS_FONT_FAMILY);
    assert_eq!(default_font_family("linux"), LINUX_FONT_FAMILY);
    assert_eq!(
        detected_font_family(),
        default_font_family(std::env::consts::OS)
    );
}

#[test]
fn gives_an_unknown_platform_linuxs_fonts() {
    assert_eq!(default_font_family("freebsd"), default_font_family("linux"));
    assert_eq!(default_font_family("freebsd"), LINUX_FONT_FAMILY);
}

#[test]
fn names_the_first_font_of_the_chain_the_system_has() {
    let chain = "\"JetBrains Mono Nerd Font\", \"JetBrains Mono\", Menlo, monospace";

    assert_eq!(
        first_installed_font(chain, &fonts(&["Menlo", "jetbrains mono"])),
        "JetBrains Mono"
    );
    assert_eq!(first_installed_font(chain, &fonts(&["Menlo"])), "Menlo");
}

#[test]
fn keeps_the_chain_when_none_of_it_is_installed() {
    let chain = "\"JetBrains Mono Nerd Font\", \"JetBrains Mono\", Menlo, monospace";

    assert_eq!(first_installed_font(chain, &[]), chain);
}

#[test]
fn trims_each_entry_like_javascript() {
    let chain = "\u{feff}Menlo\u{00a0}, monospace";

    assert_eq!(
        first_installed_font(chain, &fonts(&["MENLO"])),
        "Menlo",
        "JavaScript trim removes a byte order mark and a no-break space"
    );
}

#[test]
fn drops_one_quote_from_each_end_of_each_entry() {
    assert_eq!(
        first_installed_font("\"\"Menlo\"\", monospace", &fonts(&["\"menlo\""])),
        "\"Menlo\""
    );
    assert_eq!(
        first_installed_font("'Menlo', monospace", &fonts(&["menlo"])),
        "Menlo"
    );
}
