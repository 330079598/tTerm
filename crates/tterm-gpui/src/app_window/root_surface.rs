//! The window root surface behind the application view.
//!
//! `gpui_kit::open_window` wraps the application view in `gpui_base::Root`.
//! `gpui-component`'s root plugin paints that surface with the opaque toolkit
//! background; refining the root's own style with a transparent fill overrides
//! the plugin default while the saved window blur is on. Clearing the
//! refinement restores the plugin's opaque fill when the blur is off.

use gpui_kit::base::Root;
use gpui_kit::{App, Fill, Styled as _, Window, transparent_black};

/// Applies the saved window blur to the window's root surface.
///
/// A window without a `gpui_base::Root`, such as a view mounted directly by a
/// test, has no plugin-painted cover, so this is a no-op there.
pub(crate) fn sync(window: &mut Window, cx: &mut App, window_blur: bool) {
    let Some(Some(root)) = window.root::<Root>() else {
        return;
    };
    root.update(cx, |root, cx| {
        let style = root.style();
        if window_blur {
            let transparent = Fill::from(transparent_black());
            if style.background.as_ref() != Some(&transparent) {
                style.background = Some(transparent);
                cx.notify();
            }
        } else if style.background.take().is_some() {
            cx.notify();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::sync;
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, IntoElement, Render, Styled as _, TestAppContext, Window, div,
    };

    struct Content;

    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui_kit::test]
    fn the_root_surface_turns_transparent_for_blur_and_restores_the_plugin_default(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (root, visual) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Content);
            Root::new(content, window, cx)
        });

        visual.update(|window, cx| sync(window, cx, false));
        let background =
            visual.update(|_, cx| root.update(cx, |root, _| root.style().background.clone()));
        assert_eq!(
            background, None,
            "blur off leaves the plugin background in place"
        );

        visual.update(|window, cx| sync(window, cx, true));
        let fill = visual
            .update(|_, cx| root.update(cx, |root, _| root.style().background.clone()))
            .expect("blur on sets a transparent root fill");
        assert!(
            fill.color()
                .is_some_and(|background| background.is_transparent()),
            "the root fill becomes fully transparent with blur on"
        );

        visual.update(|window, cx| sync(window, cx, false));
        let restored =
            visual.update(|_, cx| root.update(cx, |root, _| root.style().background.clone()));
        assert_eq!(
            restored, None,
            "blur off clears the refinement so the plugin fill returns"
        );
        visual.update(|window, _| window.remove_window());
    }

    #[gpui_kit::test]
    fn syncing_without_a_window_root_is_a_no_op(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_content, visual) = cx.add_window_view(|_, _| Content);
        visual.update(|window, cx| {
            sync(window, cx, true);
            window.render_frame(cx);
        });
        visual.update(|window, _| window.remove_window());
    }
}
