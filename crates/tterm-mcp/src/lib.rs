//! In-house MCP protocol, server and tool registry.
//!
//! The crate speaks newline-delimited JSON-RPC over any async reader and
//! writer, hosts the local application endpoint and implements the `--mcp`
//! stdio bridge. It does not touch GPUI or open SSH connections; the
//! application injects an `McpBackend` for every capability.

pub mod backend;
/// The `--mcp` bridge: endpoint discovery, hello and offline behavior.
pub mod bridge;
/// The application-side local MCP endpoint and its discovery file.
pub mod endpoint;
/// Static MCP prompt templates and prompt rendering.
pub mod prompts;
/// MCP protocol messages, JSON-RPC framing and version negotiation.
pub mod protocol;
/// Read-only MCP resources over granted hosts, snippets, metrics and sessions.
pub mod resources;
/// Connection lifecycle, dispatch, cancellation and concurrency limits.
pub mod server;
/// Phase 1 tool schemas, argument validation and backend calls.
pub mod tools;

#[cfg(test)]
mod test_support;
