-- Machine-local audit records for MCP tool calls.
--
-- Backups and sync copy explicit tables only, so this table stays on the
-- device. Raw command output is never stored by default; output_prefix is
-- empty unless the user turns on output-prefix capture. The statements are
-- safe to run more than once so applying the migration directly stays
-- idempotent.

CREATE TABLE IF NOT EXISTS mcp_audit_logs (
    id              INTEGER PRIMARY KEY,
    created_at_ms   INTEGER NOT NULL,
    connection_id   TEXT NOT NULL,
    client_name     TEXT,
    client_version  TEXT,
    parent_name     TEXT,
    tool            TEXT NOT NULL,
    host_id         TEXT,
    host_name       TEXT,
    argument_summary TEXT NOT NULL,
    command_text    TEXT,
    authorization   TEXT NOT NULL
        CHECK(authorization IN ('allowed', 'allowed_after_approval', 'denied', 'timed_out')),
    deny_reason     TEXT,
    approved        INTEGER NOT NULL CHECK(approved IN (0, 1)),
    result          TEXT NOT NULL
        CHECK(result IN ('success', 'failure', 'denied', 'timed_out')),
    error_text      TEXT,
    exit_status     INTEGER,
    output_bytes    INTEGER,
    output_sha256   TEXT,
    output_prefix   TEXT,
    duration_ms     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_mcp_audit_logs_created_at_ms
    ON mcp_audit_logs(created_at_ms);

CREATE INDEX IF NOT EXISTS idx_mcp_audit_logs_host_id
    ON mcp_audit_logs(host_id);

CREATE INDEX IF NOT EXISTS idx_mcp_audit_logs_client_name
    ON mcp_audit_logs(client_name);

CREATE INDEX IF NOT EXISTS idx_mcp_audit_logs_result
    ON mcp_audit_logs(result);
