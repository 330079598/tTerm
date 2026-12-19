//! SQL persistence for transfer jobs.

use super::{FINISHED_STATES, TransferJob, validate_job};
use crate::db::{Database, sql_error};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

const SELECT_JOB: &str = "SELECT job_id, kind, connection_ref, host_label, local_path, \
                          remote_path, payload_json, state, created_at, updated_at \
                          FROM transfer_jobs";

/// Loads every job ordered by creation time and id.
pub fn load(connection: &Connection) -> Result<Vec<TransferJob>, String> {
    let sql = format!("{SELECT_JOB} ORDER BY created_at ASC, job_id ASC");
    let mut statement = connection
        .prepare(&sql)
        .map_err(sql_error("Failed to prepare transfer job list"))?;
    let rows = statement
        .query_map([], map_job)
        .map_err(sql_error("Failed to read transfer jobs"))?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error("Failed to read transfer jobs"))
}

/// Loads only unfinished jobs ordered by creation time and id.
pub fn load_unfinished(connection: &Connection) -> Result<Vec<TransferJob>, String> {
    let placeholders = vec!["?"; FINISHED_STATES.len()].join(", ");
    let sql = format!(
        "{SELECT_JOB} WHERE lower(trim(state)) NOT IN ({placeholders}) \
         ORDER BY created_at ASC, job_id ASC"
    );
    let mut statement = connection
        .prepare(&sql)
        .map_err(sql_error("Failed to prepare unfinished transfer job list"))?;
    let rows = statement
        .query_map(params_from_iter(FINISHED_STATES.iter().copied()), map_job)
        .map_err(sql_error("Failed to read unfinished transfer jobs"))?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error("Failed to read unfinished transfer jobs"))
}

/// Reads one job by its id.
pub fn get(connection: &Connection, job_id: &str) -> Result<Option<TransferJob>, String> {
    let sql = format!("{SELECT_JOB} WHERE job_id = ?1");
    connection
        .query_row(&sql, params![job_id], map_job)
        .optional()
        .map_err(sql_error("Failed to read transfer job"))
}

/// Inserts a job or replaces its mutable fields, preserving `created_at`.
pub fn upsert(connection: &Connection, job: &TransferJob) -> Result<(), String> {
    validate_job(job)?;
    connection
        .execute(
            "INSERT INTO transfer_jobs (\
                job_id, kind, connection_ref, host_label, local_path, remote_path, \
                payload_json, state, created_at, updated_at\
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT(job_id) DO UPDATE SET \
                kind = excluded.kind, \
                connection_ref = excluded.connection_ref, \
                host_label = excluded.host_label, \
                local_path = excluded.local_path, \
                remote_path = excluded.remote_path, \
                payload_json = excluded.payload_json, \
                state = excluded.state, \
                updated_at = excluded.updated_at",
            params![
                job.job_id,
                job.kind,
                job.connection_ref,
                job.host_label,
                job.local_path,
                job.remote_path,
                job.payload_json,
                job.state,
                job.created_at,
                job.updated_at,
            ],
        )
        .map_err(sql_error("Failed to save transfer job"))?;
    Ok(())
}

/// Updates an existing job, failing when its id is not stored.
pub fn update(connection: &Connection, job: &TransferJob) -> Result<(), String> {
    validate_job(job)?;
    let affected = connection
        .execute(
            "UPDATE transfer_jobs SET \
                kind = ?2, connection_ref = ?3, host_label = ?4, local_path = ?5, \
                remote_path = ?6, payload_json = ?7, state = ?8, updated_at = ?9 \
             WHERE job_id = ?1",
            params![
                job.job_id,
                job.kind,
                job.connection_ref,
                job.host_label,
                job.local_path,
                job.remote_path,
                job.payload_json,
                job.state,
                job.updated_at,
            ],
        )
        .map_err(sql_error("Failed to update transfer job"))?;
    if affected == 0 {
        return Err(format!("Transfer job '{}' was not found", job.job_id));
    }
    Ok(())
}

/// Deletes a job by id; deleting a missing id succeeds.
pub fn delete(connection: &Connection, job_id: &str) -> Result<(), String> {
    connection
        .execute(
            "DELETE FROM transfer_jobs WHERE job_id = ?1",
            params![job_id],
        )
        .map_err(sql_error("Failed to delete transfer job"))?;
    Ok(())
}

/// Repository over the shared app database.
pub struct TransferJobsRepository<'a> {
    database: &'a Database,
}

impl<'a> TransferJobsRepository<'a> {
    pub fn new(database: &'a Database) -> Self {
        Self { database }
    }

    pub fn load(&self) -> Result<Vec<TransferJob>, String> {
        self.database.read(self::load)
    }

    pub fn load_unfinished(&self) -> Result<Vec<TransferJob>, String> {
        self.database.read(self::load_unfinished)
    }

    pub fn get(&self, job_id: &str) -> Result<Option<TransferJob>, String> {
        self.database
            .read(|connection| self::get(connection, job_id))
    }

    pub fn upsert(&self, job: &TransferJob) -> Result<(), String> {
        self.database
            .write(|transaction| self::upsert(transaction, job))
    }

    pub fn update(&self, job: &TransferJob) -> Result<(), String> {
        self.database
            .write(|transaction| self::update(transaction, job))
    }

    pub fn delete(&self, job_id: &str) -> Result<(), String> {
        self.database
            .write(|transaction| self::delete(transaction, job_id))
    }
}

fn map_job(row: &Row<'_>) -> rusqlite::Result<TransferJob> {
    Ok(TransferJob {
        job_id: row.get(0)?,
        kind: row.get(1)?,
        connection_ref: row.get(2)?,
        host_label: row.get(3)?,
        local_path: row.get(4)?,
        remote_path: row.get(5)?,
        payload_json: row.get(6)?,
        state: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}
