use std::error::Error as StdError;

use moltis_common::FromMessage;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),
    #[error(transparent)]
    SerdeJson(#[from] serde_json::Error),
    #[error(transparent)]
    UrlParse(#[from] url::ParseError),
    #[error(transparent)]
    Transport(#[from] crate::types::McpTransportError),
    #[error(transparent)]
    Manager(#[from] crate::types::McpManagerError),
    /// The tool ran and answered with an error.
    #[error("MCP tool error: {0}")]
    Tool(String),
    /// The call never left for the server.
    #[error("{0}")]
    NotSent(String),
    #[error("{message}")]
    Message { message: String },
    #[error("{context}: {source}")]
    External {
        context: String,
        #[source]
        source: Box<dyn StdError + Send + Sync>,
    },
}

impl Error {
    /// Whether the outcome is known: the server turned the call down, or never got it. After a
    /// timeout or a lost connection, nobody knows if the tool ran.
    #[must_use]
    pub fn is_known(&self) -> bool {
        use crate::types::McpTransportError::{JsonRpcError, SessionLost, Unauthorized};
        // Parse error, invalid request, unknown method, invalid arguments: nothing ran.
        let turned_down = |code| matches!(code, -32700 | -32602..=-32600);
        match self {
            Self::Tool(_) | Self::NotSent(_) | Self::Manager(_) => true,
            Self::Transport(Unauthorized { .. } | SessionLost) => true,
            Self::Transport(JsonRpcError { code, .. }) => turned_down(*code),
            _ => false,
        }
    }

    #[must_use]
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message {
            message: message.into(),
        }
    }

    #[must_use]
    pub fn external<E>(context: impl Into<String>, source: E) -> Self
    where
        E: StdError + Send + Sync + 'static,
    {
        Self::External {
            context: context.into(),
            source: Box::new(source),
        }
    }
}

impl FromMessage for Error {
    fn from_message(message: String) -> Self {
        Self::Message { message }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

moltis_common::impl_context!();
