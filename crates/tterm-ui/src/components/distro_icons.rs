//! The distribution icons the server monitor draws.
//!
//! `public/assets/distro-icons/` stays the single copy of these files: the
//! React client loads them by URL, and this crate embeds the same bytes at
//! build time so the GPUI client needs no asset directory of its own. The test
//! below reads that directory and fails when a file is not listed here, so a
//! new distribution cannot land in one client only.
//!
//! The keys are the slugs `tterm_core::distro::DistroId::as_str` returns, which
//! `distro_icon_src` turns into `/assets/distro-icons/<slug>.svg`. This crate
//! does not depend on `tterm-core`, so it takes the slug rather than the enum and
//! keeps the toolkit free of the model crate.

/// The generic Linux icon, which also answers for a distribution without one.
const LINUX: &[u8] = include_bytes!("../../../../public/assets/distro-icons/linux.svg");

/// The SVG bytes for a distribution slug, or the generic Linux icon.
pub fn distro_icon_bytes(id: &str) -> &'static [u8] {
    match id {
        "alma" => include_bytes!("../../../../public/assets/distro-icons/alma.svg"),
        "alpine" => include_bytes!("../../../../public/assets/distro-icons/alpine.svg"),
        "amazon" => include_bytes!("../../../../public/assets/distro-icons/amazon.svg"),
        "antix" => include_bytes!("../../../../public/assets/distro-icons/antix.svg"),
        "arch" => include_bytes!("../../../../public/assets/distro-icons/arch.svg"),
        "bazzite" => include_bytes!("../../../../public/assets/distro-icons/bazzite.svg"),
        "biglinux" => include_bytes!("../../../../public/assets/distro-icons/biglinux.svg"),
        "cachyos" => include_bytes!("../../../../public/assets/distro-icons/cachyos.svg"),
        "centos" => include_bytes!("../../../../public/assets/distro-icons/centos.svg"),
        "debian" => include_bytes!("../../../../public/assets/distro-icons/debian.svg"),
        "deepin" => include_bytes!("../../../../public/assets/distro-icons/deepin.svg"),
        "elementary" => include_bytes!("../../../../public/assets/distro-icons/elementary.svg"),
        "endeavouros" => {
            include_bytes!("../../../../public/assets/distro-icons/endeavouros.svg")
        }
        "fedora" => include_bytes!("../../../../public/assets/distro-icons/fedora.svg"),
        "freebsd" => include_bytes!("../../../../public/assets/distro-icons/freebsd.svg"),
        "garuda" => include_bytes!("../../../../public/assets/distro-icons/garuda.svg"),
        "gentoo" => include_bytes!("../../../../public/assets/distro-icons/gentoo.svg"),
        "kali" => include_bytes!("../../../../public/assets/distro-icons/kali.svg"),
        "linuxmint" => include_bytes!("../../../../public/assets/distro-icons/linuxmint.svg"),
        "macos" => include_bytes!("../../../../public/assets/distro-icons/macos.svg"),
        "manjaro" => include_bytes!("../../../../public/assets/distro-icons/manjaro.svg"),
        "mx" => include_bytes!("../../../../public/assets/distro-icons/mx.svg"),
        "nixos" => include_bytes!("../../../../public/assets/distro-icons/nixos.svg"),
        "nobara" => include_bytes!("../../../../public/assets/distro-icons/nobara.svg"),
        "oracle" => include_bytes!("../../../../public/assets/distro-icons/oracle.svg"),
        "parrot" => include_bytes!("../../../../public/assets/distro-icons/parrot.svg"),
        "popos" => include_bytes!("../../../../public/assets/distro-icons/popos.svg"),
        "rhel" => include_bytes!("../../../../public/assets/distro-icons/rhel.svg"),
        "rocky" => include_bytes!("../../../../public/assets/distro-icons/rocky.svg"),
        "slackware" => include_bytes!("../../../../public/assets/distro-icons/slackware.svg"),
        "suse" => include_bytes!("../../../../public/assets/distro-icons/suse.svg"),
        "ubuntu" => include_bytes!("../../../../public/assets/distro-icons/ubuntu.svg"),
        "void" => include_bytes!("../../../../public/assets/distro-icons/void.svg"),
        "zorin" => include_bytes!("../../../../public/assets/distro-icons/zorin.svg"),
        // "linux" and every slug this client does not know show the generic
        // penguin, exactly as `detect_distro_id` falls back to `DistroId::Linux`.
        _ => LINUX,
    }
}

#[cfg(test)]
mod tests {
    use super::LINUX;
    use super::distro_icon_bytes;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// The shared asset directory both clients read.
    fn directory() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/assets/distro-icons")
    }

    fn is_svg(bytes: &[u8]) -> bool {
        let text = std::str::from_utf8(bytes).expect("a UTF-8 icon");
        text.starts_with("<svg") && text.trim_end().ends_with("</svg>")
    }

    #[test]
    fn every_shared_distro_file_is_embedded_verbatim() {
        let mut checked = 0;
        for entry in fs::read_dir(directory()).expect("the distro icon directory") {
            let path = entry.expect("a directory entry").path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("svg") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("a file stem");
            let file = fs::read(&path).expect("an icon file");
            let embedded = distro_icon_bytes(name);
            assert_eq!(embedded, file.as_slice(), "{name}.svg is embedded verbatim");
            assert!(is_svg(embedded), "{name}.svg is a self-contained SVG");
            checked += 1;
        }
        assert_eq!(checked, 35, "every distro icon file is checked");
    }

    #[test]
    fn known_and_unknown_slugs_answer_with_svg_bytes() {
        for slug in ["ubuntu", "macos", "debian", "linux", "unknown"] {
            assert!(is_svg(distro_icon_bytes(slug)), "{slug} has an icon");
        }
        assert_eq!(
            distro_icon_bytes("ubuntu"),
            fs::read(directory().join("ubuntu.svg"))
                .expect("the Ubuntu icon")
                .as_slice()
        );
        assert_eq!(
            distro_icon_bytes("macos"),
            fs::read(directory().join("macos.svg"))
                .expect("the macOS icon")
                .as_slice()
        );
        assert_eq!(distro_icon_bytes("linux"), LINUX);
        assert_eq!(
            distro_icon_bytes("unknown"),
            LINUX,
            "an unknown slug shows the generic Linux icon"
        );
    }
}
