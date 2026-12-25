//! The MCP protocol, with the official Rust SDK, over standard input and output.

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use super::config::Tool as Permission;
use super::service::{LIST_CONNECTIONS, Service};

#[derive(Clone)]
pub struct Handler(pub Arc<Service>);

const INSTRUCTIONS: &str = "Teiú Studio gives access to the databases its user allowed. Call \
    list_connections first: it says which connections there are and what may be done on each. \
    Reads are read-only. Some calls wait for the user to approve them.";

fn tool(name: &'static str, description: &'static str, schema: Value) -> Tool {
    let Value::Object(schema) = schema else {
        unreachable!("every schema is an object");
    };
    Tool::new(name, description, Arc::new(schema))
        .with_annotations(ToolAnnotations::new().read_only(true))
}

/// Only what is implemented: a tool that is listed works.
fn tools() -> Vec<Tool> {
    let connection = json!({ "type": "string", "description": "From list_connections" });
    let text = |description: &str| json!({ "type": "string", "description": description });
    vec![
        tool(
            LIST_CONNECTIONS,
            "The connections you were given, their engine and the tools you may use on each.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        ),
        tool(
            Permission::DescribeSchema.name(),
            "Tables and their columns. For MongoDB: databases and collections, or the fields and \
             indexes of one collection. For Redis: keys and their types.",
            json!({
                "type": "object",
                "properties": {
                    "connection": connection,
                    "schema": text("Only this schema or keyspace"),
                    "table": text("Only this table"),
                    "database": text("MongoDB: the database"),
                    "collection": text("MongoDB: describe this collection of `database`"),
                    "pattern": text("Redis: only keys that match, such as user:*"),
                },
                "required": ["connection"],
                "additionalProperties": false,
            }),
        ),
        tool(
            Permission::RunRead.name(),
            "Reads data. SQL engines and Cassandra: one SELECT in `query`, without comments, \
             calling only built-in functions. Redis: one command that reads keys, in `query`. \
             MongoDB: a `find`.",
            json!({
                "type": "object",
                "properties": {
                    "connection": connection,
                    "query": text("A SELECT, or a Redis command"),
                    "find": {
                        "type": "object",
                        "description": "MongoDB only",
                        "properties": {
                            "database": text("Database"),
                            "collection": text("Collection"),
                            "filter": text("Extended JSON, such as {\"stock\": {\"$gt\": 0}}"),
                            "sort": text("Extended JSON, such as {\"name\": 1}"),
                            "projection": text("Extended JSON, such as {\"name\": 1}"),
                            "skip": { "type": "integer", "minimum": 0 },
                        },
                        "required": ["database", "collection"],
                        "additionalProperties": false,
                    },
                },
                "required": ["connection"],
                "additionalProperties": false,
            }),
        ),
    ]
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "teiu-studio",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let result = match self.0.call(&request.name, arguments).await {
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        };
        Ok(result.into())
    }
}

/// Serves until the client closes the stream.
pub async fn serve<R, W>(service: Arc<Service>, input: R, output: W) -> std::io::Result<()>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let running = Handler(service)
        .serve((input, output))
        .await
        .map_err(std::io::Error::other)?;
    running.waiting().await.map_err(std::io::Error::other)?;
    Ok(())
}
