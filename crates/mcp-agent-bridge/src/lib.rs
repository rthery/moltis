mod adapter;
pub mod error;

pub use {
    adapter::{
        McpCall, McpCallGate, McpPrivateGate, McpToolAdapter, set_call_gate, set_prepared_tools,
        set_private_gate, set_read_only_tools, sync_mcp_tools,
    },
    error::Error,
};
