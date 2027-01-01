//! Exercise actual SSH sockets and the window's generation replacement path.

use std::sync::{Mutex, Weak};

use tterm_core::core::state::SessionTasks;

use super::*;
use crate::app::session::Session;

const READY: &str = "SAVED_SSH_READY";

struct Generation {
    tasks: SessionTasks,
    session: Weak<Session>,
    model: Weak<Terminal>,
    title: Weak<Mutex<Option<String>>>,
    nonce: u32,
}

impl Generation {
    fn released(&self) -> bool {
        self.tasks.pending() == 0
            && self.session.upgrade().is_none()
            && self.model.upgrade().is_none()
            && self.title.upgrade().is_none()
    }
}

fn session(root: &Entity<Prototype>, cx: &App, id: usize) -> Arc<Session> {
    root.read(cx)
        .tabs
        .get(id)
        .unwrap()
        .binding
        .as_ref()
        .unwrap()
        .session()
        .unwrap()
}

fn generations(h: &mut Harness<'_>, ids: &[usize]) -> Vec<Generation> {
    h.visual.update(|_, cx| {
        let ptys = h._runtime.services.session.ptys.blocking_read();
        ids.iter()
            .map(|&id| {
                let current = session(&h.root, cx, id);
                Generation {
                    tasks: ptys[&current.key().tab_id].tasks.clone(),
                    session: Arc::downgrade(&current),
                    model: Arc::downgrade(&current.model()),
                    title: Arc::downgrade(&current.title()),
                    nonce: current.session_nonce(),
                }
            })
            .collect()
    })
}

fn wait_for_output(h: &mut Harness<'_>, ids: &[usize], marker: &str) {
    pump_until(h.visual, marker, |cx| {
        ids.iter()
            .all(|&id| output(&session(&h.root, cx, id).model()).contains(marker))
    });
}

fn round_trip(h: &mut Harness<'_>, server: &ShellServer, ids: &[usize], marker: &str) {
    server.expect_round_trip(ids.len(), b"ping", marker.as_bytes());
    h.visual.update(|_, cx| {
        for &id in ids {
            session(&h.root, cx, id).write_input(b"ping").unwrap();
        }
    });
    wait_for_output(h, ids, marker);
}

fn open_batch(
    h: &mut Harness<'_>,
    server: &ShellServer,
    profile: &str,
    count: usize,
) -> Vec<usize> {
    let ids = h.visual.update(|window, cx| {
        h.root.update(cx, |workspace, cx| {
            (0..count)
                .map(|_| {
                    let launch = direct_launch(profile, profile, server);
                    workspace
                        .open_saved_profile_launch(launch, window, cx)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        })
    });
    wait_for_output(h, &ids, READY);
    ids
}

fn retry(h: &mut Harness<'_>, server: &ShellServer, ids: &[usize], old: &[Generation]) {
    let target = server.shells() + ids.len();
    server.drop_connections();
    pump_until(h.visual, "automatic reconnect", |_| {
        server.shells() >= target
    });
    round_trip(h, server, ids, "AUTO_OK");
    h.visual.update(|_, cx| {
        for (&id, prior) in ids.iter().zip(old) {
            assert_eq!(session(&h.root, cx, id).session_nonce(), prior.nonce);
        }
    });
}

fn replace(h: &mut Harness<'_>, server: &ShellServer, ids: &[usize], old: &[Generation]) {
    server.drop_connections();
    pump_until(h.visual, "broken transports to close", |_| {
        server.active() == 0
    });
    h.visual.update(|window, cx| {
        h.root.update(cx, |workspace, cx| {
            for &id in ids {
                workspace.reconnect_tab(id, Some(window), cx);
            }
        });
        window.render_frame(cx);
    });
    wait_for_output(h, ids, READY);
    round_trip(h, server, ids, "MANUAL_OK");
    h.visual.update(|_, cx| {
        for (&id, prior) in ids.iter().zip(old) {
            let current = session(&h.root, cx, id);
            assert_ne!(current.session_nonce(), prior.nonce);
            assert!(!current.accept_output(prior.nonce, b"stale"));
        }
    });
    pump_until(h.visual, "old generations to drain", |_| {
        old.iter().all(Generation::released)
    });
}

fn close_batch(h: &mut Harness<'_>, server: &ShellServer, ids: &[usize], remaining: usize) {
    let latest = generations(h, ids);
    let bindings = h.visual.update(|_, cx| {
        let tabs = &h.root.read(cx).tabs;
        ids.iter()
            .map(|&id| Rc::downgrade(tabs.get(id).unwrap().binding.as_ref().unwrap()))
            .collect::<Vec<_>>()
    });
    h.visual.update(|window, cx| {
        h.root.update(cx, |workspace, cx| {
            for &id in ids.iter().rev() {
                workspace.close_tab(id, window, cx);
            }
            assert_eq!(workspace.tabs.len(), remaining);
            for id in ids {
                assert!(
                    workspace
                        .factory
                        .sessions
                        .tab(&format!("gpui-{id}"))
                        .is_none()
                );
            }
        });
        window.render_frame(cx);
    });
    pump_until(h.visual, "closed tabs to drain", |_| {
        server.active() == 0
            && latest.iter().all(Generation::released)
            && bindings.iter().all(|binding| binding.upgrade().is_none())
    });
    assert_eq!(
        h._runtime.services.session.ptys.blocking_read().len(),
        remaining
    );
}

// This connection survives every batch. Give it enough output to fill the
// scrollback and verify each new reply independently of the previous one.
fn check_survivor(h: &mut Harness<'_>, server: &ShellServer, id: usize, batch: usize) {
    let marker = format!("ACK-{batch:08}");
    let payload = format!("{}{marker}\r\n", "persistent SSH session\r\n".repeat(200));
    server.expect_round_trip(1, b"ping", payload.as_bytes());
    h.visual
        .update(|_, cx| session(&h.root, cx, id).write_input(b"ping").unwrap());
    wait_for_output(h, &[id], &marker);
    assert_eq!(server.shells(), 1);
}

fn exercise(cx: &mut TestAppContext, width: usize, duration: Duration) {
    ensure_storage();
    let mut h = harness(cx);
    let server = ShellServer::start(h._runtime._runtime.handle());
    trust_server("lifecycle", "lifecycle", &server);
    let survivor = ShellServer::start(h._runtime._runtime.handle());
    trust_server("survivor", "survivor", &survivor);
    let long_lived = open_batch(&mut h, &survivor, "survivor", 1);
    let start = Instant::now();
    let mut last_tick = start;
    println!("lifecycle pid={} width={width}", std::process::id());
    for batch in 1.. {
        let begin = Instant::now();
        let ids = open_batch(&mut h, &server, "lifecycle", width);
        let opened = begin.elapsed();
        let old = generations(&mut h, &ids);
        let begin = Instant::now();
        retry(&mut h, &server, &ids, &old);
        let auto = begin.elapsed();
        let begin = Instant::now();
        replace(&mut h, &server, &ids, &old);
        let manual = begin.elapsed();
        let begin = Instant::now();
        close_batch(&mut h, &server, &ids, 2);
        let close = begin.elapsed();
        // GPUI's test dispatcher has its own clock. Let deferred cleanup
        // run as it would in a real window through a long series of tabs.
        let now = Instant::now();
        h.visual.executor().advance_clock(now - last_tick);
        last_tick = now;
        h.visual.run_until_parked();
        check_survivor(&mut h, &survivor, long_lived[0], batch);
        let begin = Instant::now();
        h.visual.update(|window, cx| window.render_frame(cx));
        let render = begin.elapsed();
        assert_eq!(server.shells(), batch * width * 3);
        println!(
            "drained batch={batch} ms={} shells={} open_us={} auto_us={} manual_us={} render_us={} close_us={}",
            start.elapsed().as_millis(),
            server.shells(),
            opened.as_micros(),
            auto.as_micros(),
            manual.as_micros(),
            render.as_micros(),
            close.as_micros()
        );
        if start.elapsed() >= duration {
            break;
        }
        if batch % 10 == 0 {
            // Leave an idle interval for sampling the drained process.
            std::thread::sleep(Duration::from_millis(400));
        }
    }
    close_batch(&mut h, &survivor, &long_lived, 1);
    if !duration.is_zero() {
        println!("all SSH sessions closed ms={}", start.elapsed().as_millis());
        // Sample the local-tab baseline again after idle workers have retired.
        for _ in 0..15 {
            std::thread::sleep(Duration::from_secs(1));
            h.visual.executor().advance_clock(Duration::from_secs(1));
            h.visual.run_until_parked();
            assert_eq!(server.active() + survivor.active(), 0);
            assert_eq!(h._runtime.services.session.ptys.blocking_read().len(), 1);
        }
    }
}

#[gpui_kit::test]
fn ssh_reconnect_and_close_release_old_generations(cx: &mut TestAppContext) {
    exercise(cx, 2, Duration::ZERO);
}

#[gpui_kit::test]
#[ignore = "runs a sustained loopback SSH workload in one window"]
fn sustained_ssh_lifecycle(cx: &mut TestAppContext) {
    exercise(cx, 8, Duration::from_secs(600));
}
