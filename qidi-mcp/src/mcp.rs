//! MCP server over stdio backed by injected read-only services.

use std::fmt;
use std::sync::Arc;

use rmcp::handler::server::common::reject_cursor;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::{QuitReason, RequestContext, ServerInitializeError};
use rmcp::{RoleServer, ServerHandler, ServiceExt};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::model::Error;
use crate::services::Services;

const PRINTER_STATUS_TOOL: &str = "printer_status";
const PROFILES_LIST_TOOL: &str = "profiles_list";

fn no_argument_schema() -> Arc<JsonObject> {
    Arc::new(
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
        .as_object()
        .expect("no-argument schema is a JSON object")
        .clone(),
    )
}

fn printer_status_tool() -> Tool {
    Tool::new(
        PRINTER_STATUS_TOOL,
        "Read the configured printer status.",
        no_argument_schema(),
    )
}

fn profiles_list_tool() -> Tool {
    Tool::new(
        PROFILES_LIST_TOOL,
        "List local QIDI Studio and OrcaSlicer profiles.",
        no_argument_schema(),
    )
}

fn tool_result_from_payload(payload: Result<serde_json::Value, Error>) -> CallToolResult {
    match payload {
        Ok(value) => CallToolResult::structured(value),
        Err(error) => {
            let value = serde_json::to_value(error)
                .unwrap_or_else(|_| json!({"kind": "internal", "message": "serialization failed"}));
            CallToolResult::structured_error(value)
        }
    }
}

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

    fn call(&self, name: &str) -> Result<CallToolResult, ErrorData> {
        let payload = match name {
            PRINTER_STATUS_TOOL => self.services.printer_status().and_then(|status| {
                serde_json::to_value(status).map_err(|_| Error::Internal {
                    message: "could not serialize printer status".to_string(),
                })
            }),
            PROFILES_LIST_TOOL => self.services.profiles_list().and_then(|list| {
                serde_json::to_value(list).map_err(|_| Error::Internal {
                    message: "could not serialize profile listing".to_string(),
                })
            }),
            _ => return Err(ErrorData::invalid_params("tool not found", None)),
        };
        Ok(tool_result_from_payload(payload))
    }
}

impl ServerHandler for QidiMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("qidic", env!("CARGO_PKG_VERSION")))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        match name {
            PRINTER_STATUS_TOOL => Some(printer_status_tool()),
            PROFILES_LIST_TOOL => Some(profiles_list_tool()),
            _ => None,
        }
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(ListToolsResult::with_all_items(vec![
            printer_status_tool(),
            profiles_list_tool(),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.as_ref();
        if name != PRINTER_STATUS_TOOL && name != PROFILES_LIST_TOOL {
            return Err(ErrorData::invalid_params("tool not found", None));
        }
        if let Some(arguments) = request.arguments.as_ref()
            && !arguments.is_empty()
        {
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "tool '{name}' does not accept arguments"
            ))])
            .into());
        }
        Ok(self.call(name)?.into())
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
