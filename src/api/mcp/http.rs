use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{
        AtomicU64,
        Ordering::SeqCst,
    },
};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tracing::{event, Level};
use uuid::Uuid;

use crate::{
    error::MyError,
    mcp::{
        MyMcp,
        ProtocolVersion,
        ToolInfo,
    },
};

/// Streamable HTTP transport (MCP 2025-06-18 / 2025-11-25)
/// https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#streamable-http
pub struct HttpTransport {
    client:       reqwest::Client,
    url:          String,
    headers:      Option<HashMap<String, String>>, // custom headers, e.g. Authorization
    session_id:   Arc<Mutex<Option<String>>>,      // Mcp-Session-Id, returned by initialize
    protocol_ver: Arc<Mutex<Option<String>>>,      // MCP-Protocol-Version, set after initialize
    request_id:   Arc<AtomicU64>,
}

impl HttpTransport {
    /// create a streamable http transport
    fn new(server: &HttpServer) -> Result<Self, MyError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(server.timeout_secs.unwrap_or(600)));
        if server.accept_invalid_certs { // self-signed certificate in intranet
            builder = builder.danger_accept_invalid_certs(true);
        }
        let client = builder
            .build()
            .map_err(|e| MyError::SendRequestError{url: server.url.clone(), error: e})?;
        Ok(Self {
            client,
            url: server.url.clone(),
            headers: server.headers.clone(),
            session_id: Arc::new(Mutex::new(None)),
            protocol_ver: Arc::new(Mutex::new(None)),
            request_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// POST a json-rpc body, and capture `Mcp-Session-Id` from the response headers
    async fn post(&self, body: String) -> Result<reqwest::Response, MyError> {
        let mut req = self.client
            .post(&self.url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            // both types are required by the spec, otherwise some servers return 406
            .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
            .body(body);
        // custom headers (authorization ...)
        if let Some(headers) = &self.headers {
            for (k, v) in headers {
                req = req.header(k.as_str(), v.as_str());
            }
        }
        // session id, only after initialize
        let session = { self.session_id.lock().await.clone() };
        if let Some(session) = session {
            req = req.header("Mcp-Session-Id", session);
        }
        // protocol version header, only after initialize
        let protocol_ver = { self.protocol_ver.lock().await.clone() };
        if let Some(protocol_ver) = protocol_ver {
            req = req.header("MCP-Protocol-Version", protocol_ver);
        }
        let response = req
            .send()
            .await
            .map_err(|e| MyError::SendRequestError{url: self.url.clone(), error: e})?;
        // capture session id
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
        {
            if !session.is_empty() {
                *self.session_id.lock().await = Some(session);
            }
        }
        Ok(response)
    }

    /// Sends an MCP request to the http server and returns the response
    async fn send_request(&self, method: &str, params: Value) -> Result<Value, MyError> {
        // Ensure params is an object, not null
        let params = if params.is_null() {
            json!({})
        } else {
            params
        };
        // Generate unique request ID
        let id = self.request_id.fetch_add(1, SeqCst);
        let request_body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let body = serde_json::to_string(&request_body).map_err(|e| MyError::JsonToStringError{error: e.into()})?;
        let response = self.post(body).await?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();
        // http error, show status and body for debug (401/400/406 ...)
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(MyError::McpError{info: format!(
                "mcp http {} {} failed: {} {}",
                self.url,
                method,
                status,
                truncate(&text, 500)
            )})
        }
        // 202 Accepted: notification, no body
        if status == reqwest::StatusCode::ACCEPTED {
            return Ok(Value::Null)
        }
        // text/event-stream: read chunks until the response with the matching id
        if content_type.contains("text/event-stream") {
            return self.read_sse_response(response, id).await
        }
        // application/json
        let text = response.text()
            .await
            .map_err(|e| MyError::GetResponseTextError{url: self.url.clone(), error: e})?;
        if text.trim().is_empty() {
            return Ok(Value::Null)
        }
        let response_body: Value = serde_json::from_str(text.trim()).map_err(|e| MyError::SerdeJsonFromStrError{error: e})?;
        Self::get_result(response_body)
    }

    /// read an SSE stream until a json-rpc response with the matching id is found
    /// `reqwest::Response::chunk()` is used, so no need to enable the `stream` feature of reqwest
    async fn read_sse_response(&self, mut response: reqwest::Response, id: u64) -> Result<Value, MyError> {
        let mut buffer = String::new();
        loop {
            let chunk = response
                .chunk()
                .await
                .map_err(|e| MyError::GetResponseTextError{url: self.url.clone(), error: e})?;
            match chunk {
                Some(bytes) => buffer.push_str(&String::from_utf8_lossy(&bytes)),
                None => break, // stream closed
            }
            if buffer.len() > 8 * 1024 * 1024 {
                return Err(MyError::McpError{info: format!("mcp http {} sse buffer overflow", self.url)})
            }
            // scan complete lines
            while let Some(pos) = buffer.find('\n') {
                let mut line = buffer[..pos].to_string();
                buffer.drain(..=pos);
                if line.ends_with('\r') {
                    line.pop();
                }
                // only care about `data: {json}`
                let data = match line.strip_prefix("data:") {
                    Some(d) => d.trim(),
                    None => continue,
                };
                if data.is_empty() {
                    continue
                }
                let value: Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue, // not a json line, ignore
                };
                // skip notifications and other requests, only match our response id
                let is_match = value.get("id").and_then(|i| i.as_u64()).map(|i| i == id).unwrap_or(false);
                if !is_match {
                    continue
                }
                return Self::get_result(value)
            }
        }
        Err(MyError::McpError{info: format!(
            "mcp http {} sse stream ended without response for request id {}",
            self.url, id
        )})
    }

    /// get `result` from a json-rpc response body
    fn get_result(response_body: Value) -> Result<Value, MyError> {
        if let Some(error) = response_body.get("error") {
            return Err(MyError::McpError{info: format!("mcp http server error: {}", error)});
        }
        response_body
            .get("result")
            .cloned()
            .ok_or_else(|| MyError::McpError{info: "No result in mcp http response".to_string()})
    }

    /// send a notification (no id, no response), e.g. `notifications/initialized`
    async fn send_notification(&self, method: &str) -> Result<(), MyError> {
        let body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "method": method
        })).map_err(|e| MyError::JsonToStringError{error: e.into()})?;
        let response = self.post(body).await?;
        let status = response.status();
        let _ = response.text().await; // drain body to release the connection
        if !status.is_success() {
            return Err(MyError::McpError{info: format!("mcp http {} {} failed: {}", self.url, method, status)})
        }
        Ok(())
    }

    /// The initialization phase MUST be the first interaction between client and server.
    /// https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle
    async fn initialize(&self, url: &str) -> Result<(String, String), MyError> {
        let protocol_versions = ProtocolVersion::get_all_supported_version();
        for pv in &protocol_versions {
            let current_version = ProtocolVersion::new(pv)?;
            let params = current_version.get_initialize_request_param_value("chatsong", "0.5.1")?;
            match self.send_request("initialize", params).await {
                Ok(result) => {
                    // Parse the MCP initialize result
                    match current_version.get_server_info(result) {
                        Ok((version, name)) => {
                            if &version == pv {
                                // record protocol version, it is sent in every following request
                                *self.protocol_ver.lock().await = Some(version.clone());
                                // Streamable HTTP requires this notification, otherwise `tools/list` may be rejected
                                if let Err(e) = self.send_notification("notifications/initialized").await {
                                    event!(Level::WARN, "mcp http {} send notifications/initialized: {}", url, e);
                                }
                                return Ok((version, name))
                            } else {
                                event!(Level::WARN, "MCP http server {} protocol version not match: {}(server) <--> {}(client)", name, version, pv);
                                continue
                            }
                        }
                        Err(e) => {
                            event!(Level::WARN, "parse MCP http {} initialization result: {}", url, e);
                            continue
                        },
                    }
                },
                Err(e) => {
                    event!(Level::WARN, "initialize MCP http {}: {}", url, e);
                    continue
                },
            }
        }
        Err(MyError::McpError{info: format!("mcp http not support protocol version: {:?}", protocol_versions)})
    }

    /// terminate the session (best effort)
    async fn close(&self) -> Result<(), MyError> {
        let session = { self.session_id.lock().await.clone() };
        let session = match session {
            Some(s) => s,
            None => return Ok(()), // stateless server
        };
        self.client
            .delete(&self.url)
            .header("Mcp-Session-Id", session)
            .send()
            .await
            .map_err(|e| MyError::SendRequestError{url: self.url.clone(), error: e})?;
        Ok(())
    }

    /// list all tools in this MCP server
    async fn list_tools(&self, url: &str) -> Result<Vec<(String, Option<String>, Value)>, MyError> {
        // send request
        let result = self.send_request("tools/list", Value::Null).await?;
        // Parse the MCP tool result
        let tools = result
            .get("tools")
            .and_then(|t| t.as_array())
            .ok_or_else(|| MyError::McpError{info: format!("Invalid mcp http ({}) tools response format", url)})?;
        // get tools info
        let mut tool_infos = Vec::new();
        for tool in tools {
            let name = tool
                .get("name")
                .and_then(|n| n.as_str())
                .ok_or_else(|| MyError::McpError{info: "Tool missing name".to_string()})?
                .to_string();

            let description = tool
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.to_string());

            let input_schema = tool
                .get("inputSchema")
                .cloned()
                .unwrap_or(Value::Object(serde_json::Map::new()));

            tool_infos.push((name, description, input_schema));
        }
        // sort tool by name
        tool_infos.sort_by(|a, b| a.0.cmp(&b.0));

        Ok(tool_infos)
    }

    /// call tool
    async fn call_tool(&self, tool_name: &str, arguments: Value, server_name: &str, protocol_version: &str) -> Result<String, MyError> {
        // send request
        let params = json!({
            "name": tool_name,
            "arguments": arguments
        });
        let result = self.send_request("tools/call", params).await?;
        let current_version = ProtocolVersion::new(protocol_version)?;
        current_version.get_call_tool_result(result, tool_name, server_name)
    }
}

/// truncate a long text for logging
fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push_str("...");
    }
    out
}

/// Streamable http-based MCP server
#[derive(Clone, Deserialize)]
pub struct HttpServer {
    /// mcp endpoint, e.g. `http://192.168.1.20:8080/mcp`
    pub url: String,

    /// display name, used in the html pulldown menu, default: `serverInfo.name`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// custom headers, e.g. `Authorization: Bearer xxx`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,

    /// accept self-signed certificate
    #[serde(default)]
    pub accept_invalid_certs: bool,

    /// request timeout in seconds, default: 600
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,

    /// name from server initialization (or `name` field above)
    #[serde(skip)]
    pub server_name: String,

    /// protocol version from server initialization
    #[serde(skip)]
    pub protocol_version: String,
}

/// all mcp http servers
pub struct HttpServers {
    pub id_map: HashMap<String, (HttpTransport, HttpServer)>, // key: tool id, value: (HttpTransport, HttpServer)
    pub tools:  Vec<ToolInfo>,                                // all tools
}

impl HttpServers {
    /// create http servers, a failed server is skipped (warn only) so that the app can still start
    pub async fn new(servers: Vec<HttpServer>) -> Result<Self, MyError> {
        let mut id_map: HashMap<String, (HttpTransport, HttpServer)> = HashMap::new();
        let mut tools: Vec<ToolInfo> = Vec::new();
        for mut server in servers {
            // create transport
            let transport = match HttpTransport::new(&server) {
                Ok(t) => t,
                Err(e) => {
                    event!(Level::WARN, "create MCP http transport {}: {}", server.url, e);
                    continue
                },
            };
            // initialize
            let (server_version, server_name) = match transport.initialize(&server.url).await {
                Ok(v) => v,
                Err(e) => {
                    event!(Level::WARN, "initialize MCP http server {}: {}", server.url, e);
                    continue
                },
            };
            server.server_name = server.name.clone().unwrap_or(server_name); // name from config, or serverInfo.name
            server.protocol_version = server_version; // protocol version from server initialization
            // list tools
            let tool_list = match transport.list_tools(&server.url).await {
                Ok(v) => v,
                Err(e) => {
                    event!(Level::WARN, "list tools of MCP http server {}: {}", server.url, e);
                    continue
                },
            };
            let tmp_uuid = Uuid::new_v4().to_string();
            let id = tmp_uuid[0..8].to_string();
            let server_name = server.server_name.clone();
            tools.extend(tool_list.into_iter().map(|t| ToolInfo {
                name_id:     format!("{}__{}", t.0, id), // name__id
                name:        t.0, // tool name
                id:          id.clone(), // server id
                description: t.1,
                schema:      t.2,
                server_name: server_name.clone(),
            }).collect::<Vec<ToolInfo>>());
            id_map.insert(id, (transport, server));
        }
        // sort server by name
        tools.sort_by(|a, b| a.server_name.cmp(&b.server_name));
        Ok(Self{id_map, tools})
    }

    // close all mcp servers
    pub async fn close_all(&self) {
        for (_, (transport, server)) in &self.id_map {
            if let Err(e) = transport.close().await {
                event!(Level::WARN, "close MCP http server {} error: {}", server.server_name, e);
            }
        }
    }
}

impl MyMcp for HttpServers {
    /// run command
    async fn run(&self, id: &str, tool_name: &str, args: &str) -> Result<(String, Option<String>), MyError> {
        match self.id_map.get(id) {
            Some(server) => {
                let json_args: Value = serde_json::from_str(args).map_err(|e| MyError::SerdeJsonFromStrError{error: e})?;
                Ok((server.0.call_tool(tool_name, json_args, &server.1.server_name, &server.1.protocol_version).await?, None))
            },
            None => Err(MyError::ToolNotExistError{id: id.to_string(), info: "HttpServers::run()".to_string()}),
        }
    }

    /// get all selected tools name (name format: `name__id`, max name length is 26), description and schema
    fn get_desc_and_schema(&self, selected_tools: Vec<String>) -> Vec<ToolInfo> {
        self.tools.iter().filter(|t| selected_tools.contains(&t.name_id)).map(|t| t.clone()).collect()
    }

    /// select all tools, return name__id vector
    fn select_all_tools(&self) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for tool in self.tools.iter() {
            selected_tools.push(tool.name_id.clone());
        }
        selected_tools
    }

    /// get all tools info, return vector of (name_id, name, description)
    fn get_all_tools_info(&self) -> Vec<(String, String, String)> {
        let mut tools: Vec<(String, String, String)> = Vec::with_capacity(self.tools.len());
        for tool in self.tools.iter() {
            let name_id: Vec<&str> = tool.name_id.split("__").collect(); // name_id --> ["name", "id"]
            tools.push((tool.name_id.clone(), name_id[0].to_string(), tool.description.clone().unwrap_or(String::new())));
        }
        tools
    }

    /// select tools by uuid first part, return uuid vector
    fn select_multiple_tools(&self, ids: &Vec<String>) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for id in ids {
            for tool in self.tools.iter() {
                if tool.name_id == *id {
                    selected_tools.push(id.clone());
                    break
                }
            }
        }
        selected_tools
    }

    /// select tools by server id, return selected name__id vector
    fn select_tools_by_server_id(&self, id: &str) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for tool in self.tools.iter() {
            if tool.id == id {
                selected_tools.push(tool.name_id.clone());
            }
        }
        selected_tools
    }

    /// select tool by tool name and server id, return selected name__id vector
    fn select_tool_by_name_and_id(&self, name_id: &str) -> Vec<String> {
        let mut selected_tools: Vec<String> = Vec::new();
        for tool in self.tools.iter() {
            if tool.name_id == name_id {
                selected_tools.push(tool.name_id.clone());
                break
            }
        }
        selected_tools
    }
}
