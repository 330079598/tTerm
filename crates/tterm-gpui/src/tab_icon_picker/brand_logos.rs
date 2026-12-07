//! The shells and tools a tab icon can name, from `src/lib/brandLogos.ts`.
//!
//! `tterm-core` keeps its table of brand logos private to the tab icon model: a
//! tab only needs an id's color, which [`tterm_core::workspace::tab_icons::picked_logo_color`]
//! answers. The picker also lays the logos out in their own order and shows
//! each owner's name, which the catalogue does not carry, so the names and
//! that order live here. The tests keep this table in step with the core one.

/// One shell's or tool's logo.
pub(super) struct BrandLogo {
    /// The identifier after `logo:` that names the logo.
    pub(super) id: &'static str,
    /// The name its owner gives it, which is not translated.
    pub(super) name: &'static str,
    /// The color it is tinted with, or an empty string for the text color.
    pub(super) color: &'static str,
}

/// Every logo the picker offers, in the order the reference picker lays them
/// out: shells, then platforms, then languages and tools, then services.
pub(super) const BRAND_LOGOS: &[BrandLogo] = &[
    BrandLogo {
        id: "bash",
        name: "Bash",
        color: "#4eaa25",
    },
    BrandLogo {
        id: "zsh",
        name: "Zsh",
        color: "#f15a24",
    },
    BrandLogo {
        id: "nushell",
        name: "Nushell",
        color: "#4e9a06",
    },
    BrandLogo {
        id: "git",
        name: "Git",
        color: "#f03c2e",
    },
    // Black logos and Tux's yellow fade into one theme or the other, so these
    // take the text color.
    BrandLogo {
        id: "github",
        name: "GitHub",
        color: "",
    },
    BrandLogo {
        id: "gitlab",
        name: "GitLab",
        color: "#fc6d26",
    },
    BrandLogo {
        id: "linux",
        name: "Linux",
        color: "",
    },
    BrandLogo {
        id: "apple",
        name: "Apple",
        color: "",
    },
    BrandLogo {
        id: "raspberry-pi",
        name: "Raspberry Pi",
        color: "#a22846",
    },
    BrandLogo {
        id: "docker",
        name: "Docker",
        color: "#2496ed",
    },
    BrandLogo {
        id: "kubernetes",
        name: "Kubernetes",
        color: "#326ce5",
    },
    BrandLogo {
        id: "python",
        name: "Python",
        color: "#3776ab",
    },
    BrandLogo {
        id: "nodejs",
        name: "Node.js",
        color: "#5fa04e",
    },
    BrandLogo {
        id: "go",
        name: "Go",
        color: "#00add8",
    },
    BrandLogo {
        id: "vim",
        name: "Vim",
        color: "#019733",
    },
    BrandLogo {
        id: "tmux",
        name: "tmux",
        color: "#1bb91f",
    },
    BrandLogo {
        id: "redis",
        name: "Redis",
        color: "#ff4438",
    },
    BrandLogo {
        id: "postgresql",
        name: "PostgreSQL",
        color: "#4169e1",
    },
    BrandLogo {
        id: "mysql",
        name: "MySQL",
        color: "#4479a1",
    },
    BrandLogo {
        id: "mongodb",
        name: "MongoDB",
        color: "#47a248",
    },
    BrandLogo {
        id: "nginx",
        name: "NGINX",
        color: "#009639",
    },
    BrandLogo {
        id: "ansible",
        name: "Ansible",
        color: "#ee0000",
    },
    BrandLogo {
        id: "terraform",
        name: "Terraform",
        color: "#844fba",
    },
    BrandLogo {
        id: "google-cloud",
        name: "Google Cloud",
        color: "#4285f4",
    },
    BrandLogo {
        id: "cloudflare",
        name: "Cloudflare",
        color: "#f38020",
    },
];

/// The logo with `id`, or `None` for an id this table does not name.
///
/// Only the tests below look a logo up by id; the picker walks the whole
/// table, so the lookup is compiled for them alone.
#[cfg(test)]
pub(super) fn brand_logo(id: &str) -> Option<&'static BrandLogo> {
    BRAND_LOGOS.iter().find(|logo| logo.id == id)
}
