//! One record per server allows unrelated edits and returns to inheritance
//! to merge through the ordinary settings sync without carrying measurements.
use super::merge::{Collection, SyncRecord, same_data};
use crate::monitor::archive::recording::Defaults;
use crate::monitor::archive::transfer::{Overrides, Settings};
use rusqlite::Connection;

const DEFAULTS: &str = "defaults";

fn record(value: impl serde::Serialize) -> Result<SyncRecord, String> {
    serde_json::to_value(value)
        .map(|data| SyncRecord::new(data, None))
        .map_err(|e| format!("Cannot encode monitor settings: {e}"))
}

pub(super) fn collect(db: &Connection) -> Result<Collection, String> {
    encode(Settings::read(db)?)
}

fn encode(settings: Settings) -> Result<Collection, String> {
    let mut rows = Collection::new();
    // A new device has no edit to contribute on its first sync.
    if settings.defaults != Defaults::default() {
        rows.insert(DEFAULTS.into(), record(settings.defaults)?);
    }
    for (id, entry) in settings.servers {
        rows.insert(id, record(entry)?);
    }
    Ok(rows)
}

fn decode(rows: &Collection) -> Result<Settings, String> {
    let mut settings = Settings::default();
    for (id, row) in rows {
        if id == DEFAULTS {
            settings.defaults = serde_json::from_value(row.data.clone())
                .map_err(|e| format!("Invalid synced monitor defaults: {e}"))?;
        } else {
            let entry: Overrides = serde_json::from_value(row.data.clone())
                .map_err(|e| format!("Invalid synced server monitor settings: {e}"))?;
            // Two devices can independently reset the two remaining fields.
            if entry.mode.is_none() && entry.days.is_none() {
                continue;
            }
            settings.servers.insert(id.clone(), entry);
        }
    }
    settings.validate()?;
    Ok(settings)
}

pub(super) fn normalize(rows: &Collection) -> Result<Collection, String> {
    encode(decode(rows)?)
}

pub(super) fn apply(
    db: &Connection,
    local: &Collection,
    merged: &Collection,
) -> Result<(), String> {
    // A preference saved while WebDAV was in flight must join the next merge.
    if !same_data(local, &collect(db)?) {
        return Err(
            "Monitor settings changed during sync. Sync again to include the latest changes."
                .into(),
        );
    }
    decode(merged)?.apply(db, false)
}
