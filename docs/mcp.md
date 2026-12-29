# AI Access (MCP)

English | [简体中文](./mcp.zh-CN.md)

MCP (Model Context Protocol) lets external AI agents running on your computer use saved hosts through tTerm. Saved credentials stay inside tTerm: the agent never receives your passwords, passphrases, private-key paths or login scripts, and tTerm uses them on its own side to open SSH connections.

The tTerm process must be running. The window may stay in the background or minimized, but tTerm does not start itself when an agent connects.

## Turn it on

Open **Settings → AI access (MCP)** and turn on **Enable MCP server**.

The first time you turn it on, tTerm shows **Turn on MCP access?** and explains that local AI agents will be able to connect while the app is running, that every host stays hidden until you grant access, and that you can turn the master switch off at any time. Choose **Turn on MCP** to confirm. Choosing **Cancel** (or pressing Esc or clicking outside the dialog) leaves MCP off.

The page shows:

- **Status**: whether the local endpoint is **Listening** or **Not listening**.
- **Connected clients**: each connected client's name, version, parent process, connection time and call count, with a **Disconnect** button.
- **Copy configuration**: a snippet for your MCP client (see below).
- **Default policy and capabilities**, **Host grants** and **Audit log**: covered below.

Changes on this page are saved to `mcp.json` or `mcp-grants.json` immediately and apply on the next MCP call. Turning the master switch off stops the endpoint.

## Connect a client

Click **Copy configuration** on the AI access page and paste the snippet into your MCP client's configuration. It contains the generic server entry `mcpServers.tterm`, using the executable you copied it from and the `--mcp` argument:

```json
{
  "mcpServers": {
    "tterm": {
      "command": "/path/to/the/tTerm executable",
      "args": ["--mcp"]
    }
  }
}
```

Start tTerm before the agent tries to use a host. If it is not running, the bridge still answers the MCP handshake and lists the tools, but every tool call returns:

> tTerm is not running. Ask the user to start tTerm and try again. The window may stay in the background, but the process must be running.

If tTerm is running but the master switch is off, tool calls return:

> tTerm's MCP server is disabled. Ask the user to turn it on under "AI access" in tTerm's settings.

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

This version has no file-write or session-write tools, so the higher levels mainly differ in whether `run_command` needs approval; `read_session` still always asks, even on a **Fully trusted** host.

Under **Default policy and capabilities** you can also:

- Turn whole tool domains on or off: remote command execution, SFTP file access, terminal sessions, port forwarding tunnels and UI handoff. Disabled domains are removed from the agent's tool list.
- Turn on **Show local sessions to agents** to let agents list and read local terminal tabs. This is off by default; local and serial tabs stay hidden unless it is on.
- Turn on or off **Expose host addresses and usernames**. It is on by default; when off, host summaries omit the address and username.

## Approval dialog

When an action needs confirmation, an **MCP approval request** dialog appears above the window; if the window is in the background, a notification also says **MCP approval needed**.

The dialog shows the action, the target host, group and address (or **this computer**), the command, standard input, working directory and timeout when present, a **Production / Protected host** banner when applicable, and the queue count. The caller section lists **Client**, **Version** and **Parent process** and is explicitly marked **Reported by the caller** — those values are self-reported by the connecting program, not verified by tTerm.

- **Deny** is focused by default. Esc denies the request.
- A plain Enter never allows anything. On macOS, Cmd+Enter chooses **Allow once**; on Windows and Linux, Ctrl+Enter does.
- Tab cycles between the buttons. **Deny all** refuses every request currently waiting in the queue.
- **Allow for 10 minutes** and **Allow for 15 minutes** grant temporary approval for that host and tool class. They are hidden for session writes, which always need approval for each call.
- For `read_session`, the dialog warns: **Secrets visible on screen are not automatically redacted.**

An approval request waits **120 seconds** by default (configurable from 1 to 3600 seconds under **Approval timeout**). If it times out, the call is denied and the agent is told the user did not confirm the operation in tTerm before the request timed out and to ask the user to approve it and try again.

## Tools in this version

| Tool | What it does |
| --- | --- |
| `list_hosts` | Lists granted hosts, hiding all others, with optional search, group filter and paging. |
| `get_host` | Returns one granted host's safe summary. Monitoring is reported as available, and the last connection time is currently empty. |
| `run_command` | Runs one command over its own SSH exec channel and returns the exit status, stdout and stderr; it never types into your open tabs. |
| `list_sessions` | Lists terminal tabs visible to MCP: tabs on granted hosts, plus local and serial tabs only when local sessions are shown. |
| `read_session` | Reads plain text from a visible tab as the screen, tail lines or the previous command's output. |
| `sftp_list` | Lists a remote directory over an isolated SFTP connection. |
| `sftp_stat` | Returns metadata for one remote path. |
| `sftp_read` | Reads a text file chunk from a remote host; binary content is refused. |
| `host_metrics` | Returns one snapshot of uptime, load, CPU, memory, disk and network without starting continuous monitoring. |
| `list_tunnels` | Lists saved port-forwarding rules with their running state and traffic counters. |
| `current_context` | Returns the caller's tab context: whether it is still valid, its host and its working directory. |

## When a connection fails

- **Unknown or changed host key**: MCP never shows a host-key prompt and only accepts already-pinned keys. If the key is unknown or has changed, connect to the host once in tTerm and confirm the host key, then try again.
- **Missing saved password or keyboard-interactive authentication**: MCP cannot type into a prompt, so authentication fails without a dialog. Save the host's password in tTerm or use key authentication, then try again.
- **Locked vault**: if saved passwords are locked, MCP asks you to unlock tTerm first.
- MCP connections do not use SSH agent forwarding, SFTP sudo mode, or the host's sudo autofill. Each command and SFTP read runs on an isolated MCP connection, separate from your tabs and SFTP drawer.

## Audit log

**Audit log** on the AI access page lists recent calls recorded on this device: **Time**, **Client**, **Tool**, **Host**, **Arguments** (a command or redacted argument summary), **Result** (**Success**, **Failure**, **Denied** or **Timed out**), **Duration** and **Approved**.

- Filter by host, client or result, then click **Apply**.
- **Retention** is in days, default **30**. Set **0** to keep records until you clear them.
- **Clear audit log** deletes all stored records.
- **Export JSON** saves the rows currently listed to a file (suggested name `mcp-audit.json`).

Output bodies are not stored by default; the log keeps the output's byte length and SHA-256 hash instead. Audit records stay on this computer and are not included in backup or sync. `mcp.json` and `mcp-grants.json` are local policy files too and are not included in backup or sync.

## Not included in this version

Remote access, one-click add to an agent, a per-host MCP field in the host editor, MCP sudo elevation, and file-write tools are not part of this version.
