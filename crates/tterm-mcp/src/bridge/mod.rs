//! The `--mcp` bridge: connect to the running endpoint or answer offline.
//!
//! The bridge is deliberately separate from the window runtime. It reads an
//! optional `--mcp` invocation's flags and environment, finds the endpoint
//! through the discovery file and either forwards newline-delimited JSON-RPC
//! to the application or serves the offline Option 1 behavior on stdio.

mod config;
mod connect;
mod io;
mod launch;
mod offline;
mod parent;
mod session;

#[cfg(test)]
mod tests;

use std::io::{Read, Write};
use std::path::PathBuf;

use tterm_core::mcp::ClientNarrowing;

use crate::backend::TabContext;

/// Everything the bridge needs to reach the running application.
#[derive(Debug, Clone)]
pub struct BridgeConfig {
    /// The application identifier whose endpoint to find.
    pub identifier: String,
    /// The application cache directory holding the IPC files.
    pub ipc_dir: PathBuf,
    /// The application configuration directory, available even before UI startup.
    pub config_dir: PathBuf,
    /// Client-side restrictions from flags and environment.
    pub narrowing: ClientNarrowing,
    /// Optional tab context from the agent's environment.
    pub tab_context: Option<TabContext>,
    /// Best-effort parent process id, for display only.
    pub parent_pid: Option<u32>,
    /// Best-effort parent process name, for display only.
    pub parent_name: Option<String>,
}

/// Runs the bridge on the process stdin and stdout and returns its exit code.
pub fn run_stdio(config: BridgeConfig) -> i32 {
    run_with_io(config, std::io::stdin(), std::io::stdout())
}

/// Runs the bridge over caller-supplied blocking streams.
pub fn run_with_io<R, W>(config: BridgeConfig, reader: R, writer: W) -> i32
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("tterm-mcp: failed to start the bridge runtime: {error}");
            return 1;
        }
    };
    match runtime.block_on(session::run(config, reader, writer)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tterm-mcp: {error}");
            1
        }
    }
}
