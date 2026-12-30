use serde_json::{Value, json};

use super::*;

fn prompt_text(result: &Value) -> &str {
    result["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt text")
}

#[test]
fn static_prompts_declare_the_four_diagnostic_templates() {
    let prompts = static_prompts();
    assert_eq!(prompts.len(), 4);
    let names: Vec<&str> = prompts
        .iter()
        .filter_map(|prompt| prompt["name"].as_str())
        .collect();
    assert!(names.contains(&"diagnose_disk_full"));
    assert!(names.contains(&"check_service_health"));
    assert!(names.contains(&"analyze_terminal_error"));
    assert!(names.contains(&"run_approved_snippet"));

    let disk = prompts
        .iter()
        .find(|prompt| prompt["name"] == "diagnose_disk_full")
        .expect("disk prompt");
    assert_eq!(disk["arguments"][0]["name"], "host");
    assert_eq!(disk["arguments"][0]["required"], true);
    assert_eq!(disk["arguments"][1]["name"], "path");
    assert_eq!(disk["arguments"][1]["required"], false);

    let service = prompts
        .iter()
        .find(|prompt| prompt["name"] == "check_service_health")
        .expect("service prompt");
    assert_eq!(service["arguments"][0]["required"], true);
    assert_eq!(service["arguments"][1]["name"], "service");
    assert_eq!(service["arguments"][1]["required"], true);

    let terminal = prompts
        .iter()
        .find(|prompt| prompt["name"] == "analyze_terminal_error")
        .expect("terminal prompt");
    assert_eq!(terminal["arguments"][0]["name"], "session");
    assert_eq!(terminal["arguments"][0]["required"], false);

    let snippet = prompts
        .iter()
        .find(|prompt| prompt["name"] == "run_approved_snippet")
        .expect("snippet prompt");
    assert_eq!(snippet["arguments"][0]["required"], true);
    assert_eq!(snippet["arguments"][1]["name"], "query");
    assert_eq!(snippet["arguments"][1]["required"], false);
}

#[test]
fn get_prompt_renders_valid_requests_with_real_mcp_guidance() {
    let disk = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": { "host": "host-1", "path": "/var" }
    })))
    .expect("disk prompt renders");
    assert!(
        !disk["description"]
            .as_str()
            .expect("description")
            .is_empty()
    );
    assert_eq!(disk["messages"][0]["role"], "user");
    assert_eq!(disk["messages"][0]["content"]["type"], "text");
    let text = prompt_text(&disk);
    assert!(text.contains("tterm://hosts/host-1/metrics"), "{text}");
    assert!(text.contains("host_metrics"), "{text}");
    assert!(text.contains("run_command"), "{text}");
    assert!(text.contains("stage_command"), "{text}");
    assert!(text.contains("/var"), "{text}");

    let service = get_prompt(Some(&json!({
        "name": "check_service_health",
        "arguments": { "host": "host-1", "service": "sshd" }
    })))
    .expect("service prompt renders");
    let text = prompt_text(&service);
    assert!(text.contains("sshd"), "{text}");
    assert!(text.contains("host_metrics"), "{text}");
    assert!(text.contains("stage_command"), "{text}");

    let terminal = get_prompt(Some(&json!({
        "name": "analyze_terminal_error"
    })))
    .expect("terminal prompt renders with default session");
    let text = prompt_text(&terminal);
    assert!(text.contains("\"current\""), "{text}");
    assert!(text.contains("read_session"), "{text}");
    assert!(text.contains("search_session_logs"), "{text}");
    assert!(text.contains("stage_command"), "{text}");

    let snippet = get_prompt(Some(&json!({
        "name": "run_approved_snippet",
        "arguments": { "host": "host-1", "query": "disk" }
    })))
    .expect("snippet prompt renders");
    let text = prompt_text(&snippet);
    assert!(text.contains("list_snippets"), "{text}");
    assert!(text.contains("run_snippet"), "{text}");
    assert!(text.contains("disk"), "{text}");
    assert!(text.contains("stage_command"), "{text}");
}

#[test]
fn get_prompt_rejects_missing_empty_unknown_and_unsafe_arguments() {
    for params in [
        None,
        Some(json!({})),
        Some(json!({ "name": "" })),
        Some(json!({ "name": 1 })),
        Some(json!("not-an-object")),
    ] {
        let error = get_prompt(params.as_ref()).expect_err("invalid params");
        assert_eq!(error.code, -32602);
    }

    let unknown =
        get_prompt(Some(&json!({ "name": "no_such_prompt" }))).expect_err("unknown prompt");
    assert_eq!(unknown.code, -32602);

    let missing = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": {}
    })))
    .expect_err("missing host");
    assert_eq!(missing.code, -32602);

    let empty = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": { "host": "" }
    })))
    .expect_err("empty host");
    assert_eq!(empty.code, -32602);

    let non_object = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": "host-1"
    })))
    .expect_err("arguments must be an object");
    assert_eq!(non_object.code, -32602);

    let non_string = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": { "host": 7 }
    })))
    .expect_err("argument values must be strings");
    assert_eq!(non_string.code, -32602);

    for bad in ["host\u{0}", "host\u{1b}", "host\tname", "host\r\nname"] {
        let error = get_prompt(Some(&json!({
            "name": "diagnose_disk_full",
            "arguments": { "host": bad }
        })))
        .expect_err("control characters are rejected");
        assert_eq!(error.code, -32602);
    }

    let newline = get_prompt(Some(&json!({
        "name": "diagnose_disk_full",
        "arguments": { "host": "host-1\nsecond" }
    })))
    .expect("newline is allowed");
    assert!(prompt_text(&newline).contains("second"));
}
