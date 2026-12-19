-- Resumable SFTP transfer jobs that survive an application restart.
--
-- The model keeps only routing and checkpoint references in `payload_json`;
-- passwords, private keys and other secrets stay in the secret store and
-- must never be written here. The statement is safe to run more than once so
-- applying the migration directly stays idempotent.

CREATE TABLE IF NOT EXISTS transfer_jobs (
    job_id          TEXT PRIMARY KEY NOT NULL CHECK(length(trim(job_id)) > 0),
    kind            TEXT NOT NULL CHECK(length(trim(kind)) > 0),
    connection_ref  TEXT NOT NULL DEFAULT '',
    host_label      TEXT NOT NULL DEFAULT '',
    local_path      TEXT NOT NULL DEFAULT '',
    remote_path     TEXT NOT NULL DEFAULT '',
    payload_json    TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(payload_json)),
    state           TEXT NOT NULL CHECK(length(trim(state)) > 0),
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_transfer_jobs_state_updated_at
    ON transfer_jobs(state, updated_at);

CREATE INDEX IF NOT EXISTS idx_transfer_jobs_updated_at
    ON transfer_jobs(updated_at);
