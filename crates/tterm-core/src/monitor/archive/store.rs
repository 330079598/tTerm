//! SQLite work runs only on the blocking pool. The due index makes
//! maintenance independent of the number of inactive profiles.
use super::{Bucket, Change, DAY, Metrics, Page, Policy, combine};
use crate::db::{Database, sql_error};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Batch = BTreeMap<(Arc<str>, i64), Metrics>;

fn policy(db: &Connection, key: &str) -> Result<Policy, String> {
    db.prepare_cached("SELECT enabled,days FROM monitor_preferences WHERE server=?1")
        .and_then(|mut stmt| {
            stmt.query_row([key], |r| {
                Ok(Policy {
                    enabled: r.get(0)?,
                    days: r.get(1)?,
                })
            })
        })
        .optional()
        .map(Option::unwrap_or_default)
        .map_err(sql_error("Read monitor settings"))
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

pub(super) fn disabled(db: &Database) -> Result<std::collections::HashSet<Arc<str>>, String> {
    db.read(|conn| {
        conn.prepare("SELECT server FROM monitor_preferences WHERE enabled=0")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| r.get::<_, String>(0).map(Arc::from))?
                    .collect()
            })
            .map_err(sql_error("Read disabled monitors"))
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
            if p.enabled && stamp + 60 > now - p.days * DAY {
                upsert(tx, key, *stamp, resolution(*stamp, now), p.days, metrics)?;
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
                "SELECT h.server,h.stamp,h.step,h.metrics,coalesce(p.days,30)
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

pub(super) fn change(db: &Database, key: &str, change: Change, now: i64) -> Result<(), String> {
    db.write(|tx| {
        let mut p = policy(tx, key)?;
        match change {
            Change::Read => return Ok(()),
            Change::Clear => {
                tx.execute("DELETE FROM monitor_history WHERE server=?1", [key])
                    .map_err(sql_error("Clear monitor history"))?;
                return Ok(());
            }
            Change::Enable(enabled) => p.enabled = enabled,
            Change::Retain(days) => {
                if !matches!(days, 1 | 7 | 30) {
                    return Err("Choose 1, 7 or 30 days".into());
                }
                // Expire old rows before extending retention so they cannot reappear.
                tx.execute(
                    "DELETE FROM monitor_history WHERE server=?1 AND stamp+step<=?2",
                    params![key, now - p.days.min(days) * DAY],
                )
                .map_err(sql_error("Trim monitor history"))?;
                p.days = days;
                tx.execute(
                    "UPDATE monitor_history SET due=min(stamp+step+?2,CASE step
                    WHEN 60 THEN (stamp/300+1)*300+86400
                    WHEN 300 THEN (stamp/1800+1)*1800+604800
                    ELSE stamp+step+?2 END) WHERE server=?1",
                    params![key, days * DAY],
                )
                .map_err(sql_error("Change monitor retention"))?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO monitor_preferences(server,enabled,days) VALUES(?1,?2,?3)",
            params![key, p.enabled, p.days],
        )
        .map_err(sql_error("Save monitor preferences"))?;
        Ok(())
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
        let from = start.max(now - policy.days * DAY);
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
    if policy.enabled {
        for ((id, stamp), metrics) in pending {
            if id.as_ref() == key && *stamp < end && stamp + 60 > start.max(now - policy.days * DAY)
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
