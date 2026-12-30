use serde_json::{Value, json};
use tterm_core::mcp::{CapabilityToggles, McpAccessLevel, ToolClass};

use super::exec::run_command_spec;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
use crate::backend::{
    Authorization, CancelToken, ConnectionInfo, ProgressReporter, ToolCallContext,
};
use crate::tools::{ToolCallError, ToolCallResult, dispatch_tool};

fn fake_with_host(level: McpAccessLevel) -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", level));
    fake
}

fn sudo_enabled() -> CapabilityToggles {
    CapabilityToggles {
        sudo: true,
        ..CapabilityToggles::default()
    }
}

async fn call_with_connection(
    fake: &FakeBackend,
    connection: &ConnectionInfo,
    name: &str,
    arguments: Value,
) -> Result<ToolCallResult, ToolCallError> {
    dispatch_tool(
        fake,
        connection,
        name,
        Some(arguments),
        CancelToken::new(),
        ProgressReporter::disabled(),
        None,
    )
    .await
}

async fn call(
    fake: &FakeBackend,
    name: &str,
    arguments: Value,
) -> Result<ToolCallResult, ToolCallError> {
    call_with_connection(fake, &ConnectionInfo::default(), name, arguments).await
}

fn assert_invalid_params(result: Result<ToolCallResult, ToolCallError>, needle: &str) {
    match result {
        Err(ToolCallError::InvalidParams(message)) => {
            assert!(
                message.contains(needle),
                "{message} does not contain {needle}"
            );
        }
        other => panic!("expected invalid params containing {needle}, got {other:?}"),
    }
}

async fn assert_sudo_denied(fake: &FakeBackend, connection: &ConnectionInfo, needle: &str) {
    let result = call_with_connection(
        fake,
        connection,
        "run_command",
        json!({ "host": "host-1", "command": "id", "sudo": true }),
    )
    .await;
    match result {
        Err(ToolCallError::ToolError(message)) => {
            assert!(
                message.contains(needle),
                "{message} does not contain {needle}"
            );
        }
        other => panic!("expected sudo denial containing {needle}, got {other:?}"),
    }
    assert!(fake.run_command_requests().is_empty());
    let calls: Vec<ToolCallContext> = fake.authorize_calls();
    let last_call = calls.last().expect("authorize call");
    assert!(last_call.sudo_requested);
    let inputs = fake.policy_inputs();
    let last_input = inputs.last().expect("policy input");
    assert!(last_input.sudo_requested);
}

#[test]
fn run_command_spec_exposes_optional_boolean_sudo() {
    let spec = run_command_spec();
    let required = spec.input_schema["required"]
        .as_array()
        .expect("required array");
    assert!(!required.iter().any(|item| item == "sudo"));
    let sudo = &spec.input_schema["properties"]["sudo"];
    assert_eq!(sudo["type"], "boolean");
    assert_eq!(sudo["default"], false);
    let description = sudo["description"].as_str().expect("sudo description");
    assert!(
        description.contains("per-call confirmation"),
        "{description}"
    );
    assert!(description.contains("protected hosts"), "{description}");
}

#[tokio::test]
async fn run_command_sudo_defaults_to_false_when_omitted_or_null() {
    for arguments in [
        json!({ "host": "host-1", "command": "id" }),
        json!({ "host": "host-1", "command": "id", "sudo": null }),
    ] {
        let fake = fake_with_host(McpAccessLevel::FullyTrusted);
        call(&fake, "run_command", arguments)
            .await
            .expect("run_command succeeds");
        let requests = fake.run_command_requests();
        assert_eq!(requests.len(), 1);
        assert!(!requests[0].sudo);
        let calls = fake.authorize_calls();
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].sudo_requested);
    }
}

#[tokio::test]
async fn run_command_sudo_rejects_non_boolean_values() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    let result = call(
        &fake,
        "run_command",
        json!({ "host": "host-1", "command": "id", "sudo": "yes" }),
    )
    .await;
    assert_invalid_params(result, "sudo");
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.run_command_requests().is_empty());
}

#[tokio::test]
async fn run_command_sudo_rejects_stdin() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    let result = call(
        &fake,
        "run_command",
        json!({
            "host": "host-1",
            "command": "id",
            "sudo": true,
            "stdin": "input"
        }),
    )
    .await;
    match result {
        Err(ToolCallError::InvalidParams(message)) => {
            assert_eq!(message, "run_command cannot pass stdin when sudo is true.");
        }
        other => panic!("expected invalid params, got {other:?}"),
    }
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.run_command_requests().is_empty());
}

#[tokio::test]
async fn run_command_sudo_rejected_when_global_sudo_is_off() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    fake.set_host_sudo_allowed("host-1", true);
    let connection = ConnectionInfo::default();
    assert_sudo_denied(
        &fake,
        &connection,
        "Global MCP sudo elevation is turned off",
    )
    .await;
}

#[tokio::test]
async fn run_command_sudo_rejected_when_host_sudo_is_off() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    fake.set_capabilities(sudo_enabled());
    let connection = ConnectionInfo::default();
    assert_sudo_denied(&fake, &connection, "not enabled for this host").await;
}

#[tokio::test]
async fn run_command_sudo_rejected_on_protected_host() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    fake.set_capabilities(sudo_enabled());
    fake.set_host_sudo_allowed("host-1", true);
    fake.set_host_protected("host-1", true);
    let connection = ConnectionInfo::default();
    assert_sudo_denied(&fake, &connection, "Protected (production) hosts").await;
}

#[tokio::test]
async fn run_command_sudo_rejected_on_remote_connection() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    fake.set_capabilities(sudo_enabled());
    fake.set_host_sudo_allowed("host-1", true);
    let connection = ConnectionInfo {
        is_remote: true,
        ..ConnectionInfo::default()
    };
    assert_sudo_denied(
        &fake,
        &connection,
        "Remote MCP connections cannot use sudo elevation.",
    )
    .await;
}

#[tokio::test]
async fn run_command_sudo_confirms_every_time_then_runs_after_approval() {
    let fake = fake_with_host(McpAccessLevel::FullyTrusted);
    fake.set_capabilities(sudo_enabled());
    fake.set_host_sudo_allowed("host-1", true);
    let connection = ConnectionInfo::default();
    let arguments = json!({
        "host": "host-1",
        "command": "systemctl restart nginx",
        "sudo": true
    });

    let error = call_with_connection(&fake, &connection, "run_command", arguments.clone())
        .await
        .expect_err("sudo must require confirmation");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(
                message.contains("sudo elevation always requires approval"),
                "{message}"
            );
        }
        other => panic!("expected confirmation tool error, got {other:?}"),
    }
    assert!(fake.run_command_requests().is_empty());

    let calls = fake.authorize_calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].sudo_requested);
    let inputs = fake.policy_inputs();
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].sudo_requested);
    let specs = fake.confirm_specs();
    assert_eq!(specs.len(), 1);
    assert!(specs[0].sudo);
    assert!(!specs[0].temporary_grant_eligible);
    assert_eq!(specs[0].tool_class, ToolClass::Exec);
    assert_eq!(specs[0].host_id.as_deref(), Some("host-1"));

    fake.set_authorization(Authorization::Allow { approved: true });
    let result = call_with_connection(&fake, &connection, "run_command", arguments)
        .await
        .expect("approved sudo command should run");
    assert!(!result.is_error);
    let requests = fake.run_command_requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].sudo);
    assert_eq!(requests[0].command, "systemctl restart nginx");
}
