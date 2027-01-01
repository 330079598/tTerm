//! Domain services the GPUI application calls: SSH sessions, authentication,
//! SFTP, tunnels, storage, backup and sync.
//!
//! Logic that does not depend on a window or on drawing lives here, so the
//! application crate keeps only event and session sinks and the window glue.

/// AI coding agents: command recognition, hook integration, status tracking
/// and user-defined agent definitions.
pub mod agents;
/// Entry adapters that assemble the concrete contexts from `AppServices`.
pub mod app_context;
/// The state the app keeps for itself rather than as user settings.
pub mod app_state;
/// Notifications and agent reports carried by terminal OSC sequences.
pub mod attention_reports;
/// Closing, quitting, the exit guard and the tray the app keeps running in.
pub mod background;
/// Backup: the WebDAV client a remote backup drives.
pub mod backup;
/// The saved command library every client shares.
pub mod command_library;
/// Command lines, timing and shell-integration marks for one terminal.
pub mod command_tracking;
/// The compose bar's input and line-by-line run rules.
pub mod composer;
/// Configuration values both clients keep: the config directory, keymap
/// overrides, keyword highlight sets, split pane layouts and tab icons.
pub mod config;
pub mod connection_context;
/// The connection launcher's client-side models.
pub mod connections;

/// Cross-cutting services shared by the clients, such as the blocking worker.
pub mod core;
/// Crash reports written when the app panics, and the newest ones kept.
pub mod crash_log;
/// The app's SQLite database and the stores that keep their queries in it.
pub mod db;
/// Distribution identity for the server monitor's icons.
pub mod distro;
/// Quoting for paths dropped onto a terminal, and the shell's `cd` line.
pub mod dropped_paths;
/// Typed events and delivery interfaces shared by client adapters.
pub mod events;
/// The name shown for the external editor.
pub mod external_editor;
/// The fonts installed on this computer, and their families.
pub mod fonts;
/// The user data the web view moved from localStorage into `app_meta`.
pub mod frontend_state;
/// The shared translation catalogue, language rules and interpolation.
pub mod i18n;
/// Application identity supplied by the client.
pub mod identity;
/// ECMAScript string behaviour the ported frontend modules rely on.
mod js;
/// Keyboard shortcut parsing, display, conflicts and dispatch.
pub mod keymap;
/// Keyword highlight configuration and editing.
pub mod keyword_highlight;
/// Shared launch forwarding entry point.
pub mod launch;
/// Directories handed to a running tTerm by a second launch.
pub mod launch_dir;
/// Types a login script into a shell one command at a time.
pub mod login_script;
/// MCP grants, policy, outward host views and credential redaction.
pub mod mcp;
/// One-shot host metrics used by MCP.
pub mod mcp_metrics;
/// Isolated read-only SFTP operations used by MCP.
pub mod mcp_sftp;
/// Moves the data older versions kept outside the app directories.
pub mod migrate;
/// Local and remote system monitoring: the metric collectors and snapshots.
pub mod monitor;
/// System notifications: their rules, badge and sound.
pub mod notification;
/// Filtering searchable option groups.
pub mod option_search;

/// Distribution reports from a local WSL launcher.
pub mod os_reports;
/// The number of characters a password prompt holds.
pub mod password_feedback;
/// Rules for confirming a multi-line paste.
pub mod paste_guard;
/// Application directories resolved by the client at startup.
pub mod paths;

/// Telnet and plain TCP sessions.
pub mod network;
/// Saved connection profiles and the OpenSSH config import.
pub mod profiles;
/// Prompt lifetimes shared by host keys, authentication and proxies.
pub mod prompt_scope;
/// One-shot interactive requests with scoped cancellation.
pub mod prompts;
/// Proxies an SSH connection reaches its first host through.
pub mod proxy;
/// One-off remote commands used by MCP, separate from interactive tabs.
pub mod remote_exec;
/// Saved-password offers at SSH sudo prompts.
pub mod saved_password_prompts;
/// Serial connections: their settings, ports and line controls.
pub mod serial;
/// The services both clients build once and hand to their commands.
pub mod services;
/// Session output endpoints shared by client adapters.
pub mod session;
/// Terminal session logs and the screen they replay.
pub mod session_log;
/// The tabs and layout to restore on the next launch.
pub mod session_restore;
/// The settings search ranking.
pub mod settings;
/// Shared SFTP value and streaming types.
pub mod sftp;
/// Splitting the compose bar's text into the commands a shell reads.
pub mod shell_commands;
/// Shell integration helpers for local and remote shells.
pub mod shell_integration;
/// SSH connections, their authentication and the stores behind them.
pub mod ssh;
/// Merging the records two devices wrote during sync.
pub mod sync;
/// Installing the shell-integration helpers on this computer.
pub mod system_integration;
/// Local and remote terminal sessions and their output.
pub mod terminal;
/// The word search quick connect and the option lists share.
pub mod text_search;
/// Theme definitions, the bundled catalog, imports and custom themes.
pub mod theme;
/// The custom themes the user saved as rows in the database.
pub mod themes;
/// Resumable SFTP transfer jobs persisted across restarts.
pub mod transfer_jobs;
/// SSH tunnel rules, forwarding specs and the SOCKS5 handshake.
pub mod tunnel;
/// The pending update downloads and the services that drive them.
pub mod updater;
/// Saved window geometry and the monitors it fits.
pub mod window_state;
/// Workspace panes, tab navigation and tab menu models.
pub mod workspace;
/// The I/O-free half of the ZMODEM file transfer.
pub mod zmodem;
