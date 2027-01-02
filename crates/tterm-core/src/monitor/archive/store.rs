//! SQLite work runs only on the blocking pool. The due index makes
//! maintenance independent of the number of inactive profiles.
use super::recording::{Defaults, Mode, Preferences};
use super::{Bucket, Change, DAY, Metrics, Page, Policy, combine};
use crate::db::{Database, sql_error};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Batch = BTreeMap<(Arc<str>, i64), Metrics>;

fn defaults(db: &Connection) -> Result<Defaults, String> {
    db.query_row(
        "SELECT mode,days,seconds FROM monitor_defaults WHERE id=1",
        [],
        |row| {
            Ok(Defaults {
                mode: Mode::from_db(row.get(0)?),
                days: row.get(1)?,
                seconds: row.get(2)?,
            })
        },
    )
    .map_err(sql_error("Read monitor defaults"))
}

fn policy(db: &Connection, key: &str) -> Result<Policy, String> {
    let defaults = defaults(db)?;
    let (mode, days) = db
        .prepare_cached("SELECT mode,days FROM monitor_preferences WHERE server=?1")
        .and_then(|mut stmt| {
            stmt.query_row([key], |r| {
                Ok((r.get::<_, Option<i64>>(0)?.map(Mode::from_db), r.get(1)?))
            })
        })
        .optional()
        .map_err(sql_error("Read monitor settings"))?
        .unwrap_or_default();
    Ok(Policy {
        defaults,
        mode,
        days,
    })
}

pub(super) fn preferences(conn: &Connection) -> Result<Preferences, String> {
    let defaults = defaults(conn)?;
    let servers = conn
        .prepare("SELECT server,mode,days FROM monitor_preferences")
        .and_then(|mut stmt| {
            stmt.query_map([], |r| {
                let key = Arc::from(r.get::<_, String>(0)?);
                Ok((
                    key,
                    Policy {
                        defaults,
                        mode: r.get::<_, Option<i64>>(1)?.map(Mode::from_db),
                        days: r.get(2)?,
                    },
                ))
            })?
            .collect()
        })
        .map_err(sql_error("Read monitor preferences"))?;
    Ok(Preferences { defaults, servers })
}

pub(super) fn load(db: &Database) -> Result<Preferences, String> {
    db.read(preferences)
}

fn due(stamp: i64, step: i64, days: i64) -> i64 {
    // Move complete groups together, including the last minute of each group.
    let (next, age) = match step {
        60 => (300, 1),
        300 => (1800, 7),
        _ => (1800, 30),
    };
    let expires = stamp + step + days * DAY;
    expires.min(stamp.div_euclid(next) * next + next + age * DAY)
}

fn resolution(stamp: i64, now: i64) -> i64 {
    if stamp < (now - 7 * DAY).div_euclid(1800) * 1800 {
        1800
    } else if stamp < (now - DAY).div_euclid(300) * 300 {
        300
    } else {
        60
    }
}

fn decode(data: &[u8]) -> Result<Metrics, String> {
    serde_json::from_slice(data).map_err(|e| format!("Read monitor history: {e}"))
}

fn upsert(
    db: &Connection,
    key: &str,
    stamp: i64,
    step: i64,
    days: i64,
    metrics: &Metrics,
) -> Result<(), String> {
    let stamp = stamp.div_euclid(step) * step;
    let existing = db
        .prepare_cached(
            "SELECT metrics FROM monitor_history WHERE server=?1 AND stamp=?2 AND step=?3",
        )
        .and_then(|mut stmt| {
            stmt.query_row(params![key, stamp, step], |r| r.get::<_, Vec<u8>>(0))
                .optional()
        })
        .map_err(sql_error("Read monitor bucket"))?;
    let mut values = *metrics;
    if let Some(bytes) = existing {
        match decode(&bytes) {
            Ok(previous) => combine(&mut values, &previous),
            // One unreadable interval must not roll back healthy servers in the batch.
            Err(error) => eprintln!("Replacing unreadable monitor bucket at {stamp}: {error}"),
        }
    }
    let data = serde_json::to_vec(&values).map_err(|e| e.to_string())?;
    db.prepare_cached("INSERT OR REPLACE INTO monitor_history(server,stamp,step,due,metrics) VALUES(?1,?2,?3,?4,?5)")
        .and_then(|mut stmt|stmt.execute(params![key,stamp,step,due(stamp,step,days),data]))
        .map_err(sql_error("Save monitor history"))?;
    Ok(())
}

pub(super) fn has_due(db: &Database, now: i64) -> Result<bool, String> {
    db.read(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM monitor_history WHERE due<=?1)",
            [now],
            |r| r.get(0),
        )
        .map_err(sql_error("Check history maintenance"))
    })
}

pub(super) fn flush(db: &Database, batch: &Batch, now: i64) -> Result<(), String> {
    if batch.is_empty() {
        return Ok(());
    }
    db.write(|tx| {
        let mut previous = None;
        let mut p = Policy::default();
        for ((key, stamp), metrics) in batch {
            if previous != Some(key) {
                p = policy(tx, key)?;
                previous = Some(key);
            }
            if p.effective_mode() != Mode::Live && stamp + 60 > now - p.retention() * DAY {
                upsert(
                    tx,
                    key,
                    *stamp,
                    resolution(*stamp, now),
                    p.retention(),
                    metrics,
                )?;
            }
        }
        Ok(())
    })
}

/// Limit lock hold time on the shared connection after a long shutdown.
pub(super) fn maintain(db: &Database, now: i64) -> Result<bool, String> {
    const LIMIT: usize = 64;
    db.write(|tx| {
        let rows = tx
            .prepare_cached(
                "SELECT h.server,h.stamp,h.step,h.metrics,coalesce(p.days,(SELECT days FROM monitor_defaults WHERE id=1))
            FROM monitor_history h LEFT JOIN monitor_preferences p ON p.server=h.server
            WHERE h.due<=?1 ORDER BY h.due LIMIT ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![now, LIMIT as i64], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()
            })
            .map_err(sql_error("Find expired monitor history"))?;
        let more = rows.len() == LIMIT;
        let mut groups = BTreeMap::new();
        for (key, stamp, step, data, days) in rows {
            let expires=stamp+step+days*DAY;
            let metrics=if expires>now {
                match decode(&data) {
                    Ok(metrics)=>Some(metrics),
                    Err(_) => {
                        // Keep damaged rows visible as gaps until normal expiry,
                        // without retrying them ahead of every other server.
                        tx.execute("UPDATE monitor_history SET due=?4 WHERE server=?1 AND stamp=?2 AND step=?3",
                            params![&key,stamp,step,expires]).map_err(sql_error("Defer unreadable interval"))?;
                        continue;
                    }
                }
            } else {None};
            tx.prepare_cached(
                "DELETE FROM monitor_history WHERE server=?1 AND stamp=?2 AND step=?3",
            )
            .and_then(|mut stmt| stmt.execute(params![&key, stamp, step]))
            .map_err(sql_error("Expire monitor history"))?;
            if let Some(metrics)=metrics {
                let next = resolution(stamp, now);
                let group = groups
                    .entry((key, stamp.div_euclid(next) * next, next, days))
                    .or_default();
                combine(group,&metrics);
            }
        }
        for ((key, stamp, step, days), metrics) in groups {
            upsert(tx, &key, stamp, step, days, &metrics)?;
        }
        Ok(more)
    })
}

/// A change of lifetime only affects servers inheriting that setting, or
/// the single server being edited. Expired readings must never reappear.
fn retime(tx: &Connection, key: Option<&str>, old: i64, days: i64, now: i64) -> Result<(), String> {
    if old == days {
        return Ok(());
    }
    let scope = "((?1 IS NOT NULL AND server=?1) OR (?1 IS NULL AND server NOT IN
        (SELECT server FROM monitor_preferences WHERE days IS NOT NULL)))";
    tx.execute(
        &format!("DELETE FROM monitor_history WHERE {scope} AND stamp+step<=?2"),
        params![key, now - old.min(days) * DAY],
    )
    .map_err(sql_error("Trim monitor history"))?;
    tx.execute(
        &format!(
            "UPDATE monitor_history SET due=min(stamp+step+?2,CASE step
        WHEN 60 THEN (stamp/300+1)*300+86400
        WHEN 300 THEN (stamp/1800+1)*1800+604800
        ELSE stamp+step+?2 END) WHERE {scope}"
        ),
        params![key, days * DAY],
    )
    .map_err(sql_error("Change monitor retention"))?;
    Ok(())
}

pub(super) fn set_defaults(db: &Database, next: Defaults, now: i64) -> Result<Preferences, String> {
    next.validate()?;
    db.write(|tx| {
        retime(tx, None, defaults(tx)?.days, next.days, now)?;
        tx.execute(
            "UPDATE monitor_defaults SET mode=?1,days=?2,seconds=?3 WHERE id=1",
            params![next.mode as i64, next.days, next.seconds],
        )
        .map_err(sql_error("Save monitor defaults"))?;
        preferences(tx)
    })
}

pub(super) fn change(
    db: &Database,
    key: &str,
    change: Change,
    now: i64,
) -> Result<Preferences, String> {
    db.write(|tx| {
        let mut p = policy(tx, key)?;
        match change {
            Change::Read => return preferences(tx),
            Change::Clear => {
                tx.execute("DELETE FROM monitor_history WHERE server=?1", [key])
                    .map_err(sql_error("Clear monitor history"))?;
                return preferences(tx);
            }
            Change::Mode(mode) => p.mode = mode,
            Change::Retain(days) => {
                if days.is_some_and(|n| !matches!(n, 1 | 7 | 30)) {
                    return Err("Choose 1, 7 or 30 days".into());
                }
                retime(
                    tx,
                    Some(key),
                    p.retention(),
                    days.unwrap_or(p.defaults.days),
                    now,
                )?;
                p.days = days;
            }
        }
        if p.mode.is_none() && p.days.is_none() {
            tx.execute("DELETE FROM monitor_preferences WHERE server=?1", [key])
                .map_err(sql_error("Restore monitor defaults"))?;
        } else {
            tx.execute(
                "INSERT OR REPLACE INTO monitor_preferences(server,mode,days) VALUES(?1,?2,?3)",
                params![key, p.mode.map(|mode| mode as i64), p.days],
            )
            .map_err(sql_error("Save monitor preferences"))?;
        }
        preferences(tx)
    })
}

pub(super) fn page(
    db: &Database,
    key: &str,
    start: i64,
    end: i64,
    now: i64,
    pending: &Batch,
) -> Result<Page, String> {
    let (policy, raw) = db.read(|conn| {
        let policy = policy(conn, key)?;
        let from = start.max(now - policy.retention() * DAY);
        let rows = conn
            .prepare_cached(
                "SELECT stamp,step,metrics FROM monitor_history
            WHERE server=?1 AND stamp>=?2 AND stamp<?3 AND stamp+step>?4 ORDER BY stamp",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![key, from - 1800, end, from], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()
            })
            .map_err(sql_error("Load monitor history"))?;
        Ok((policy, rows))
    })?;
    // Decode outside the shared database mutex. Rollups in progress and the
    // uncommitted current minute must appear exactly once in the result.
    let mut grouped = BTreeMap::new();
    let mut append = |stamp: i64, step: i64, metrics: &Metrics| {
        let step = step.max(resolution(stamp, now));
        combine(
            grouped
                .entry((stamp.div_euclid(step) * step, step))
                .or_default(),
            metrics,
        );
    };
    let mut warning = None;
    for (stamp, step, data) in raw {
        match decode(&data) {
            Ok(metrics) => append(stamp, step, &metrics),
            Err(error) => warning = Some(error),
        }
    }
    if policy.effective_mode() != Mode::Live {
        for ((id, stamp), metrics) in pending {
            if id.as_ref() == key
                && *stamp < end
                && stamp + 60 > start.max(now - policy.retention() * DAY)
            {
                append(*stamp, 60, metrics);
            }
        }
    }
    let mut totals = Metrics::default();
    let rows = grouped
        .into_iter()
        .map(|((stamp, step), metrics)| {
            combine(&mut totals, &metrics);
            Bucket {
                stamp,
                step,
                metrics,
            }
        })
        .collect();
    Ok(Page {
        start,
        end,
        rows,
        totals,
        warning,
        policy,
    })
}
