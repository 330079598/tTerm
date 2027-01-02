-- Keep recording preferences separate from device-local readings.
CREATE TABLE monitor_defaults (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    mode INTEGER NOT NULL CHECK (mode IN (0, 1, 2)),
    days INTEGER NOT NULL CHECK (days IN (1, 7, 30)),
    seconds INTEGER NOT NULL CHECK (seconds IN (15, 30, 60, 120))
);
INSERT INTO monitor_defaults VALUES (1, 0, 7, 30);

ALTER TABLE monitor_preferences RENAME TO monitor_preferences_v16;
CREATE TABLE monitor_preferences (
    server TEXT PRIMARY KEY,
    mode INTEGER CHECK (mode IN (0, 1, 2)),
    days INTEGER CHECK (days IN (1, 7, 30))
) WITHOUT ROWID;
-- Only saved choices opt into foreground recording. Never opt into background SSH.
INSERT INTO monitor_preferences SELECT server, enabled, days FROM monitor_preferences_v16;
DROP TABLE monitor_preferences_v16;
-- Keep the previous lifetime of existing history without enabling new writes.
INSERT OR IGNORE INTO monitor_preferences(server, days)
    SELECT DISTINCT server, 30 FROM monitor_history;
