//! SFTP write tools: `sftp_write`, `sftp_mkdir`, `sftp_remove` and `sftp_rename`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{
    TOOL_SFTP_MKDIR, TOOL_SFTP_REMOVE, TOOL_SFTP_RENAME, TOOL_SFTP_WRITE, ToolClass, WritePreview,
};
use tterm_core::mcp_sftp::content_looks_binary;
use tterm_core::mcp_sftp::write::MAX_WRITE_BYTES;
use tterm_core::mcp_sftp::write_types::SftpWriteBaseline;

use super::hosts::{host_ref, resolve_host};
use super::{
    AuditCapture, AuthorizeRequest, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec,
    authorize, authorize_request, boolean_arg, optional_integer, required_string, structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// Largest `expected_mtime` value accepted, matching SFTP's 32-bit mtime.
pub const MAX_SFTP_MTIME: u64 = u32::MAX as u64;

/// Arguments for preparing one `sftp_write` preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpPrepareWriteRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The remote file path.
    pub path: String,
    /// Whether an existing path must be refused.
    pub create_only: bool,
    /// The expected remote modification time, when supplied.
    pub expected_mtime: Option<u64>,
}

/// Baseline and preview text returned before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpPrepareWriteResult {
    /// The trimmed remote path.
    pub path: String,
    /// The baseline to re-check before writing.
    pub baseline: SftpWriteBaseline,
    /// Existing text when the target is a previewable regular text file.
    pub previous_text: Option<String>,
}

/// Arguments for committing one `sftp_write`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpWriteRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The remote file path.
    pub path: String,
    /// The new text content.
    pub content: String,
    /// Whether an existing path must be refused.
    pub create_only: bool,
    /// The expected remote modification time, when supplied.
    pub expected_mtime: Option<u64>,
    /// The baseline captured during preview.
    pub baseline: SftpWriteBaseline,
}

/// Result of `sftp_write`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpWriteResult {
    /// The written path.
    pub path: String,
    /// How many content bytes were written.
    pub bytes_written: u64,
    /// Whether a new file was created.
    pub created: bool,
    /// The resulting file size in bytes.
    pub size: u64,
    /// The resulting modification time in Unix seconds.
    pub modified_at: Option<u64>,
}

/// Arguments for `sftp_mkdir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpMkdirRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The directory path to create.
    pub path: String,
}

/// Result of `sftp_mkdir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpMkdirResult {
    /// The created directory path.
    pub path: String,
}

/// Arguments for `sftp_remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRemoveRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The file or empty directory path to remove.
    pub path: String,
}

/// Result of `sftp_remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRemoveResult {
    /// The removed path.
    pub path: String,
}

/// Arguments for `sftp_rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRenameRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The existing source path.
    pub source: String,
    /// The destination path that must not exist yet.
    pub destination: String,
}

/// Result of `sftp_rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRenameResult {
    /// The original source path.
    pub source: String,
    /// The new destination path.
    pub destination: String,
}

/// The `sftp_write` tool specification.
pub fn sftp_write_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_WRITE,
        description: "Writes a UTF-8 text file on a granted host through an isolated SFTP connection. Content is limited to 5 MiB (5,242,880 bytes). The entire JSON request including escapes is limited to 6 MiB. Use sftp_upload for larger transfers. Binary content is refused. Symlinks are refused and never replaced or followed. Overwrites require atomic posix-rename support and preserve the reported mode, owner and group. Other hard links retain the old content. New files request mode 0644. create_only fails when the path exists, and expected_mtime fails when the existing remote file's modification time differs.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "path", "content"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" },
                "path": { "type": "string", "description": "Remote text file path" },
                "content": {
                    "type": "string",
                    "description": "New UTF-8 text content, at most 5 MiB"
                },
                "create_only": { "type": "boolean", "default": false },
                "expected_mtime": {
                    "type": ["integer", "null"],
                    "minimum": 0,
                    "maximum": MAX_SFTP_MTIME,
                    "description": "Expected remote modification time in Unix seconds"
                }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["path", "bytes_written", "created", "size", "modified_at"],
            "properties": {
                "path": { "type": "string" },
                "bytes_written": { "type": "integer" },
                "created": { "type": "boolean" },
                "size": { "type": "integer" },
                "modified_at": { "type": ["integer", "null"] }
            }
        }),
        annotations: write_annotations(true),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

/// The `sftp_mkdir` tool specification.
pub fn sftp_mkdir_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_MKDIR,
        description: "Creates one directory on a granted host through an isolated SFTP connection. It fails when the path exists and does not create missing parent directories.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "path"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" },
                "path": { "type": "string", "description": "Remote directory path to create" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": { "type": "string" }
            }
        }),
        annotations: write_annotations(false),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

/// The `sftp_remove` tool specification.
pub fn sftp_remove_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_REMOVE,
        description: "Removes one file or one empty directory on a granted host through an isolated SFTP connection. It never removes recursively, refuses dangerous paths, and refuses a non-empty directory.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "path"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" },
                "path": { "type": "string", "description": "Remote file or empty directory path" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": { "type": "string" }
            }
        }),
        annotations: write_annotations(true),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

/// The `sftp_rename` tool specification.
pub fn sftp_rename_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_RENAME,
        description: "Renames or moves one path on a granted host through an isolated SFTP connection. It refuses dangerous paths and fails when the destination already exists; overwriting is not supported.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "source", "destination"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" },
                "source": { "type": "string", "description": "Existing remote source path" },
                "destination": { "type": "string", "description": "Remote destination path that must not exist" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["source", "destination"],
            "properties": {
                "source": { "type": "string" },
                "destination": { "type": "string" }
            }
        }),
        annotations: write_annotations(true),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

fn write_annotations(destructive: bool) -> ToolAnnotations {
    ToolAnnotations {
        read_only_hint: false,
        destructive_hint: destructive,
        idempotent_hint: false,
        open_world_hint: true,
    }
}

/// Runs the `sftp_write` tool.
pub(crate) async fn call_sftp_write(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let path = required_string(arguments, "path")?;
    let content = required_string(arguments, "content")?;
    let create_only = boolean_arg(arguments, "create_only", false)?;
    let expected_mtime = optional_integer(arguments, "expected_mtime", 0, MAX_SFTP_MTIME)?;
    if content.len() > MAX_WRITE_BYTES {
        return Err(ToolCallError::invalid_params(format!(
            "Argument \"content\" must be at most {MAX_WRITE_BYTES} bytes (5 MiB)."
        )));
    }
    if content_looks_binary(&content) {
        return Err(ToolCallError::invalid_params(format!(
            "Refusing to write binary content to '{path}': sftp_write only accepts text files."
        )));
    }
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    super::access::before_preview(backend, connection, TOOL_SFTP_WRITE, &host, capture).await?;
    let prepared = backend
        .sftp_prepare_write(
            SftpPrepareWriteRequest {
                host_id: host.id.clone(),
                path: path.clone(),
                create_only,
                expected_mtime,
            },
            cancel.clone(),
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let preview = WritePreview {
        path: prepared.path.clone(),
        content_bytes: content.len() as u64,
        is_new: !prepared.baseline.exists,
        previous_text: prepared.previous_text,
        new_text: content.clone(),
    };
    authorize_request(
        backend,
        connection,
        AuthorizeRequest {
            tool_name: TOOL_SFTP_WRITE,
            host: Some(&host),
            arguments,
            write_preview: Some(&preview),
            session_preview: None,
            transfer_preview: None,
            sudo_requested: false,
        },
        &cancel,
        capture,
    )
    .await?;
    let request = SftpWriteRequest {
        host_id: host.id,
        path: prepared.path,
        content,
        create_only,
        expected_mtime,
        baseline: prepared.baseline,
    };
    let result = backend
        .sftp_write(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = if result.created {
        format!("Created {} ({} bytes).", result.path, result.bytes_written)
    } else {
        format!("Wrote {} bytes to {}.", result.bytes_written, result.path)
    };
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `sftp_mkdir` tool.
pub(crate) async fn call_sftp_mkdir(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let path = required_string(arguments, "path")?;
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_SFTP_MKDIR,
        Some(&host),
        arguments,
        &cancel,
        capture,
    )
    .await?;
    let result = backend
        .sftp_mkdir(
            SftpMkdirRequest {
                host_id: host.id,
                path,
            },
            cancel,
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Created directory {}.", result.path);
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `sftp_remove` tool.
pub(crate) async fn call_sftp_remove(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let path = required_string(arguments, "path")?;
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_SFTP_REMOVE,
        Some(&host),
        arguments,
        &cancel,
        capture,
    )
    .await?;
    let result = backend
        .sftp_remove(
            SftpRemoveRequest {
                host_id: host.id,
                path,
            },
            cancel,
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Removed {}.", result.path);
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `sftp_rename` tool.
pub(crate) async fn call_sftp_rename(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let source = required_string(arguments, "source")?;
    let destination = required_string(arguments, "destination")?;
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_SFTP_RENAME,
        Some(&host),
        arguments,
        &cancel,
        capture,
    )
    .await?;
    let result = backend
        .sftp_rename(
            SftpRenameRequest {
                host_id: host.id,
                source,
                destination,
            },
            cancel,
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Renamed {} to {}.", result.source, result.destination);
    Ok(ToolCallResult::success(structured, text))
}
