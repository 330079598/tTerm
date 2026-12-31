use super::*;
use std::task::Poll;
use tray_icon::menu::MenuId;
use tterm_platform::tray::MenuEntry;

fn actions() -> UnboundedSender<String> {
    mpsc::unbounded_channel().0
}

/// Resolves a future that is already ready without starting a runtime.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn click(button: MouseButton, button_state: MouseButtonState) -> TrayIconEvent {
    TrayIconEvent::Click {
        id: tray_icon::TrayIconId::new("test"),
        position: tray_icon::dpi::PhysicalPosition::new(0.0, 0.0),
        rect: tray_icon::Rect::default(),
        button,
        button_state,
        activation_token: None,
    }
}

#[test]
fn the_handle_can_be_cloned_into_other_threads() {
    fn assert_traits<T: Clone + Send + Sync>() {}
    assert_traits::<TrayHandle>();
}

#[test]
fn the_handle_only_queues_what_the_host_applies() {
    let (handle, mut host) = channel(actions());
    handle
        .present(TrayModel {
            entries: Vec::new(),
        })
        .expect("the host is running");
    handle
        .set_tooltip("tTerm".to_string())
        .expect("the host is running");
    assert!(
        !handle.is_present(),
        "a queued present is not an applied one"
    );
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::Present(model)) if model.entries.is_empty()
    ));
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::SetTooltip(text)) if text == "tTerm"
    ));
    assert!(host.commands.try_recv().is_err());
}

#[test]
fn a_queued_removal_clears_presence_before_the_host_applies_it() {
    let (handle, mut host) = channel(actions());
    // The state a successful `Present` apply leaves behind. Applying one
    // here would create an `NSStatusItem`, which needs the running event
    // loop a unit test does not have.
    host.shared.presence.set(true);
    assert!(handle.is_present());
    handle.remove().expect("the host is running");
    assert!(!handle.is_present());
    assert!(matches!(host.commands.try_recv(), Ok(HostCommand::Remove)));
}

#[test]
fn a_present_after_a_removal_is_queued_again() {
    let (handle, mut host) = channel(actions());
    host.shared.presence.set(true);
    handle.remove().expect("the host is running");
    handle
        .present(TrayModel {
            entries: Vec::new(),
        })
        .expect("the host is running");
    assert!(
        !handle.is_present(),
        "the removal is still waiting to be applied"
    );
    assert!(matches!(host.commands.try_recv(), Ok(HostCommand::Remove)));
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::Present(_))
    ));
}

#[test]
fn a_closed_host_makes_every_delivery_fail() {
    let (handle, host) = channel(actions());
    drop(host);
    assert!(
        handle
            .present(TrayModel {
                entries: Vec::new()
            })
            .is_err()
    );
    assert!(handle.set_tooltip("tTerm".to_string()).is_err());
    assert!(handle.dispatch(Box::new(|| {})).is_err());
    assert!(handle.remove().is_err());
    assert!(!handle.is_present());
}

#[test]
fn take_error_reports_the_last_failure_once() {
    let (handle, host) = channel(actions());
    assert_eq!(handle.take_error(), None);
    host.shared.record_error("the first failure".to_string());
    host.shared.record_error("the last failure".to_string());
    assert_eq!(handle.take_error().as_deref(), Some("the last failure"));
    assert_eq!(handle.take_error(), None);
}

#[test]
fn dispatch_runs_its_closure_when_the_host_applies_it() {
    let (handle, mut host) = channel(actions());
    let ran = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    handle
        .dispatch(Box::new(move || flag.store(true, Ordering::SeqCst)))
        .expect("the host is running");
    assert!(!ran.load(Ordering::SeqCst));
    let command = block_on(host.recv()).expect("a queued command");
    host.apply(command);
    assert!(ran.load(Ordering::SeqCst));
}

#[test]
fn a_tooltip_waits_for_the_next_icon() {
    let (handle, mut host) = channel(actions());
    handle
        .set_tooltip("tTerm".to_string())
        .expect("the host is running");
    let command = block_on(host.recv()).expect("a queued command");
    host.apply(command);
    assert_eq!(host.tooltip.as_deref(), Some("tTerm"));
}

#[test]
fn a_left_release_asks_for_the_window_and_other_clicks_do_not() {
    assert_eq!(
        tray_action(&click(MouseButton::Left, MouseButtonState::Up)).as_deref(),
        Some("tray-show")
    );
    assert_eq!(
        tray_action(&click(MouseButton::Left, MouseButtonState::Down)),
        None
    );
    assert_eq!(
        tray_action(&click(MouseButton::Right, MouseButtonState::Up)),
        None
    );
    assert_eq!(
        tray_action(&click(MouseButton::Middle, MouseButtonState::Up)),
        None
    );
}

#[test]
fn a_double_click_and_a_hover_send_the_actions_the_client_handles() {
    let double_click = TrayIconEvent::DoubleClick {
        id: tray_icon::TrayIconId::new("test"),
        position: tray_icon::dpi::PhysicalPosition::new(0.0, 0.0),
        rect: tray_icon::Rect::default(),
        button: MouseButton::Left,
    };
    assert_eq!(tray_action(&double_click).as_deref(), Some("tray-show"));
    let enter = TrayIconEvent::Enter {
        id: tray_icon::TrayIconId::new("test"),
        position: tray_icon::dpi::PhysicalPosition::new(0.0, 0.0),
        rect: tray_icon::Rect::default(),
    };
    assert_eq!(tray_action(&enter).as_deref(), Some("tray-hover"));
}

#[test]
fn a_menu_event_forwards_the_id_the_client_gave_the_entry() {
    let event = MenuEvent {
        id: MenuId::new("tray-tunnel:t1"),
    };
    assert_eq!(menu_action(&event), "tray-tunnel:t1");
}

fn item(id: &str, label: &str) -> MenuEntry {
    MenuEntry::Item {
        id: id.to_string(),
        label: label.to_string(),
        enabled: true,
        checked: None,
    }
}

fn tray_model() -> Vec<MenuEntry> {
    vec![
        item("tray-show", "Show tTerm"),
        MenuEntry::Separator,
        MenuEntry::Submenu {
            label: "Port Forwarding".to_string(),
            entries: vec![
                MenuEntry::Item {
                    id: "tray-tunnel:t1".to_string(),
                    label: "Tunnel".to_string(),
                    enabled: true,
                    checked: Some(true),
                },
                MenuEntry::Item {
                    id: String::new(),
                    label: "No tunnels".to_string(),
                    enabled: false,
                    checked: None,
                },
                MenuEntry::Separator,
                item("tray-tunnels-page", "Open Port Forwarding"),
            ],
        },
        MenuEntry::Separator,
        item("tray-updates", "Check for updates…"),
        item("tray-quit", "Quit"),
    ]
}

#[test]
fn the_plan_keeps_the_whole_tree_including_checks_separators_and_submenus() {
    let planned = menu::plan(&tray_model());
    assert_eq!(planned.len(), 6);
    assert!(matches!(
        &planned[0],
        menu::MenuNode::Item { id, .. } if id == "tray-show"
    ));
    assert_eq!(planned[1], menu::MenuNode::Separator);
    let menu::MenuNode::Submenu { label, entries } = &planned[2] else {
        panic!("Port Forwarding must stay a submenu: {planned:?}");
    };
    assert_eq!(label, "Port Forwarding");
    assert!(matches!(
        &entries[0],
        menu::MenuNode::Check {
            id,
            checked: true,
            enabled: true,
            ..
        } if id == "tray-tunnel:t1"
    ));
    assert!(matches!(
        &entries[1],
        menu::MenuNode::Item {
            id,
            enabled: false,
            ..
        } if id.is_empty()
    ));
    assert_eq!(entries[2], menu::MenuNode::Separator);
    assert!(matches!(
        &entries[3],
        menu::MenuNode::Item { id, .. } if id == "tray-tunnels-page"
    ));
    assert_eq!(planned[3], menu::MenuNode::Separator);
    assert!(matches!(
        &planned[4],
        menu::MenuNode::Item { id, .. } if id == "tray-updates"
    ));
    assert!(matches!(
        &planned[5],
        menu::MenuNode::Item { id, .. } if id == "tray-quit"
    ));
}

// macOS is left out on purpose: `muda::Menu::new` wraps an AppKit `NSMenu`, which
// needs the process main thread and a running event loop, while libtest runs
// every test on a worker thread. The macOS tree is covered by the plan test
// above, which checks the same rows without building AppKit objects.
#[cfg(target_os = "windows")]
#[test]
fn the_native_menu_builds_every_row_and_keeps_tunnel_checks() {
    use tray_icon::menu::MenuItemKind;

    let menu = menu::build_menu(&tray_model()).expect("the menu builds");
    let items = menu.items();
    assert_eq!(items.len(), 6);
    assert!(matches!(
        &items[0],
        MenuItemKind::MenuItem(entry) if entry.id().0 == "tray-show"
    ));
    assert!(matches!(&items[1], MenuItemKind::Predefined(_)));
    let MenuItemKind::Submenu(submenu) = &items[2] else {
        panic!("Port Forwarding must build a native submenu");
    };
    assert_eq!(submenu.text(), "Port Forwarding");
    let children = submenu.items();
    assert!(matches!(
        &children[0],
        MenuItemKind::Check(entry) if entry.id().0 == "tray-tunnel:t1" && entry.is_checked()
    ));
    assert!(matches!(
        &children[1],
        MenuItemKind::MenuItem(entry) if entry.id().0.is_empty()
    ));
    assert!(matches!(&children[2], MenuItemKind::Predefined(_)));
    assert!(matches!(
        &children[3],
        MenuItemKind::MenuItem(entry) if entry.id().0 == "tray-tunnels-page"
    ));
    assert!(matches!(
        &items[4],
        MenuItemKind::MenuItem(entry) if entry.id().0 == "tray-updates"
    ));
    assert!(matches!(
        &items[5],
        MenuItemKind::MenuItem(entry) if entry.id().0 == "tray-quit"
    ));
}

#[test]
fn the_attention_dot_sits_in_the_top_right_corner_apart_from_the_icon() {
    let blue = [0, 0, 255, 255];
    let dotted = icon::dotted_rgba(&blue.repeat(64 * 64), 64, 64);
    let pixel = |x: usize, y: usize| {
        let start = (y * 64 + x) * 4;
        dotted[start..start + 4].to_vec()
    };
    let (centre, ring) = if cfg!(windows) {
        // The Windows crab's right eye reaches the last quarter on a wave.
        assert_eq!(pixel(47, 7), blue);
        ((56, 7), (51, 12))
    } else {
        ((51, 12), (43, 20))
    };
    assert_eq!(pixel(centre.0, centre.1), [0xE8, 0x11, 0x23, 255]);
    assert_eq!(pixel(ring.0, ring.1)[3], 0);
    assert_eq!(pixel(36, 12), blue);
    assert_eq!(pixel(8, 56), blue);
}

#[test]
fn the_tray_artwork_is_the_crab_on_a_clear_background() {
    let still = animation::LAYOUT.rest(animation::PUPILS);
    let pixels = icon::rgba(&still, false).expect("the crab rasterises");
    let (width, height, _) = icon::SIZE;
    // The menu bar template is 18 pt tall at 2x and as wide as the crab; the
    // Windows and Linux trays scale down square bitmaps.
    #[cfg(target_os = "macos")]
    assert_eq!((width, height), (54, 36));
    #[cfg(windows)]
    assert_eq!((width, height), (64, 64));
    #[cfg(target_os = "linux")]
    assert_eq!((width, height), (32, 32));
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let alpha = |x: u32, y: u32| pixels[((y * width + x) * 4 + 3) as usize];
    for (x, y) in [
        (0, 0),
        (width - 1, 0),
        (0, height - 1),
        (width - 1, height - 1),
    ] {
        assert_eq!(alpha(x, y), 0, "corner ({x}, {y}) is not clear");
    }
    // The fully covered pixels are the crab and its outline, in their ink,
    // unpremultiplied. Where the crab's soft edge lies over its outline the two
    // blend, so a pixel may sit anywhere between the two inks.
    let ink = icon::ink();
    let outline = ink.outline.unwrap_or(ink.fill);
    let solid: Vec<&[u8; 4]> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] == 255)
        .collect();
    assert!(
        solid.len() > (width * height / 5) as usize,
        "only {} solid pixels",
        solid.len()
    );
    assert!(solid.iter().all(|pixel| {
        (0..3).all(|channel| {
            let (fill, edge) = (ink.fill[channel], outline[channel]);
            (fill.min(edge)..=fill.max(edge)).contains(&pixel[channel])
        })
    }));
    assert!(
        solid
            .iter()
            .any(|pixel| [pixel[0], pixel[1], pixel[2]] == ink.fill),
        "the crab's own colour is missing"
    );
    assert!(icon::icon(&still, true).is_ok() && icon::icon(&still, false).is_ok());
}

#[cfg(windows)]
#[test]
fn the_windows_tray_crab_fills_the_square_at_rest() {
    let now = Instant::now();
    let still = animation::TrayAnimation::new(now).still(now);
    let pixels = icon::rgba(&still, false).expect("the crab rasterises");
    let (width, height, _) = icon::SIZE;
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] >= 128 {
            let x = i as u32 % width;
            let y = i as u32 / width;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    // At 100% scaling the shell turns four source pixels into one. Keep at
    // least 14 of the 16 pixels in both directions, excluding faint fringes.
    assert!(right >= left + 56, "horizontal extent {left}..{right}");
    assert!(bottom >= top + 56, "vertical extent {top}..{bottom}");
}

#[cfg(windows)]
#[test]
fn the_windows_tray_keeps_the_moving_crab_inside_the_bitmap() {
    use tterm_ui::components::logo_crab::LogoCrabMotion;

    let (width, height, _) = icon::SIZE;
    let ink = icon::ink();
    // The animation samples elapsed time, so a delayed redraw may land
    // between ticks, including the peak of the hop and the deepest tap.
    let samples_per_frame = 5;
    let step = animation::FRAME / samples_per_frame;
    for motion in [LogoCrabMotion::Type, LogoCrabMotion::Wave] {
        for frame in 0..=60 * samples_per_frame {
            let seconds = (step * frame).as_secs_f32();
            let still = animation::LAYOUT.still(motion, seconds, animation::PUPILS);
            let pixels = raster::rasterize(&still, width, height, ink).expect("frame rasterises");
            for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let x = i as u32 % width;
                let y = i as u32 / width;
                if x == 0 || x == width - 1 || y == 0 || y == height - 1 {
                    assert_eq!(pixel[3], 0, "{motion:?} frame {frame} touches ({x}, {y})");
                }
            }
        }
    }
}

#[test]
fn refresh_icon_queues_a_redraw_that_keeps_the_attention_state() {
    let (handle, mut host) = channel(actions());
    handle.set_attention(true).expect("the host is running");
    let command = block_on(host.recv()).expect("a queued command");
    host.apply(command);
    handle.refresh_icon().expect("the host is running");
    let command = block_on(host.recv()).expect("a queued command");
    assert!(matches!(command, HostCommand::RefreshIcon));
    host.apply(command);
    assert!(host.attention, "a redraw does not clear the dot");
    assert!(handle.take_error().is_none());
}

#[test]
fn set_attention_toggles_the_installed_icon_state_without_recreating_the_tray() {
    let (handle, mut host) = channel(actions());
    assert!(!handle.attention());
    handle.set_attention(true).expect("the host is running");
    assert!(handle.attention());
    assert!(!host.attention, "the host applies the queued change");
    let command = block_on(host.recv()).expect("a queued command");
    assert!(matches!(command, HostCommand::SetAttention(true)));
    host.apply(command);
    assert!(host.attention);
    let icon = host.icon.as_ref().map(|icon| icon as *const TrayIcon);
    handle.set_attention(false).expect("the host is running");
    let command = block_on(host.recv()).expect("a queued command");
    host.apply(command);
    assert!(!host.attention);
    assert_eq!(
        host.icon.as_ref().map(|icon| icon as *const TrayIcon),
        icon,
        "toggling attention must reuse the installed tray"
    );
}

#[test]
fn the_host_wakes_for_agent_activity_and_draws_no_frames_without_an_icon() {
    let (handle, mut host) = channel(actions());
    handle
        .set_agent_activity(Some(AgentActivity::Processing))
        .expect("the host is running");
    let Wake::Command(command) = block_on(host.wait(|_| std::future::ready(()))) else {
        panic!("the queued activity did not wake the host");
    };
    assert!(matches!(
        command,
        HostCommand::SetAgentActivity(Some(AgentActivity::Processing))
    ));
    host.apply(command);
    assert_eq!(host.frame_delay(), None, "no icon is installed to animate");
    handle.set_animated(false).expect("the host is running");
    let Wake::Command(command) = block_on(host.wait(|_| std::future::ready(()))) else {
        panic!("the queued setting did not wake the host");
    };
    assert!(matches!(command, HostCommand::SetAnimated(false)));
    host.apply(command);
    assert!(handle.take_error().is_none());
    drop(handle);
    assert!(matches!(
        block_on(host.wait(|_| std::future::ready(()))),
        Wake::Closed
    ));
}

#[test]
fn set_attention_does_not_queue_the_same_state_twice() {
    let (handle, mut host) = channel(actions());
    handle.set_attention(true).expect("the host is running");
    handle
        .set_attention(true)
        .expect("the host already shows the dot");
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::SetAttention(true))
    ));
    assert!(host.commands.try_recv().is_err());
}

#[test]
fn the_handle_injects_directly_as_the_platform_tray() {
    let (handle, mut host) = channel(actions());
    let tray: Arc<dyn Tray> = Arc::new(handle);
    tray.present(TrayModel {
        entries: vec![item("tray-show", "Show tTerm")],
    })
    .expect("the host is running");
    tray.set_tooltip("tTerm".to_string())
        .expect("the host is running");
    assert!(!tray.is_present(), "a queued present is not an applied one");
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::Present(model)) if model.entries.len() == 1
    ));
    assert!(matches!(
        host.commands.try_recv(),
        Ok(HostCommand::SetTooltip(text)) if text == "tTerm"
    ));
}

#[test]
fn a_removal_queued_while_a_panel_check_runs_outlives_its_answer() {
    // Linux confirms the icon from a worker thread after the host created it.
    let (handle, host) = channel(actions());
    let started = host.shared.presence.generation();
    handle.remove().expect("the host is running");
    host.shared.presence.confirm(started, true);
    assert!(
        !handle.is_present(),
        "a late panel check must not bring back an icon that is being removed"
    );
}
