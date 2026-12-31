//! MCP-specific message helpers, server identity and version negotiation.

use serde_json::{Map, Value, json};

use super::jsonrpc::RpcError;
use super::{
    LATEST_LEGACY_VERSION, PROTOCOL_VERSION_MODERN, SUPPORTED_LEGACY_VERSIONS, SUPPORTED_VERSIONS,
};

/// The server name reported to clients.
pub const SERVER_NAME: &str = "tterm";
/// The server version reported to clients, taken from the crate version.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Short guidance returned in initialize and discover results.
pub const SERVER_INSTRUCTIONS: &str = "Tools operate only on hosts the user granted in tTerm. Credentials never leave tTerm. Hidden hosts do not appear.";

/// The `_meta` key carrying the modern protocol version.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// The `_meta` key carrying the client's capabilities.
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
/// The `_meta` key carrying optional client information.
pub const META_CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
/// The `_meta` key carrying the server's information in discover results.
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
/// The `_meta` key carrying an optional progress token.
pub const META_PROGRESS_TOKEN: &str = "progressToken";

/// Human-readable list of supported versions used in recovery errors.
pub const SUPPORTED_VERSIONS_TEXT: [&str; 5] = SUPPORTED_VERSIONS;

/// The protocol era selected for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Era {
    /// No request has selected an era yet.
    #[default]
    Unknown,
    /// The modern `2026-07-28` protocol with `_meta` on every request.
    Modern,
    /// The legacy `initialize` handshake from `2025-11-25` and earlier.
    Legacy,
}

/// The modern per-request `_meta` fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModernMeta {
    /// The protocol version the client requested.
    pub protocol_version: String,
    /// The self-reported client name, when present.
    pub client_name: Option<String>,
    /// The self-reported client version, when present.
    pub client_version: Option<String>,
    /// Whether the client supplied `io.modelcontextprotocol/clientCapabilities`.
    pub client_capabilities_present: bool,
    /// The optional progress token carried by this request.
    pub progress_token: Option<Value>,
}

/// Parameters parsed from a legacy `initialize` request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InitializeParams {
    /// The protocol version the client requested.
    pub protocol_version: Option<String>,
    /// The self-reported client name.
    pub client_name: Option<String>,
    /// The self-reported client version.
    pub client_version: Option<String>,
}

/// The server identity reported to clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerIdentity {
    /// The server name.
    pub name: String,
    /// The server version.
    pub version: String,
}

impl Default for ServerIdentity {
    fn default() -> Self {
        Self {
            name: SERVER_NAME.to_string(),
            version: SERVER_VERSION.to_string(),
        }
    }
}

/// Parses modern `_meta` from request params.
///
/// Returns `None` when no protocol version key is present, which leaves era
/// selection to the legacy handshake or to the unknown-era error.
pub fn parse_modern_meta(params: Option<&Value>) -> Result<Option<ModernMeta>, RpcError> {
    let Some(params) = params else {
        return Ok(None);
    };
    let Some(meta_value) = params.get("_meta") else {
        return Ok(None);
    };
    let Some(meta) = meta_value.as_object() else {
        return Err(RpcError::invalid_request(
            "The _meta field must be a JSON object.",
        ));
    };
    let Some(version_value) = meta.get(META_PROTOCOL_VERSION) else {
        return Ok(None);
    };
    let protocol_version = match version_value {
        Value::String(version) => version.clone(),
        _ => {
            return Err(RpcError::invalid_request(format!(
                "_meta[{META_PROTOCOL_VERSION}] must be a string."
            )));
        }
    };
    let (client_name, client_version) = match meta.get(META_CLIENT_INFO) {
        Some(value) => parse_client_info(value)?,
        None => (None, None),
    };
    Ok(Some(ModernMeta {
        protocol_version,
        client_name,
        client_version,
        client_capabilities_present: meta.contains_key(META_CLIENT_CAPABILITIES),
        progress_token: meta.get(META_PROGRESS_TOKEN).cloned(),
    }))
}

/// Extracts a progress token from request params `_meta`, for both eras.
pub fn progress_token(params: Option<&Value>) -> Option<Value> {
    params
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get(META_PROGRESS_TOKEN))
        .cloned()
}

/// Parses legacy `initialize` parameters.
pub fn parse_initialize_params(params: Option<&Value>) -> Result<InitializeParams, RpcError> {
    let Some(params) = params else {
        return Ok(InitializeParams::default());
    };
    let Some(params) = params.as_object() else {
        return Err(RpcError::invalid_params(
            "initialize params must be a JSON object.",
        ));
    };
    let protocol_version = optional_string(params, "protocolVersion")?;
    let (client_name, client_version) = match params.get("clientInfo") {
        Some(value) => parse_client_info(value)?,
        None => (None, None),
    };
    Ok(InitializeParams {
        protocol_version,
        client_name,
        client_version,
    })
}

fn optional_string(params: &Map<String, Value>, key: &str) -> Result<Option<String>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(RpcError::invalid_params(format!(
            "initialize parameter \"{key}\" must be a string."
        ))),
    }
}

fn parse_client_info(value: &Value) -> Result<(Option<String>, Option<String>), RpcError> {
    let Some(info) = value.as_object() else {
        return Err(RpcError::invalid_params(
            "clientInfo must be a JSON object.",
        ));
    };
    let name = match info.get("name") {
        Some(Value::String(name)) => Some(name.clone()),
        _ => None,
    };
    let version = match info.get("version") {
        Some(Value::String(version)) => Some(version.clone()),
        _ => None,
    };
    Ok((name, version))
}

/// Whether the version is the modern `2026-07-28` revision.
pub fn is_modern_version(version: &str) -> bool {
    version == PROTOCOL_VERSION_MODERN
}

/// Whether the version is supported on the legacy handshake.
pub fn is_legacy_version(version: &str) -> bool {
    SUPPORTED_LEGACY_VERSIONS.contains(&version)
}

/// Whether the version is supported in either era.
pub fn is_supported_version(version: &str) -> bool {
    SUPPORTED_VERSIONS.contains(&version)
}

/// Chooses the legacy version to echo on `initialize`.
///
/// A supported version is echoed verbatim; anything else receives the newest
/// legacy version, never the modern one, because a legacy client cannot speak
/// the modern `_meta` dialect.
pub fn negotiate_legacy_version(requested: Option<&str>) -> &'static str {
    requested
        .and_then(|version| {
            SUPPORTED_LEGACY_VERSIONS
                .iter()
                .find(|supported| **supported == version)
                .copied()
        })
        .unwrap_or(LATEST_LEGACY_VERSION)
}

/// Builds the `initialize` result for a legacy connection.
pub fn legacy_initialize_result(protocol_version: &str) -> Value {
    json!({
        "protocolVersion": protocol_version,
        "capabilities": {
            "tools": { "listChanged": true },
            "resources": { "subscribe": true, "listChanged": false },
            "prompts": { "listChanged": false },
            "logging": {},
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION,
        },
        "instructions": SERVER_INSTRUCTIONS,
    })
}

/// Builds the mandatory modern `server/discover` result.
pub fn discover_result() -> Value {
    let mut meta = Map::new();
    meta.insert(
        META_SERVER_INFO.to_string(),
        json!({
            "name": SERVER_NAME,
            "version": SERVER_VERSION,
        }),
    );
    json!({
        "resultType": "complete",
        "supportedVersions": SUPPORTED_VERSIONS,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false },
            "logging": {},
        },
        "instructions": SERVER_INSTRUCTIONS,
        "ttlMs": 0,
        "cacheScope": "private",
        "_meta": Value::Object(meta),
    })
}

/// Builds the `tools/list` result for the selected era.
///
/// Modern `2026-07-28` list results require `ttlMs` and `cacheScope`; tTerm's
/// visible tools depend on per-connection narrowing and live host grants, so
/// responses are private and immediately stale (`ttlMs: 0`).
pub fn tools_list_result(era: Era, tools: Vec<Value>) -> Value {
    match era {
        Era::Modern => json!({
            "resultType": "complete",
            "ttlMs": 0,
            "cacheScope": "private",
            "tools": tools,
        }),
        Era::Unknown | Era::Legacy => json!({ "tools": tools }),
    }
}

/// Builds the params for a `notifications/message` log notification.
pub fn log_notification_params(level: &str, logger: &str, message: &str) -> Value {
    json!({ "level": level, "logger": logger, "data": message })
}

/// Builds the params for a `notifications/resources/updated` notification.
pub fn resource_updated_params(uri: &str) -> Value {
    json!({ "uri": uri })
}

/// Builds the `resources/list` result for the selected era.
///
/// Resources expose only granted hosts and MCP-enabled snippets, so the list
/// is private and immediately stale (`ttlMs: 0`).
pub fn resources_list_result(era: Era, resources: Vec<Value>) -> Value {
    list_result(era, "resources", resources)
}

/// Builds the `resources/templates/list` result for the selected era.
pub fn resource_templates_list_result(era: Era, resource_templates: Vec<Value>) -> Value {
    list_result(era, "resourceTemplates", resource_templates)
}

/// Builds the `prompts/list` result for the selected era.
pub fn prompts_list_result(era: Era, prompts: Vec<Value>) -> Value {
    list_result(era, "prompts", prompts)
}

fn list_result(era: Era, key: &str, items: Vec<Value>) -> Value {
    let mut map = Map::new();
    if era == Era::Modern {
        map.insert(
            "resultType".to_string(),
            Value::String("complete".to_string()),
        );
        map.insert("ttlMs".to_string(), Value::from(0));
        map.insert(
            "cacheScope".to_string(),
            Value::String("private".to_string()),
        );
    }
    map.insert(key.to_string(), Value::Array(items));
    Value::Object(map)
}

/// Builds the ping result for the selected era.
pub fn ping_result(era: Era) -> Value {
    match era {
        Era::Modern => json!({ "resultType": "complete" }),
        Era::Unknown | Era::Legacy => json!({}),
    }
}

/// Adds `resultType: "complete"` to modern successful results.
pub fn add_result_type(era: Era, result: Value) -> Value {
    if era != Era::Modern {
        return result;
    }
    match result {
        Value::Object(mut map) => {
            map.entry("resultType".to_string())
                .or_insert_with(|| Value::String("complete".to_string()));
            Value::Object(map)
        }
        other => other,
    }
}

/// The recovery error for a request that selected neither era.
pub fn missing_protocol_version_error() -> RpcError {
    let supported = SUPPORTED_VERSIONS.join(", ");
    RpcError::invalid_request(format!(
        "The request did not select an MCP protocol version. Supported versions, newest first: {supported}. Send initialize for legacy servers or _meta[{META_PROTOCOL_VERSION}] for modern servers."
    ))
}
