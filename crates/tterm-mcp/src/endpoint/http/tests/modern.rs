//! Cross-request job ownership, quotas and live Streamable HTTP tests.

use super::*;

fn tool(server: &TestServer, name: &str, args: Value) -> Value {
    server
        .post_json(&call_request(1, name, args, Some(modern_meta())), &[])
        .json()["result"]
        .clone()
}

#[test]
fn jobs_follow_the_authenticated_listener_across_posts_and_stop_on_rotation() {
    let fake = FakeBackend::new();
    fake.set_hold_jobs(true);
    let mut first = TestServer::with_backend(fake.clone(), McpLimits::default());
    let other = TestServer::with_backend(fake.clone(), McpLimits::default());
    let list = first
        .post_json(
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":modern_meta()}}),
            &[],
        )
        .json();
    for name in tterm_core::mcp::JOB_TOOL_NAMES {
        assert!(
            list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == name)
        );
    }
    let args = json!({"host":"host-1","command":"build"});
    let started = tool(&first, "start_job", args.clone());
    let id = started["structuredContent"]["job_id"].as_str().unwrap();
    let job = json!({"job_id":id});
    assert_eq!(fake.cancelled_jobs(), 0);
    for name in ["get_job", "cancel_job"] {
        assert_eq!(tool(&other, name, job.clone())["isError"], true);
    }
    fake.push_job_output(id, "progress", "").unwrap();
    let poll = tool(&first, "get_job", job.clone());
    assert_eq!(poll["structuredContent"]["stdout"], "progress");
    assert_eq!(
        tool(&first, "cancel_job", job)["structuredContent"]["status"],
        "cancelled"
    );
    let other_job = tool(&other, "start_job", args.clone());
    let live = tool(&first, "start_job", args);
    assert!(live["structuredContent"]["job_id"].is_string());
    first.server.stop();
    assert_eq!(fake.cancelled_jobs(), 2);
    assert_eq!(
        tool(&other, "get_job", other_job["structuredContent"].clone())["structuredContent"]["status"],
        "running"
    );
}
