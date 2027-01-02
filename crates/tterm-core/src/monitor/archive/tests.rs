use super::recording::Defaults;
use super::worker::Recorder;

fn recording_db() -> Database {
    let db = Database::open_in_memory().unwrap();
    enable_recording(&db);
    db
}

fn enable_recording(db: &Database) {
    store::set_defaults(
        db,
        Defaults {
            mode: Mode::Foreground,
            days: 30,
            seconds: 30,
        },
        0,
    )
    .unwrap();
}
use super::*;
use crate::db::Database;

fn batch(stamp: i64, values: &[f64]) -> store::Batch {
    let mut batch = store::Batch::new();
    for &value in values {
        Sample {
            cpu: Some(value),
            ..Default::default()
        }
        .add(batch.entry(("one".into(), stamp)).or_default());
    }
    batch
}

fn load(db: &Database, now: i64) -> Page {
    store::page(db, "one", now - 30 * DAY, now + 1, now, &Default::default()).unwrap()
}

#[test]
fn tier_changes_keep_weighted_extremes_and_preserve_missing_metrics() {
    let db = recording_db();
    let t = 100 * DAY;
    for (at, values) in [
        (t, vec![5., 10.]),
        (t, vec![25.]),
        (t + 60, vec![100.]),
        (t + 300, vec![0.]),
    ] {
        store::flush(&db, &batch(at, &values), t + 301).unwrap();
    }
    let raw = load(&db, t + 301);
    assert_eq!(raw.rows.len(), 3);
    assert_eq!(raw.rows[0].metrics[0].count, 3);
    for (age, step, n) in [(DAY, 300, 2), (7 * DAY, 1800, 1), (30 * DAY, 1800, 0)] {
        let now = t + age + 1800;
        assert!(!store::maintain(&db, now).unwrap());
        let page = load(&db, now);
        assert_eq!(page.rows.len(), n);
        if n > 0 {
            assert_eq!(page.rows[0].step, step);
            let cpu = page.totals[0];
            assert_eq!((cpu.low, cpu.high, cpu.average()), (0., 100., Some(28.)));
            assert_eq!(page.totals[1].average(), None);
        }
    }
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row("SELECT count(*) FROM monitor_history", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn short_retention_expires_inactive_servers_and_cannot_resurrect_data() {
    let db = recording_db();
    let t = 100 * DAY;
    store::flush(&db, &batch(t, &[1.]), t).unwrap();
    store::change(&db, "one", Change::Retain(Some(1)), t).unwrap();
    assert!(store::change(&db, "one", Change::Retain(Some(0)), t).is_err());
    store::change(&db, "one", Change::Retain(Some(30)), t + DAY + 60).unwrap();
    assert!(load(&db, t + DAY + 60).rows.is_empty());
    assert_eq!(load(&db, t + DAY + 60).policy.retention(), 30);
}

#[test]
fn custom_window_and_csv_preserve_real_zeroes_and_blank_unobserved_fields() {
    let db = recording_db();
    let t = 100 * DAY;
    store::flush(&db, &batch(t, &[1.]), t).unwrap();
    let pending = batch(t + 60, &[0., 2.]);
    let page = store::page(&db, "one", t + 60, t + 120, t + 90, &pending).unwrap();
    assert_eq!(page.rows.len(), 1);
    let mut buf = Vec::new();
    page.csv(&mut buf).unwrap();
    let csv = String::from_utf8(buf).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("Z,60,1,0,2,2,,,,0"));
    assert!(csv.lines().all(|l| l.split(',').count() == 34));
}

#[tokio::test]
async fn queue_orders_cross_tab_clear_disable_flush_and_reopen() {
    let db: &'static Database = Box::leak(Box::new(recording_db()));
    let runtime = tokio::runtime::Handle::current();
    let r = Recorder::start(&runtime, db);
    let a: Arc<str> = "a".into();
    let b: Arc<str> = "b".into();
    let now = chrono::Utc::now().timestamp();
    let s = Sample {
        stamp: now,
        memory: Some(44.),
        ..Default::default()
    };
    let query = |r: Recorder, id: Arc<str>, change| async move {
        r.query(id, now - 3600, now + 1, change).await.unwrap()
    };
    assert!(r.record(&a, s));
    assert!(r.record(&b, s));
    assert_eq!(
        query(r.clone(), a.clone(), Change::Read).await.totals[1].count,
        1
    );
    assert!(
        query(r.clone(), a.clone(), Change::Clear)
            .await
            .rows
            .is_empty()
    );
    query(r.clone(), a.clone(), Change::Mode(Some(Mode::Live))).await;
    assert!(r.record(&a, s));
    assert!(r.record(&b, s));
    r.flush().await.unwrap();
    drop(r);
    let r = Recorder::start(&runtime, db);
    let paused = query(r.clone(), a.clone(), Change::Read).await;
    assert_eq!(paused.policy.effective_mode(), Mode::Live);
    assert!(paused.rows.is_empty());
    assert_eq!(query(r.clone(), b, Change::Read).await.totals[1].count, 2);
    assert!(r.record(&a, s));
    assert!(
        query(r.clone(), a.clone(), Change::Mode(Some(Mode::Foreground)))
            .await
            .rows
            .is_empty()
    );
    assert!(r.record(&a, s));
    assert_eq!(query(r, a, Change::Read).await.totals[1].count, 1);
}

#[test]
fn reopening_an_on_disk_database_keeps_settings_and_does_not_mix_servers() {
    let temp = tempfile::tempdir().unwrap();
    let t = 100 * DAY;
    {
        let db = Database::open_in_config_dir(temp.path()).unwrap();
        enable_recording(&db);
        store::flush(&db, &batch(t, &[8., 98.]), t).unwrap();
        store::change(&db, "one", Change::Retain(Some(7)), t).unwrap();
        store::change(&db, "one", Change::Mode(Some(Mode::Live)), t).unwrap();
    }
    let db = Database::open_in_config_dir(temp.path()).unwrap();
    let page = load(&db, t + 120);
    assert_eq!(
        page.policy,
        Policy {
            mode: Some(Mode::Live),
            days: Some(7),
            defaults: Defaults {
                mode: Mode::Foreground,
                days: 30,
                seconds: 30
            }
        }
    );
    assert_eq!(page.totals[0].average(), Some(53.));
    assert!(
        store::page(&db, "two", t, t + 120, t + 120, &Default::default())
            .unwrap()
            .rows
            .is_empty()
    );
    let path = temp.path().join("metrics.csv");
    page.export(&path).unwrap();
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains(",53,8,98,2,")
    );
}

#[test]
fn a_busy_database_cannot_hold_up_sampling_or_grow_the_queue() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let db: &'static Database = Box::leak(Box::new(recording_db()));
    let r = Recorder::start(runtime.handle(), db);
    let id: Arc<str> = "one".into();
    let now = chrono::Utc::now().timestamp();
    let sample = Sample {
        stamp: now,
        cpu: Some(1.),
        ..Default::default()
    };
    {
        // Prevent both database access and worker progress until all producers return.
        let _guard = db.lock().unwrap();
        let accepted = (0..10_000).filter(|_| r.record(&id, sample)).count();
        assert_eq!(accepted, 1024);
    }
    runtime.block_on(r.flush()).unwrap();
    assert_eq!(load(db, now).totals[0].count, 1024);
}

#[test]
fn identity_excludes_credentials_and_changes_with_the_destination() {
    let mut c = TabConnection::default();
    assert!(identity(&c).is_none());
    c.set_host(Some("db.example".into()));
    c.set_username(Some("db".into()));
    let id = identity(&c).unwrap();
    c.set_password(Some("ignore-me".into()));
    c.set_port(Some(22));
    assert_eq!(identity(&c).unwrap(), id);
    c.set_port(Some(2222));
    assert_ne!(identity(&c).unwrap(), id);
}

#[test]
fn history_reader_works_while_the_application_connection_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_in_config_dir(dir.path()).unwrap();
    enable_recording(&db);
    let reader = db.open_reader().unwrap().unwrap();
    let now = 100 * DAY;
    store::flush(&db, &batch(now, &[3.]), now).unwrap();
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM monitor_history", []).unwrap();
    assert_eq!(load(&reader, now).totals[0].average(), Some(3.));
    assert!(
        reader
            .lock()
            .unwrap()
            .execute("DELETE FROM monitor_history", [])
            .is_err()
    );
    tx.commit().unwrap();
    assert!(load(&reader, now).rows.is_empty());
}

#[test]
fn damaged_rows_do_not_block_healthy_servers_or_expiration() {
    let db = recording_db();
    let stamp = 100 * DAY;
    store::flush(&db, &batch(stamp, &[1.]), stamp).unwrap();
    db.lock()
        .unwrap()
        .execute("UPDATE monitor_history SET metrics=X'00'", [])
        .unwrap();
    let mut other = store::Batch::new();
    Sample {
        memory: Some(17.),
        ..Default::default()
    }
    .add(other.entry(("two".into(), stamp)).or_default());
    store::flush(&db, &other, stamp).unwrap();
    let now = stamp + DAY + 300;
    store::maintain(&db, now).unwrap();
    assert!(!store::has_due(&db, now).unwrap());
    assert!(load(&db, now).warning.is_some());
    let healthy = store::page(&db, "two", stamp, now, now, &Default::default()).unwrap();
    assert_eq!(healthy.totals[1].average(), Some(17.));
    assert_eq!(healthy.rows[0].step, 300);
    assert!(healthy.warning.is_none());
    store::maintain(&db, stamp + 31 * DAY).unwrap();
    assert!(!store::has_due(&db, stamp + 31 * DAY).unwrap());
}

#[tokio::test(start_paused = true)]
async fn changing_one_server_does_not_commit_or_discard_other_sessions() {
    let db: &'static Database = Box::leak(Box::new(recording_db()));
    let r = Recorder::start(&tokio::runtime::Handle::current(), db);
    let now = chrono::Utc::now().timestamp();
    let ids: Vec<Arc<str>> = (0..130).map(|i| format!("server-{i}").into()).collect();
    for id in &ids {
        assert!(r.record(
            id,
            Sample {
                stamp: now,
                cpu: Some(17.),
                ..Default::default()
            }
        ));
    }
    r.query(
        ids[0].clone(),
        now - 300,
        now + 1,
        Change::Mode(Some(Mode::Live)),
    )
    .await
    .unwrap();
    let count = || {
        db.lock()
            .unwrap()
            .query_row("SELECT count(*) FROM monitor_history", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(count(), 1);
    let page = r
        .query(ids[1].clone(), now - 300, now + 1, Change::Read)
        .await
        .unwrap();
    assert_eq!(page.totals[0].count, 1);
    r.flush().await.unwrap();
    assert_eq!(count(), 130);
    let page = r
        .query(ids[1].clone(), now - 300, now + 1, Change::Read)
        .await
        .unwrap();
    assert_eq!(page.totals[0].count, 1);
}

#[tokio::test]
async fn live_by_default_overrides_and_late_background_samples_follow_committed_policy() {
    let db: &'static Database = Box::leak(Box::new(Database::open_in_memory().unwrap()));
    let r = Recorder::start(&tokio::runtime::Handle::current(), db);
    let now = chrono::Utc::now().timestamp();
    let key: Arc<str> = "host".into();
    let sample = Sample {
        stamp: now,
        cpu: Some(7.),
        ..Default::default()
    };
    let query = |change| r.query(key.clone(), now - 120, now + 1, change);
    assert!(r.record(&key, sample));
    r.flush().await.unwrap();
    let page = query(Change::Read).await.unwrap();
    assert_eq!(page.policy, Policy::default());
    assert!(page.rows.is_empty());
    let mut defaults = Defaults {
        mode: Mode::Foreground,
        ..Default::default()
    };
    r.set_defaults(defaults).await.unwrap();
    assert!(r.record_background(&key, sample));
    assert!(r.record(&key, sample));
    assert_eq!(query(Change::Read).await.unwrap().totals[0].count, 1);
    query(Change::Mode(Some(Mode::Continuous))).await.unwrap();
    defaults.mode = Mode::Live;
    r.set_defaults(defaults).await.unwrap();
    assert!(r.record_background(&key, sample));
    assert_eq!(query(Change::Read).await.unwrap().totals[0].count, 2);
    query(Change::Mode(None)).await.unwrap();
    assert!(r.record(&key, sample));
    r.flush().await.unwrap();
    assert_eq!(query(Change::Read).await.unwrap().totals[0].count, 2);
    assert_eq!(
        r.subscribe().borrow().as_ref().unwrap().policy(&key),
        Policy::default()
    );
    assert!(
        r.set_defaults(Defaults {
            seconds: 1,
            ..defaults
        })
        .await
        .is_err()
    );
}

#[test]
fn inherited_retention_only_trims_servers_without_a_saved_lifetime() {
    let db = recording_db();
    let now = 100 * DAY;
    store::flush(&db, &batch(now, &[5.]), now).unwrap();
    store::change(&db, "one", Change::Retain(Some(30)), now).unwrap();
    store::set_defaults(&db, Defaults::default(), now + 8 * DAY).unwrap();
    assert_eq!(load(&db, now + 8 * DAY).totals[0].count, 1);
    store::change(&db, "one", Change::Retain(None), now + 8 * DAY).unwrap();
    assert!(load(&db, now + 8 * DAY).rows.is_empty());
}

#[tokio::test]
async fn monitor_recording_external_changes_reach_running_recorder() {
    let db: &'static Database = Box::leak(Box::new(Database::open_in_memory().unwrap()));
    let recorder = Recorder::start(&tokio::runtime::Handle::current(), db);
    let mut prefs = recorder.subscribe();
    let id = "a".repeat(64);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        prefs.wait_for(|p| p.is_some()).await.unwrap();
        let mut imported = transfer::Settings::default();
        imported.defaults.mode = Mode::Continuous;
        imported.servers.insert(
            id.clone(),
            transfer::Overrides {
                mode: Some(Mode::Live),
                days: None,
            },
        );
        db.write(|tx| imported.apply(tx, false)).unwrap();
        db.monitor_settings_changed();
        prefs
            .wait_for(|p| {
                p.as_ref().is_some_and(|p| {
                    p.defaults == imported.defaults && p.policy(&id).effective_mode() == Mode::Live
                })
            })
            .await
            .unwrap();
    })
    .await
    .unwrap();
}
