-- Local aggregates only. No remote process, command or credential data.
CREATE TABLE monitor_preferences (
    server TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL,
    days INTEGER NOT NULL CHECK (days IN (1, 7, 30))
) WITHOUT ROWID;

CREATE TABLE monitor_history (
    server TEXT NOT NULL,
    stamp INTEGER NOT NULL,
    step INTEGER NOT NULL CHECK (step IN (60, 300, 1800)),
    due INTEGER NOT NULL,
    metrics BLOB NOT NULL,
    PRIMARY KEY (server, stamp, step)
) WITHOUT ROWID;

CREATE INDEX monitor_history_due ON monitor_history(due);
