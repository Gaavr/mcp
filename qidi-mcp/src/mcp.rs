//! MCP server over stdio backed by injected read-only services.

use std::fmt;
use std::io::Write;
use std::path::Path;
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

use crate::comparison::handle_comparison;
use crate::model::{ComparisonRequest, ComparisonResult, Error};
use crate::services::{Composition, PrinterCollaborators, Services};

const PRINTER_STATUS_TOOL: &str = "printer_status";
const BOX_STATUS_TOOL: &str = "box_status";
const PROFILES_LIST_TOOL: &str = "profiles_list";
const PROFILES_COMPARE_TOOL: &str = "profiles_compare";

fn schema_object(value: serde_json::Value) -> Arc<JsonObject> {
    Arc::new(
        value
            .as_object()
            .expect("tool schema is a JSON object")
            .clone(),
    )
}

fn no_argument_schema() -> Arc<JsonObject> {
    schema_object(json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    }))
}

fn selector_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "slicer": {
                "type": "string",
                "enum": ["qidi_studio", "orca_slicer"]
            },
            "kind": {
                "type": "string",
                "enum": ["machine", "process", "filament"]
            },
            "origin": {
                "type": "string",
                "enum": ["bundled", "user"]
            },
            "id": {
                "type": "string"
            }
        },
        "required": ["slicer", "kind", "id"],
        "additionalProperties": false
    })
}

fn comparison_schema() -> Arc<JsonObject> {
    schema_object(json!({
        "type": "object",
        "properties": {
            "left": selector_schema(),
            "right": selector_schema()
        },
        "required": ["left", "right"],
        "additionalProperties": false
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolName {
    PrinterStatus,
    BoxStatus,
    ProfilesList,
    ProfilesCompare,
}

impl ToolName {
    fn parse(name: &str) -> Option<Self> {
        match name {
            PRINTER_STATUS_TOOL => Some(Self::PrinterStatus),
            BOX_STATUS_TOOL => Some(Self::BoxStatus),
            PROFILES_LIST_TOOL => Some(Self::ProfilesList),
            PROFILES_COMPARE_TOOL => Some(Self::ProfilesCompare),
            _ => None,
        }
    }

    fn tool(self) -> Tool {
        match self {
            Self::PrinterStatus => Tool::new(
                PRINTER_STATUS_TOOL,
                "Read the configured printer status.",
                no_argument_schema(),
            ),
            Self::BoxStatus => Tool::new(
                BOX_STATUS_TOOL,
                "Read QIDI Box telemetry from the configured printer.",
                no_argument_schema(),
            ),
            Self::ProfilesList => Tool::new(
                PROFILES_LIST_TOOL,
                "List local QIDI Studio and OrcaSlicer profiles.",
                no_argument_schema(),
            ),
            Self::ProfilesCompare => Tool::new(
                PROFILES_COMPARE_TOOL,
                "Compare two explicitly selected local QIDI Studio or OrcaSlicer presets offline.",
                comparison_schema(),
            ),
        }
    }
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

fn comparison_tool_result(outcome: ComparisonToolOutcome) -> CallToolResult {
    match outcome {
        ComparisonToolOutcome::Comparison(result) => {
            let payload = serde_json::to_value(result).map_err(|_| Error::Internal {
                message: "could not serialize profile comparison".to_string(),
            });
            tool_result_from_payload(payload)
        }
        ComparisonToolOutcome::Error(error) => tool_result_from_payload(Err(error)),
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

    async fn call(
        &self,
        tool: ToolName,
        input: serde_json::Value,
    ) -> Result<CallToolResult, ErrorData> {
        let services = self.services.clone();
        let result = tokio::task::spawn_blocking(move || match tool {
            ToolName::PrinterStatus => {
                let payload = services.printer_status().and_then(|status| {
                    serde_json::to_value(status).map_err(|_| Error::Internal {
                        message: "could not serialize printer status".to_string(),
                    })
                });
                tool_result_from_payload(payload)
            }
            ToolName::BoxStatus => {
                let payload = services.box_status().and_then(|status| {
                    serde_json::to_value(status).map_err(|_| Error::Internal {
                        message: "could not serialize QIDI Box status".to_string(),
                    })
                });
                tool_result_from_payload(payload)
            }
            ToolName::ProfilesList => {
                let payload = services.profiles_list().and_then(|list| {
                    serde_json::to_value(list).map_err(|_| Error::Internal {
                        message: "could not serialize profile listing".to_string(),
                    })
                });
                tool_result_from_payload(payload)
            }
            ToolName::ProfilesCompare => {
                let outcome =
                    if let Some((config_path, collaborators)) = services.comparison_entry() {
                        let mut output = Vec::new();
                        match profiles_compare_tool_entry(
                            &input,
                            config_path,
                            collaborators.clone(),
                            &mut output,
                        ) {
                            Ok(outcome) => outcome,
                            Err(error) => ComparisonToolOutcome::Error(error),
                        }
                    } else {
                        match decode_comparison_request(&input) {
                            Ok(request) => match services.profiles_compare(&request) {
                                Ok(result) => ComparisonToolOutcome::Comparison(result),
                                Err(error) => ComparisonToolOutcome::Error(error),
                            },
                            Err(error) => ComparisonToolOutcome::Error(error),
                        }
                    };
                comparison_tool_result(outcome)
            }
        })
        .await
        .map_err(|_| ErrorData::internal_error("tool execution failed", None))?;
        Ok(result)
    }
}

impl ServerHandler for QidiMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("qidic", env!("CARGO_PKG_VERSION")))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        ToolName::parse(name).map(ToolName::tool)
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(ListToolsResult::with_all_items(vec![
            ToolName::PrinterStatus.tool(),
            ToolName::BoxStatus.tool(),
            ToolName::ProfilesList.tool(),
            ToolName::ProfilesCompare.tool(),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.as_ref();
        let tool = ToolName::parse(name)
            .ok_or_else(|| ErrorData::invalid_params("tool not found", None))?;
        if tool == ToolName::ProfilesCompare {
            let input = serde_json::Value::Object(request.arguments.clone().unwrap_or_default());
            return Ok(self.call(tool, input).await?.into());
        }
        if let Some(arguments) = request.arguments.as_ref()
            && !arguments.is_empty()
        {
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "tool '{name}' does not accept arguments"
            ))])
            .into());
        }
        Ok(self.call(tool, serde_json::Value::Null).await?.into())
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

/// Outcome of one in-process `profiles_compare` MCP tool call.
#[derive(Debug, Clone, PartialEq)]
pub enum ComparisonToolOutcome {
    Comparison(ComparisonResult),
    Error(Error),
}

impl ComparisonToolOutcome {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    pub fn payload(&self) -> serde_json::Value {
        match self {
            Self::Comparison(result) => serde_json::to_value(result)
                .unwrap_or_else(|_| json!({"kind": "internal", "message": "serialization failed"})),
            Self::Error(error) => serde_json::to_value(error)
                .unwrap_or_else(|_| json!({"kind": "internal", "message": "serialization failed"})),
        }
    }
}

/// Decode MCP comparison arguments into typed selectors.
///
/// Rejects roots, paths, URLs, commands and any other unknown fields before
/// any file access.
pub fn decode_comparison_request(input: &serde_json::Value) -> Result<ComparisonRequest, Error> {
    serde_json::from_value(input.clone()).map_err(|_| Error::Preset {
        message: "invalid comparison request: only left and right preset selectors are accepted"
            .to_string(),
    })
}

/// In-process MCP entry point for the `profiles_compare` tool.
///
/// Accepts protocol input arguments and writes the serialized tool payload to
/// the supplied output writer. The shared comparison handler and composition
/// seam are used from the local configuration path.
pub fn profiles_compare_tool_entry(
    input: &serde_json::Value,
    config_path: &Path,
    collaborators: PrinterCollaborators,
    output: &mut dyn Write,
) -> Result<ComparisonToolOutcome, Error> {
    let outcome = match decode_comparison_request(input) {
        Ok(request) => {
            let composition =
                Composition::with_collaborators(config_path.to_path_buf(), collaborators);
            let service = composition.comparison_service();
            match handle_comparison(&service, &request) {
                Ok(result) => ComparisonToolOutcome::Comparison(result),
                Err(error) => ComparisonToolOutcome::Error(error),
            }
        }
        Err(error) => ComparisonToolOutcome::Error(error),
    };
    serde_json::to_writer(&mut *output, &outcome.payload()).map_err(|_| Error::Internal {
        message: "could not serialize comparison tool result".to_string(),
    })?;
    Ok(outcome)
}

/// Production wrapper for the in-process MCP comparison entry point.
///
/// Uses production printer collaborators; the MCP server passes its protocol
/// stream writer.
pub fn profiles_compare_tool_production<W: Write>(
    input: &serde_json::Value,
    config_path: &Path,
    output: &mut W,
) -> Result<ComparisonToolOutcome, Error> {
    profiles_compare_tool_entry(
        input,
        config_path,
        PrinterCollaborators::production(),
        output,
    )
}
