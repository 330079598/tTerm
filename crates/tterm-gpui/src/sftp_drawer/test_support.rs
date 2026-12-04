//! Fixtures the SFTP drawer's test modules share: rows, listings, a runtime,
//! a wake channel and a loader that answers from memory.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};

use super::controller::{SftpDrawerController, SftpWake};
use super::loader::{SftpDirectoryLoader, SftpListRequest};
use super::state::SftpDrawerState;

/// How long a test waits for an asynchronous answer.
pub const WAIT: Duration = Duration::from_secs(5);

/// One row of a listing under `parent`.
pub fn entry(parent: &str, name: &str, is_dir: bool) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_owned(),
        path: join_remote_path(parent, name),
        is_dir,
        is_symlink: false,
        size: None,
        modified_at: None,
        permissions: None,
        mode: None,
        owner: None,
        group: None,
    }
}

/// A folder listing with `entries` under `path`.
pub fn listing(
    path: &str,
    parent: Option<&str>,
    entries: Vec<SftpDirectoryEntry>,
) -> SftpDirectoryListing {
    SftpDirectoryListing {
        current_path: path.to_owned(),
        parent_path: parent.map(str::to_owned),
        entries,
    }
}

/// The SSH connection options every drawer test opens its tabs with.
pub fn ssh_connection() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_owned()),
        host: Some("db.example".to_owned()),
        port: Some(22),
        username: Some("root".to_owned()),
        ..PtyConnectionOptions::default()
    }
}

/// A one-worker runtime for the controller's requests.
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a test runtime")
}

/// A wake callback that reports each repaint request through a channel.
pub fn wake_channel() -> (SftpWake, Receiver<()>) {
    let (sender, receiver) = mpsc::channel();
    let wake: SftpWake = Arc::new(move || {
        let _ = sender.send(());
    });
    (wake, receiver)
}

/// A loader that answers every request from memory and logs the paths.
///
/// A directory holds a folder, a file and a dotfile, so hide/show and
/// selection tests have all three.
pub fn recording_loader(
    requests: Arc<Mutex<Vec<Option<String>>>>,
    start: &str,
) -> SftpDirectoryLoader {
    let start = start.to_owned();
    Arc::new(move |request: SftpListRequest| {
        requests
            .lock()
            .expect("the request log")
            .push(request.path.clone());
        let start = start.clone();
        Box::pin(async move {
            let path = request.path.unwrap_or(start);
            let parent = parent_remote_path(&path);
            Ok(listing(
                &path,
                Some(&parent),
                vec![
                    entry(&path, "sub", true),
                    entry(&path, "keep.txt", false),
                    entry(&path, ".env", false),
                ],
            ))
        })
    })
}

/// Waits until the tab's drawer satisfies `done`, or fails the test.
pub fn wait_until(
    controller: &SftpDrawerController,
    tab_id: &str,
    wake: &Receiver<()>,
    done: impl Fn(&SftpDrawerState) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        if controller
            .with_state(tab_id, |state| done(state))
            .unwrap_or(false)
        {
            return;
        }
        if Instant::now() >= deadline {
            panic!("the drawer did not reach the expected state");
        }
        let _ = wake.recv_timeout(Duration::from_millis(20));
    }
}

/// Opens `tab_id`'s drawer and waits for its first listing.
pub fn open_drawer(controller: &SftpDrawerController, tab_id: &str, wake: &Receiver<()>) {
    assert!(
        controller.toggle(tab_id, ssh_connection()),
        "the drawer opens"
    );
    wait_until(controller, tab_id, wake, |state| {
        !state.loading && state.history.index >= 0
    });
}
