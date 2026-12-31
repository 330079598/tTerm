use serde_json::{Value, json};

use super::MAX_LINE_BYTES;
use super::jsonrpc::{RequestId, RpcMessage, RpcRequest, RpcResponse, parse_message_line};
use super::messages::{
    self, Era, META_SERVER_INFO, discover_result, legacy_initialize_result,
    negotiate_legacy_version, parse_initialize_params, parse_modern_meta, ping_result,
    prompts_list_result, resource_templates_list_result, resources_list_result, tools_list_result,
};

#[test]
fn parses_a_request() {
    let line = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let message = parse_message_line(line).expect("valid request");
    match message {
        RpcMessage::Request(request) => {
            assert_eq!(request.id, RequestId::Number(1.into()));
            assert_eq!(request.method, "ping");
            assert!(request.params.is_none());
        }
        other => panic!("expected request, got {other:?}"),
    }
}

#[test]
fn parses_a_notification_without_an_id() {
    let line = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let message = parse_message_line(line).expect("valid notification");
    match message {
        RpcMessage::Notification(notification) => {
            assert_eq!(notification.method, "notifications/initialized");
        }
        other => panic!("expected notification, got {other:?}"),
    }
}

#[test]
fn parses_a_response_with_a_string_id() {
    let line = br#"{"jsonrpc":"2.0","id":"abc","result":{"ok":true}}"#;
    let message = parse_message_line(line).expect("valid response");
    match message {
        RpcMessage::Response(RpcResponse { id, result, error }) => {
            assert_eq!(id, RequestId::String("abc".to_string()));
            assert_eq!(result, Some(json!({ "ok": true })));
            assert!(error.is_none());
        }
        other => panic!("expected response, got {other:?}"),
    }
}

#[test]
fn rejects_batches() {
    let line = br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#;
    let error = parse_message_line(line).expect_err("batch must fail");
    assert_eq!(error.code, -32600);
    assert!(
        error.message.to_lowercase().contains("batch"),
        "{}",
        error.message
    );
}

#[test]
fn rejects_null_request_ids() {
    let line = br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#;
    let error = parse_message_line(line).expect_err("null id must fail");
    assert_eq!(error.code, -32600);
    assert!(error.message.contains("null"), "{}", error.message);
}

#[test]
fn rejects_oversized_lines() {
    let line = vec![b'a'; MAX_LINE_BYTES + 1];
    let error = parse_message_line(&line).expect_err("oversized line must fail");
    assert_eq!(error.code, -32600);
    assert!(
        error.message.contains("maximum line size"),
        "{}",
        error.message
    );
}

#[test]
fn rejects_embedded_newlines() {
    let line = b"{\"jsonrpc\":\"2.0\",\n\"id\":1,\"method\":\"ping\"}";
    let error = parse_message_line(line).expect_err("embedded newline must fail");
    assert!(error.message.contains("newline"), "{}", error.message);
}

#[test]
fn legacy_initialize_negotiates_versions() {
    assert_eq!(negotiate_legacy_version(Some("2025-06-18")), "2025-06-18");
    assert_eq!(negotiate_legacy_version(Some("2024-11-05")), "2024-11-05");
    assert_eq!(negotiate_legacy_version(Some("2025-03-26")), "2025-03-26");
    assert_eq!(negotiate_legacy_version(Some("2025-11-25")), "2025-11-25");
    assert_eq!(negotiate_legacy_version(Some("2099-01-01")), "2025-11-25");
    assert_eq!(negotiate_legacy_version(Some("2026-07-28")), "2025-11-25");
    assert_eq!(negotiate_legacy_version(None), "2025-11-25");
}

#[test]
fn legacy_initialize_result_declares_tools_and_logging() {
    let result = legacy_initialize_result("2025-06-18");
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(result["capabilities"]["resources"]["subscribe"], true);
    assert_eq!(result["capabilities"]["resources"]["listChanged"], false);
    assert_eq!(result["capabilities"]["prompts"]["listChanged"], false);
    assert!(result["capabilities"]["logging"].is_object());
    assert_eq!(result["serverInfo"]["name"], messages::SERVER_NAME);
    assert_eq!(result["serverInfo"]["version"], messages::SERVER_VERSION);
    assert!(result.get("resultType").is_none());
    assert!(
        result["instructions"]
            .as_str()
            .is_some_and(|text| text.contains("Credentials never leave"))
    );
}

#[test]
fn parses_legacy_initialize_params() {
    let params = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": { "name": "claude", "version": "2.0" }
    });
    let parsed = parse_initialize_params(Some(&params)).expect("valid params");
    assert_eq!(parsed.protocol_version.as_deref(), Some("2025-06-18"));
    assert_eq!(parsed.client_name.as_deref(), Some("claude"));
    assert_eq!(parsed.client_version.as_deref(), Some("2.0"));
}

#[test]
fn modern_discover_lists_versions_capabilities_and_server_info() {
    let result = discover_result();
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["supportedVersions"][0], "2026-07-28");
    let versions = result["supportedVersions"]
        .as_array()
        .expect("supportedVersions should be an array");
    assert_eq!(versions.len(), super::SUPPORTED_VERSIONS.len());
    assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
    assert_eq!(result["capabilities"]["resources"]["subscribe"], false);
    assert_eq!(result["capabilities"]["resources"]["listChanged"], false);
    assert_eq!(result["capabilities"]["prompts"]["listChanged"], false);
    assert!(result["capabilities"]["logging"].is_object());
    assert_eq!(result["ttlMs"], 0);
    assert_eq!(result["cacheScope"], "private");
    let server_info = &result["_meta"][META_SERVER_INFO];
    assert_eq!(server_info["name"], messages::SERVER_NAME);
    assert_eq!(server_info["version"], messages::SERVER_VERSION);
    assert!(server_info.get("name").is_some());
}

#[test]
fn tools_list_result_adds_cache_hints_only_for_modern_era() {
    let modern = tools_list_result(Era::Modern, vec![json!({ "name": "list_hosts" })]);
    assert_eq!(modern["resultType"], "complete");
    assert_eq!(modern["ttlMs"], 0);
    assert_eq!(modern["cacheScope"], "private");
    assert_eq!(modern["tools"][0]["name"], "list_hosts");

    let legacy = tools_list_result(Era::Legacy, vec![json!({ "name": "list_hosts" })]);
    assert!(legacy.get("resultType").is_none());
    assert!(legacy.get("ttlMs").is_none());
    assert!(legacy.get("cacheScope").is_none());
    assert_eq!(legacy["tools"][0]["name"], "list_hosts");
}

#[test]
fn resource_and_prompt_list_results_add_cache_hints_only_for_modern_era() {
    let resources = resources_list_result(Era::Modern, vec![json!({ "uri": "x://hosts" })]);
    assert_eq!(resources["resultType"], "complete");
    assert_eq!(resources["ttlMs"], 0);
    assert_eq!(resources["cacheScope"], "private");
    assert_eq!(resources["resources"][0]["uri"], "x://hosts");

    let templates = resource_templates_list_result(
        Era::Modern,
        vec![json!({ "uriTemplate": "x://hosts/{id}/metrics" })],
    );
    assert_eq!(templates["resultType"], "complete");
    assert_eq!(templates["ttlMs"], 0);
    assert_eq!(templates["cacheScope"], "private");
    assert_eq!(
        templates["resourceTemplates"][0]["uriTemplate"],
        "x://hosts/{id}/metrics"
    );

    let prompts = prompts_list_result(Era::Modern, vec![json!({ "name": "check" })]);
    assert_eq!(prompts["resultType"], "complete");
    assert_eq!(prompts["ttlMs"], 0);
    assert_eq!(prompts["cacheScope"], "private");
    assert_eq!(prompts["prompts"][0]["name"], "check");

    let legacy_resources = resources_list_result(Era::Legacy, vec![json!({ "uri": "x://hosts" })]);
    assert!(legacy_resources.get("resultType").is_none());
    assert!(legacy_resources.get("ttlMs").is_none());
    assert!(legacy_resources.get("cacheScope").is_none());
    assert_eq!(legacy_resources["resources"][0]["uri"], "x://hosts");

    let legacy_templates =
        resource_templates_list_result(Era::Legacy, vec![json!({ "name": "t" })]);
    assert!(legacy_templates.get("ttlMs").is_none());
    assert!(legacy_templates.get("cacheScope").is_none());
    assert_eq!(legacy_templates["resourceTemplates"][0]["name"], "t");

    let legacy_prompts = prompts_list_result(Era::Legacy, vec![json!({ "name": "p" })]);
    assert!(legacy_prompts.get("ttlMs").is_none());
    assert!(legacy_prompts.get("cacheScope").is_none());
    assert_eq!(legacy_prompts["prompts"][0]["name"], "p");
}

#[test]
fn parses_modern_meta() {
    let params = json!({
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "cursor", "version": "1.2" },
            "progressToken": "token-1"
        }
    });
    let meta = parse_modern_meta(Some(&params))
        .expect("meta should parse")
        .expect("meta should be present");
    assert_eq!(meta.protocol_version, "2026-07-28");
    assert_eq!(meta.client_name.as_deref(), Some("cursor"));
    assert_eq!(meta.client_version.as_deref(), Some("1.2"));
    assert!(meta.client_capabilities_present);
    assert_eq!(meta.progress_token, Some(json!("token-1")));
}

#[test]
fn unsupported_modern_version_uses_minus_32022() {
    let error = super::jsonrpc::RpcError::unsupported_protocol_version("2099-01-01");
    assert_eq!(error.code, -32022);
    let data = error.data.expect("error data");
    assert_eq!(data["requested"], "2099-01-01");
    let supported = data["supported"].as_array().expect("supported array");
    assert!(supported.iter().any(|version| version == "2026-07-28"));
}

#[test]
fn ping_result_differs_by_era() {
    assert_eq!(ping_result(Era::Legacy), json!({}));
    assert_eq!(ping_result(Era::Unknown), json!({}));
    assert_eq!(
        ping_result(Era::Modern),
        json!({ "resultType": "complete" })
    );
}

#[test]
fn parses_an_error_response() {
    let line = br#"{"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"nope"}}"#;
    let message = parse_message_line(line).expect("valid error response");
    match message {
        RpcMessage::Response(response) => {
            assert_eq!(response.id, RequestId::Number(7.into()));
            let error = response.error.expect("error");
            assert_eq!(error.code, -32601);
            assert_eq!(error.message, "nope");
        }
        other => panic!("expected response, got {other:?}"),
    }
}

#[test]
fn request_struct_round_trip_value() {
    let request = RpcRequest {
        id: RequestId::String("x".to_string()),
        method: "ping".to_string(),
        params: Some(Value::Null),
    };
    assert_eq!(request.method, "ping");
    assert_eq!(request.id.to_string(), "x");
}

#[test]
fn encoded_response_budget_preserves_the_request_id_and_reports_uncertain_writes() {
    let oversized =
        json!({"jsonrpc":"2.0","id":"job","result":"x".repeat(super::MAX_RESPONSE_BYTES)});
    let line = super::jsonrpc::serialize_message(&oversized).unwrap();
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["id"], "job");
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("before retrying")
    );
}

#[test]
fn maximum_plain_text_write_fits_the_request_budget() {
    let content = "x".repeat(tterm_core::mcp_sftp::write::MAX_WRITE_BYTES);
    let request = crate::test_support::call_request(
        7,
        "sftp_write",
        json!({"content":content,"path":"/path","host":"a"}),
        None,
    );
    assert!(parse_message_line(&serde_json::to_vec(&request).unwrap()).is_ok());
}
