//! SQLite storage for MCP audit records.

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params};

use super::{AuditAuthorization, AuditFilter, AuditPage, AuditRecord, AuditResult, PAGE_LIMIT};

const COLUMNS: &str = "id, created_at_ms, connection_id, client_name, client_version, \
     parent_name, tool, host_id, host_name, argument_summary, command_text, authorization, \
     deny_reason, approved, result, error_text, exit_status, output_bytes, output_sha256, \
     output_prefix, duration_ms, is_remote, remote_addr";

/// Inserts one audit record and returns its new row id.
pub fn insert(connection: &Connection, record: &AuditRecord) -> Result<i64, String> {
    connection
        .execute(
            "INSERT INTO mcp_audit_logs (\
                created_at_ms, connection_id, client_name, client_version, parent_name, \
                tool, host_id, host_name, argument_summary, command_text, authorization, \
                deny_reason, approved, result, error_text, exit_status, output_bytes, \
                output_sha256, output_prefix, duration_ms, is_remote, remote_addr\
             ) VALUES (\
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
                ?17, ?18, ?19, ?20, ?21, ?22\
             )",
            params![
                record.created_at_ms,
                record.connection_id,
                record.client_name,
                record.client_version,
                record.parent_name,
                record.tool,
                record.host_id,
                record.host_name,
                record.argument_summary,
                record.command_text,
                record.authorization.as_str(),
                record.deny_reason,
                i64::from(record.approved),
                record.result.as_str(),
                record.error_text,
                record.exit_status,
                record.output_bytes,
                record.output_sha256,
                record.output_prefix,
                record.duration_ms,
                i64::from(record.is_remote),
                record.remote_addr,
            ],
        )
        .map_err(|error| format!("Failed to save the MCP audit record: {error}"))?;
    Ok(connection.last_insert_rowid())
}

/// Lists matching audit records newest first, with a total count.
pub fn list(connection: &Connection, filter: &AuditFilter) -> Result<AuditPage, String> {
    let (where_sql, params) = build_filter(filter);
    let total: i64 = connection
        .query_row(
            &format!("SELECT COUNT(*) FROM mcp_audit_logs{where_sql}"),
            rusqlite::params_from_iter(params.iter()),
            |row| row.get(0),
        )
        .map_err(|error| format!("Failed to count the MCP audit records: {error}"))?;
    let sql = format!(
        "SELECT {COLUMNS} FROM mcp_audit_logs{where_sql} \
         ORDER BY created_at_ms DESC, id DESC LIMIT ? OFFSET ?"
    );
    let mut row_params = params;
    row_params.push(SqlValue::Integer(i64::from(PAGE_LIMIT)));
    row_params.push(SqlValue::Integer(i64::from(filter.offset)));
    let mut statement = connection
        .prepare(&sql)
        .map_err(|error| format!("Failed to read the MCP audit records: {error}"))?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(row_params.iter()), map_row)
        .map_err(|error| format!("Failed to read the MCP audit records: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("Failed to read the MCP audit records: {error}"))?;
    Ok(AuditPage {
        rows,
        total: total.max(0) as u64,
    })
}

/// Deletes every audit record and returns how many were removed.
pub fn delete_all(connection: &Connection) -> Result<usize, String> {
    connection
        .execute("DELETE FROM mcp_audit_logs", [])
        .map_err(|error| format!("Failed to clear the MCP audit records: {error}"))
}

fn build_filter(filter: &AuditFilter) -> (String, Vec<SqlValue>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    if let Some(host) = filter
        .host
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        clauses.push("instr(lower(COALESCE(host_name, host_id, '')), lower(?)) > 0".to_string());
        params.push(SqlValue::Text(host.to_string()));
    }
    if let Some(client) = filter
        .client
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        clauses.push("instr(lower(COALESCE(client_name, '')), lower(?)) > 0".to_string());
        params.push(SqlValue::Text(client.to_string()));
    }
    if let Some(result) = filter.result {
        clauses.push("result = ?".to_string());
        params.push(SqlValue::Text(result.as_str().to_string()));
    }
    if filter.remote_only {
        clauses.push("is_remote = 1".to_string());
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (where_sql, params)
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditRecord> {
    let authorization: String = row.get(11)?;
    let result: String = row.get(14)?;
    let approved: i64 = row.get(13)?;
    Ok(AuditRecord {
        id: row.get(0)?,
        created_at_ms: row.get(1)?,
        connection_id: row.get(2)?,
        client_name: row.get(3)?,
        client_version: row.get(4)?,
        parent_name: row.get(5)?,
        tool: row.get(6)?,
        host_id: row.get(7)?,
        host_name: row.get(8)?,
        argument_summary: row.get(9)?,
        command_text: row.get(10)?,
        authorization: AuditAuthorization::from_db(&authorization).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(
                11,
                "authorization".to_string(),
                rusqlite::types::Type::Text,
            )
        })?,
        deny_reason: row.get(12)?,
        approved: approved != 0,
        result: AuditResult::from_db(&result).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(
                14,
                "result".to_string(),
                rusqlite::types::Type::Text,
            )
        })?,
        error_text: row.get(15)?,
        exit_status: row.get(16)?,
        output_bytes: row.get(17)?,
        output_sha256: row.get(18)?,
        output_prefix: row.get(19)?,
        duration_ms: row.get(20)?,
        is_remote: row.get::<_, i64>(21)? != 0,
        remote_addr: row.get(22)?,
    })
}
