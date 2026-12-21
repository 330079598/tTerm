//! Domain services both clients call: SSH sessions, authentication, SFTP,
//! tunnels, storage, backup and sync.
//!
//! Everything that is not a Tauri command or a Tauri adapter lives here after
//! P1-09. `src-tauri` keeps the command functions that convert IPC arguments,
//! the event and session sinks, the platform implementations and the window
//! glue.

/// Recognizing the agent a shell command line starts.
pub mod agent_command;
/// Hooks and plugins installed into AI coding agents so they report what they do.
pub mod agent_integration;
/// Agent status reports and the tracker that follows them.
pub mod agent_status;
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
/// User-defined AI coding agents and their validation.
pub mod custom_agents;

/// Cross-cutting services shared by the clients, such as the blocking worker.
pub mod core;
/// Crash reports written when the app panics, and the newest ones kept.
pub mod crash_log;
/// Follows local and remote shell directory reports.
pub mod cwd_reports;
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

/// The unseen-notification label and overlay size.
pub mod notification_badge;
/// Saved connection profiles and the OpenSSH config import.
pub mod profiles;
/// Prompt lifetimes shared by host keys, authentication and proxies.
pub mod prompt_scope;
/// One-shot interactive requests with scoped cancellation.
pub mod prompts;
/// Proxies an SSH connection reaches its first host through.
pub mod proxy;
/// Per-tab directories and hosts reported by remote shells.
pub mod remote_cwd;
/// Command-mark and directory-report scripts for remote shells.
pub mod remote_shell_integration;
/// Saved-password offers at SSH sudo prompts.
pub mod saved_password_prompts;
/// Serial connections: their settings, ports and line controls.
pub mod serial;
/// The services both clients build once and hand to their commands.
pub mod services;
/// Session output endpoints shared by client adapters (P1-06).
pub mod session;
/// Terminal session logs and the screen they replay.
pub mod session_log;
/// The tabs and layout to restore on the next launch.
pub mod session_restore;
/// The settings search ranking.
pub mod settings;
/// Shared SFTP value and streaming types (P1-04).
pub mod sftp;
/// Splitting the compose bar's text into the commands a shell reads.
pub mod shell_commands;
/// SSH connections, their authentication and the stores behind them.
pub mod ssh;
/// A connection's shell integration choice and when a fallback is announced.
pub mod ssh_shell_integration;
/// Merging the records two devices wrote during sync.
pub mod sync;
/// Installing the shell-integration helpers on this computer.
pub mod system_integration;
/// Local and remote terminal sessions and their output.
pub mod terminal;
/// Notification requests and the rules for announcing them.
pub mod terminal_notifications;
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
/// The updater's state machine, independent of the platform's IPC.
pub mod update_state;
/// The pending update downloads and the services that drive them.
pub mod updater;
/// Update routing and cache policy.
pub mod updates;
/// Saved window geometry and the monitors it fits.
pub mod window_state;
/// Workspace panes, tab navigation and tab menu models.
pub mod workspace;
/// The I/O-free half of the ZMODEM file transfer.
pub mod zmodem;
