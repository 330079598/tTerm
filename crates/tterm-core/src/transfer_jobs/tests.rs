use super::repository::TransferJobsRepository;
use super::{
    FINISHED_STATES, STATE_CANCELLED, STATE_COMPLETED, STATE_FAILED, STATE_PAUSED, STATE_PENDING,
    STATE_RUNNING, STATE_TRANSFERRING, TransferJob, delete, get, load, load_unfinished, update,
    upsert,
};
use crate::db::Database;
use rusqlite::Transaction;
use serde_json::json;

fn job(id: &str, state: &str, created_at: i64) -> TransferJob {
    TransferJob {
        job_id: id.to_string(),
        kind: "upload".to_string(),
        connection_ref: "profile:p1".to_string(),
        host_label: "prod.example.com".to_string(),
        local_path: format!("/tmp/{id}.bin"),
        remote_path: format!("/srv/{id}.bin"),
        payload_json: r#"{"chunk_size":4194304}"#.to_string(),
        state: state.to_string(),
        created_at,
        updated_at: created_at,
    }
}

fn in_memory() -> Database {
    Database::open_in_memory().expect("open in-memory database")
}

#[test]
fn migration_is_idempotent_through_repository_database() {
    let database = in_memory();
    // Opening a second in-memory database reruns every migration, and this
    // test also proves the new table is available without manual setup.
    let second = in_memory();
    for database in [&database, &second] {
        let count: i64 = database
            .read(|connection| {
                connection
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master \
                         WHERE type = 'table' AND name = 'transfer_jobs'",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|error| error.to_string())
            })
            .expect("read transfer_jobs table");
        assert_eq!(count, 1);
    }
}

#[test]
fn upsert_load_update_delete_round_trip() {
    let database = in_memory();
    let first = job("job-a", STATE_PENDING, 100);
    let second = job("job-b", STATE_PAUSED, 200);

    database
        .write(|connection| {
            upsert(connection, &second)?;
            upsert(connection, &first)?;
            assert_eq!(load(connection)?, vec![first.clone(), second.clone()]);
            assert_eq!(get(connection, "job-a")?, Some(first.clone()));
            assert_eq!(get(connection, "missing")?, None);

            let mut changed = first.clone();
            changed.host_label = "new.example.com".to_string();
            changed.local_path = "/tmp/new.bin".to_string();
            changed.remote_path = "/srv/new.bin".to_string();
            changed.payload_json = r#"{"offset":1024}"#.to_string();
            changed.state = STATE_RUNNING.to_string();
            changed.created_at = 999;
            changed.updated_at = 300;
            update(connection, &changed)?;

            let loaded = get(connection, "job-a")?.expect("updated job exists");
            assert_eq!(loaded.host_label, "new.example.com");
            assert_eq!(loaded.local_path, "/tmp/new.bin");
            assert_eq!(loaded.remote_path, "/srv/new.bin");
            assert_eq!(loaded.payload_json, r#"{"offset":1024}"#);
            assert_eq!(loaded.state, STATE_RUNNING);
            // The original creation time is immutable on update.
            assert_eq!(loaded.created_at, 100);
            assert_eq!(loaded.updated_at, 300);

            let mut missing = changed.clone();
            missing.job_id = "missing".to_string();
            let error = update(connection, &missing).expect_err("missing update fails");
            assert!(error.contains("was not found"), "{error}");

            delete(connection, "job-a")?;
            assert_eq!(get(connection, "job-a")?, None);
            delete(connection, "job-a")?;
            assert_eq!(load(connection)?, vec![second]);
            Ok(())
        })
        .expect("run repository round trip");
}

#[test]
fn upsert_preserves_created_at_and_replaces_mutable_fields() {
    let database = in_memory();
    let original = job("job-a", STATE_PENDING, 123);
    let mut replacement = original.clone();
    replacement.kind = "download".to_string();
    replacement.connection_ref = "profile:p2".to_string();
    replacement.host_label = "other.example.com".to_string();
    replacement.local_path = "/tmp/down.bin".to_string();
    replacement.remote_path = "/srv/down.bin".to_string();
    replacement.payload_json = r#"{"offset":2048}"#.to_string();
    replacement.state = STATE_PAUSED.to_string();
    replacement.created_at = 456;
    replacement.updated_at = 789;

    database
        .write(|connection| {
            upsert(connection, &original)?;
            upsert(connection, &replacement)?;
            let stored = get(connection, "job-a")?.expect("job exists");
            assert_eq!(stored.job_id, "job-a");
            assert_eq!(stored.kind, "download");
            assert_eq!(stored.connection_ref, "profile:p2");
            assert_eq!(stored.host_label, "other.example.com");
            assert_eq!(stored.local_path, "/tmp/down.bin");
            assert_eq!(stored.remote_path, "/srv/down.bin");
            assert_eq!(stored.payload_json, r#"{"offset":2048}"#);
            assert_eq!(stored.state, STATE_PAUSED);
            assert_eq!(stored.created_at, 123);
            assert_eq!(stored.updated_at, 789);
            Ok(())
        })
        .expect("run upsert");
}

#[test]
fn load_unfinished_returns_only_non_terminal_states() {
    let database = in_memory();
    let unfinished = [
        job("pending", STATE_PENDING, 1),
        job("running", STATE_RUNNING, 2),
        job("transferring", STATE_TRANSFERRING, 3),
        job("paused", STATE_PAUSED, 4),
        job("custom-waiting", "retrying", 5),
    ];
    let finished = [
        job("completed", STATE_COMPLETED, 6),
        job("failed", STATE_FAILED, 7),
        job("cancelled", STATE_CANCELLED, 8),
        job("done", "done", 9),
        job("canceled", "canceled", 10),
    ];

    database
        .write(|connection| {
            for item in unfinished.iter().chain(finished.iter()) {
                upsert(connection, item)?;
            }
            assert_eq!(load(connection)?.len(), unfinished.len() + finished.len());
            assert_eq!(load_unfinished(connection)?, unfinished);
            assert!(unfinished.iter().all(TransferJob::is_unfinished));
            assert!(finished.iter().all(|item| !item.is_unfinished()));
            assert!(FINISHED_STATES.contains(&STATE_COMPLETED));
            assert!(FINISHED_STATES.contains(&STATE_FAILED));
            assert!(FINISHED_STATES.contains(&STATE_CANCELLED));
            Ok(())
        })
        .expect("run unfinished query");
}

#[test]
fn rejects_secret_payloads_and_invalid_jobs_before_writing() {
    let database = in_memory();
    database
        .write(|connection| {
            let mut secret_job = job("secret", STATE_PENDING, 1);
            secret_job.payload_json = json!({"password": "hunter2"}).to_string();
            let error = upsert(connection, &secret_job).expect_err("password must be rejected");
            assert!(error.contains("must not contain"), "{error}");

            let mut nested = job("nested", STATE_PENDING, 2);
            nested.payload_json =
                json!({"resume": {"private_key": "-----BEGIN OPENSSH PRIVATE KEY-----"}})
                    .to_string();
            let error = upsert(connection, &nested).expect_err("private key must be rejected");
            assert!(error.contains("must not contain"), "{error}");

            let mut array_secret = job("array", STATE_PENDING, 3);
            array_secret.payload_json = json!({"headers": [{"api_token": "x"}]}).to_string();
            let error = upsert(connection, &array_secret).expect_err("token must be rejected");
            assert!(error.contains("must not contain"), "{error}");

            let mut pem_value = job("pem", STATE_PENDING, 4);
            pem_value.payload_json = json!({"note": "-----BEGIN RSA PRIVATE KEY-----"}).to_string();
            upsert(connection, &pem_value).expect_err("PEM private key must be rejected");

            let mut invalid_json = job("json", STATE_PENDING, 5);
            invalid_json.payload_json = "not json".to_string();
            upsert(connection, &invalid_json).expect_err("invalid JSON must be rejected");

            let mut blank_id = job("blank-id", STATE_PENDING, 6);
            blank_id.job_id = " ".to_string();
            upsert(connection, &blank_id).expect_err("blank id must be rejected");

            let mut blank_kind = job("kind", STATE_PENDING, 7);
            blank_kind.kind = " ".to_string();
            upsert(connection, &blank_kind).expect_err("blank kind must be rejected");

            let mut blank_state = job("state", STATE_PENDING, 8);
            blank_state.state = " ".to_string();
            upsert(connection, &blank_state).expect_err("blank state must be rejected");

            let mut safe = job("safe", STATE_PENDING, 9);
            safe.set_payload(&json!({
                "chunk_size": 4194304,
                "resume": {"offset": 1024, "bitmap": [1, 0, 1]}
            }))?;
            safe.touch(1000);
            upsert(connection, &safe)?;
            let stored = get(connection, "safe")?.expect("safe job stored");
            assert_eq!(
                stored.payload()?,
                json!({
                    "chunk_size": 4194304,
                    "resume": {"offset": 1024, "bitmap": [1, 0, 1]}
                })
            );
            assert_eq!(load(connection)?, vec![safe]);
            Ok(())
        })
        .expect("run validation test");
}

#[test]
fn repository_struct_reads_and_writes_and_jobs_survive_reopening() {
    let directory = tempfile::tempdir().expect("create temp directory");
    let path = directory.path().join("transfer-jobs.db");
    let saved = job("persisted", STATE_PAUSED, 42);

    {
        let database = Database::open(&path).expect("open temp database");
        let repository = TransferJobsRepository::new(&database);
        repository.upsert(&saved).expect("upsert job");
        assert_eq!(
            repository.get("persisted").expect("get job"),
            Some(saved.clone())
        );
        assert_eq!(
            repository.load_unfinished().expect("load unfinished"),
            vec![saved.clone()]
        );
    }

    {
        let database = Database::open(&path).expect("reopen temp database");
        let repository = TransferJobsRepository::new(&database);
        assert_eq!(repository.load().expect("load jobs"), vec![saved.clone()]);
        repository.delete("persisted").expect("delete job");
        assert!(repository.load().expect("load empty").is_empty());
    }
}

#[test]
fn connection_helpers_and_new_job_defaults_work() {
    let database = in_memory();
    database
        .write(|connection: &Transaction<'_>| {
            let mut fresh = TransferJob::new(
                "fresh",
                "download",
                "profile:p1",
                "host",
                "/local",
                "/remote",
            );
            assert_eq!(fresh.state, STATE_PENDING);
            assert_eq!(fresh.payload_json, "{}");
            assert_eq!(fresh.payload()?, json!({}));
            assert!(fresh.created_at > 0);
            assert!(fresh.updated_at >= fresh.created_at);
            fresh.touch(123);
            upsert(connection, &fresh)?;
            assert_eq!(get(connection, "fresh")?, Some(fresh));
            Ok(())
        })
        .expect("run helper test");
}
