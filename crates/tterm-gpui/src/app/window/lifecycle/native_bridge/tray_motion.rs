//! Drives the tray host on the application thread and feeds it what the
//! agents across every tab are doing, so the tray crab types or waves.

use std::sync::Arc;

use gpui_kit::{App, Entity};
use tterm_core::config::AppConfig;

use super::super::super::Prototype;
use crate::app::native_tray::{TrayHandle, TrayHost, Wake};

/// Applies the tray host's commands as they arrive and, while the crab
/// animates, draws its frames in between.
pub(super) fn drive_tray_host(cx: &mut App, mut tray_host: TrayHost, tray: Arc<TrayHandle>) {
    let executor = cx.background_executor().clone();
    cx.spawn(async move |_| {
        loop {
            match tray_host.wait(|delay| executor.timer(delay)).await {
                Wake::Command(command) => tray_host.apply(command),
                Wake::Frame => tray_host.advance(),
                Wake::Closed => break,
            }
            if let Some(error) = tray.take_error() {
                eprintln!("tterm-gpui: failed to apply a tray command: {error}");
            }
        }
    })
    .detach();
}

/// Tells the tray what the agents across every tab are doing whenever that
/// changes, and whether the user lets it animate whenever the setting does.
pub(super) fn feed_agent_activity(cx: &mut App, root: &Entity<Prototype>, tray: &Arc<TrayHandle>) {
    let factory = &root.read(cx).factory;
    let attention = factory.sessions.attention();
    let config = factory.config.clone();

    let activity_tray = Arc::clone(tray);
    attention
        .borrow_mut()
        .watch_agent_activity(move |activity| {
            report(activity_tray.set_agent_activity(activity));
        });

    let animated =
        |config: &AppConfig, cx: &App| config.tray_agent_animation && !cx.reduce_motion();
    let mut shown = animated(config.read(cx).config(), cx);
    report(tray.set_animated(shown));
    let animated_tray = Arc::clone(tray);
    cx.observe(&config, move |config, cx| {
        let wanted = animated(config.read(cx).config(), cx);
        if wanted != shown {
            shown = wanted;
            report(animated_tray.set_animated(wanted));
        }
    })
    .detach();
}

fn report(queued: Result<(), String>) {
    if let Err(error) = queued {
        eprintln!("tterm-gpui: failed to update the tray animation: {error}");
    }
}
