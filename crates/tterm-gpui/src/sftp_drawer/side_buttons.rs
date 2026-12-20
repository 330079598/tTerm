//! Mouse side-button navigation for the SFTP drawer.
//!
//! A mouse's Back and Forward buttons are delivered to whatever is under the
//! pointer. The drawer listens for them on its root and navigates its own
//! history, except while an overlay is open: the press is still recorded so
//! the release cannot fall through to the drawer's history, but it does not
//! navigate. The press is tracked in a small pure state machine so its rules
//! can be tested without a window.

use gpui_kit::{
    App, Context, Div, InteractiveElement, MouseButton, MouseDownEvent, MouseUpEvent,
    NavigationDirection, Stateful,
};

use super::panel::SftpDrawerView;

/// One side-button press waiting for the release that ends it.
#[derive(Debug, Clone, Copy)]
struct SideButtonPress {
    /// Which side button the user pressed.
    direction: NavigationDirection,
    /// Whether an overlay covered the drawer when the press arrived.
    blocked: bool,
}

/// The side-button press that is waiting for its release.
#[derive(Debug, Default)]
pub(super) struct SideButtonPressState {
    pending: Option<SideButtonPress>,
}

impl SideButtonPressState {
    /// Records a press of `direction`, noting whether an overlay was open.
    pub(super) fn begin(&mut self, direction: NavigationDirection, blocked: bool) {
        self.pending = Some(SideButtonPress { direction, blocked });
    }

    /// Ends the pending press and returns the direction when the release
    /// matches a press that was not blocked.
    pub(super) fn finish(&mut self, direction: NavigationDirection) -> Option<NavigationDirection> {
        let press = self.pending.take()?;
        (press.direction == direction && !press.blocked).then_some(direction)
    }

    /// Forgets the pending press, so its release does nothing.
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
}

impl SftpDrawerView {
    /// Attaches the drawer's mouse side-button handlers to its root.
    ///
    /// The press listener runs in the capture phase so it sees the drawer
    /// before the context menu's outside-click handler dismisses the menu,
    /// which lets it record whether a blocking overlay was open. It does not
    /// stop propagation there: the same press must still reach the menu's
    /// outside-click handler so the menu closes.
    pub(super) fn attach_side_button_handlers(
        &self,
        root: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        root.capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _window, cx| {
            if let MouseButton::Navigate(direction) = event.button {
                this.handle_side_button_down(direction, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                this.handle_side_button_up(NavigationDirection::Back, cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                this.handle_side_button_up(NavigationDirection::Forward, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|this, _event: &MouseUpEvent, _window, _cx| {
                this.side_button_press.cancel();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|this, _event: &MouseUpEvent, _window, _cx| {
                this.side_button_press.cancel();
            }),
        )
    }

    /// Whether an open dialog or menu should keep a side-button release from
    /// navigating the drawer underneath it.
    fn has_blocking_overlay(&self, cx: &App) -> bool {
        let dialog_open = self
            .active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| !state.dialog.is_none())
            })
            .unwrap_or(false);
        dialog_open
            || self.external_menu_open()
            || self.menu.is_open(cx)
            || self.context_menu_open()
    }

    /// Records a side-button press and whether an overlay blocked it.
    fn handle_side_button_down(&mut self, direction: NavigationDirection, cx: &mut Context<Self>) {
        let blocked = self.has_blocking_overlay(cx);
        self.side_button_press.begin(direction, blocked);
    }

    /// Navigates when a side-button release matches an unblocked press.
    fn handle_side_button_up(&mut self, direction: NavigationDirection, cx: &mut Context<Self>) {
        let Some(direction) = self.side_button_press.finish(direction) else {
            return;
        };
        if self.has_blocking_overlay(cx) {
            return;
        }
        match direction {
            NavigationDirection::Back => {
                self.go_back(cx);
            }
            NavigationDirection::Forward => {
                self.go_forward(cx);
            }
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::NavigationDirection;

    use super::SideButtonPressState;

    #[test]
    fn matching_press_and_release_fires_back_and_forward_once() {
        let mut state = SideButtonPressState::default();

        state.begin(NavigationDirection::Back, false);
        assert_eq!(
            state.finish(NavigationDirection::Back),
            Some(NavigationDirection::Back)
        );
        assert_eq!(state.finish(NavigationDirection::Back), None);

        state.begin(NavigationDirection::Forward, false);
        assert_eq!(
            state.finish(NavigationDirection::Forward),
            Some(NavigationDirection::Forward)
        );
        assert_eq!(state.finish(NavigationDirection::Forward), None);
    }

    #[test]
    fn mismatched_direction_cancels_without_firing() {
        let mut state = SideButtonPressState::default();

        state.begin(NavigationDirection::Back, false);
        assert_eq!(state.finish(NavigationDirection::Forward), None);
        assert_eq!(state.finish(NavigationDirection::Back), None);
    }

    #[test]
    fn blocked_press_does_not_fire() {
        let mut state = SideButtonPressState::default();

        state.begin(NavigationDirection::Back, true);
        assert_eq!(state.finish(NavigationDirection::Back), None);
    }

    #[test]
    fn stray_release_without_press_does_not_fire() {
        let mut state = SideButtonPressState::default();

        assert_eq!(state.finish(NavigationDirection::Back), None);
        assert_eq!(state.finish(NavigationDirection::Forward), None);
    }

    #[test]
    fn cancel_drops_the_pending_press() {
        let mut state = SideButtonPressState::default();

        state.begin(NavigationDirection::Back, false);
        state.cancel();
        assert_eq!(state.finish(NavigationDirection::Back), None);
    }
}
