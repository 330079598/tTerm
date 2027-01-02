//! Reads which system an SSH host runs, so its tab can show the
//! distribution's icon.

use crate::events::ssh::RemoteOsPayload;
use crate::events::ssh::SshEvent;
use crate::events::{AppEvent, EventSink};

use crate::monitor::metrics::parse_os_identity;

use crate::monitor::shared::Permit;
use crate::sftp::internal::exec::RemoteScript;
use std::time::Duration;

/// Bounds starting the script and, separately, reading its output, so a
/// server that never answers costs the terminal nothing.
const TIMEOUT: Duration = Duration::from_secs(3);

/// Linux and FreeBSD describe themselves in `/etc/os-release`, macOS through
/// `sw_vers`. It runs under `sh -s`, so a csh login shell, which would read
/// `2>/dev/null` as an argument, does not matter.
const SCRIPT: &str = "if [ -r /etc/os-release ]; then cat /etc/os-release; \
                      elif command -v sw_vers >/dev/null 2>&1; then sw_vers; fi\n";

/// Asks the host what it runs on a channel of its own, and reports the
/// answer for `tab_id` in the background. A server that refuses another
/// channel, such as one allowing a single session, reports nothing.
pub(crate) async fn probe(events: std::sync::Arc<dyn EventSink>, tab_id: String, permit: Permit) {
    let Ok((permit, channel)) = permit.open(TIMEOUT).await else {
        return;
    };
    let mut script = RemoteScript::on_channel(channel);
    let collect = async {
        script.send_script(SCRIPT).await.ok()?;
        read_output(&mut script).await
    };
    let Ok(Some(output)) = tokio::time::timeout(TIMEOUT, collect).await else {
        let _ = tokio::time::timeout(Duration::from_millis(500), script.stop()).await;
        return;
    };
    let _ = tokio::time::timeout(Duration::from_millis(500), script.finish()).await;
    if !permit.is_current() {
        return;
    }
    let payload = RemoteOsPayload {
        tab_id,
        distribution: parse_os_identity(&output),
    };
    if let Err(error) = events.emit(AppEvent::Ssh(SshEvent::RemoteOs(payload))) {
        eprintln!("Failed to report the remote OS: {error}");
    }
}

/// An OS release file is tiny. Discard a misconfigured shell's endless output.
async fn read_output(script: &mut RemoteScript) -> Option<String> {
    let mut output = Vec::new();
    while let Some(chunk) = script.next_output().await {
        if output.len() + chunk.len() > 64 * 1024 {
            return None;
        }
        output.extend_from_slice(&chunk);
    }
    Some(String::from_utf8_lossy(&output).into_owned())
}

#[cfg(all(test, unix))]
mod tests {
    use super::{SCRIPT, read_output};
    use crate::monitor::metrics::parse_os_identity;
    use crate::sftp::internal::exec::RemoteScript;
    use crate::ssh::test_sshd::TestSshd;

    #[tokio::test]
    #[ignore = "spawns a real sshd; run with --ignored real_sshd"]
    async fn real_sshd_names_this_system() {
        let sshd =
            TestSshd::spawn(12352, &["-t", "ed25519"], "Subsystem sftp internal-sftp\n").await;
        let (ssh, _sftp) = sshd.sftp_session().await;
        let mut script = RemoteScript::start(&ssh, SCRIPT)
            .await
            .expect("start script");
        let output = read_output(&mut script).await.unwrap();
        script.finish().await;

        let distribution = parse_os_identity(&output).expect("distribution");
        if cfg!(target_os = "macos") {
            assert_eq!(distribution.id, "macos");
        } else {
            assert!(!distribution.id.is_empty(), "{output}");
        }
    }
}

#[cfg(test)]
#[path = "remote_os_legacy_tests.rs"]
mod legacy_contract_tests;
