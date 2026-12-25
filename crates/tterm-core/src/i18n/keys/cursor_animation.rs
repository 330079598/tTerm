//! Catalogue keys for smooth cursor movement and the cursor trail on the
//! terminal page.

use super::super::translate::TranslationKey;

translation_keys! {
    CURSOR_BLINK => "fontSettings.cursorBlink",
    CURSOR_BLINK_DESC => "fontSettings.cursorBlinkDesc",
    CURSOR_SMOOTH_ANIMATION => "fontSettings.cursorSmoothAnimation",
    CURSOR_SMOOTH_ANIMATION_DESC => "fontSettings.cursorSmoothAnimationDesc",
    CURSOR_SMOOTH_ANIMATION_OFF => "fontSettings.cursorSmoothAnimations.off",
    CURSOR_SMOOTH_ANIMATION_EXPLICIT => "fontSettings.cursorSmoothAnimations.explicit",
    CURSOR_SMOOTH_ANIMATION_ON => "fontSettings.cursorSmoothAnimations.on",
    CURSOR_TRAIL => "fontSettings.cursorTrail",
    CURSOR_TRAIL_DESC => "fontSettings.cursorTrailDesc",
}
