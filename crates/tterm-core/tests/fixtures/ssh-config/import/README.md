# SSH config import fixture

`config` and `included.conf` are the synthetic OpenSSH configuration used by
`crates/tterm-gpui/tests/ssh_config_import.rs`. That test calls the core
preview and import services the GPUI import dialog calls, then rereads the
saved profiles, their list summaries and the imported forwarding rules.

The test copies the templates to an isolated temporary directory and fills in
`__INCLUDE_PATH__`, `__KEY_PATH__` and `__CERT_PATH__` with absolute paths
from that directory. The paths use `/` separators because the parser, like
`ssh`, treats `\` as an escape. Nothing reads the user's `~/.ssh/config`,
database or private keys.

The fixture deliberately contains:

- an `Include` whose `Match exec` line warns with the included file's absolute
  path and line 3;
- `focus`, the selected host, with a `ProxyJump` that has no username, key
  authentication, keepalive values and local, remote and dynamic forwards;
- `optional`, a second importable host that the first import does not select;
- `*.dropped`, a wildcard entry that the preview reports as skipped.
