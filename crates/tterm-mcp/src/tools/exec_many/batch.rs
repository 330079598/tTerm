//! Authorization, bounded concurrent execution, per-host audit and rendering
//! for `run_command_many`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tterm_core::mcp::audit::{AuditAuthorization, AuditRecordInput, AuditResult};
use tterm_core::mcp::{TOOL_RUN_COMMAND_MANY, ToolClass};
use tterm_core::remote_exec::ExecRequest;

use super::super::access::CheckedCall;
use super::super::exec::ExecToolResult;
use super::{AuditCapture, BatchArgs, HostRef, TargetEntry};
use crate::backend::{Authorization, CancelToken, ConnectionInfo, McpBackend, ToolCallContext};

const CANCELLED_MESSAGE: &str = "The operation was cancelled.";
const NEEDS_CONFIRM_MESSAGE: &str = "This operation needs the user's confirmation in tTerm, which is not available on this connection.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BatchStatus {
    Ok,
    Error,
    Denied,
    TimedOut,
    Cancelled,
}

impl BatchStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Denied => "denied",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BatchHostResult {
    selector: String,
    host: Option<HostRef>,
    status: BatchStatus,
    exit_status: Option<u32>,
    signal: Option<String>,
    timed_out: bool,
    stdout: String,
    stderr: String,
    stdout_truncated: bool,
    stderr_truncated: bool,
    duration_ms: u64,
    error: Option<String>,
}

impl BatchHostResult {
    fn simple(
        selector: String,
        host: Option<HostRef>,
        status: BatchStatus,
        error: Option<String>,
    ) -> Self {
        Self {
            selector,
            host,
            status,
            exit_status: None,
            signal: None,
            timed_out: status == BatchStatus::TimedOut,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            duration_ms: 0,
            error,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BatchSummary {
    total: usize,
    succeeded: usize,
    failed: usize,
    denied: usize,
    timed_out: usize,
    cancelled: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BatchResult {
    results: Vec<BatchHostResult>,
    summary: BatchSummary,
}

struct ApprovedTarget {
    checked: CheckedCall,
    index: usize,
    selector: String,
    host: HostRef,
    approved: bool,
}

struct HostAudit {
    host: HostRef,
    arguments: Value,
    authorization: AuditAuthorization,
    deny_reason: Option<String>,
    result: AuditResult,
    error_text: Option<String>,
    exit_status: Option<i64>,
    output_text: Option<String>,
    duration_ms: i64,
}

struct DenyInfo {
    status: BatchStatus,
    authorization: AuditAuthorization,
    audit_result: AuditResult,
    reason: String,
}

impl DenyInfo {
    fn denied(reason: String) -> Self {
        Self {
            status: BatchStatus::Denied,
            authorization: AuditAuthorization::Denied,
            audit_result: AuditResult::Denied,
            reason,
        }
    }
}

pub(super) async fn run_batch(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    args: &BatchArgs,
    entries: Vec<TargetEntry>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<BatchResult, crate::tools::ToolCallError> {
    let auth_arguments = json!({
        "command": args.command,
        "cwd": args.cwd,
        "timeout_secs": args.timeout_secs,
        "stdin": args.stdin
    });
    let mut results: Vec<Option<BatchHostResult>> = (0..entries.len()).map(|_| None).collect();
    let mut approved = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        let target = match entry {
            TargetEntry::Unresolved { selector, error } => {
                results[index] = Some(BatchHostResult::simple(
                    selector,
                    None,
                    BatchStatus::Error,
                    Some(error),
                ));
                continue;
            }
            TargetEntry::Resolved(target) => target,
        };
        if cancel.is_cancelled() {
            results[index] = Some(BatchHostResult::simple(
                target.selector,
                Some(target.host),
                BatchStatus::Cancelled,
                Some(CANCELLED_MESSAGE.to_string()),
            ));
            continue;
        }
        let call = ToolCallContext {
            tool_name: TOOL_RUN_COMMAND_MANY.to_string(),
            tool_class: ToolClass::Exec,
            host_id: Some(target.host.id.clone()),
            host_name: Some(target.host.name.clone()),
            arguments: auth_arguments.clone(),
            connection: connection.clone(),
            write_preview: None,
            session_preview: None,
            transfer_preview: None,
            sudo_requested: false,
            call_id: capture.call_id(),
        };
        let info = match CheckedCall::new(backend, call).await {
            Err(reason) => DenyInfo::denied(reason),
            Ok(checked) => match backend.authorize(&checked.call, &cancel).await {
                Ok(Authorization::Allow {
                    approved: approved_now,
                }) => {
                    approved.push(ApprovedTarget {
                        checked,
                        index,
                        selector: target.selector,
                        host: target.host,
                        approved: approved_now,
                    });
                    continue;
                }
                Ok(Authorization::TimedOut(reason)) => DenyInfo {
                    status: BatchStatus::TimedOut,
                    authorization: AuditAuthorization::TimedOut,
                    audit_result: AuditResult::TimedOut,
                    reason,
                },
                Ok(Authorization::NeedsConfirm(reason)) if reason.trim().is_empty() => {
                    DenyInfo::denied(NEEDS_CONFIRM_MESSAGE.into())
                }
                Ok(Authorization::Deny(reason) | Authorization::NeedsConfirm(reason)) => {
                    DenyInfo::denied(reason)
                }
                Err(message) => return Err(crate::tools::ToolCallError::tool(message)),
            },
        };
        deny_target(
            backend,
            connection,
            &mut results[index],
            target,
            &auth_arguments,
            info,
        )
        .await;
        capture.skip_outer_audit = true;
    }
    let executed_count = approved.len();
    execute_targets(
        backend,
        connection,
        args,
        &auth_arguments,
        approved,
        &mut results,
        cancel,
    )
    .await;
    if executed_count > 0 {
        capture.skip_outer_audit = true;
    }
    let results: Vec<BatchHostResult> = results.into_iter().flatten().collect();
    let summary = summarize(&results);
    Ok(BatchResult { results, summary })
}

async fn deny_target(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    slot: &mut Option<BatchHostResult>,
    target: super::ResolvedTarget,
    auth_arguments: &Value,
    info: DenyInfo,
) {
    *slot = Some(BatchHostResult::simple(
        target.selector,
        Some(target.host.clone()),
        info.status,
        Some(info.reason.clone()),
    ));
    record_host_audit(
        backend,
        connection,
        HostAudit {
            host: target.host,
            arguments: auth_arguments.clone(),
            authorization: info.authorization,
            deny_reason: Some(info.reason.clone()),
            result: info.audit_result,
            error_text: Some(info.reason),
            exit_status: None,
            output_text: None,
            duration_ms: 0,
        },
    )
    .await;
}

struct ExecutedTarget {
    denied: bool,
    target: ApprovedTarget,
    outcome: Result<ExecToolResult, String>,
    cancelled: bool,
    elapsed_ms: u64,
}

async fn execute_targets(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    args: &BatchArgs,
    auth_arguments: &Value,
    approved: Vec<ApprovedTarget>,
    results: &mut [Option<BatchHostResult>],
    cancel: CancelToken,
) {
    // The executor applies its limit independently to stdout and stderr.
    // Both also appear in structured and human-readable output.
    let per_host = tterm_core::remote_exec::MAX_MAX_OUTPUT_BYTES / (2 * approved.len().max(1));
    let semaphore = Arc::new(Semaphore::new(args.max_concurrency));
    let futures = approved.into_iter().map(|target| {
        let semaphore = Arc::clone(&semaphore);
        let cancel = cancel.clone();
        let request = ExecRequest {
            host_id: target.host.id.clone(),
            command: args.command.clone(),
            cwd: args.cwd.clone(),
            timeout_secs: Some(args.timeout_secs),
            max_output_bytes: Some(args.max_output_bytes.min(per_host)),
            stdin: args.stdin.clone(),
            sudo: false,
            ..ExecRequest::default()
        };
        async move {
            let Ok(_permit) = semaphore.acquire().await else {
                return ExecutedTarget {
                    denied: false,
                    target,
                    outcome: Err("The batch was closed.".to_string()),
                    cancelled: false,
                    elapsed_ms: 0,
                };
            };
            if cancel.is_cancelled() {
                return ExecutedTarget {
                    denied: false,
                    target,
                    outcome: Err(CANCELLED_MESSAGE.to_string()),
                    cancelled: true,
                    elapsed_ms: 0,
                };
            }
            if let Err(reason) = target.checked.verify(backend, target.approved).await {
                return ExecutedTarget {
                    denied: true,
                    target,
                    outcome: Err(reason),
                    cancelled: false,
                    elapsed_ms: 0,
                };
            }
            let started = Instant::now();
            let outcome = backend
                .run_command(request, cancel.clone(), connection)
                .await;
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let cancelled = cancel.is_cancelled();
            ExecutedTarget {
                denied: false,
                target,
                outcome,
                cancelled,
                elapsed_ms,
            }
        }
    });
    for item in JoinAll::new(futures).await {
        let result = build_executed_result(&item);
        let authorization = if item.denied {
            AuditAuthorization::Denied
        } else if item.target.approved {
            AuditAuthorization::AllowedAfterApproval
        } else {
            AuditAuthorization::Allowed
        };
        let output_text = match &item.outcome {
            Ok(_) => Some(render_single(&result)),
            Err(_) => None,
        };
        let duration_ms = match &item.outcome {
            Ok(exec) => i64::try_from(exec.duration_ms).unwrap_or(i64::MAX),
            Err(_) => i64::try_from(item.elapsed_ms).unwrap_or(i64::MAX),
        };
        let audit_result = match result.status {
            BatchStatus::Ok => AuditResult::Success,
            BatchStatus::Denied => AuditResult::Denied,
            BatchStatus::TimedOut => AuditResult::TimedOut,
            _ => AuditResult::Failure,
        };
        record_host_audit(
            backend,
            connection,
            HostAudit {
                host: item.target.host.clone(),
                arguments: auth_arguments.clone(),
                authorization,
                deny_reason: if item.denied {
                    result.error.clone()
                } else {
                    None
                },
                result: audit_result,
                error_text: result.error.clone(),
                exit_status: result.exit_status.map(i64::from),
                output_text,
                duration_ms,
            },
        )
        .await;
        results[item.target.index] = Some(result);
    }
}

fn build_executed_result(item: &ExecutedTarget) -> BatchHostResult {
    let selector = item.target.selector.clone();
    let host = Some(item.target.host.clone());
    match &item.outcome {
        Ok(exec) => BatchHostResult {
            selector,
            host,
            status: if exec.timed_out {
                BatchStatus::TimedOut
            } else {
                BatchStatus::Ok
            },
            exit_status: exec.exit_status,
            signal: exec.signal.clone(),
            timed_out: exec.timed_out,
            stdout: exec.stdout.clone(),
            stderr: exec.stderr.clone(),
            stdout_truncated: exec.stdout_truncated,
            stderr_truncated: exec.stderr_truncated,
            duration_ms: exec.duration_ms,
            error: None,
        },
        Err(message) => {
            let status = if item.denied {
                BatchStatus::Denied
            } else if item.cancelled {
                BatchStatus::Cancelled
            } else {
                BatchStatus::Error
            };
            let result = BatchHostResult::simple(selector, host, status, Some(message.clone()));
            BatchHostResult {
                duration_ms: item.elapsed_ms,
                ..result
            }
        }
    }
}

async fn record_host_audit(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    audit: HostAudit,
) {
    let record = AuditRecordInput {
        created_at_ms: tterm_core::ssh::store::now_unix_ms(),
        connection_id: connection.connection_id.clone(),
        client_name: connection.client_name.clone(),
        client_version: connection.client_version.clone(),
        parent_name: connection.parent_name.clone(),
        is_remote: connection.is_remote,
        remote_addr: connection.remote_addr.clone(),
        tool: TOOL_RUN_COMMAND_MANY.to_string(),
        host_id: Some(audit.host.id),
        host_name: Some(audit.host.name),
        arguments: audit.arguments,
        authorization: audit.authorization,
        deny_reason: audit.deny_reason,
        result: audit.result,
        error_text: audit.error_text,
        exit_status: audit.exit_status,
        output_text: audit.output_text,
        duration_ms: audit.duration_ms,
    };
    backend.record_audit(record).await;
}

fn summarize(results: &[BatchHostResult]) -> BatchSummary {
    let mut summary = BatchSummary {
        total: results.len(),
        succeeded: 0,
        failed: 0,
        denied: 0,
        timed_out: 0,
        cancelled: 0,
    };
    for item in results {
        match item.status {
            BatchStatus::Ok => summary.succeeded += 1,
            BatchStatus::Error => summary.failed += 1,
            BatchStatus::Denied => summary.denied += 1,
            BatchStatus::TimedOut => summary.timed_out += 1,
            BatchStatus::Cancelled => summary.cancelled += 1,
        }
    }
    summary
}

pub(super) fn render_many(batch: &BatchResult) -> String {
    let mut lines = vec![format!(
        "Ran command on {} targets: {} succeeded, {} failed, {} denied, {} timed out, {} cancelled.",
        batch.summary.total,
        batch.summary.succeeded,
        batch.summary.failed,
        batch.summary.denied,
        batch.summary.timed_out,
        batch.summary.cancelled
    )];
    for item in &batch.results {
        lines.push(render_single(item));
    }
    lines.join("\n")
}

fn render_single(item: &BatchHostResult) -> String {
    let label = item
        .host
        .as_ref()
        .map(|host| format!("{} ({})", host.name, host.id))
        .unwrap_or_else(|| item.selector.clone());
    let mut lines = vec![format!("--- {label}: {} ---", item.status.as_str())];
    if let Some(error) = &item.error {
        lines.push(format!("error: {error}"));
    }
    if let Some(exit_status) = item.exit_status {
        lines.push(format!("exit status: {exit_status}"));
    }
    if let Some(signal) = &item.signal {
        lines.push(format!("signal: {signal}"));
    }
    if item.timed_out {
        lines.push("timed out".to_string());
    }
    if item.stdout_truncated {
        lines.push("stdout was truncated in the middle.".to_string());
    }
    lines.push("--- stdout (untrusted remote output) ---".to_string());
    lines.push(item.stdout.clone());
    if item.stderr_truncated {
        lines.push("stderr was truncated in the middle.".to_string());
    }
    lines.push("--- stderr (untrusted remote output) ---".to_string());
    lines.push(item.stderr.clone());
    lines.push("--- end ---".to_string());
    lines.join("\n")
}

struct JoinAll<F: Future> {
    pending: Vec<Option<Pin<Box<F>>>>,
    results: Vec<Option<F::Output>>,
}

impl<F: Future> JoinAll<F> {
    fn new(futures: impl IntoIterator<Item = F>) -> Self {
        let pending: Vec<Option<Pin<Box<F>>>> = futures
            .into_iter()
            .map(|future| Some(Box::pin(future)))
            .collect();
        let results = (0..pending.len()).map(|_| None).collect();
        Self { pending, results }
    }
}

impl<F: Future> Future for JoinAll<F>
where
    F::Output: Unpin,
{
    type Output = Vec<F::Output>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let mut remaining = 0;
        for (index, slot) in this.pending.iter_mut().enumerate() {
            let Some(future) = slot else {
                continue;
            };
            match future.as_mut().poll(cx) {
                Poll::Ready(output) => {
                    this.results[index] = Some(output);
                    *slot = None;
                }
                Poll::Pending => remaining += 1,
            }
        }
        if remaining == 0 {
            Poll::Ready(this.results.iter_mut().filter_map(Option::take).collect())
        } else {
            Poll::Pending
        }
    }
}
