mod adapter;
pub mod error;

pub use {
    adapter::{McpCallGate, McpToolAdapter, set_call_gate, sync_mcp_tools},
    error::Error,
};
