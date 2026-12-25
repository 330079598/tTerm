use crate::tokens::palette::Colors;

/// A theme of the stylesheet: the values that `:root` or a `[data-theme="…"]`
/// block declares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    /// The value of `data-theme` that selects this theme; the default theme is
    /// served from `:root` instead. A theme from the bundled library keeps its
    /// own id here, which is not a selector the stylesheet declares.
    pub id: &'static str,
    /// The colours the theme declares for the interface.
    pub colors: Colors,
    /// Whether the stylesheet's dark variant applies. This is kept separately
    /// from `id` because a library theme's id does not name a preset selector.
    pub(crate) dark: bool,
    /// The opacity of card-like surfaces. The bundled themes are opaque; a
    /// window can lower this so settings cards read as glass over a blurred
    /// backdrop while dialogs and menus stay opaque.
    pub(crate) card_alpha: f32,
}

impl Theme {
    /// A theme built from a bundled library entry: the entry's own id, the
    /// interface colours derived from it, and the darkness that derivation
    /// decided rather than one guessed from the id.
    pub const fn library(id: &'static str, colors: Colors, dark: bool) -> Self {
        Self {
            id,
            colors,
            dark,
            card_alpha: 1.0,
        }
    }

    /// Matches the stylesheet's `dark:` variant.
    pub fn uses_dark_variant(self) -> bool {
        self.dark
    }

    /// Returns this theme with card-like surfaces painted at `alpha`.
    ///
    /// The value is clamped to `0.0..=1.0`; `1.0` keeps the opaque surfaces
    /// the bundled themes use.
    pub fn with_card_alpha(mut self, alpha: f32) -> Self {
        self.card_alpha = alpha.clamp(0.0, 1.0);
        self
    }

    /// The opacity of card-like surfaces, in `0.0..=1.0`.
    pub fn card_alpha(self) -> f32 {
        self.card_alpha
    }
}

#[cfg(test)]
mod tests {
    use crate::tokens::palette::DARK;

    #[test]
    fn card_alpha_defaults_to_opaque_and_clamps() {
        assert_eq!(DARK.card_alpha(), 1.0);
        assert_eq!(DARK.with_card_alpha(0.4).card_alpha(), 0.4);
        assert_eq!(DARK.with_card_alpha(-1.0).card_alpha(), 0.0);
        assert_eq!(DARK.with_card_alpha(2.0).card_alpha(), 1.0);
    }
}
