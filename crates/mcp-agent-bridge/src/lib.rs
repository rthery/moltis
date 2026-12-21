mod adapter;
pub mod error;

pub use {
    adapter::{McpCall, McpCallGate, McpToolAdapter, set_call_gate, sync_mcp_tools},
    error::Error,
};
