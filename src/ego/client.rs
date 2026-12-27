use async_trait::async_trait;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use reqwest::{Client, StatusCode};
use serde_json::{json, Map, Value};
use std::time::Duration;
use tokio::sync::Mutex;
use url::Url;

const CLIENT_NAME: &str = "xianyu-mcp";
const CLIENT_VERSION: &str = "0.2.0";
const NODEJS_TOOL: &str = "nodejs";
const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";
const FALLBACK_PROTOCOL_VERSION: &str = "2025-03-26";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];
const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 60_000;
const DELETE_TIMEOUT_MS: u64 = 5_000;
const OUTPUT_TRUNCATE_LIMIT: usize = 1200;

#[derive(Debug, Clone)]
pub struct EgoClientError {
    pub message: String,
    pub tool: Option<String>,
    pub output: Option<String>,
}
impl std::fmt::Display for EgoClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for EgoClientError {}

impl EgoClientError {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            tool: None,
            output: None,
        }
    }
}

#[async_trait]
pub trait NodejsCaller: Send + Sync {
    async fn call_nodejs(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<String, EgoClientError>;
    async fn check_health(&self) -> Result<(), EgoClientError>;
    async fn close(&self) -> Result<(), EgoClientError>;
}

#[derive(Default)]
struct ConnectionState {
    connected: bool,
    session_id: Option<String>,
    protocol_version: Option<String>,
    generation: u64,
    next_id: u64,
}

pub struct EgoMcpClient {
    url: Url,
    token: String,
    http: Client,
    state: Mutex<ConnectionState>,
    connect_lock: Mutex<()>,
}

struct PostResponse {
    status: StatusCode,
    content_type: String,
    body: String,
}

impl EgoMcpClient {
    pub fn new(url: &str, token: &str) -> Result<Self, EgoClientError> {
        let parsed = Url::parse(url)
            .map_err(|_| EgoClientError::message(format!("Invalid ego-bridge URL: {}", url)))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(EgoClientError::message(format!(
                "Invalid ego-bridge URL: {}",
                url
            )));
        }
        let http = Client::builder().build().map_err(|err| {
            EgoClientError::message(format!("Failed to create HTTP client: {}", err))
        })?;
        Ok(Self {
            url: parsed,
            token: token.to_string(),
            http,
            state: Mutex::new(ConnectionState::default()),
            connect_lock: Mutex::new(()),
        })
    }

    pub async fn connect(&self) -> Result<(), EgoClientError> {
        if self.state.lock().await.connected {
            return Ok(());
        }
        let _guard = self.connect_lock.lock().await;
        if self.state.lock().await.connected {
            return Ok(());
        }
        match self.do_connect().await {
            Ok(()) => Ok(()),
            Err(reason) => {
                self.reset_connection().await;
                Err(EgoClientError::message(format!(
                    "Failed to connect to ego-bridge at {}: {}",
                    self.url.as_str(),
                    reason
                )))
            }
        }
    }

    async fn do_connect(&self) -> Result<(), String> {
        self.reset_connection().await;
        let generation = self.state.lock().await.generation;

        let mut requested_version = DEFAULT_PROTOCOL_VERSION.to_string();
        let init_result = loop {
            let id = self.next_request_id().await;
            let params = json!({
                "protocolVersion": requested_version,
                "capabilities": {},
                "clientInfo": {
                    "name": CLIENT_NAME,
                    "version": CLIENT_VERSION,
                },
            });
            let message = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "initialize",
                "params": params,
            });
            let response = self
                .post_message(&message, None, None, DEFAULT_REQUEST_TIMEOUT_MS)
                .await?;
            if response.status.is_client_error() && requested_version == DEFAULT_PROTOCOL_VERSION {
                requested_version = FALLBACK_PROTOCOL_VERSION.to_string();
                continue;
            }
            if !response.status.is_success() {
                return Err(http_status_error(response.status, &response.body));
            }
            let parsed = parse_rpc_body(&response.content_type, &response.body, id)?;
            break extract_rpc_result(&parsed)?;
        };

        let protocol_version = init_result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .map(|value| value.to_string())
            .ok_or_else(|| {
                format!(
                    "Server sent invalid initialize result: {}",
                    compact_json(&init_result)
                )
            })?;
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&protocol_version.as_str()) {
            return Err(format!(
                "Server's protocol version is not supported: {}",
                protocol_version
            ));
        }

        let session_id = self.state.lock().await.session_id.clone();
        let notification = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        });
        let notification_response = self
            .post_message(
                &notification,
                session_id.as_deref(),
                Some(&protocol_version),
                DEFAULT_REQUEST_TIMEOUT_MS,
            )
            .await?;
        if !notification_response.status.is_success() {
            return Err(http_status_error(
                notification_response.status,
                &notification_response.body,
            ));
        }

        let list_id = self.next_request_id().await;
        let tools_result = self
            .request(
                list_id,
                "tools/list",
                json!({}),
                session_id.as_deref(),
                Some(&protocol_version),
                DEFAULT_REQUEST_TIMEOUT_MS,
            )
            .await?;
        ensure_nodejs_tool(&tools_result)?;

        let mut state = self.state.lock().await;
        if state.generation != generation {
            return Err("connection was closed while connecting".to_string());
        }
        state.protocol_version = Some(protocol_version);
        state.connected = true;
        Ok(())
    }

    pub async fn call_nodejs(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<String, EgoClientError> {
        if script.trim().is_empty() {
            return Err(EgoClientError::message("nodejs script must not be empty"));
        }

        let mut arguments = Map::new();
        arguments.insert("script".to_string(), Value::String(script.to_string()));
        let http_timeout_ms = match timeout_ms {
            Some(value) => {
                if value == 0 {
                    return Err(EgoClientError::message(format!(
                        "Invalid nodejs timeout: {}",
                        value
                    )));
                }
                arguments.insert("timeout_ms".to_string(), json!(value));
                value.saturating_add(5_000)
            }
            None => DEFAULT_REQUEST_TIMEOUT_MS,
        };

        if !self.state.lock().await.connected {
            self.connect().await?;
        }
        let (generation, id, session_id, protocol_version) = {
            let mut state = self.state.lock().await;
            if !state.connected {
                return Err(EgoClientError::message(
                    "EgoMcpClient.connect() must be called before calling the nodejs tool",
                ));
            }
            state.next_id += 1;
            (
                state.generation,
                state.next_id,
                state.session_id.clone(),
                state.protocol_version.clone(),
            )
        };

        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": NODEJS_TOOL,
                "arguments": Value::Object(arguments),
            },
        });
        let response = match self
            .post_message(
                &message,
                session_id.as_deref(),
                protocol_version.as_deref(),
                http_timeout_ms,
            )
            .await
        {
            Ok(response) => response,
            Err(reason) => return Err(self.fail_call(generation, reason).await),
        };
        if !response.status.is_success() {
            let reason = http_status_error(response.status, &response.body);
            return Err(self.fail_call(generation, reason).await);
        }
        let parsed = match parse_rpc_body(&response.content_type, &response.body, id) {
            Ok(parsed) => parsed,
            Err(reason) => return Err(self.fail_call(generation, reason).await),
        };
        let result = match extract_rpc_result(&parsed) {
            Ok(result) => result,
            Err(reason) => return Err(self.fail_call(generation, reason).await),
        };

        let output = collect_text(result.get("content"));
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if is_error {
            let output = if output.is_empty() {
                "(no output)".to_string()
            } else {
                output
            };
            return Err(EgoClientError {
                message: format!(
                    "MCP tool \"{}\" failed: {}",
                    NODEJS_TOOL,
                    truncate(&output, OUTPUT_TRUNCATE_LIMIT)
                ),
                tool: Some(NODEJS_TOOL.to_string()),
                output: Some(output),
            });
        }

        if output.is_empty() {
            if let Some(structured) = result.get("structuredContent") {
                return Ok(compact_json(structured));
            }
        }
        Ok(output)
    }

    pub async fn check_health(&self) -> Result<(), EgoClientError> {
        if !self.state.lock().await.connected {
            self.connect().await?;
        }
        let (generation, id, session_id, protocol_version) = {
            let mut state = self.state.lock().await;
            if !state.connected {
                return Err(EgoClientError::message("ego-bridge is not connected"));
            }
            state.next_id += 1;
            (
                state.generation,
                state.next_id,
                state.session_id.clone(),
                state.protocol_version.clone(),
            )
        };

        let outcome = match self
            .request(
                id,
                "tools/list",
                json!({}),
                session_id.as_deref(),
                protocol_version.as_deref(),
                DEFAULT_REQUEST_TIMEOUT_MS,
            )
            .await
        {
            Ok(result) => ensure_nodejs_tool(&result),
            Err(reason) => Err(reason),
        };
        if let Err(reason) = outcome {
            let should_reset = self.state.lock().await.generation == generation;
            if should_reset {
                self.reset_connection().await;
            }
            return Err(EgoClientError::message(format!(
                "ego-bridge health check failed: {}",
                reason
            )));
        }
        Ok(())
    }

    pub async fn close(&self) -> Result<(), EgoClientError> {
        self.reset_connection().await;
        Ok(())
    }

    async fn fail_call(&self, generation: u64, reason: String) -> EgoClientError {
        let should_reset = self.state.lock().await.generation == generation;
        if should_reset {
            self.reset_connection().await;
        }
        EgoClientError::message(format!(
            "ego-bridge \"{}\" call failed: {}",
            NODEJS_TOOL, reason
        ))
    }

    async fn reset_connection(&self) {
        let (session_id, protocol_version) = {
            let mut state = self.state.lock().await;
            state.generation = state.generation.wrapping_add(1);
            state.connected = false;
            state.next_id = 0;
            let session_id = state.session_id.take();
            let protocol_version = state.protocol_version.take();
            (session_id, protocol_version)
        };
        if let Some(session_id) = session_id {
            self.terminate_session(&session_id, protocol_version.as_deref())
                .await;
        }
    }

    async fn terminate_session(&self, session_id: &str, protocol_version: Option<&str>) {
        let mut request = self
            .http
            .delete(self.url.clone())
            .timeout(Duration::from_millis(DELETE_TIMEOUT_MS))
            .header(AUTHORIZATION, format!("Bearer {}", self.token))
            .header("mcp-session-id", session_id);
        if let Some(version) = protocol_version {
            request = request.header("mcp-protocol-version", version);
        }
        let _ = request.send().await;
    }

    async fn next_request_id(&self) -> u64 {
        let mut state = self.state.lock().await;
        state.next_id += 1;
        state.next_id
    }

    async fn request(
        &self,
        id: u64,
        method: &str,
        params: Value,
        session_id: Option<&str>,
        protocol_version: Option<&str>,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let response = self
            .post_message(&message, session_id, protocol_version, timeout_ms)
            .await?;
        if !response.status.is_success() {
            return Err(http_status_error(response.status, &response.body));
        }
        let parsed = parse_rpc_body(&response.content_type, &response.body, id)?;
        extract_rpc_result(&parsed)
    }

    async fn post_message(
        &self,
        message: &Value,
        session_id: Option<&str>,
        protocol_version: Option<&str>,
        timeout_ms: u64,
    ) -> Result<PostResponse, String> {
        let mut request = self
            .http
            .post(self.url.clone())
            .timeout(Duration::from_millis(timeout_ms))
            .header(AUTHORIZATION, format!("Bearer {}", self.token))
            .header(ACCEPT, "application/json, text/event-stream")
            .json(message);
        if let Some(session_id) = session_id {
            request = request.header("mcp-session-id", session_id);
        }
        if let Some(protocol_version) = protocol_version {
            request = request.header("mcp-protocol-version", protocol_version);
        }

        let response = request.send().await.map_err(reqwest_error_message)?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let response_session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string());
        let body = response.text().await.map_err(reqwest_error_message)?;
        if let Some(session_id) = response_session {
            self.state.lock().await.session_id = Some(session_id);
        }
        Ok(PostResponse {
            status,
            content_type,
            body,
        })
    }
}

#[async_trait]
impl NodejsCaller for EgoMcpClient {
    async fn call_nodejs(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<String, EgoClientError> {
        EgoMcpClient::call_nodejs(self, script, timeout_ms).await
    }

    async fn check_health(&self) -> Result<(), EgoClientError> {
        EgoMcpClient::check_health(self).await
    }

    async fn close(&self) -> Result<(), EgoClientError> {
        EgoMcpClient::close(self).await
    }
}

fn reqwest_error_message(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "Request timed out".to_string()
    } else {
        error.to_string()
    }
}

fn http_status_error(status: StatusCode, body: &str) -> String {
    let body = body.trim();
    if body.is_empty() {
        format!("Error POSTing to endpoint: HTTP {}", status)
    } else {
        format!(
            "Error POSTing to endpoint (HTTP {}): {}",
            status,
            truncate(body, OUTPUT_TRUNCATE_LIMIT)
        )
    }
}

fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

fn truncate(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    let mut truncated: String = value.chars().take(limit).collect();
    truncated.push('…');
    truncated
}

fn collect_text(content: Option<&Value>) -> String {
    let Some(items) = content.and_then(Value::as_array) else {
        return String::new();
    };
    let parts: Vec<&str> = items
        .iter()
        .filter_map(|item| {
            let object = item.as_object()?;
            if object.get("type").and_then(Value::as_str) != Some("text") {
                return None;
            }
            object.get("text").and_then(Value::as_str)
        })
        .collect();
    parts.join("\n")
}

fn ensure_nodejs_tool(result: &Value) -> Result<(), String> {
    let has_tool = result
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .any(|tool| tool.get("name").and_then(Value::as_str) == Some(NODEJS_TOOL))
        })
        .unwrap_or(false);
    if has_tool {
        Ok(())
    } else {
        Err(format!(
            "server does not expose the \"{}\" tool",
            NODEJS_TOOL
        ))
    }
}

fn parse_rpc_body(content_type: &str, body: &str, expected_id: u64) -> Result<Value, String> {
    if content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
    {
        for data in parse_sse_data(body) {
            if let Ok(value) = serde_json::from_str::<Value>(&data) {
                if let Some(found) = find_rpc_response(&value, expected_id) {
                    return Ok(found.clone());
                }
            }
        }
        Err("SSE stream ended without a response".to_string())
    } else {
        let value: Value = serde_json::from_str(body)
            .map_err(|err| format!("Invalid JSON response from ego-bridge: {}", err))?;
        find_rpc_response(&value, expected_id)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "ego-bridge returned no JSON-RPC response for request {}",
                    expected_id
                )
            })
    }
}

fn parse_sse_data(body: &str) -> Vec<String> {
    let mut messages = Vec::new();
    let mut data_lines: Vec<&str> = Vec::new();
    for raw_line in body.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            if !data_lines.is_empty() {
                messages.push(data_lines.join("\n"));
                data_lines.clear();
            }
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if !data_lines.is_empty() {
        messages.push(data_lines.join("\n"));
    }
    messages
}

fn find_rpc_response(value: &Value, expected_id: u64) -> Option<&Value> {
    match value {
        Value::Array(items) => items
            .iter()
            .find(|item| rpc_response_matches(item, expected_id)),
        Value::Object(_) => {
            if rpc_response_matches(value, expected_id) {
                Some(value)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn rpc_response_matches(value: &Value, expected_id: u64) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let has_result_or_error = object.contains_key("result") || object.contains_key("error");
    let id_matches = object.get("id").and_then(Value::as_u64) == Some(expected_id);
    id_matches && has_result_or_error
}

fn extract_rpc_result(response: &Value) -> Result<Value, String> {
    if let Some(error) = response.get("error").filter(|value| !value.is_null()) {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(match error.get("code").and_then(Value::as_i64) {
            Some(code) => format!("MCP error {}: {}", code, message),
            None => format!("MCP error: {}", message),
        });
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, Bytes};
    use axum::extract::State;
    use axum::http::{HeaderMap as AxumHeaderMap, HeaderValue, Method};
    use axum::response::Response;
    use axum::routing::post;
    use axum::Router;
    use std::sync::{Arc, Mutex as StdMutex};

    #[derive(Default)]
    struct MockInner {
        token: String,
        issue_session: bool,
        session_id: Option<String>,
        emit_sse: bool,
        omit_nodejs: bool,
        tool_is_error: bool,
        tool_error_text: Option<String>,
        structured_only: bool,
        fail_calls: usize,
        down: bool,
        required_protocol: Option<String>,
        init_count: usize,
        init_versions: Vec<String>,
        calls: Vec<String>,
        call_args: Vec<Value>,
        delete_count: usize,
        seen_authorization: bool,
    }

    type MockState = Arc<StdMutex<MockInner>>;

    fn rpc_ok(id: &Value, result: Value, emit_sse: bool) -> Response {
        let message = json!({ "jsonrpc": "2.0", "id": id, "result": result });
        rpc_message(message, emit_sse)
    }

    fn rpc_message(message: Value, emit_sse: bool) -> Response {
        let text = serde_json::to_string(&message).unwrap();
        if emit_sse {
            let sse = format!("event: message\ndata: {}\n\n", text);
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "text/event-stream")
                .body(Body::from(sse))
                .unwrap()
        } else {
            Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json")
                .body(Body::from(text))
                .unwrap()
        }
    }

    fn with_session(mut response: Response, session_id: &str) -> Response {
        response
            .headers_mut()
            .insert("mcp-session-id", HeaderValue::from_str(session_id).unwrap());
        response
    }

    fn plain_status(status: StatusCode, message: &str) -> Response {
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Body::from(message.to_string()))
            .unwrap()
    }

    async fn mock_handler(
        State(state): State<MockState>,
        method: Method,
        headers: AxumHeaderMap,
        body: Bytes,
    ) -> Response {
        let (token, issue_session, expected_session, emit_sse, omit_nodejs, tool_is_error, down) = {
            let inner = state.lock().unwrap();
            (
                inner.token.clone(),
                inner.issue_session,
                inner.session_id.clone(),
                inner.emit_sse,
                inner.omit_nodejs,
                inner.tool_is_error,
                inner.down,
            )
        };

        let expected_auth = format!("Bearer {}", token);
        let auth_ok = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            == Some(expected_auth.as_str());
        if !auth_ok {
            return plain_status(StatusCode::UNAUTHORIZED, r#"{"error":"unauthorized"}"#);
        }
        state.lock().unwrap().seen_authorization = true;

        if method == Method::DELETE {
            let session_ok = headers
                .get("mcp-session-id")
                .and_then(|value| value.to_str().ok())
                == expected_session.as_deref();
            if !session_ok {
                return plain_status(StatusCode::BAD_REQUEST, r#"{"error":"missing session"}"#);
            }
            state.lock().unwrap().delete_count += 1;
            return plain_status(StatusCode::OK, "{}");
        }

        if down {
            return plain_status(
                StatusCode::SERVICE_UNAVAILABLE,
                r#"{"error":"unavailable"}"#,
            );
        }

        let message: Value = match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(_) => return plain_status(StatusCode::BAD_REQUEST, r#"{"error":"invalid json"}"#),
        };
        let rpc_method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        if rpc_method != "initialize" {
            let version_ok = headers.contains_key("mcp-protocol-version");
            if !version_ok {
                return plain_status(
                    StatusCode::BAD_REQUEST,
                    r#"{"error":"missing mcp-protocol-version header"}"#,
                );
            }
            if let Some(expected) = &expected_session {
                let session_ok = headers
                    .get("mcp-session-id")
                    .and_then(|value| value.to_str().ok())
                    == Some(expected.as_str());
                if !session_ok {
                    return plain_status(
                        StatusCode::BAD_REQUEST,
                        r#"{"error":"missing mcp-session-id header"}"#,
                    );
                }
            }
        }

        match rpc_method {
            "initialize" => {
                let version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let required = {
                    let mut inner = state.lock().unwrap();
                    inner.init_count += 1;
                    inner.init_versions.push(version.clone());
                    inner.required_protocol.clone()
                };
                if let Some(required) = required {
                    if version != required {
                        return plain_status(
                            StatusCode::BAD_REQUEST,
                            r#"{"error":"unsupported protocol version"}"#,
                        );
                    }
                }
                if issue_session {
                    state.lock().unwrap().session_id = Some("sess-1".to_string());
                }
                let response = rpc_ok(
                    &id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "fake-ego", "version": "0.1.0" },
                    }),
                    emit_sse,
                );
                if issue_session {
                    with_session(response, "sess-1")
                } else {
                    response
                }
            }
            "notifications/initialized" => Response::builder()
                .status(StatusCode::ACCEPTED)
                .body(Body::empty())
                .unwrap(),
            "tools/list" => {
                let tools = if omit_nodejs {
                    json!([])
                } else {
                    json!([{
                        "name": "nodejs",
                        "description": "fake",
                        "inputSchema": { "type": "object" },
                    }])
                };
                rpc_ok(&id, json!({ "tools": tools }), emit_sse)
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                if name != "nodejs" {
                    return rpc_message(
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "unknown tool" },
                        }),
                        emit_sse,
                    );
                }
                let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
                let fail = {
                    let mut inner = state.lock().unwrap();
                    if inner.fail_calls > 0 {
                        inner.fail_calls -= 1;
                        true
                    } else {
                        false
                    }
                };
                if fail {
                    return plain_status(StatusCode::INTERNAL_SERVER_ERROR, r#"{"error":"boom"}"#);
                }
                let script = arguments
                    .get("script")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                {
                    let mut inner = state.lock().unwrap();
                    inner.calls.push(script.clone());
                    inner.call_args.push(arguments);
                }
                let tool_error_text = state.lock().unwrap().tool_error_text.clone();
                let structured_only = state.lock().unwrap().structured_only;
                if tool_is_error {
                    let text = tool_error_text.unwrap_or_else(|| "tool failed".to_string());
                    return rpc_ok(
                        &id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": true,
                        }),
                        emit_sse,
                    );
                }
                if structured_only {
                    return rpc_ok(
                        &id,
                        json!({
                            "content": [],
                            "structuredContent": { "ok": true },
                        }),
                        emit_sse,
                    );
                }
                rpc_ok(
                    &id,
                    json!({
                        "content": [{ "type": "text", "text": format!("ran:{}", script) }],
                    }),
                    emit_sse,
                )
            }
            _ => rpc_message(
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("unknown method: {}", rpc_method) },
                }),
                emit_sse,
            ),
        }
    }

    async fn start_mock(inner: MockInner) -> (String, MockState) {
        let shared: MockState = Arc::new(StdMutex::new(inner));
        let app = Router::new()
            .route("/mcp", post(mock_handler).delete(mock_handler))
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{}/mcp", addr), shared)
    }

    #[tokio::test]
    async fn connect_and_call_nodejs_with_json_responses() {
        let inner = MockInner {
            token: "test-token".to_string(),
            issue_session: true,
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        assert_eq!(
            client.call_nodejs("return 1;", None).await.unwrap(),
            "ran:return 1;"
        );
        assert_eq!(
            client.call_nodejs("return 2;", Some(1500)).await.unwrap(),
            "ran:return 2;"
        );
        // connect() is idempotent once connected.
        client.connect().await.unwrap();
        {
            let inner = shared.lock().unwrap();
            assert_eq!(inner.init_count, 1);
            assert_eq!(inner.calls, vec!["return 1;", "return 2;"]);
            assert_eq!(inner.call_args[0].get("timeout_ms"), None);
            assert_eq!(inner.call_args[1].get("timeout_ms"), Some(&json!(1500)));
            assert!(inner.seen_authorization);
        }
        client.close().await.unwrap();
        assert_eq!(shared.lock().unwrap().delete_count, 1);
    }

    #[tokio::test]
    async fn connect_and_call_nodejs_with_sse_responses() {
        let inner = MockInner {
            token: "test-token".to_string(),
            emit_sse: true,
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        assert_eq!(
            client.call_nodejs("return 'sse';", None).await.unwrap(),
            "ran:return 'sse';"
        );
        assert_eq!(shared.lock().unwrap().init_count, 1);
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn connect_fails_when_nodejs_tool_is_missing() {
        let inner = MockInner {
            token: "test-token".to_string(),
            omit_nodejs: true,
            ..Default::default()
        };
        let (url, _shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        let error = client.connect().await.unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "Failed to connect to ego-bridge at {}: server does not expose the \"nodejs\" tool",
                url
            )
        );
    }

    #[tokio::test]
    async fn connect_fails_on_unauthorized_token() {
        let inner = MockInner {
            token: "right-token".to_string(),
            ..Default::default()
        };
        let (url, _shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "wrong-token").unwrap();

        let error = client.connect().await.unwrap_err();
        assert!(error
            .message
            .starts_with(&format!("Failed to connect to ego-bridge at {}:", url)));
        assert!(error.message.contains("401"));
    }

    #[tokio::test]
    async fn tool_error_keeps_raw_output() {
        let marker_text = concat!(
            "__XIANYU_MCP_EGO_RESULT__",
            "{\"spaceId\":1,\"error\":{\"name\":\"Error\",\"message\":\"boom\"}}"
        );
        let inner = MockInner {
            token: "test-token".to_string(),
            tool_is_error: true,
            tool_error_text: Some(marker_text.to_string()),
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        let error = client.call_nodejs("return 1;", None).await.unwrap_err();
        assert_eq!(error.tool.as_deref(), Some("nodejs"));
        assert_eq!(error.output.as_deref(), Some(marker_text));
        assert_eq!(
            error.message,
            format!("MCP tool \"nodejs\" failed: {}", marker_text)
        );

        // A tool error does not tear down the connection.
        {
            let mut inner = shared.lock().unwrap();
            inner.tool_is_error = false;
        }
        assert_eq!(
            client.call_nodejs("return 2;", None).await.unwrap(),
            "ran:return 2;"
        );
        assert_eq!(shared.lock().unwrap().init_count, 1);
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn transport_failure_does_not_replay_script_and_next_call_reconnects() {
        let inner = MockInner {
            token: "test-token".to_string(),
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        assert_eq!(client.call_nodejs("one", None).await.unwrap(), "ran:one");

        shared.lock().unwrap().fail_calls = 1;
        let error = client.call_nodejs("two", None).await.unwrap_err();
        assert!(error
            .message
            .starts_with("ego-bridge \"nodejs\" call failed:"));
        {
            let inner = shared.lock().unwrap();
            assert_eq!(
                inner.calls,
                vec!["one"],
                "the failing call must not record the script"
            );
            assert_eq!(inner.init_count, 1);
        }

        assert_eq!(
            client.call_nodejs("three", None).await.unwrap(),
            "ran:three"
        );
        {
            let inner = shared.lock().unwrap();
            assert_eq!(
                inner.calls,
                vec!["one", "three"],
                "the failed script must not be replayed"
            );
            assert_eq!(
                inner.init_count, 2,
                "the next call re-initializes the connection"
            );
        }
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn rejects_empty_script_and_invalid_timeout() {
        let client = EgoMcpClient::new("http://127.0.0.1:1/mcp", "token").unwrap();
        let empty = client.call_nodejs("   ", None).await.unwrap_err();
        assert_eq!(empty.message, "nodejs script must not be empty");
        let timeout = client.call_nodejs("return 1;", Some(0)).await.unwrap_err();
        assert_eq!(timeout.message, "Invalid nodejs timeout: 0");
        assert!(EgoMcpClient::new("not a url", "token").is_err());
    }

    #[tokio::test]
    async fn falls_back_to_older_protocol_version_on_4xx_initialize() {
        let inner = MockInner {
            token: "test-token".to_string(),
            required_protocol: Some("2025-03-26".to_string()),
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        assert_eq!(client.call_nodejs("one", None).await.unwrap(), "ran:one");
        {
            let inner = shared.lock().unwrap();
            assert_eq!(inner.init_count, 2);
            assert_eq!(inner.init_versions, vec!["2025-11-25", "2025-03-26"]);
        }
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn structured_content_is_returned_when_text_output_is_empty() {
        let inner = MockInner {
            token: "test-token".to_string(),
            structured_only: true,
            ..Default::default()
        };
        let (url, _shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.connect().await.unwrap();
        assert_eq!(
            client.call_nodejs("one", None).await.unwrap(),
            "{\"ok\":true}"
        );
        client.close().await.unwrap();
    }

    #[tokio::test]
    async fn health_check_reconnects_after_failure() {
        let inner = MockInner {
            token: "test-token".to_string(),
            ..Default::default()
        };
        let (url, shared) = start_mock(inner).await;
        let client = EgoMcpClient::new(&url, "test-token").unwrap();

        client.check_health().await.unwrap();
        shared.lock().unwrap().down = true;
        let error = client.check_health().await.unwrap_err();
        assert!(error.message.starts_with("ego-bridge health check failed:"));
        shared.lock().unwrap().down = false;
        client.check_health().await.unwrap();
        assert_eq!(shared.lock().unwrap().init_count, 2);
        client.close().await.unwrap();
    }
}
