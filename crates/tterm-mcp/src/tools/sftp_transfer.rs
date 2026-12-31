//! SFTP file transfer tools: `sftp_download` and `sftp_upload`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{
    SftpTransferDirection, SftpTransferPreview, TOOL_SFTP_DOWNLOAD, TOOL_SFTP_UPLOAD, ToolClass,
};

use super::hosts::{host_ref, resolve_host};
use super::{
    AuditCapture, AuthorizeRequest, HostRef, ToolAnnotations, ToolCallError, ToolCallResult,
    ToolSpec, authorize_request, boolean_arg, required_string, structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// Arguments for preparing or committing one `sftp_download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpDownloadRequest {
    /// Captured by the backend. The agent cannot supply this value.
    #[serde(skip)]
    pub baseline: Option<tterm_core::mcp_sftp::transfer::SftpTransferBaseline>,
    /// The resolved host id.
    pub host: String,
    /// The remote source file path.
    pub remote_path: String,
    /// The local destination file path.
    pub local_path: String,
    /// Whether an existing local file may be replaced.
    pub overwrite: bool,
}

/// Preview information returned before a download is approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpDownloadPrepareResult {
    /// The resolved host id and name.
    pub host: HostRef,
    /// The trimmed remote source path.
    pub remote_path: String,
    /// The local destination path.
    pub local_path: String,
    /// The remote file size in bytes.
    pub size_bytes: u64,
    /// The remote modification time in Unix seconds, when reported.
    pub remote_modified_at: Option<u64>,
    /// Whether the local destination already exists.
    pub local_exists: bool,
    /// Size of the previous local file, if present.
    pub local_size: Option<u64>,
}

/// Result of `sftp_download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpDownloadResult {
    /// The resolved host id and name.
    pub host: HostRef,
    /// The downloaded remote path.
    pub remote_path: String,
    /// The local destination path.
    pub local_path: String,
    /// How many bytes were copied.
    pub bytes_transferred: u64,
    /// The lowercase SHA-256 hex digest of the copied bytes.
    pub sha256: String,
    /// Whether an existing local file was replaced.
    pub overwritten: bool,
}

/// Arguments for preparing or committing one `sftp_upload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpUploadRequest {
    /// Captured by the backend. The agent cannot supply this value.
    #[serde(skip)]
    pub baseline: Option<tterm_core::mcp_sftp::transfer::SftpTransferBaseline>,
    /// The resolved host id.
    pub host: String,
    /// The local source file path.
    pub local_path: String,
    /// The remote destination file path.
    pub remote_path: String,
    /// Whether an existing remote file may be replaced.
    pub overwrite: bool,
}

/// Preview information returned before an upload is approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpUploadPrepareResult {
    /// The resolved host id and name.
    pub host: HostRef,
    /// The local source path.
    pub local_path: String,
    /// The trimmed remote destination path.
    pub remote_path: String,
    /// The local file size in bytes.
    pub size_bytes: u64,
    /// Whether the remote destination already exists.
    pub remote_exists: bool,
    /// Destination size at approval time.
    pub remote_size: Option<u64>,
    /// The remote modification time in Unix seconds, when reported.
    pub remote_modified_at: Option<u64>,
}

/// Result of `sftp_upload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpUploadResult {
    /// The resolved host id and name.
    pub host: HostRef,
    /// The local source path.
    pub local_path: String,
    /// The uploaded remote path.
    pub remote_path: String,
    /// How many bytes were copied.
    pub bytes_transferred: u64,
    /// The lowercase SHA-256 hex digest of the copied bytes.
    pub sha256: String,
    /// Whether an existing remote file was replaced.
    pub overwritten: bool,
    /// The resulting remote modification time in Unix seconds, when reported.
    pub modified_at: Option<u64>,
}

fn transfer_annotations() -> ToolAnnotations {
    ToolAnnotations {
        read_only_hint: false,
        destructive_hint: true,
        idempotent_hint: false,
        open_world_hint: true,
    }
}

fn host_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id", "name"],
        "properties": {
            "id": { "type": "string" },
            "name": { "type": "string" }
        }
    })
}

/// The `sftp_download` tool specification.
pub fn sftp_download_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_DOWNLOAD,
        description: "Downloads one regular file from a granted host to an allowlisted local folder through an isolated SFTP connection. Local paths must stay inside the user's allowed folders, symlinks and directories are refused on both sides, and overwrite must be true to replace an existing local file.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "remote_path", "local_path"],
            "properties": {
                "host": { "type": "string", "minLength": 1, "description": "Host id, host name, or \"current\"" },
                "remote_path": { "type": "string", "minLength": 1, "description": "Remote source file path" },
                "local_path": { "type": "string", "minLength": 1, "description": "Local destination file path inside an allowed folder" },
                "overwrite": { "type": "boolean", "default": false }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["host", "remote_path", "local_path", "bytes_transferred", "sha256", "overwritten"],
            "properties": {
                "host": host_schema(),
                "remote_path": { "type": "string" },
                "local_path": { "type": "string" },
                "bytes_transferred": { "type": "integer" },
                "sha256": { "type": "string" },
                "overwritten": { "type": "boolean" }
            }
        }),
        annotations: transfer_annotations(),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

/// The `sftp_upload` tool specification.
pub fn sftp_upload_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_SFTP_UPLOAD,
        description: "Uploads one regular file from an allowlisted local folder to a granted host through an isolated SFTP connection. Local paths must stay inside the user's allowed folders, symlinks and directories are refused on both sides, and overwrite must be true to replace an existing remote file. Overwrites require atomic posix-rename support. Other hard links retain the old content.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "local_path", "remote_path"],
            "properties": {
                "host": { "type": "string", "minLength": 1, "description": "Host id, host name, or \"current\"" },
                "local_path": { "type": "string", "minLength": 1, "description": "Local source file path inside an allowed folder" },
                "remote_path": { "type": "string", "minLength": 1, "description": "Remote destination file path" },
                "overwrite": { "type": "boolean", "default": false }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["host", "local_path", "remote_path", "bytes_transferred", "sha256", "overwritten", "modified_at"],
            "properties": {
                "host": host_schema(),
                "local_path": { "type": "string" },
                "remote_path": { "type": "string" },
                "bytes_transferred": { "type": "integer" },
                "sha256": { "type": "string" },
                "overwritten": { "type": "boolean" },
                "modified_at": { "type": ["integer", "null"] }
            }
        }),
        annotations: transfer_annotations(),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

fn required_non_empty_string(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<String, ToolCallError> {
    let value = required_string(arguments, key)?;
    if value.trim().is_empty() {
        return Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must not be empty."
        )));
    }
    Ok(value)
}

/// Runs the `sftp_download` tool.
pub(crate) async fn call_sftp_download(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let _ = required_non_empty_string(arguments, "host")?;
    let remote_path = required_non_empty_string(arguments, "remote_path")?;
    let local_path = required_non_empty_string(arguments, "local_path")?;
    let overwrite = boolean_arg(arguments, "overwrite", false)?;
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    let mut request = SftpDownloadRequest {
        baseline: None,
        host: host.id.clone(),
        remote_path,
        local_path,
        overwrite,
    };
    super::access::before_preview(backend, connection, TOOL_SFTP_DOWNLOAD, &host, capture).await?;
    let prepared = backend
        .sftp_prepare_download(request.clone(), cancel.clone(), connection)
        .await
        .map_err(ToolCallError::tool)?;
    let preview = SftpTransferPreview {
        direction: SftpTransferDirection::Download,
        remote_path: prepared.remote_path.clone(),
        local_path: prepared.local_path.clone(),
        size_bytes: prepared.size_bytes,
        destination_exists: prepared.local_exists,
        overwrite,
    };
    authorize_request(
        backend,
        connection,
        AuthorizeRequest {
            tool_name: TOOL_SFTP_DOWNLOAD,
            host: Some(&prepared.host),
            arguments,
            write_preview: None,
            session_preview: None,
            transfer_preview: Some(&preview),
            sudo_requested: false,
        },
        &cancel,
        capture,
    )
    .await?;
    request.baseline = Some(tterm_core::mcp_sftp::transfer::SftpTransferBaseline {
        exists: true,
        size: Some(prepared.size_bytes),
        modified_at: prepared.remote_modified_at,
        local_size: prepared.local_size,
    });
    let result = backend
        .sftp_download(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!(
        "Downloaded {} bytes from {} to {}.",
        result.bytes_transferred, result.remote_path, result.local_path
    );
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `sftp_upload` tool.
pub(crate) async fn call_sftp_upload(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let _ = required_non_empty_string(arguments, "host")?;
    let local_path = required_non_empty_string(arguments, "local_path")?;
    let remote_path = required_non_empty_string(arguments, "remote_path")?;
    let overwrite = boolean_arg(arguments, "overwrite", false)?;
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    let mut request = SftpUploadRequest {
        baseline: None,
        host: host.id.clone(),
        local_path,
        remote_path,
        overwrite,
    };
    super::access::before_preview(backend, connection, TOOL_SFTP_UPLOAD, &host, capture).await?;
    let prepared = backend
        .sftp_prepare_upload(request.clone(), cancel.clone(), connection)
        .await
        .map_err(ToolCallError::tool)?;
    let preview = SftpTransferPreview {
        direction: SftpTransferDirection::Upload,
        remote_path: prepared.remote_path.clone(),
        local_path: prepared.local_path.clone(),
        size_bytes: prepared.size_bytes,
        destination_exists: prepared.remote_exists,
        overwrite,
    };
    authorize_request(
        backend,
        connection,
        AuthorizeRequest {
            tool_name: TOOL_SFTP_UPLOAD,
            host: Some(&prepared.host),
            arguments,
            write_preview: None,
            session_preview: None,
            transfer_preview: Some(&preview),
            sudo_requested: false,
        },
        &cancel,
        capture,
    )
    .await?;
    request.baseline = Some(tterm_core::mcp_sftp::transfer::SftpTransferBaseline {
        local_size: Some(prepared.size_bytes),
        exists: prepared.remote_exists,
        size: prepared.remote_size,
        modified_at: prepared.remote_modified_at,
    });
    let result = backend
        .sftp_upload(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!(
        "Uploaded {} bytes from {} to {}.",
        result.bytes_transferred, result.local_path, result.remote_path
    );
    Ok(ToolCallResult::success(structured, text))
}
