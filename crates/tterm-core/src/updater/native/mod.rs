//! A pure-Rust updater: it reads the same release manifest, checks the same
//! Minisign signature and installs the same archives as tauri-plugin-updater,
//! without a webview runtime.

mod install;
pub mod manifest;

use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, StatusCode};
use tterm_platform::PlatformFuture;
use tterm_platform::updates::{
    AvailableUpdate, DownloadEvent, DownloadedUpdate, UpdateMetadata, UpdateProgress, Updates,
};

use crate::core::blocking::run_blocking;

/// The public key the release workflow signs installers with, stored the way
/// `tauri.conf.json` stores it.
pub const DEFAULT_UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IERFMDgwRDY2RDRCMjU4REIKUldUYldMTFVaZzBJM3B0WXBtYmlXdmtqc1dnM0cwRzlaK1dhSEhoK0pzdms1bXNVcndUcDEzRjkK";

/// How long a check or a download may take to connect.
const UPDATE_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Resets after every chunk, so a slow but steady download is never cut off.
const UPDATE_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// One check or download is tried this many times before the error surfaces.
const UPDATE_MAX_ATTEMPTS: u32 = 3;
/// The first retry waits this long, and every later one waits one multiple more.
const UPDATE_RETRY_BASE_DELAY: Duration = Duration::from_secs(2);
/// A server that announces a huge body must not make the client reserve it.
const MAX_PREALLOCATED_DOWNLOAD_BYTES: u64 = 8 * 1024 * 1024;

/// Checks and downloads releases without the Tauri runtime.
pub struct NativeUpdates {
    current_version: String,
    pubkey: String,
    retry_base_delay: Duration,
    /// A single platform key used instead of the running platform's, for tests.
    target: Option<String>,
}

impl NativeUpdates {
    /// Uses the running application's version and the release workflow's key.
    pub fn new() -> Self {
        Self::with_config(
            crate::identity::app_version().unwrap_or("0.0.0"),
            DEFAULT_UPDATER_PUBKEY,
        )
    }

    /// Uses an explicit version and public key, as a test or a preview build does.
    pub fn with_config(current_version: impl Into<String>, pubkey: impl Into<String>) -> Self {
        Self {
            current_version: current_version.into(),
            pubkey: pubkey.into(),
            retry_base_delay: UPDATE_RETRY_BASE_DELAY,
            target: None,
        }
    }

    /// Changes how long the first retry waits; later retries wait one multiple
    /// more. Tests set this to zero so retries do not sleep.
    pub fn with_retry_base_delay(mut self, delay: Duration) -> Self {
        self.retry_base_delay = delay;
        self
    }

    /// Looks the release asset up under `target` instead of the running
    /// platform's keys, so a test can run on any host.
    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    /// The platform keys this release manifest may use, most specific first.
    fn target_candidates(&self) -> Result<Vec<&str>, String> {
        if let Some(target) = &self.target {
            return Ok(vec![target.as_str()]);
        }
        manifest::target_candidates(std::env::consts::OS, std::env::consts::ARCH)
            .map(<[&str]>::to_vec)
            .ok_or_else(|| {
                format!(
                    "Updates are not available for {} {}.",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                )
            })
    }

    /// Reads the manifest, retrying the attempts that can succeed later.
    async fn check_release(&self, endpoint: &str) -> Result<Option<NativeRelease>, String> {
        let client = http_client(&self.current_version)?;
        let mut attempt = 1;
        loop {
            match fetch_manifest(&client, endpoint).await {
                Ok(manifest) => {
                    let candidates = self.target_candidates()?;
                    let release = manifest
                        .newer_release(&self.current_version, &candidates)?
                        .map(|release| NativeRelease {
                            version: release.version,
                            current_version: self.current_version.clone(),
                            notes: release.notes,
                            date: release.pub_date,
                            url: release.url,
                            signature: release.signature,
                            pubkey: self.pubkey.clone(),
                            retry_base_delay: self.retry_base_delay,
                        });
                    return Ok(release);
                }
                Err(failure) if should_retry(attempt, &failure) => {
                    report_retry(attempt, &failure);
                    tokio::time::sleep(self.retry_base_delay * attempt).await;
                    attempt += 1;
                }
                Err(failure) => return Err(failure.message),
            }
        }
    }
}

impl Default for NativeUpdates {
    fn default() -> Self {
        Self::new()
    }
}

impl Updates for NativeUpdates {
    fn check(&self, endpoint: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        Box::pin(async move {
            Ok(self
                .check_release(&endpoint)
                .await?
                .map(|release| Box::new(release) as Box<dyn AvailableUpdate>))
        })
    }
}

/// A checked release, owned so a download can outlive the check.
struct NativeRelease {
    version: String,
    current_version: String,
    notes: Option<String>,
    date: Option<String>,
    url: String,
    signature: String,
    pubkey: String,
    retry_base_delay: Duration,
}

impl AvailableUpdate for NativeRelease {
    fn metadata(&self) -> UpdateMetadata {
        UpdateMetadata {
            version: self.version.clone(),
            current_version: self.current_version.clone(),
            body: self.notes.clone(),
            date: self.date.clone(),
        }
    }

    fn download(
        self: Box<Self>,
        progress: Arc<dyn UpdateProgress>,
    ) -> PlatformFuture<'static, Box<dyn DownloadedUpdate>> {
        Box::pin(async move {
            let bytes = self.download_verified(progress.as_ref()).await?;
            Ok(Box::new(VerifiedDownload { bytes }) as Box<dyn DownloadedUpdate>)
        })
    }
}

impl NativeRelease {
    /// Streams the installer, retrying the attempts that can succeed later, and
    /// keeps the bytes only when the published signature covers them.
    async fn download_verified(&self, progress: &dyn UpdateProgress) -> Result<Vec<u8>, String> {
        let client = http_client(&self.current_version)?;
        let mut attempt = 1;
        loop {
            match stream_release(&client, &self.url, progress).await {
                Ok(bytes) => {
                    // Nothing unverified ever leaves this function.
                    manifest::verify_minisign_signature(&bytes, &self.signature, &self.pubkey)?;
                    return Ok(bytes);
                }
                Err(failure) if should_retry(attempt, &failure) => {
                    report_retry(attempt, &failure);
                    tokio::time::sleep(self.retry_base_delay * attempt).await;
                    attempt += 1;
                }
                Err(failure) => return Err(failure.message),
            }
        }
    }
}

/// The installer bytes whose signature has already been checked.
struct VerifiedDownload {
    bytes: Vec<u8>,
}

impl DownloadedUpdate for VerifiedDownload {
    fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }

    fn install(self: Arc<Self>, bytes: Vec<u8>) -> PlatformFuture<'static, ()> {
        Box::pin(async move { run_blocking(move || install::install_verified_bytes(&bytes)).await })
    }
}

/// One failed request, with the decision the caller must not make itself.
struct Failure {
    message: String,
    retryable: bool,
}

impl Failure {
    /// A transport failure: the server may answer on the next attempt.
    fn transport(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    /// A non-2xx answer; a server error or a missing manifest may clear up.
    fn status(status: StatusCode, url: &str) -> Self {
        Self {
            message: format!("The update server answered HTTP {status} for '{url}'."),
            retryable: status.is_server_error() || status == StatusCode::NOT_FOUND,
        }
    }

    /// A sound answer this client cannot use: retrying returns the same answer.
    fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

/// The client every request is made with.
///
/// The crate enables `rustls-no-provider`, so a process default must be
/// installed before the first client is built.
fn http_client(current_version: &str) -> Result<Client, String> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let builder = Client::builder()
        .connect_timeout(UPDATE_CONNECT_TIMEOUT)
        .read_timeout(UPDATE_READ_TIMEOUT)
        .user_agent(format!("tTerm/{current_version}"));
    // The unit tests only ever talk to a loopback mock server, and an `HTTP_PROXY`
    // in the developer's shell would send that traffic to the proxy instead.
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder
        .build()
        .map_err(|error| format!("Failed to create the update client: {error}"))
}

/// Fetches and parses the manifest at `endpoint` once.
async fn fetch_manifest(client: &Client, endpoint: &str) -> Result<manifest::Manifest, Failure> {
    let response = client
        .get(endpoint)
        .send()
        .await
        .map_err(|error| Failure::transport(format!("Failed to check for updates: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Failure::status(status, endpoint));
    }
    let bytes = response.bytes().await.map_err(|error| {
        Failure::transport(format!("Failed to read the update manifest: {error}"))
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        Failure::permanent(format!(
            "The update manifest at '{endpoint}' is not valid JSON: {error}"
        ))
    })
}

/// Downloads the installer once, reporting every chunk it receives.
async fn stream_release(
    client: &Client,
    url: &str,
    progress: &dyn UpdateProgress,
) -> Result<Vec<u8>, Failure> {
    let mut response =
        client.get(url).send().await.map_err(|error| {
            Failure::transport(format!("Failed to download the update: {error}"))
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(Failure::status(status, url));
    }
    let content_length = response.content_length();
    let capacity = content_length
        .unwrap_or(0)
        .min(MAX_PREALLOCATED_DOWNLOAD_BYTES);
    let mut bytes = Vec::with_capacity(capacity as usize);
    let mut started = false;
    loop {
        let chunk = response.chunk().await.map_err(|error| {
            Failure::transport(format!("Failed to download the update: {error}"))
        })?;
        let Some(chunk) = chunk else { break };
        if !started {
            progress.report(DownloadEvent::Started { content_length });
            started = true;
        }
        if chunk.is_empty() {
            continue;
        }
        progress.report(DownloadEvent::Progress {
            chunk_length: chunk.len(),
        });
        bytes.extend_from_slice(&chunk);
    }
    if !started {
        // An empty body still announces its start before it finishes.
        progress.report(DownloadEvent::Started { content_length });
    }
    progress.report(DownloadEvent::Finished);
    Ok(bytes)
}

/// Whether another attempt may succeed where this attempt failed.
fn should_retry(attempt: u32, failure: &Failure) -> bool {
    failure.retryable && attempt < UPDATE_MAX_ATTEMPTS
}

/// Tells the user a retry follows, as the Tauri updater does.
fn report_retry(attempt: u32, failure: &Failure) {
    eprintln!(
        "Update request failed (attempt {attempt}/{UPDATE_MAX_ATTEMPTS}): {}",
        failure.message
    );
}

#[cfg(test)]
mod tests;
