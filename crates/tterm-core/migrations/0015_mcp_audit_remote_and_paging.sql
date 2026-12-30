-- Records whether an MCP audit record came from a remote HTTP/HTTPS client,
-- the peer address when known, and supports newest-first keyset paging.

ALTER TABLE mcp_audit_logs ADD COLUMN is_remote INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mcp_audit_logs ADD COLUMN remote_addr TEXT;

CREATE INDEX IF NOT EXISTS idx_mcp_audit_logs_created_id
    ON mcp_audit_logs (created_at_ms DESC, id DESC);
