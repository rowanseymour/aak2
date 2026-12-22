//! Serves a program's tools over the [Model Context Protocol], through
//! [rmcp] on a thread of its own, since Bevy runs no async runtime: on stdin
//! and stdout ([`serve_stdio`]), for a client that starts the program, or
//! over Streamable HTTP on a port of this machine ([`serve_http`]), for one
//! that attaches to it running. What's offered comes from [`Tools`], whose
//! calls run in turn, off the runtime, so they may block until answered.
//!
//! There's no authentication: the port takes connections from this machine
//! only, and refuses requests from a web page other than a local one, by
//! their `Origin` and `Host`, so a site can't reach it by rebinding its name
//! to here.
//!
//! [Model Context Protocol]: https://modelcontextprotocol.io

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::Value;

/// What a program offers over MCP.
pub(crate) trait Tools: Send + Sync + 'static {
    /// What the program is called, for clients to show.
    fn name(&self) -> &str;
    /// What the model is told of how to use the tools.
    fn instructions(&self) -> &str;
    fn tools(&self) -> Vec<Tool>;
    /// Calls a tool [`Tools::tools`] lists with its arguments, waiting for
    /// what it comes to.
    fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult;
    /// The client on stdin and stdout has gone.
    fn closed(&self) {}
}

/// Answers what the client on stdin asks, telling `tools` once it's gone.
/// Stdout carries only the protocol from here on, so whatever else the
/// program says goes to stderr.
pub(crate) fn serve_stdio(tools: Arc<dyn Tools>) {
    std::thread::spawn(move || {
        let served = runtime().block_on(async {
            let running = Handler(tools.clone()).serve(rmcp::transport::stdio()).await;
            let running = running.map_err(|e| e.to_string())?;
            running.waiting().await.map_err(|e| e.to_string())?;
            Ok::<_, String>(())
        });
        if let Err(e) = served {
            bevy::log::error!("mcp: {e}");
        }
        tools.closed();
    });
}

/// Answers what's asked on `port` of this machine, any port if it's 0, each
/// of `served` at its path; where it listens.
pub(crate) fn serve_http(
    port: u16,
    served: Vec<(&'static str, Arc<dyn Tools>)>,
) -> Result<SocketAddr, String> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map_err(|e| format!("mcp port {port}: {e}"))?;
    let at = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let local = ["localhost", "127.0.0.1", "[::1]"];
    let origins = (local.iter()).flat_map(|h| [format!("http://{h}:*"), format!("https://{h}:*")]);
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_origins(origins)
        .enforce_origin_validation();
    let router = (served.into_iter()).fold(axum::Router::new(), |router, (path, tools)| {
        let service = StreamableHttpService::new(
            move || Ok(Handler(tools.clone())),
            Arc::new(LocalSessionManager::default()),
            config.clone(),
        );
        router.route_service(path, service)
    });
    std::thread::spawn(move || {
        let served = runtime().block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            axum::serve(listener, router).await
        });
        if let Err(e) = served {
            bevy::log::error!("mcp: {e}");
        }
    });
    Ok(at)
}

fn runtime() -> tokio::runtime::Runtime {
    (tokio::runtime::Builder::new_current_thread().enable_all())
        .build()
        .expect("a runtime starts")
}

/// A tool for each of the variants of an enum tagged by `tag`, as serde
/// writes `#[serde(tag = "...")]`, such as a request: named by its tag,
/// described by its doc comment, and taking its fields.
pub(crate) fn variants<T: schemars::JsonSchema>(tag: &str) -> Vec<Tool> {
    let schema = schema::<T>();
    let each = schema.get("oneOf").and_then(Value::as_array);
    let each = each.into_iter().flatten().filter_map(Value::as_object);
    let tool = |variant: &JsonObject| {
        let mut input = variant.clone();
        let description = input.remove("description");
        let properties = input.get_mut("properties")?.as_object_mut()?;
        let tagged = properties.remove(tag)?;
        let name = tagged.get("const").and_then(Value::as_str)?.to_string();
        if let Some(Value::Array(required)) = input.get_mut("required") {
            required.retain(|r| r != tag);
        }
        let description = description.as_ref().and_then(Value::as_str).unwrap_or("");
        Some(Tool::new(name, unlinked(description), input))
    };
    each.filter_map(tool).collect()
}

/// A self-contained JSON schema of `T`, without the keywords clients
/// differ on: `$schema`, and formats beyond JSON's own types, such as
/// `uint32`.
pub(crate) fn schema<T: schemars::JsonSchema>() -> JsonObject {
    generated::<T>(schemars::generate::SchemaSettings::draft2020_12())
}

/// The [`schema`] of `T` as it's answered with, where what it can leave
/// out isn't required.
pub(crate) fn answered<T: schemars::JsonSchema>() -> JsonObject {
    generated::<T>(schemars::generate::SchemaSettings::draft2020_12().for_serialize())
}

fn generated<T: schemars::JsonSchema>(settings: schemars::generate::SchemaSettings) -> JsonObject {
    let settings = settings.with(|s| {
        s.inline_subschemas = true;
        s.meta_schema = None;
    });
    let mut schema = settings
        .into_generator()
        .into_root_schema_for::<T>()
        .to_value();
    plain(&mut schema);
    match schema {
        Value::Object(schema) => schema,
        // `true`, of a type that takes anything.
        _ => JsonObject::new(),
    }
}

fn plain(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            fields.remove("format");
            fields.values_mut().for_each(plain);
        }
        Value::Array(items) => items.iter_mut().for_each(plain),
        _ => {}
    }
}

/// A doc comment's text with its links to other items as their names
/// alone, such as `` [`play::Raised`] `` as `` `Raised` ``.
fn unlinked(doc: &str) -> String {
    let mut out = String::with_capacity(doc.len());
    let mut rest = doc;
    while let Some(start) = rest.find("[`") {
        let Some(end) = rest[start..].find("`]") else {
            break;
        };
        let item = &rest[start + 2..start + end];
        out.push_str(&rest[..start]);
        out.push('`');
        out.push_str(item.rsplit("::").next().unwrap_or(item));
        out.push('`');
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    out
}

/// [`Tools`] as rmcp serves them.
#[derive(Clone)]
struct Handler(Arc<dyn Tools>);

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new(
                self.0.name(),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(self.0.instructions())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.0.tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        if !self.0.tools().iter().any(|t| t.name == name) {
            return Err(ErrorData::invalid_params(format!("no tool {name:?}"), None));
        }
        let tools = self.0.clone();
        let arguments = request.arguments.unwrap_or_default();
        let called = tokio::task::spawn_blocking(move || tools.call(&name, arguments));
        let called = called
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(called.into())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;

    use rmcp::model::ContentBlock;
    use serde_json::json;

    use super::*;

    /// Tools that answer with what they're given, one failing.
    struct Echo(Vec<Tool>);

    impl Echo {
        fn tools() -> Arc<dyn Tools> {
            let tool = |name: &str| Tool::new(name.to_string(), "echoes", JsonObject::new());
            Arc::new(Echo(vec![tool("echo"), tool("fail")]))
        }
    }

    impl Tools for Echo {
        fn name(&self) -> &str {
            "echo"
        }
        fn instructions(&self) -> &str {
            "Echoes."
        }
        fn tools(&self) -> Vec<Tool> {
            self.0.clone()
        }
        fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
            let text = ContentBlock::text(Value::Object(arguments.clone()).to_string());
            let mut called = match tool {
                "fail" => CallToolResult::error(vec![text]),
                _ => CallToolResult::success(vec![text]),
            };
            called.structured_content = Some(Value::Object(arguments));
            called
        }
    }

    /// Posts a message to `/mcp` at `at`, from a page at `origin` if given,
    /// for the status and the body.
    fn post(at: SocketAddr, origin: Option<&str>, message: &Value) -> (u16, Value) {
        let body = message.to_string();
        let origin = origin
            .map(|o| format!("Origin: {o}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{origin}\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2025-06-18\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            at.port(),
            body.len()
        );
        let mut stream = TcpStream::connect(at).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status).unwrap();
        let status = status.split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut rest = String::new();
        reader.read_to_string(&mut rest).unwrap();
        let body = rest.split("\r\n\r\n").nth(1).unwrap_or("");
        (
            status,
            serde_json::from_str(body.trim()).unwrap_or(Value::Null),
        )
    }

    fn initialize(id: u32) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}})
    }

    #[test]
    fn initializing_says_what_is_offered() {
        let at = serve_http(0, vec![("/mcp", Echo::tools())]).unwrap();
        let (status, answered) = post(at, None, &initialize(1));
        assert_eq!(status, 200);
        let result = &answered["result"];
        assert_eq!(result["protocolVersion"], "2025-06-18");
        assert_eq!(result["serverInfo"]["name"], "echo");
        assert_eq!(result["instructions"], "Echoes.");
        assert!(result["capabilities"]["tools"].is_object());
    }

    #[test]
    fn tools_are_listed_and_called() {
        let at = serve_http(0, vec![("/mcp", Echo::tools())]).unwrap();
        let listed = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let (_, listed) = post(at, None, &listed);
        let names: Vec<&str> = (listed["result"]["tools"].as_array().unwrap().iter())
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["echo", "fail"]);
        let call = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "echo", "arguments": {"said": "hi"}}});
        let (_, called) = post(at, None, &call);
        assert_eq!(called["result"]["structuredContent"], json!({"said": "hi"}));
        assert_eq!(called["result"]["isError"], false);
        let call = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "nothing"}});
        let (_, called) = post(at, None, &call);
        assert_eq!(called["error"]["code"], -32602);
    }

    #[test]
    fn only_a_local_page_may_ask() {
        let at = serve_http(0, vec![("/mcp", Echo::tools())]).unwrap();
        let (status, _) = post(at, Some("http://localhost:5173"), &initialize(1));
        assert_eq!(status, 200);
        let (status, _) = post(at, Some("https://rebound.example.com"), &initialize(1));
        assert_eq!(status, 403);
    }

    #[test]
    fn a_tool_is_made_of_each_variant() {
        /// What's asked.
        #[derive(schemars::JsonSchema, serde::Deserialize)]
        #[serde(tag = "request", rename_all = "snake_case", deny_unknown_fields)]
        #[expect(dead_code, reason = "only its schema is read")]
        enum Asked {
            /// Says hello to a [`crate::Screen`].
            Greet { who: String, times: Option<u32> },
            /// Says nothing.
            Hush {},
        }
        let tools = variants::<Asked>("request");
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, ["greet", "hush"]);
        let greet = &tools[0];
        assert_eq!(
            greet.description.as_deref(),
            Some("Says hello to a `Screen`.")
        );
        let input = Value::Object((*greet.input_schema).clone());
        assert_eq!(input["type"], "object");
        assert_eq!(input["required"], json!(["who"]));
        assert!(input["properties"].get("request").is_none());
        assert!(input["properties"]["times"].get("format").is_none());
        assert_eq!(input["additionalProperties"], false);
    }
}
