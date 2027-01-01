# AI Access (MCP)

English | [简体中文](./mcp.zh-CN.md)

MCP (Model Context Protocol) lets external AI agents running on your computer use saved hosts through tTerm. Saved credentials stay inside tTerm: the agent never receives your passwords, passphrases, private-key paths or login scripts, and tTerm uses them on its own side to open SSH connections.

tTerm must be running. Its window may stay in the background or minimized. Start it first unless you enable **Allow MCP bridge to launch tTerm** (`allowLaunchFromBridge`, off by default). With this option enabled, the bridge attempts one launch if its first connection fails.

## Turn it on

Open **Settings → AI access (MCP)** and turn on **Enable MCP server**.

The first time you turn it on, tTerm shows **Turn on MCP access?** and explains that local AI agents will be able to connect while the app is running, that every host stays hidden until you grant access, and that you can turn the master switch off at any time. Choose **Turn on MCP** to confirm. Choosing **Cancel** (or pressing Esc or clicking outside the dialog) leaves MCP off.

The page shows:

- **Status**: whether the local endpoint is **Listening** or **Not listening**.
- **Connected clients**: each connected client's name, version, parent process, connection time and call count, with a **Disconnect** button.
- **One-click setup**: detected AI clients with **Add**, **Remove** and, when a configured path is stale, **Repair** buttons (see below).
- **Copy configuration**: a snippet for your MCP client using the stable bridge path (see below).
- **Default policy and capabilities**, **Host grants** and **Audit log**: covered below.

Changes on this page are saved to `mcp.json` or `mcp-grants.json` immediately and apply on the next MCP call. Turning the master switch off stops the endpoint.

## Connect a client

Other agents that support MCP over stdio can use **Copy configuration**. New entries use `tTerm`. Existing `tterm` entries keep their name.

You can add tTerm to a detected client with **Add** in the **One-click setup** section, or click **Copy configuration** and paste the snippet into your client's configuration. Both use the stable bridge path and the `--mcp` argument:

```json
{
  "mcpServers": {
    "tTerm": {
      "command": "/home/you/.tterm/bin/tterm-mcp",
      "args": ["--mcp"]
    }
  }
}
```

The stable bridge path is `~/.tterm/bin/tterm-mcp` on macOS and Linux, and `%LOCALAPPDATA%\tTerm\bin\tterm-mcp.exe` on Windows. On macOS and Linux it is a small shell script that `exec`s the real application binary and forwards your arguments without redirecting standard input or output. On Windows it is a copy of the application executable. tTerm refreshes this path when it starts and before copying, adding or repairing, so a client that already points at it keeps working after the application is updated or moved.

If automatic launch is disabled or fails and tTerm is still offline, the bridge still answers the MCP handshake and lists the tools, but every tool call returns:

> tTerm is not running. Ask the user to start tTerm and try again. The window may stay in the background, but the process must be running.

If tTerm is running but the master switch is off, tool calls return:

> tTerm's MCP server is disabled. Ask the user to turn it on under "AI access" in tTerm's settings.

## One-click setup

The **One-click setup** section lists only the clients detected on this computer: Claude Code, Codex, Cursor, OpenCode, pi and Antigravity CLI. Click **Add** to write the user-level configuration for that client, or **Remove** to delete only the `tTerm` entry. Other servers and settings in the file are left in place, and the previous file is backed up as `<file>.tterm-bak` before an edit. Project-level client files are never changed.

- Claude Code uses `claude mcp add --scope user --transport stdio tTerm -- <bridge> --mcp` when its CLI is available, and otherwise edits `~/.claude.json`. Removal uses `claude mcp remove tTerm --scope user` or the same file.
- Codex edits `$CODEX_HOME/config.toml` or `~/.codex/config.toml`, keeping comments and other tables, or uses the `codex mcp` commands when available.
- Cursor edits `~/.cursor/mcp.json` and writes `"type": "stdio"`.
- OpenCode edits `opencode.json` or an existing `opencode.jsonc` under the global OpenCode config directory, using the current V2 `mcp.servers` layout for new or V2 files and the older direct `mcp` layout for V1 files. If the file contains JSONC comments, tTerm refuses the rewrite and asks you to add the entry yourself so the comments are not dropped.
- pi edits `<pi agent dir>/mcp.json`.
- Antigravity CLI edits `~/.gemini/config/mcp_config.json` or uses `agy mcp add` and `agy mcp remove` when available.

A damaged config file is never overwritten; the error names the file so you can fix it.

### Uninstalling on Windows

Uninstalling tTerm removes the current installation's MCP bridge and default entries added by one-click setup. Upgrades and reinstalls preserve them. If the bridge is in use, close the agents using it and click Retry.

One-click setup records the configuration file path. Remove manually copied `tTerm` entries and entries with custom arguments yourself. Older versions did not track setup, so uninstall also removes lowercase `tterm` entries that exactly match the old default bridge path, arguments and fields, including identical manual entries.

### Client-side narrowing

A client can restrict its own access with bridge arguments. They can only tighten the policy you set in tTerm, never widen it:

- `--read-only` caps this connection at **Read only**.
- `--group <path>` (repeatable, or `--group=<path>`) limits the connection to hosts under that group path.
- The `TTERM_MCP_MAX_ACCESS` environment variable sets a maximum access level for the connection.

One-click setup does not write these flags; they stay opt-in. Add them in a per-project client configuration when you want a workspace scoped to read-only access or one group, for example:

```json
{
  "mcpServers": {
    "tTerm": {
      "command": "/home/you/.tterm/bin/tterm-mcp",
      "args": ["--mcp", "--read-only", "--group", "staging"]
    }
  }
}
```

### Stale bridge paths

A configured `tTerm` entry is shown as stale when its command is not the current stable bridge path, when the bridge file is missing, or when the Unix bridge script points at an executable that no longer exists. The setup section shows a warning and a **Repair** button for that client. Repair refreshes the stable bridge and rewrites only the stale `tTerm` entry to the stable path, leaving other servers alone. tTerm refreshes the bridge itself at startup but does not rewrite client configuration files automatically.

## Grants and access levels

Every host starts **Hidden**. A host is invisible to agents until you grant it access; hidden hosts do not appear in `list_hosts` and every tool call against them is denied.

The effective level for a host is resolved in this order:

1. A grant set directly on the host.
2. Otherwise, the nearest parent group with a grant. Group grants inherit downward to subgroups and hosts.
3. Otherwise, **Default access**.

Two caps always apply on top: the **Global ceiling** and the **Protected** switch. A production/protected host or group is capped at **Confirm**, and marking a group protected also caps its descendants. The global ceiling defaults to **Trusted**, so nothing can exceed it: choosing **Fully trusted** for a host or group has no effect until you raise the ceiling.

The five levels mean:

- **Hidden**: the host is not listed and no MCP tool can use it.
- **Read only**: the agent can see the host and use read-only tools such as SFTP listing, SFTP reads and host metrics. Commands, file changes and session writes are denied; session reads still ask for confirmation.
- **Confirm**: read-only tools work, while commands and session reads each need your approval in the dialog.
- **Trusted**: commands run without an approval dialog. File writes and session access still ask for approval.
- **Fully trusted**: commands and file writes run without approval. Session reads and session writes still always ask for confirmation.

`send_to_session` always asks for approval, even on a **Fully trusted** host, and the dialog shows the tab's last lines before any text is typed. Only visible SSH tabs on granted hosts can be written; local and serial tabs cannot be written, and control characters other than newline are refused. `read_session` still always asks, even on a **Fully trusted** host.

You can also view a host's inherited MCP level, set a per-host override, or toggle **Protected (production)** directly inside the SSH host editor. Those settings are stored only in local `mcp-grants.json`, never in the saved host profile, so they do not sync or back up. The host editor's **Sudo autofill** switch applies only to your own terminal tabs and never grants sudo to MCP agents.

Under **Default policy and capabilities** you can also:

- Turn whole tool domains on or off: remote command execution, SFTP file access, terminal sessions, port forwarding tunnels and UI handoff. Disabled domains are removed from the agent's tool list.
- Turn on **Show local sessions to agents** to let agents list and read local terminal tabs. This is off by default; local and serial tabs stay hidden unless it is on.
- Turn on or off **Expose host addresses and usernames**. It is on by default; when off, host summaries omit the address and username.
- Configure **Allowed local transfer folders** for `sftp_download` and `sftp_upload`. This list starts empty, which blocks all local file transfers and hides those two tools until you explicitly add at least one folder. Symlinks and paths that traverse outside the allowed folders are always refused.

## Activity indicator and disconnect all

While at least one client is connected, the title bar shows a small activity icon. It animates while a call is in progress. Hovering over it names the client, the action and the host — for example **Claude Code is running a command on prod-web-1** — and never shows the command text.

Clicking the icon opens a popover listing connected clients, active temporary grants with their remaining time and a **Revoke** button, and **Disconnect all**.

While MCP is on, the tray menu also offers **Disconnect all AI clients and turn off MCP**. The same action is on the indicator, because the tray may be hidden — for example when the window closes to Quit, or on Linux without a status panel.

**Disconnect all** cancels calls in progress, closes the MCP connections, disconnects every client, stops the endpoint and turns the master switch off.

After an agent reads a tab, that tab briefly shows a mark.

## Approval dialog

When an action needs confirmation, an **MCP approval request** dialog appears above the window. An approval notification titled **MCP approval needed** appears only when the window is in the background. The notification does not include the command text and does not raise the window. Clicking it shows the window and the pending dialog with **Deny** focused; if the request was already answered or expired, showing the window is enough. Ordinary tool calls do not generate notifications.

The dialog shows the action, the target host, group and address (or **this computer**), the command, standard input, working directory and timeout when present, a **Production / Protected host** banner when applicable, and the queue count. For file writes it shows the path, content size, whether a new file will be created, and an expandable diff of the previous and new text with control characters shown visibly. When the file is new or no diff is available, the dialog shows the content that will be written. Creating, deleting and renaming each have their own action description. For `send_to_session` it shows the tab's last lines and the text that will be typed, with control characters shown visibly. The caller section lists **Client**, **Version** and **Parent process** and is explicitly marked **Reported by the caller** — those values are self-reported by the connecting program, not verified by tTerm.

- **Deny** is focused by default. Esc denies the request.
- A plain Enter never allows anything. On macOS, Cmd+Enter chooses **Allow once**; on Windows and Linux, Ctrl+Enter does.
- Tab cycles between the buttons. **Deny all** refuses every request currently waiting in the queue.
- **Allow for 10 minutes** and **Allow for 15 minutes** apply to the current connection, host and tool class. A grant no longer applies if the saved target or effective host permissions change. Reading a session, searching historical logs and writing to a session each require approval on every call.
- For `read_session`, the dialog shows the tab, the read mode and the line limit, and warns: **Secrets visible on screen are not automatically redacted.**

An approval request waits **120 seconds** by default (configurable from 1 to 3600 seconds under **Approval timeout**). If it times out, the call is denied and the agent is told the user did not confirm the operation in tTerm before the request timed out and to ask the user to approve it and try again.

tTerm checks eligibility before preparing an SFTP preview and rechecks the target and permissions after approval. A batch also checks each host when its execution slot opens. Review the target and submit a new request if it changed.

## Tools in this version

| Tool | What it does |
| --- | --- |
| `list_hosts` | Lists granted hosts, hiding all others, with optional search, group filter and paging. |
| `get_host` | Returns one granted host's safe summary, including the last recorded connection time when available; monitoring is reported as available. |
| `run_command` | Runs one command over its own SSH exec channel and returns the exit status, stdout and stderr; it never types into your open tabs. Supports optional `sudo: true` only on non-protected local hosts where MCP privilege elevation is explicitly enabled. |
| `run_command_many` | Runs one command concurrently across up to 20 granted hosts (by explicit `hosts` list or `group` path), authorizing and auditing each host individually with bounded concurrency (default 4, max 8). |
| `start_job` | Starts a long-running command in the background and returns a job id; the default timeout is 600 seconds and the maximum is 3600. |
| `get_job` | Reads new decoded, redacted stdout and stderr from a background job using an opaque cursor. |
| `cancel_job` | Cancels a background job and returns its final status; cancelling an already finished job succeeds. |
| `list_sessions` | Lists terminal tabs visible to MCP: tabs on granted hosts, plus local and serial tabs only when local sessions are shown. |
| `read_session` | Reads plain text from a visible tab as the screen, tail lines or the previous command's output. |
| `search_session_logs` | Searches plain-text historical terminal logs (`.log` and `.log.gz`) across visible granted SSH hosts (plus local and serial logs only when local sessions are shown), always asking for confirmation and redacting saved secrets. |
| `send_to_session` | Types text into one visible SSH tab on a granted saved host. Every call asks for approval, the dialog shows the tab's last lines, local and serial tabs are refused, and control characters other than newline are refused. |
| `sftp_list` | Lists a remote directory over an isolated SFTP connection. |
| `sftp_stat` | Returns metadata for one remote path. |
| `sftp_read` | Reads a text file chunk from a remote host; binary content is refused. |
| `sftp_write` | Writes a text file up to 5 MiB over an isolated SFTP connection; binary content and symlinks are refused, existing files keep their mode, owner and group, and `create_only` and `expected_mtime` guard optimistic concurrency. |
| `sftp_mkdir` | Creates one remote directory and fails if the path exists. |
| `sftp_remove` | Removes one file or one empty directory; recursive removal and dangerous paths are refused. |
| `sftp_rename` | Renames or moves one path; an existing destination and dangerous paths are refused. |
| `sftp_download` | Streams a remote regular file (up to 50 MiB) to a local file inside an allowed local transfer folder; symlinks, directories and accidental overwrites (`overwrite: false` by default) are refused. |
| `sftp_upload` | Streams a local regular file (up to 50 MiB) from an allowed local transfer folder to a remote host; symlinks, directories and accidental overwrites (`overwrite: false` by default) are refused, and existing remote files keep their mode, owner and group. |
| `host_metrics` | Returns one snapshot of uptime, load, CPU, memory, disk and network without starting continuous monitoring. |
| `list_tunnels` | Lists saved port-forwarding rules with their running state and traffic counters. |
| `start_tunnel` | Starts one existing saved port-forwarding rule and waits until it is running. It cannot create or edit rules. |
| `stop_tunnel` | Stops one existing saved port-forwarding rule. It cannot create, edit or delete rules; stopping an already stopped rule succeeds. |
| `current_context` | Returns the caller's tab context: whether it is still valid, its host and its working directory. |
| `open_session` | Opens a new tab for a granted saved host. It types nothing into the session and runs no command. |
| `stage_command` | Prefills a guarded command in the command composer for a host or visible tab without running it. |
| `open_sftp_path` | Opens the desktop SFTP drawer for a granted host at a remote directory or file path. |
| `focus_session` | Selects a visible tab and brings the window forward. |
| `open_monitor` | Shows the server monitor panel for a granted host, opening an SSH tab first when needed. |
| `list_snippets` | Lists only command-library snippets the user marked **Available to MCP** on this computer, optionally filtered by host and query. |
| `run_snippet` | Renders and runs one marked snippet on its allowed host over an isolated SSH exec channel. |

MCP `2026-07-28` HTTP clients can use `start_job`, `get_job` and `cancel_job` across POST requests. Clients sharing a bearer token on one listener share access to its jobs. Keep each random `job_id` private. Anyone with the token and ID can read or cancel that job if current host permissions allow it. Client names are self-reported and provide no isolation.

The encoded JSON request limit is 6 MiB and the response limit is 16 MiB. Text writes accept up to 5 MiB. Use an authorized `sftp_upload` if escaping makes the request too large. Batch commands divide a 1 MiB output budget among approved hosts. An oversized response can follow a completed operation. Check its status before retrying.

Uploads and downloads check the local folder allowlist before connecting over SSH. Transfers stop if the local size, remote size or reported remote modification time changes after approval. These checks can miss edits that leave those values unchanged.

For overwrites, `sftp_write` and `sftp_upload` stage data in the same directory, verify size, permissions and reported ownership, then replace the file atomically using `posix-rename@openssh.com`. Save under another name if the server lacks this extension or cannot preserve those attributes. Other hard links keep the old contents. ACLs and extended attributes may change. After a disconnect, check the destination and any remaining `.tterm-mcp-*.part` files.

`start_job` follows the approval rules for `run_command`. The default timeout is 600 seconds and the maximum is 3600 seconds. Use the cursor from `get_job` to read output incrementally. Polling and cancellation recheck permissions for the job’s host. Up to four jobs can run per host and per owner, with 32 across the process. Each owner can retrieve up to 16 completed jobs. Results expire 15 minutes after completion and are pruned on the next registry access.

Closing a local stdio connection or ending a legacy HTTP session cancels its jobs. Modern HTTP jobs survive individual POSTs until the listener stops, restarts or rotates its token. HTTP clients on the same listener share the concurrency and per-minute call limits. Idle subscriptions release their tool call slots.

The tunnel write tools only start or stop rules you already saved in tTerm; an agent cannot create, edit or delete a rule. An MCP tunnel start uses a pinned host key, does not use SSH agent forwarding, and does not share an SSH session with a tunnel started in the application.

The five UI handoff tools open or focus the desktop UI and never run the staged command or type into a terminal. `stage_command` leaves the command in the composer for you to review and press Run yourself; a `sudo` command that needs a password should be handed off this way. Each successful handoff shows a toast naming the self-reported client and the action. Only `focus_session` raises a background window; the other handoffs show a clickable system notification instead and do not steal keyboard focus. `send_to_session` is a separate session-write tool rather than a UI handoff: it always asks before typing into a visible SSH tab on a granted host.

Snippet tools only see commands you mark **Available to MCP** in the command library editor. The mark is stored locally in `mcp.json`, stays on this computer, and is not synced or included in backups. Unmarked snippets are never listed or named. Global snippets are available on every granted host; a profile-scoped snippet is listed and can run only on its own host. A snippet with a secret variable is refused by `run_snippet`, so agents cannot supply secret values or receive secret defaults; insert such commands from the command library instead. `run_snippet` renders variables before asking for approval, and approval still follows the host's MCP grant: marking a snippet makes it available, it does not skip confirmation. The mark also does not add a second confirmation when `confirm_before_run` is set, because MCP approval already covers execution.

## Current tab awareness

A local tab's shell receives `TTERM_TAB_ID` and `TTERM_SESSION_NONCE`. An agent started in that tab passes them to tTerm `--mcp`, so `host: "current"`, `session: "current"` and `current_context` can name that tab.

Restarting the local shell gives the new shell a new nonce. A bridge that still carries the old nonce no longer matches the tab.

These variables only choose the default target. The host's grant and the local-session switch still apply; forged values cannot widen access.

`session: "current"` and `current_context` follow **Show local sessions to agents**. While that switch is off, a local tab stays hidden even from an agent running inside it.

`host: "current"` works when the caller's tab is an SSH tab on a granted saved host. A local tab, including one where the user ran `ssh` by hand, is not a saved host, and the tool says so.

Clients started outside tTerm, such as Cursor or Claude Desktop, do not get these variables. They should pick a tab id from `list_sessions` or a host from `list_hosts`. `list_sessions` marks the focused tab with `is_active`.

On Windows, WSL tabs forward the two variables through `WSLENV`.

An agent running on a remote SSH host still cannot reach this computer's MCP endpoint.

## When a connection fails

- **Unknown or changed host key**: MCP never shows a host-key prompt and only accepts already-pinned keys. If the key is unknown or has changed, connect to the host once in tTerm and confirm the host key, then try again.
- **Missing saved password or keyboard-interactive authentication**: MCP cannot type into a prompt, so authentication fails without a dialog. Save the host's password in tTerm or use key authentication, then try again.
- **Locked vault**: if saved passwords are locked, MCP asks you to unlock tTerm first.
- MCP connections do not use SSH agent forwarding, SFTP sudo mode, or the host's terminal `sudo_autofill` switch. Each command and SFTP operation runs on an isolated MCP connection, separate from your tabs and SFTP drawer, and an MCP-started tunnel does not share its SSH session with a tunnel started in the application.

## Privilege elevation (`sudo`)

MCP privilege elevation is **off by default** and completely separate from the host editor's terminal **sudo autofill** switch:

- Enabling it requires **both** the global **Privilege elevation (sudo)** capability switch in **Settings → AI access (MCP)** and the per-host **Allow MCP sudo** switch (on the AI access page or in the host editor's local MCP section). Turning either switch on shows a risk confirmation explaining that prompt injection or mistakes can reach `root` directly and that passwordless `sudo` on the remote host is also permitted.
- **Protected (production)** hosts and **remote MCP connections** can never elevate; marking a host protected automatically revokes its per-host MCP sudo switch.
- Even on a **Fully trusted** host, every `run_command` with `sudo: true` always requires per-call confirmation on this computer (temporary 10/15-minute approvals are hidden and never apply to sudo).
- When confirmed, tTerm answers `sudo -S` over the isolated exec channel without ever exposing the password to the command's stdin (even on `NOPASSWD` hosts), never returns the password to the agent, redacts it from stdout/stderr, and marks the audit summary with `[sudo]`. `sudo: true` cannot be combined with custom `stdin`.

## Audit log

**Audit log** on the AI access page lists recent calls recorded on this device: **Time**, **Client**, **Tool**, **Host**, **Arguments** (a command or redacted argument summary), **Result** (**Success**, **Failure**, **Denied** or **Timed out**), **Duration** and **Approved**.

- Filter by host, client or result, then click **Apply**.
- **Retention** is in days, default **30**. Set **0** to keep records until you clear them.
- **Clear audit log** deletes all stored records after you confirm.
- **Export JSON** saves the rows currently listed to a file (suggested name `mcp-audit.json`).

Output bodies are not stored by default; the log keeps the output's byte length and SHA-256 hash instead. For `start_job`, the audit log records the command text and never stores standard input or job output bodies by default. For `run_snippet`, the audit log records the rendered command text and only the names of the variables supplied, never a separate variable payload. For `send_to_session`, the audit log keeps the text's byte length and SHA-256 hash, not the text itself. Audit records stay on this computer and are not included in backup or sync. `mcp.json` and `mcp-grants.json` are local policy files too and are not included in backup or sync; this includes the snippet marks in `mcp.json`.

## Remote access

Remote access is **off by default** and supports two transport modes under **Remote access** in **Settings → AI access (MCP)** (first enable asks for risk confirmation):

### SSH port forwarding (`sshTunnel`, default)

- tTerm binds **only `127.0.0.1:<port>`** (default `3847`, configurable `1024–65535`) and serves MCP Streamable HTTP at `http://127.0.0.1:<port>/mcp`. It never binds a LAN or public interface in this mode.
- Forward the port from the other machine with `ssh -L 3847:127.0.0.1:3847 user@this-host` and point that machine's MCP client at `http://127.0.0.1:3847/mcp` with the Bearer token.

### LAN HTTPS direct (`lanHttps`, optional)

- Requires an explicit local interface **Bind address** (wildcard `0.0.0.0` and `::` are refused) and at least one **Allowed source CIDR** such as `192.168.1.0/24` (wildcard `0.0.0.0/0` and `::/0` are refused). Peers outside the allowlist are dropped before the TLS handshake.
- **HTTPS is always enforced** — plaintext HTTP is never permitted on the LAN.
- tTerm can generate a dedicated local ECDSA P-256 CA and server certificate in `<config_dir>/mcp-tls/` (never synced or backed up; private keys are owner-only `0600`), or you can import your own PEM certificate chain and private key.
- Export the local CA certificate (**Export CA cert**) to the remote machine and configure the MCP client to trust it (for example via `NODE_EXTRA_CA_CERTS=/path/to/tterm-mcp-ca.pem` or the client's CA bundle). Never disable certificate verification.
- The leaf certificate's SHA-256 fingerprint is pinned in `mcp.json`; if the certificate expires or its fingerprint changes unexpectedly, tTerm refuses to start the listener until you regenerate or import a certificate.

### Shared remote security rules

- Every request must carry `Authorization: Bearer <token>` using the separate local token in `mcp-remote.token` (copyable and rotatable from the settings page, never synced or backed up). Mismatched `Host` headers and cross-origin browser `Origin` headers are rejected.
- Remote connections always have stricter hard limits: effective access is capped at **Confirm** (no temporary approvals), **Protected (production)** hosts are hidden and denied, `send_to_session` and privilege elevation are disabled, and every approval dialog still appears on **this computer**.
- Turning off the master switch or clicking **Disconnect all** immediately stops the remote listener and turns remote access off.

## Resources and prompts

tTerm also exposes read-only MCP **resources**, **resource templates**, and **prompts** (compatible with both MCP `2026-07-28` and legacy `2025-11-25` clients):

### Resources (`resources/list` & `resources/templates/list`)

| URI / Template | MIME type | What it returns |
| --- | --- | --- |
| `tterm://hosts` | `application/json` | Granted SSH hosts on this computer; hidden hosts are omitted. |
| `tterm://snippets` | `application/json` | Command library snippets marked **Available to MCP** on this computer. |
| `tterm://hosts/{id}/metrics` | `application/json` | One-shot CPU, memory, disk, network, load and uptime snapshot for a granted host. |
| `tterm://sessions/{id}/screen` | `text/plain` | Plain-text visible screen snapshot from a visible terminal tab. |

Every `resources/read` call goes through the exact same authorization, approval dialog, hidden-host isolation, redaction and audit pipeline as the corresponding tool (`list_hosts`, `list_snippets`, `host_metrics` and `read_session`).

MCP `2026-07-28` supports [`subscriptions/listen`](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions) over stdio and HTTP. In `params.notifications`, set `toolsListChanged: true` or pass up to eight `tterm://sessions/{id}/screen` URIs in `resourceSubscriptions`. The first `notifications/subscriptions/acknowledged` lists the accepted filters. Each notification carries the original request ID in `params._meta["io.modelcontextprotocol/subscriptionId"]`.

Screen subscriptions require read access. Change notifications carry only the URI. Reading the screen checks permissions again. Cancel with `notifications/cancelled` over stdio or close the corresponding HTTP SSE stream. Legacy `resources/subscribe` and `resources/unsubscribe` remain local stdio only.

Modern [Streamable HTTP](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http) clients should send `Accept: application/json, text/event-stream` and match `MCP-Protocol-Version` and `Mcp-Method` to the body. Set `Mcp-Name` to the name for `tools/call` and `prompts/get`, or the URI for `resources/read`. Subscriptions use SSE with a heartbeat comment every 20 seconds. On stdio or modern HTTP, supply `_meta.progressToken` for `run_command` to receive `notifications/progress`. Closing the progress stream cancels its call.

### Prompts (`prompts/list` & `prompts/get`)

Static, read-only diagnostic prompt templates that guide an agent using tTerm's tools while keeping destructive or elevated actions behind confirmation or `stage_command`:

- `diagnose_disk_full` (`host`, optional `path`)
- `check_service_health` (`host`, `service`)
- `analyze_terminal_error` (optional `session`, defaults to `"current"`)
- `run_approved_snippet` (`host`, optional `query`)
