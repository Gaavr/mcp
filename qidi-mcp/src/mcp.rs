//! MCP server over stdio backed by injected read-only services.

use std::fmt;

use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::{QuitReason, ServerInitializeError};
use rmcp::{ServerHandler, ServiceExt};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::services::Services;

/// MCP handler that holds injected services for its tools.
pub struct QidiMcpServer {
    services: Services,
}

impl QidiMcpServer {
    pub fn new(services: Services) -> Self {
        Self { services }
    }

    pub fn services(&self) -> &Services {
        &self.services
    }
}

impl ServerHandler for QidiMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::default())
            .with_server_info(Implementation::new("qidic", env!("CARGO_PKG_VERSION")))
    }
}

/// Transport or lifecycle failure of the MCP server.
#[derive(Debug)]
pub enum ServeError {
    Initialize(Box<ServerInitializeError>),
    Task(tokio::task::JoinError),
    Stopped(QuitReason),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Initialize(error) => write!(f, "MCP initialization failed: {error}"),
            Self::Task(error) => write!(f, "MCP server task failed: {error}"),
            Self::Stopped(reason) => write!(f, "MCP server stopped unexpectedly: {reason:?}"),
        }
    }
}

impl std::error::Error for ServeError {}

/// Serve the MCP protocol on the process standard streams.
///
/// Only MCP messages are written to stdout. EOF on stdin ends the server
/// cleanly, including when it arrives before initialization.
pub async fn serve_stdio(services: Services) -> Result<(), ServeError> {
    let (reader, writer) = rmcp::transport::stdio_pipes();
    serve_with(services, reader, writer).await
}

/// Serve the MCP protocol on any asynchronous byte streams.
pub async fn serve_with<R, W>(services: Services, reader: R, writer: W) -> Result<(), ServeError>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let server = QidiMcpServer::new(services);
    let running = match server.serve((reader, writer)).await {
        Ok(running) => running,
        Err(ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
        Err(error) => return Err(ServeError::Initialize(Box::new(error))),
    };

    match running.waiting().await {
        Ok(QuitReason::Closed | QuitReason::Cancelled) => Ok(()),
        Ok(QuitReason::JoinError(error)) => Err(ServeError::Task(error)),
        Ok(reason) => Err(ServeError::Stopped(reason)),
        Err(error) => Err(ServeError::Task(error)),
    }
}
