//! The portable format deliberately has no history, pending samples or SSH fields.
use super::recording::{Defaults, Mode};
use super::store;
use crate::db::sql_error;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Keep hostnames and login names out of settings-only exports.
pub(super) fn server_id(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Re-key both sides of the local join in one migration. Existing readings
/// keep their original timestamps, buckets and expiration schedule.
pub(crate) fn migrate_ids(db: &Connection) -> Result<(), String> {
    let keys = db
        .prepare("SELECT server FROM monitor_preferences UNION SELECT server FROM monitor_history")
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(sql_error("Read legacy monitor keys"))?;
    for key in keys {
        let id = server_id(&key);
        db.execute(
            "UPDATE monitor_preferences SET server=?1 WHERE server=?2",
            params![id, key],
        )
        .map_err(sql_error("Migrate monitor preferences"))?;
        db.execute(
            "UPDATE monitor_history SET server=?1 WHERE server=?2",
            params![id, key],
        )
        .map_err(sql_error("Migrate local monitor identity"))?;
    }
    Ok(())
}

/// Omitted values inherit the defaults, even after another device edits them.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Overrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub defaults: Defaults,
    pub servers: BTreeMap<String, Overrides>,
}

impl Defaults {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !matches!(self.days, 1 | 7 | 30) || !matches!(self.seconds, 15 | 30 | 60 | 120) {
            return Err("Choose a listed retention and background interval".into());
        }
        Ok(())
    }
}

impl Overrides {
    pub(crate) fn validate(self, id: &str) -> Result<(), String> {
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("Invalid server identifier in monitor settings".into());
        }
        if self.days.is_some_and(|d| !matches!(d, 1 | 7 | 30))
            || (self.days.is_none() && self.mode.is_none())
        {
            return Err("Invalid server monitor override".into());
        }
        Ok(())
    }
}

impl Settings {
    pub(crate) fn read(db: &Connection) -> Result<Self, String> {
        let prefs = store::preferences(db)?;
        let servers = prefs
            .servers
            .into_iter()
            .map(|(id, p)| {
                (
                    id.to_string(),
                    Overrides {
                        mode: p.mode,
                        days: p.days,
                    },
                )
            })
            .collect();
        let data = Self {
            defaults: prefs.defaults,
            servers,
        };
        data.validate()?;
        Ok(data)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.defaults.validate()?;
        for (id, entry) in &self.servers {
            entry.validate(id)?;
        }
        Ok(())
    }

    /// The caller owns the transaction. Merge keeps unrelated local overrides,
    /// while replacement also restores deletions and a return to inheritance.
    pub(crate) fn apply(&self, db: &Connection, merge: bool) -> Result<(), String> {
        self.validate()?;
        let before = Self::read(db)?;
        if &before == self {
            return Ok(());
        }
        let defaults = self.defaults;
        db.execute(
            "UPDATE monitor_defaults SET mode=?1,days=?2,seconds=?3 WHERE id=1",
            params![defaults.mode as i64, defaults.days, defaults.seconds],
        )
        .map_err(sql_error("Restore monitor defaults"))?;
        let mut changed_days = Vec::new();
        if !merge {
            for (id, old) in &before.servers {
                if !self.servers.contains_key(id) {
                    db.execute("DELETE FROM monitor_preferences WHERE server=?1", [id])
                        .map_err(sql_error("Restore inherited monitor settings"))?;
                    if old.days.is_some() {
                        changed_days.push((id, defaults.days));
                    }
                }
            }
        }
        for (id, entry) in &self.servers {
            let old = before.servers.get(id);
            if old == Some(entry) {
                continue;
            }
            db.prepare_cached(
                "INSERT OR REPLACE INTO monitor_preferences(server,mode,days) VALUES(?1,?2,?3)",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![id, entry.mode.map(|mode| mode as i64), entry.days])
            })
            .map_err(sql_error("Restore server monitor settings"))?;
            if old.and_then(|o| o.days) != entry.days {
                changed_days.push((id, entry.days.unwrap_or(defaults.days)));
            }
        }
        // Only move maintenance earlier. It rechecks the committed policy before
        // expiring anything, so a failed import can roll back without losing rows.
        if defaults.days < before.defaults.days {
            db.execute("UPDATE monitor_history SET due=min(due,stamp+step+?1)
                WHERE server NOT IN (SELECT server FROM monitor_preferences WHERE days IS NOT NULL)",
                [defaults.days*super::DAY]).map_err(sql_error("Schedule inherited monitor retention"))?;
        }
        for (id, days) in changed_days {
            db.prepare_cached(
                "UPDATE monitor_history SET due=min(due,stamp+step+?1) WHERE server=?2",
            )
            .and_then(|mut stmt| stmt.execute(params![days * super::DAY, id]))
            .map_err(sql_error("Schedule server monitor retention"))?;
        }
        Ok(())
    }
}
