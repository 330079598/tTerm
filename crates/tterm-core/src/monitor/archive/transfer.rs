//! The portable format deliberately has no history, pending samples or SSH fields.
use super::recording::Defaults;
use crate::db::sql_error;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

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

impl Defaults {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !matches!(self.days, 1 | 7 | 30) || !matches!(self.seconds, 15 | 30 | 60 | 120) {
            return Err("Choose a listed retention and background interval".into());
        }
        Ok(())
    }
}
