use rusqlite::{Connection, params};

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "command_library",
        sql: include_str!("../../migrations/0001_command_library.sql"),
    },
    Migration {
        version: 2,
        name: "command_tag_catalog",
        sql: include_str!("../../migrations/0002_command_tag_catalog.sql"),
    },
    Migration {
        version: 3,
        name: "app_data",
        sql: include_str!("../../migrations/0003_app_data.sql"),
    },
    Migration {
        version: 4,
        name: "secrets",
        sql: include_str!("../../migrations/0004_secrets.sql"),
    },
    Migration {
        version: 5,
        name: "sudo_secrets",
        sql: include_str!("../../migrations/0005_sudo_secrets.sql"),
    },
    Migration {
        version: 6,
        name: "tunnel_traffic",
        sql: include_str!("../../migrations/0006_tunnel_traffic.sql"),
    },
    Migration {
        version: 7,
        name: "sync",
        sql: include_str!("../../migrations/0007_sync.sql"),
    },
    Migration {
        version: 8,
        name: "custom_themes",
        sql: include_str!("../../migrations/0008_custom_themes.sql"),
    },
    Migration {
        version: 9,
        name: "proxies",
        sql: include_str!("../../migrations/0009_proxies.sql"),
    },
    Migration {
        version: 10,
        name: "trusted_proxy_commands",
        sql: include_str!("../../migrations/0010_trusted_proxy_commands.sql"),
    },
    Migration {
        version: 11,
        name: "serial_send_history",
        sql: include_str!("../../migrations/0011_serial_send_history.sql"),
    },
    Migration {
        version: 12,
        name: "nested_profile_groups",
        sql: include_str!("../../migrations/0012_nested_profile_groups.sql"),
    },
    Migration {
        version: 13,
        name: "transfer_jobs",
        sql: include_str!("../../migrations/0013_transfer_jobs.sql"),
    },
    Migration {
        version: 14,
        name: "mcp_audit_logs",
        sql: include_str!("../../migrations/0014_mcp_audit_logs.sql"),
    },
    Migration {
        version: 15,
        name: "mcp_audit_remote_and_paging",
        sql: include_str!("../../migrations/0015_mcp_audit_remote_and_paging.sql"),
    },
    Migration {
        version: 16,
        name: "monitor_history",
        sql: include_str!("../../migrations/0016_monitor_history.sql"),
    },
    Migration {
        version: 17,
        name: "monitor_recording",
        sql: include_str!("../../migrations/0017_monitor_recording.sql"),
    },
    Migration {
        version: 18,
        name: "monitor_server_ids",
        // The conversion needs the same fingerprint as new monitor sessions.
        sql: "DELETE FROM monitor_preferences WHERE mode IS NULL AND days IS NULL;",
    },
];

pub(super) fn apply(connection: &mut Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (\
                version INTEGER PRIMARY KEY,\
                name TEXT NOT NULL,\
                applied_at INTEGER NOT NULL\
            );",
        )
        .map_err(|error| format!("Failed to initialize migration metadata: {error}"))?;

    let current_version = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("Failed to read database schema version: {error}"))?;

    if current_version > MIGRATIONS.last().map_or(0, |migration| migration.version) {
        return Err(format!(
            "Database schema version {current_version} is newer than this application supports"
        ));
    }

    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > current_version)
    {
        let transaction = connection.transaction().map_err(|error| {
            format!(
                "Failed to start database migration {}: {error}",
                migration.version
            )
        })?;
        transaction.execute_batch(migration.sql).map_err(|error| {
            format!(
                "Failed to apply database migration {} ({}): {error}",
                migration.version, migration.name
            )
        })?;
        if migration.version == 18 {
            crate::monitor::archive::transfer::migrate_ids(&transaction)?;
        }
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, name, applied_at) \
                 VALUES (?1, ?2, unixepoch('subsec') * 1000)",
                params![migration.version, migration.name],
            )
            .map_err(|error| {
                format!(
                    "Failed to record database migration {}: {error}",
                    migration.version
                )
            })?;
        transaction.commit().map_err(|error| {
            format!(
                "Failed to commit database migration {}: {error}",
                migration.version
            )
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_upgrade_preserves_saved_choices_and_old_history_without_background_access() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../migrations/0016_monitor_history.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO monitor_preferences VALUES ('opted-in',1,7),('opted-out',0,1);
            INSERT INTO monitor_history VALUES ('automatic',0,60,100,X'01');",
        )
        .unwrap();
        db.execute_batch(include_str!("../../migrations/0017_monitor_recording.sql"))
            .unwrap();
        let read = |key: &str| {
            db.query_row(
            "SELECT coalesce(p.mode,d.mode),coalesce(p.days,d.days),d.seconds FROM monitor_defaults d
             LEFT JOIN monitor_preferences p ON p.server=?1",[key],
            |r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).unwrap()
        };
        assert_eq!(read("opted-in"), (1, 7, 30));
        assert_eq!(read("opted-out"), (0, 1, 30));
        assert_eq!(read("automatic"), (0, 30, 30));
        assert_eq!(read("new"), (0, 7, 30));
        assert_eq!(
            db.query_row("SELECT count(*) FROM monitor_history", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn monitor_recording_upgrade_preserves_identity_and_local_samples() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../migrations/0016_monitor_history.sql"))
            .unwrap();
        db.execute_batch(include_str!("../../migrations/0017_monitor_recording.sql"))
            .unwrap();
        db.execute_batch(r#"CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT, applied_at INTEGER);
            INSERT INTO schema_migrations VALUES(17,'recording',0);
            INSERT INTO monitor_preferences VALUES ('["","db.example",22,""]',2,7);
            INSERT INTO monitor_history VALUES ('["","db.example",22,""]',60,60,100,X'AB');"#).unwrap();
        apply(&mut db).unwrap();
        apply(&mut db).unwrap();
        let mut tab = crate::workspace::tab::TabConnection::default();
        tab.set_host(Some("db.example".into()));
        let id = crate::monitor::archive::identity(&tab).unwrap();
        assert_eq!(id.len(), 64);
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM monitor_history JOIN monitor_preferences USING(server)
             WHERE server=?1 AND mode=2 AND days=7 AND stamp=60 AND due=100 AND metrics=X'AB'",
                [id.as_ref()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn migrations_are_idempotent() {
        let mut connection = Connection::open_in_memory().expect("open database");

        apply(&mut connection).expect("first migration run");
        apply(&mut connection).expect("second migration run");

        let version: i64 = connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("read schema version");
        assert_eq!(version, 18);

        let table_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'saved_commands'",
                [],
                |row| row.get(0),
            )
            .expect("read schema");
        assert_eq!(table_count, 1);
    }

    #[test]
    fn profile_groups_named_before_become_records_keyed_by_their_name() {
        let mut connection = Connection::open_in_memory().expect("open database");
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (\
                    version INTEGER PRIMARY KEY,\
                    name TEXT NOT NULL,\
                    applied_at INTEGER NOT NULL\
                );",
            )
            .expect("create migration metadata");
        for migration in MIGRATIONS.iter().filter(|migration| migration.version < 12) {
            connection
                .execute_batch(migration.sql)
                .expect("apply older migration");
            connection
                .execute(
                    "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, 0)",
                    params![migration.version, migration.name],
                )
                .expect("record older migration");
        }
        connection
            .execute_batch(
                "INSERT INTO profile_groups (name) VALUES ('empty'), ('ops');\
                 INSERT INTO profiles (id, position, data) VALUES\
                    ('a', 0, '{\"id\":\"a\",\"name\":\"A\",\"group\":\" ops \"}'),\
                    ('b', 1, '{\"id\":\"b\",\"name\":\"B\",\"group\":\"web\"}'),\
                    ('c', 2, '{\"id\":\"c\",\"name\":\"C\",\"group\":\"\"}'),\
                    ('d', 3, '{\"id\":\"d\",\"name\":\"D\"}');",
            )
            .expect("seed groups by name");

        apply(&mut connection).expect("migrate");

        let groups = connection
            .prepare("SELECT id, name, parent_id FROM profile_groups ORDER BY id")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("read groups");
        let named = |name: &str| (name.to_string(), name.to_string(), None);
        assert_eq!(groups, [named("empty"), named("ops"), named("web")]);

        let data = |id: &str| {
            connection
                .query_row("SELECT data FROM profiles WHERE id = ?1", [id], |row| {
                    row.get::<_, String>(0)
                })
                .expect("read profile")
        };
        assert_eq!(data("a"), r#"{"id":"a","name":"A","group_id":"ops"}"#);
        assert_eq!(data("b"), r#"{"id":"b","name":"B","group_id":"web"}"#);
        assert_eq!(data("c"), r#"{"id":"c","name":"C"}"#);
        assert_eq!(data("d"), r#"{"id":"d","name":"D"}"#);
    }

    #[test]
    fn transfer_jobs_migration_is_idempotent_and_has_its_columns_and_indexes() {
        let connection = Connection::open_in_memory().expect("open database");
        let migration = MIGRATIONS
            .iter()
            .find(|migration| migration.name == "transfer_jobs")
            .expect("transfer_jobs migration is registered");

        connection
            .execute_batch(migration.sql)
            .expect("first direct application");
        connection
            .execute_batch(migration.sql)
            .expect("second direct application");

        let columns: Vec<String> = connection
            .prepare("PRAGMA table_info(transfer_jobs)")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(1))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("read transfer_jobs columns");
        let expected = [
            "job_id",
            "kind",
            "connection_ref",
            "host_label",
            "local_path",
            "remote_path",
            "payload_json",
            "state",
            "created_at",
            "updated_at",
        ];
        assert_eq!(
            columns,
            expected
                .iter()
                .map(|column| (*column).to_string())
                .collect::<Vec<_>>()
        );

        let indexes: Vec<String> = connection
            .prepare(
                "SELECT name FROM sqlite_master \
                 WHERE type = 'index' AND tbl_name = 'transfer_jobs' ORDER BY name",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("read transfer_jobs indexes");
        assert!(
            indexes
                .iter()
                .any(|name| name == "idx_transfer_jobs_state_updated_at")
        );
        assert!(
            indexes
                .iter()
                .any(|name| name == "idx_transfer_jobs_updated_at")
        );
    }

    #[test]
    fn newer_database_versions_are_rejected() {
        let mut connection = Connection::open_in_memory().expect("open database");
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (\
                    version INTEGER PRIMARY KEY,\
                    name TEXT NOT NULL,\
                    applied_at INTEGER NOT NULL\
                );\
                INSERT INTO schema_migrations VALUES (999, 'future', 0);",
            )
            .expect("seed future migration");

        let error = apply(&mut connection).expect_err("future schema must fail");
        assert!(error.contains("newer than this application supports"));
    }
}
