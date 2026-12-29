use crate::config::parse_listen_address;
use crate::mcp::{
    rpc_error_with_null, McpServer, SERVER_NAME, SERVER_VERSION, SUPPORTED_PROTOCOL_VERSIONS,
};
use crate::workbench_page::WORKBENCH_PAGE_HTML;
use crate::xianyu::inbox::{InboxController, ReadInboxInput};
use crate::xianyu::login::LoginStatusInput;
use crate::xianyu::types::{LoginQrInput, XianyuToolService};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use futures::stream::Stream;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const DEFAULT_SESSION_IDLE_TIMEOUT_MS: u64 = 30 * 60 * 1000;
const DEFAULT_MAX_SWEEP_INTERVAL_MS: u64 = 60_000;
const MAX_REQUEST_BODY_SIZE: usize = 4 * 1024 * 1024;
const MAX_BATCH_SIZE: usize = 100;
const SSE_KEEPALIVE_MS: u64 = 15_000;

#[derive(Debug, Clone, Default)]
pub struct HttpServerOptions {
    pub session_idle_timeout_ms: Option<u64>,
    pub session_sweep_interval_ms: Option<u64>,
}

struct SessionEntry {
    id: String,
    last_activity_ms: AtomicI64,
    active_requests: AtomicUsize,
    sse_active: AtomicBool,
    closed: CancellationToken,
}

impl SessionEntry {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            last_activity_ms: AtomicI64::new(now_millis()),
            active_requests: AtomicUsize::new(0),
            sse_active: AtomicBool::new(false),
            closed: CancellationToken::new(),
        }
    }

    fn touch(&self) {
        self.last_activity_ms.store(now_millis(), Ordering::Relaxed);
    }

    fn close(&self) {
        self.closed.cancel();
    }
}

struct ActivityGuard {
    entry: Arc<SessionEntry>,
}

impl ActivityGuard {
    fn enter(entry: &Arc<SessionEntry>) -> Self {
        entry.active_requests.fetch_add(1, Ordering::Relaxed);
        entry.touch();
        Self {
            entry: entry.clone(),
        }
    }
}

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        self.entry.active_requests.fetch_sub(1, Ordering::Relaxed);
        self.entry.touch();
    }
}

struct AppState {
    token: String,
    service: Arc<dyn XianyuToolService>,
    inbox: Arc<InboxController>,
    mcp: Arc<McpServer>,
    sessions: RwLock<HashMap<String, Arc<SessionEntry>>>,
    shutdown: CancellationToken,
    closing: AtomicBool,
}

pub struct HttpServerHandle {
    pub host: String,
    pub port: u16,
    pub url: String,
    pub mcp_url: String,
    state: Arc<AppState>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl HttpServerHandle {
    pub async fn close(&self) {
        if !self.state.closing.swap(true, Ordering::SeqCst) {
            self.state.shutdown.cancel();
            let entries: Vec<Arc<SessionEntry>> = {
                let mut map = self.state.sessions.write().unwrap();
                let values = map.values().cloned().collect();
                map.clear();
                values
            };
            for entry in entries {
                entry.close();
            }
        }
        let mut guard = self.join.lock().await;
        if let Some(handle) = guard.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for HttpServerHandle {
    fn drop(&mut self) {
        self.state.shutdown.cancel();
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub async fn start_http_server(
    xianyu_listen: &str,
    xianyu_token: &str,
    service: Arc<dyn XianyuToolService>,
    inbox: Arc<InboxController>,
    options: HttpServerOptions,
) -> Result<HttpServerHandle, String> {
    let listen = parse_listen_address(xianyu_listen)?;
    let idle_timeout_ms = options
        .session_idle_timeout_ms
        .unwrap_or(DEFAULT_SESSION_IDLE_TIMEOUT_MS);
    if idle_timeout_ms == 0 {
        return Err("Invalid sessionIdleTimeoutMs: 0".to_string());
    }
    let sweep_interval_ms = options
        .session_sweep_interval_ms
        .unwrap_or_else(|| (idle_timeout_ms / 2).clamp(20, DEFAULT_MAX_SWEEP_INTERVAL_MS));
    if sweep_interval_ms == 0 {
        return Err("Invalid sessionSweepIntervalMs: 0".to_string());
    }

    let shutdown = CancellationToken::new();
    let state = Arc::new(AppState {
        token: xianyu_token.to_string(),
        mcp: McpServer::new(service.clone(), inbox.clone()),
        service,
        inbox,
        sessions: RwLock::new(HashMap::new()),
        shutdown: shutdown.clone(),
        closing: AtomicBool::new(false),
    });

    let sweep_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(sweep_interval_ms));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = sweep_state.shutdown.cancelled() => break,
                _ = interval.tick() => {
                    if sweep_state.closing.load(Ordering::Relaxed) {
                        break;
                    }
                    let now = now_millis();
                    let expired: Vec<Arc<SessionEntry>> = {
                        let mut map = sweep_state.sessions.write().unwrap();
                        let keys: Vec<String> = map
                            .iter()
                            .filter(|(_, e)| {
                                e.active_requests.load(Ordering::Relaxed) == 0
                                    && now - e.last_activity_ms.load(Ordering::Relaxed) >= idle_timeout_ms as i64
                            })
                            .map(|(k, _)| k.clone())
                            .collect();
                        keys.into_iter().filter_map(|k| map.remove(&k)).collect()
                    };
                    for entry in expired {
                        entry.close();
                    }
                }
            }
        }
    });

    let app = Router::new()
        .route("/healthz", any(health_handler))
        .route("/setup", any(setup_page_handler))
        .route("/", any(setup_page_handler))
        .route("/workbench", any(setup_page_handler))
        .route("/api/workbench/overview", any(workbench_overview_handler))
        .route(
            "/api/workbench/login-state",
            any(workbench_login_state_handler),
        )
        .route("/api/workbench/qr", any(workbench_qr_handler))
        .route("/api/workbench/qr-status", any(workbench_qr_status_handler))
        .route("/api/workbench/logout", any(workbench_logout_handler))
        .route("/mcp", any(mcp_handler))
        .fallback(not_found_handler)
        .layer(axum::extract::DefaultBodyLimit::disable())
        .with_state(state.clone());

    let bind_host = listen.host.trim_start_matches('[').trim_end_matches(']');
    let listener = tokio::net::TcpListener::bind((bind_host, listen.port))
        .await
        .map_err(|e| {
            format!(
                "Failed to listen on {}:{}: {e} (if the port is already in use, is another xianyu-mcp already running?)",
                listen.host, listen.port
            )
        })?;
    let local_addr = listener.local_addr().map_err(|e| e.to_string())?;

    let server_shutdown = shutdown.clone();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(server_shutdown.cancelled_owned())
            .await;
    });

    let display = display_host(&listen.host);
    let url = format!("http://{display}:{}", local_addr.port());
    Ok(HttpServerHandle {
        host: listen.host,
        port: local_addr.port(),
        url: url.clone(),
        mcp_url: format!("{url}/mcp"),
        state,
        join: Mutex::new(Some(join)),
    })
}

fn display_host(host: &str) -> String {
    if host == "0.0.0.0" {
        "127.0.0.1".to_string()
    } else if host == "::" || host == "0:0:0:0:0:0:0:0" {
        "[::1]".to_string()
    } else if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

fn json_response_with(
    status: StatusCode,
    value: &Value,
    content_type: &'static str,
    extra: &[(&str, &str)],
    no_store: bool,
) -> Response {
    let body = value.to_string();
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type);
    if no_store {
        builder = builder.header(header::CACHE_CONTROL, "no-store");
    }
    for (k, v) in extra {
        builder = builder.header(*k, *v);
    }
    builder
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn outer_json(status: StatusCode, value: &Value) -> Response {
    json_response_with(status, value, "application/json; charset=utf-8", &[], true)
}

fn transport_json(status: StatusCode, value: &Value) -> Response {
    json_response_with(status, value, "application/json", &[], false)
}

fn transport_error(status: StatusCode, code: i64, message: &str) -> Response {
    transport_json(status, &rpc_error_with_null(code, message))
}

fn empty_response(status: StatusCode) -> Response {
    let mut resp = Response::new(axum::body::Body::empty());
    *resp.status_mut() = status;
    resp
}

async fn not_found_handler() -> Response {
    outer_json(StatusCode::NOT_FOUND, &json!({ "error": "not_found" }))
}

const SETUP_PAGE_HTML: &str = WORKBENCH_PAGE_HTML;

async fn setup_page_handler(req: Request) -> Response {
    if req.method() != axum::http::Method::GET {
        return json_response_with(
            StatusCode::METHOD_NOT_ALLOWED,
            &json!({ "error": "method_not_allowed" }),
            "application/json; charset=utf-8",
            &[("allow", "GET")],
            true,
        );
    }
    let builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store");
    builder
        .body(axum::body::Body::from(SETUP_PAGE_HTML))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn workbench_unauthorized() -> Response {
    outer_json(
        StatusCode::UNAUTHORIZED,
        &json!({
            "error": "unauthorized",
            "message": "A valid bearer token is required (Authorization: Bearer <token>)",
        }),
    )
}

fn workbench_method_not_allowed(allow: &str) -> Response {
    json_response_with(
        StatusCode::METHOD_NOT_ALLOWED,
        &json!({ "error": "method_not_allowed" }),
        "application/json; charset=utf-8",
        &[("allow", allow)],
        true,
    )
}

fn workbench_service_error(err: crate::error::XianyuError) -> Response {
    outer_json(
        StatusCode::BAD_GATEWAY,
        &json!({
            "error": err.code,
            "message": crate::mcp::redact_secrets(&err.message),
        }),
    )
}

async fn workbench_body_json(req: Request) -> Result<Value, Response> {
    let bytes = to_bytes(req.into_body(), MAX_REQUEST_BODY_SIZE)
        .await
        .map_err(|_| {
            workbench_service_error(crate::error::XianyuError::new(
                "invalid_body",
                "Failed to read request body",
            ))
        })?;
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice::<Value>(&bytes).map_err(|_| {
        outer_json(
            StatusCode::BAD_REQUEST,
            &json!({ "error": "invalid_json", "message": "Request body must be valid JSON" }),
        )
    })
}

async fn workbench_overview_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return workbench_unauthorized();
    }
    if req.method() != axum::http::Method::GET {
        return workbench_method_not_allowed("GET");
    }
    let (inbox_status, inbox_value, inbox_error) = match state.inbox.status().await {
        Ok(st) => (
            "ok",
            serde_json::to_value(st).unwrap_or_else(|_| json!({})),
            None,
        ),
        Err(err) => (
            "error",
            json!({}),
            Some(crate::mcp::redact_secrets(&err.message)),
        ),
    };
    let recent_messages = match state
        .inbox
        .read_inbox(ReadInboxInput {
            id_or_url: None,
            limit: Some(20),
        })
        .await
    {
        Ok(r) => serde_json::to_value(r.messages).unwrap_or_else(|_| json!([])),
        Err(_) => json!([]),
    };
    let (ego_status, ego_error) = if state.service.supports_health_check() {
        match state.service.check_health().await {
            Ok(()) => ("ok", None),
            Err(msg) => ("error", Some(crate::mcp::redact_secrets(&msg))),
        }
    } else {
        ("unchecked", None)
    };
    let active_sessions = state.sessions.read().unwrap().len();
    let mut body = json!({
        "version": SERVER_VERSION,
        "serverName": SERVER_NAME,
        "egoStatus": ego_status,
        "inboxStatus": inbox_status,
        "inbox": inbox_value,
        "recentMessages": recent_messages,
        "activeSessions": active_sessions,
    });
    if let Some(e) = ego_error {
        body["egoError"] = Value::String(e);
    }
    if let Some(e) = inbox_error {
        body["inboxError"] = Value::String(e);
    }
    outer_json(StatusCode::OK, &body)
}

async fn workbench_login_state_handler(
    State(state): State<Arc<AppState>>,
    req: Request,
) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return workbench_unauthorized();
    }
    if req.method() != axum::http::Method::POST {
        return workbench_method_not_allowed("POST");
    }
    match state.service.get_login_state().await {
        Ok(r) => outer_json(
            StatusCode::OK,
            &serde_json::to_value(r).unwrap_or_else(|_| json!({})),
        ),
        Err(e) => workbench_service_error(e),
    }
}

async fn workbench_qr_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return workbench_unauthorized();
    }
    if req.method() != axum::http::Method::POST {
        return workbench_method_not_allowed("POST");
    }
    if let Err(resp) = workbench_body_json(req).await {
        return resp;
    }
    match state
        .service
        .get_login_qr(LoginQrInput {
            include_image: true,
        })
        .await
    {
        Ok(out) => {
            let mut v = serde_json::to_value(out.result).unwrap_or_else(|_| json!({}));
            if let Some(map) = v.as_object_mut() {
                map.insert(
                    "imageBase64".into(),
                    out.png_base64.map(Value::String).unwrap_or(Value::Null),
                );
            }
            outer_json(StatusCode::OK, &v)
        }
        Err(e) => workbench_service_error(e),
    }
}

async fn workbench_qr_status_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return workbench_unauthorized();
    }
    if req.method() != axum::http::Method::POST {
        return workbench_method_not_allowed("POST");
    }
    let body = match workbench_body_json(req).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let timeout_seconds = body
        .get("timeoutSeconds")
        .and_then(|v| v.as_i64())
        .unwrap_or(10)
        .clamp(1, 30);
    match state
        .service
        .get_login_status(LoginStatusInput {
            timeout_seconds: Some(timeout_seconds),
        })
        .await
    {
        Ok(r) => outer_json(
            StatusCode::OK,
            &serde_json::to_value(r).unwrap_or_else(|_| json!({})),
        ),
        Err(e) => workbench_service_error(e),
    }
}

async fn workbench_logout_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return workbench_unauthorized();
    }
    if req.method() != axum::http::Method::POST {
        return workbench_method_not_allowed("POST");
    }
    match state.service.logout_login().await {
        Ok(r) => outer_json(
            StatusCode::OK,
            &serde_json::to_value(r).unwrap_or_else(|_| json!({})),
        ),
        Err(e) => workbench_service_error(e),
    }
}

async fn health_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if req.method() != axum::http::Method::GET {
        return json_response_with(
            StatusCode::METHOD_NOT_ALLOWED,
            &json!({ "error": "method_not_allowed" }),
            "application/json; charset=utf-8",
            &[("allow", "GET")],
            true,
        );
    }

    let (inbox_status, inbox_error) = match state.inbox.status().await {
        Ok(_) => ("ok", None),
        Err(err) => ("error", Some(crate::mcp::redact_secrets(&err.message))),
    };
    let (ego_status, ego_error) = if state.service.supports_health_check() {
        match state.service.check_health().await {
            Ok(()) => ("ok", None),
            Err(msg) => ("error", Some(crate::mcp::redact_secrets(&msg))),
        }
    } else {
        ("unchecked", None)
    };
    let healthy = inbox_status == "ok" && ego_status != "error";
    let sessions = state.sessions.read().unwrap().len();
    let mut body = json!({
        "status": if healthy { "ok" } else { "error" },
        "name": SERVER_NAME,
        "version": SERVER_VERSION,
        "sessions": sessions,
        "inbox": inbox_status,
        "ego": ego_status,
    });
    if let Some(e) = inbox_error {
        body["inboxError"] = Value::String(e);
    }
    if let Some(e) = ego_error {
        body["egoError"] = Value::String(e);
    }
    outer_json(
        if healthy {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        &body,
    )
}

fn is_authorized(headers: &HeaderMap, expected: &str) -> bool {
    let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let trimmed = raw.trim();
    let Some(rest) = trimmed
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case("bearer"))
    else {
        return false;
    };
    let _ = rest;
    let after = &trimmed[6..];
    let ws_len = after.len() - after.trim_start().len();
    if ws_len == 0 || ws_len == after.len() {
        return false;
    }
    let provided = &after.as_bytes()[ws_len..];
    let expected_bytes = expected.as_bytes();
    provided.len() == expected_bytes.len() && provided.ct_eq(expected_bytes).into()
}

fn session_id_from_headers(headers: &HeaderMap) -> Option<String> {
    headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn validate_protocol_version(headers: &HeaderMap) -> Option<Response> {
    if let Some(v) = headers.get("mcp-protocol-version") {
        let s = v.to_str().unwrap_or("");
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&s) {
            return Some(transport_error(
                StatusCode::BAD_REQUEST,
                -32000,
                &format!(
                    "Bad Request: Unsupported protocol version: {s} (supported versions: {})",
                    SUPPORTED_PROTOCOL_VERSIONS.join(", ")
                ),
            ));
        }
    }
    None
}

fn is_valid_jsonrpc_message(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    if obj.get("jsonrpc").and_then(|x| x.as_str()) != Some("2.0") {
        return false;
    }
    if let Some(method) = obj.get("method") {
        if !method.is_string() {
            return false;
        }
        if let Some(id) = obj.get("id") {
            if !id.is_string() && !id.is_number() {
                return false;
            }
        }
        if let Some(params) = obj.get("params") {
            if !params.is_object() && !params.is_array() {
                return false;
            }
        }
        return true;
    }
    if obj.contains_key("result") || obj.contains_key("error") {
        return match obj.get("id") {
            Some(id) => id.is_null() || id.is_string() || id.is_number(),
            None => false,
        };
    }
    false
}

fn is_initialize_message(v: &Value) -> bool {
    v.get("method").and_then(|m| m.as_str()) == Some("initialize")
        && v.get("id")
            .map(|i| i.is_string() || i.is_number())
            .unwrap_or(false)
}

async fn mcp_handler(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !is_authorized(req.headers(), &state.token) {
        return json_response_with(
            StatusCode::UNAUTHORIZED,
            &json!({
                "error": "unauthorized",
                "message": "A valid bearer token is required (Authorization: Bearer <token>)",
            }),
            "application/json; charset=utf-8",
            &[("www-authenticate", "Bearer realm=\"xianyu\"")],
            true,
        );
    }

    let method = req.method().clone();
    if method != axum::http::Method::POST
        && method != axum::http::Method::GET
        && method != axum::http::Method::DELETE
    {
        return json_response_with(
            StatusCode::METHOD_NOT_ALLOWED,
            &rpc_error_with_null(-32000, "Method not allowed"),
            "application/json; charset=utf-8",
            &[("allow", "GET, POST, DELETE")],
            true,
        );
    }

    let headers = req.headers().clone();
    let session_id = session_id_from_headers(&headers);

    if method == axum::http::Method::POST && session_id.is_none() {
        return handle_new_session_post(state, headers, req).await;
    }

    let Some(sid) = session_id else {
        return outer_json(
            StatusCode::BAD_REQUEST,
            &rpc_error_with_null(-32000, "Bad Request: Mcp-Session-Id header is required"),
        );
    };
    let entry = {
        let map = state.sessions.read().unwrap();
        map.get(&sid).cloned()
    };
    let Some(entry) = entry else {
        return outer_json(
            StatusCode::NOT_FOUND,
            &rpc_error_with_null(-32001, "Session not found"),
        );
    };
    if entry.closed.is_cancelled() {
        return outer_json(
            StatusCode::NOT_FOUND,
            &rpc_error_with_null(-32001, "Session not found"),
        );
    }

    if method == axum::http::Method::GET {
        return handle_get_on_session(state, entry, headers).await;
    }
    if method == axum::http::Method::DELETE {
        let _guard = ActivityGuard::enter(&entry);
        if let Some(resp) = validate_protocol_version(&headers) {
            return resp;
        }
        remove_session(&state, &sid);
        entry.close();
        return empty_response(StatusCode::OK);
    }

    let _guard = ActivityGuard::enter(&entry);
    handle_post_on_session(state, entry, headers, req).await
}

fn remove_session(state: &AppState, sid: &str) {
    let removed = state.sessions.write().unwrap().remove(sid).is_some();
    if removed {
        tracing::debug!(session_id = %sid, "MCP session removed");
    }
}

async fn handle_new_session_post(
    state: Arc<AppState>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    let parsed = match parse_post_body(headers, req).await {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let has_init = parsed.iter().any(is_initialize_message);
    if !has_init {
        return transport_error(
            StatusCode::BAD_REQUEST,
            -32000,
            "Bad Request: Server not initialized",
        );
    }
    if parsed.len() > 1 {
        return transport_error(
            StatusCode::BAD_REQUEST,
            -32600,
            "Invalid Request: Only one initialization request is allowed",
        );
    }

    let sid = Uuid::new_v4().to_string();
    tracing::info!(session_id = %sid, "MCP session created");
    let entry = Arc::new(SessionEntry::new(&sid));
    state
        .sessions
        .write()
        .unwrap()
        .insert(sid.clone(), entry.clone());
    let _guard = ActivityGuard::enter(&entry);
    let mut responses = Vec::new();
    for msg in &parsed {
        if let Some(resp) = state.mcp.handle_rpc(msg).await {
            responses.push(resp);
        }
    }
    if responses.is_empty() {
        return empty_response(StatusCode::ACCEPTED);
    }
    let body = if responses.len() == 1 {
        responses.pop().unwrap()
    } else {
        Value::Array(responses)
    };
    json_response_with(
        StatusCode::OK,
        &body,
        "application/json",
        &[("mcp-session-id", &sid)],
        false,
    )
}

async fn handle_post_on_session(
    state: Arc<AppState>,
    entry: Arc<SessionEntry>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    let parsed = match parse_post_body(headers.clone(), req).await {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let init_count = parsed.iter().filter(|m| is_initialize_message(m)).count();
    if init_count > 0 {
        if init_count > 1 || parsed.len() > 1 {
            return transport_error(
                StatusCode::BAD_REQUEST,
                -32600,
                "Invalid Request: Only one initialization request is allowed",
            );
        }
        return transport_error(
            StatusCode::BAD_REQUEST,
            -32600,
            "Invalid Request: Server already initialized",
        );
    }
    if let Some(resp) = validate_protocol_version(&headers) {
        return resp;
    }
    let has_requests = parsed
        .iter()
        .any(|m| m.get("method").is_some() && m.get("id").map(|i| !i.is_null()).unwrap_or(false));
    if !has_requests {
        return empty_response(StatusCode::ACCEPTED);
    }
    let mut responses = Vec::new();
    for msg in &parsed {
        if msg.get("method").is_some() && msg.get("id").map(|i| !i.is_null()).unwrap_or(false) {
            if let Some(resp) = state.mcp.handle_rpc(msg).await {
                responses.push(resp);
            }
        }
    }
    if responses.is_empty() {
        return empty_response(StatusCode::ACCEPTED);
    }
    let body = if responses.len() == 1 {
        responses.pop().unwrap()
    } else {
        Value::Array(responses)
    };
    json_response_with(
        StatusCode::OK,
        &body,
        "application/json",
        &[("mcp-session-id", entry.id.as_str())],
        false,
    )
}

async fn parse_post_body(headers: HeaderMap, req: Request) -> Result<Vec<Value>, Response> {
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !accept.contains("application/json") || !accept.contains("text/event-stream") {
        return Err(transport_error(
            StatusCode::NOT_ACCEPTABLE,
            -32000,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
        ));
    }
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let essence = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if essence != "application/json" {
        return Err(transport_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            -32000,
            "Unsupported Media Type: Content-Type must be application/json",
        ));
    }
    let content_length_over = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|n| n > MAX_REQUEST_BODY_SIZE as u64)
        .unwrap_or(false);
    if content_length_over {
        return Err(transport_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            -32000,
            &format!(
                "Payload Too Large: Request body must not exceed {MAX_REQUEST_BODY_SIZE} bytes"
            ),
        ));
    }

    let bytes = match to_bytes(req.into_body(), MAX_REQUEST_BODY_SIZE + 1).await {
        Ok(b) => b,
        Err(_) => {
            return Err(transport_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                -32000,
                &format!(
                    "Payload Too Large: Request body must not exceed {MAX_REQUEST_BODY_SIZE} bytes"
                ),
            ))
        }
    };
    if bytes.len() > MAX_REQUEST_BODY_SIZE {
        return Err(transport_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            -32000,
            &format!(
                "Payload Too Large: Request body must not exceed {MAX_REQUEST_BODY_SIZE} bytes"
            ),
        ));
    }
    let raw: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return Err(transport_error(
                StatusCode::BAD_REQUEST,
                -32700,
                "Parse error: Invalid JSON",
            ))
        }
    };
    let messages = match raw {
        Value::Array(arr) => {
            if arr.len() > MAX_BATCH_SIZE {
                return Err(transport_error(
                    StatusCode::BAD_REQUEST,
                    -32600,
                    &format!("Invalid Request: Batch must not exceed {MAX_BATCH_SIZE} messages"),
                ));
            }
            arr
        }
        single => vec![single],
    };
    if !messages.iter().all(is_valid_jsonrpc_message) {
        return Err(transport_error(
            StatusCode::BAD_REQUEST,
            -32700,
            "Parse error: Invalid JSON-RPC message",
        ));
    }
    Ok(messages)
}

async fn handle_get_on_session(
    _state: Arc<AppState>,
    entry: Arc<SessionEntry>,
    headers: HeaderMap,
) -> Response {
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !accept.contains("text/event-stream") {
        return transport_error(
            StatusCode::NOT_ACCEPTABLE,
            -32000,
            "Not Acceptable: Client must accept text/event-stream",
        );
    }
    if let Some(resp) = validate_protocol_version(&headers) {
        return resp;
    }
    if entry.sse_active.swap(true, Ordering::SeqCst) {
        return transport_error(
            StatusCode::CONFLICT,
            -32000,
            "Conflict: Only one SSE stream is allowed per session",
        );
    }

    let stream = SseKeepAliveStream {
        entry: entry.clone(),
        interval: {
            let period = Duration::from_millis(SSE_KEEPALIVE_MS);
            let mut i = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            i
        },
    };
    let builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header(header::CONNECTION, "keep-alive")
        .header("x-accel-buffering", "no")
        .header("mcp-session-id", entry.id.as_str());
    builder
        .body(axum::body::Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

struct SseKeepAliveStream {
    entry: Arc<SessionEntry>,
    interval: tokio::time::Interval,
}

impl Stream for SseKeepAliveStream {
    type Item = Result<Vec<u8>, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let closed_token = self.entry.closed.clone();
        let closed_fut = closed_token.cancelled();
        tokio::pin!(closed_fut);
        if closed_fut.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        match self.interval.poll_tick(cx) {
            Poll::Ready(_) => Poll::Ready(Some(Ok(b": keepalive\n\n".to_vec()))),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for SseKeepAliveStream {
    fn drop(&mut self) {
        self.entry.sse_active.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::xianyu::inbox::InboxOptions;
    use crate::xianyu::types::*;
    use tempfile::tempdir;

    struct MockService {
        fail_health: bool,
    }

    #[async_trait::async_trait]
    impl XianyuToolService for MockService {
        async fn search(&self, input: SearchInput) -> crate::error::XResult<SearchResult> {
            Ok(SearchResult {
                keyword: input.keyword,
                page: input.page.unwrap_or(1),
                page_size: input.limit.unwrap_or(20),
                total_pages: Some(3),
                count: 0,
                items: vec![],
            })
        }
        async fn get_item(&self, input: ItemInput) -> crate::error::XResult<ItemDetail> {
            Err(crate::error::XianyuError::new(
                "EGO_UNAVAILABLE",
                format!(
                    "ego failed for {} with Bearer xy_super_secret_token and token=abc12345",
                    input.id_or_url
                ),
            ))
        }
        async fn get_skus(
            &self,
            _: ItemInput,
        ) -> crate::error::XResult<crate::xianyu::sku::ItemSkuResult> {
            unimplemented!()
        }
        async fn get_item_images(
            &self,
            _: ItemImagesInput,
        ) -> crate::error::XResult<ItemImagesResult> {
            unimplemented!()
        }
        async fn get_chat(
            &self,
            _: ChatInput,
            _: ChatReadOptions,
        ) -> crate::error::XResult<crate::xianyu::chat::ItemChatResult> {
            unimplemented!()
        }
        async fn send_chat_message(
            &self,
            _: SendChatMessageInput,
        ) -> crate::error::XResult<crate::xianyu::chat::SendChatMessageResult> {
            unimplemented!()
        }
        async fn get_login_qr(&self, input: LoginQrInput) -> crate::error::XResult<LoginQrOutput> {
            Ok(LoginQrOutput {
                result: crate::xianyu::login::LoginQrResult {
                    status: "waiting_scan".into(),
                    qr_text: Some("https://passport.goofish.com/qrcodeCheck.htm?lgToken=wb".into()),
                    terminal_qr: Some("████\n█  █\n████".into()),
                    image_path: Some("C:/temp/wb-qr.png".into()),
                    expires_in_seconds: 120,
                    already_logged_in: false,
                    message: "scan".into(),
                    fetched_at: "2026-12-29T00:00:00Z".into(),
                },
                png_base64: if input.include_image {
                    Some("aGVsbG8=".into())
                } else {
                    None
                },
            })
        }
        async fn get_login_status(
            &self,
            _: LoginStatusInput,
        ) -> crate::error::XResult<LoginStatusResult> {
            Ok(LoginStatusResult {
                status: "logged_in".into(),
                logged_in: true,
                last_qr_code_status: Some("CONFIRMED".into()),
                reason: None,
                checked_at: "2026-12-29T00:00:00Z".into(),
            })
        }
        async fn get_login_state(&self) -> crate::error::XResult<LoginStateResult> {
            Ok(LoginStateResult {
                logged_in: true,
                nickname: Some("测试用户".into()),
                checked_at: "2026-12-29T00:00:00Z".into(),
            })
        }
        async fn logout_login(&self) -> crate::error::XResult<LogoutResult> {
            Ok(LogoutResult {
                logged_out: true,
                logged_in: false,
                message: "cleared".into(),
                checked_at: "2026-12-29T00:00:00Z".into(),
            })
        }
        fn supports_health_check(&self) -> bool {
            self.fail_health
        }
        async fn check_health(&self) -> Result<(), String> {
            if self.fail_health {
                Err("ego down xy_abcdef123456".into())
            } else {
                Ok(())
            }
        }
    }

    async fn spawn_server(
        service: Arc<MockService>,
        opts: HttpServerOptions,
        corrupt_inbox: bool,
    ) -> (HttpServerHandle, tempfile::TempDir, AppConfig) {
        let dir = tempdir().unwrap();
        let inbox_path = dir.path().join("inbox.json");
        if corrupt_inbox {
            std::fs::write(&inbox_path, "{ not valid json").unwrap();
        }
        let read_chat: crate::xianyu::inbox::ReadChatFn =
            Arc::new(|_, _| Box::pin(async { unreachable!() }));
        let inbox = InboxController::new(InboxOptions::new(&inbox_path, read_chat));
        let cfg = AppConfig {
            xianyu_listen: "127.0.0.1:8788".into(),
            xianyu_token: "xy_unit_test_token_do_not_use".into(),
            ego_mcp_url: "http://127.0.0.1:1/mcp".into(),
            ego_mcp_token: "unused".into(),
            xianyu_inbox_path: inbox_path.to_string_lossy().into_owned(),
            xianyu_watch_interval_ms: 30_000,
            log_level: "warn".into(),
            open_browser: false,
        };
        let free_port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let listen_addr = format!("127.0.0.1:{free_port}");
        let handle = start_http_server(&listen_addr, &cfg.xianyu_token, service, inbox, opts)
            .await
            .unwrap();
        (handle, dir, cfg)
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder().build().unwrap()
    }

    fn auth(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
        req.header("authorization", format!("Bearer {token}"))
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
    }

    async fn init_session(c: &reqwest::Client, url: &str, token: &str) -> (String, Value) {
        let r = auth(c.post(url), token)
            .body(
                json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        let status = r.status();
        let headers_clone = r.headers().clone();
        let text = r.text().await.unwrap();
        assert_eq!(status, 200, "init failed: {text}");
        let sid = headers_clone
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let body: Value = serde_json::from_str(&text).unwrap();
        (sid, body)
    }

    #[tokio::test]
    async fn health_auth_routes_and_mcp_session_flow() {
        let token = "xy_unit_test_token_do_not_use";
        let (handle, _dir, _) = spawn_server(
            Arc::new(MockService { fail_health: false }),
            HttpServerOptions::default(),
            false,
        )
        .await;
        let c = client();

        let h = c
            .get(format!("{}/healthz", handle.url))
            .send()
            .await
            .unwrap();
        assert_eq!(h.status(), 200);
        let hb: Value = h.json().await.unwrap();
        assert_eq!(hb["status"], "ok");
        assert_eq!(hb["name"], "xianyu");
        assert_eq!(hb["ego"], "unchecked");

        assert_eq!(
            c.post(format!("{}/healthz", handle.url))
                .send()
                .await
                .unwrap()
                .status(),
            405
        );
        assert_eq!(
            c.get(format!("{}/nope", handle.url))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        assert_eq!(
            c.post(&handle.mcp_url)
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            auth(c.post(&handle.mcp_url), "wrong")
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        let (sid, init_body) = init_session(&c, &handle.mcp_url, token).await;
        assert_eq!(init_body["result"]["serverInfo"]["name"], "xianyu");
        assert_eq!(init_body["result"]["protocolVersion"], "2025-06-18");
        assert!(init_body["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("验货宝"));

        let notif = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(notif.status(), 202);

        let list = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(list.status(), 200);
        let lb: Value = list.json().await.unwrap();
        assert_eq!(lb["result"]["tools"].as_array().unwrap().len(), 13);

        let call = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"xianyu_search","arguments":{"keyword":"机械键盘"}}}).to_string())
            .send().await.unwrap();
        let cb: Value = call.json().await.unwrap();
        assert!(cb["result"].get("isError").is_none());
        assert_eq!(cb["result"]["structuredContent"]["pageSize"], 20);

        let fail = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"xianyu_get_item","arguments":{"idOrUrl":"123"}}}).to_string())
            .send().await.unwrap();
        let fb: Value = fail.json().await.unwrap();
        assert_eq!(fb["result"]["isError"], true);
        assert!(fb["result"].get("structuredContent").is_none());
        let raw = fb.to_string();
        assert!(
            !raw.contains("xy_super_secret_token") && !raw.contains("abc12345"),
            "{raw}"
        );

        // Header checks
        let bad_accept = c
            .post(&handle.mcp_url)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":5,"method":"ping"}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(bad_accept.status(), 406);

        let bad_ct = c
            .post(&handle.mcp_url)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "text/plain")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_ct.status(), 415);

        let bad_ver = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .header("mcp-protocol-version", "1999-01-01")
            .body(json!({"jsonrpc":"2.0","id":6,"method":"ping"}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(bad_ver.status(), 400);

        let reinit = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":7,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}).to_string())
            .send().await.unwrap();
        assert_eq!(reinit.status(), 400);

        // SSE GET and conflict
        let sse_resp = c
            .get(&handle.mcp_url)
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "text/event-stream")
            .header("mcp-session-id", &sid)
            .send()
            .await
            .unwrap();
        assert_eq!(sse_resp.status(), 200);
        assert_eq!(
            sse_resp.headers().get("content-type").unwrap(),
            "text/event-stream"
        );
        let conflict = c
            .get(&handle.mcp_url)
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "text/event-stream")
            .header("mcp-session-id", &sid)
            .send()
            .await
            .unwrap();
        assert_eq!(conflict.status(), 409);
        drop(sse_resp);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let del = c
            .delete(&handle.mcp_url)
            .header("authorization", format!("Bearer {token}"))
            .header("mcp-session-id", &sid)
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), 200);
        let after = auth(c.post(&handle.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":8,"method":"tools/list"}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(after.status(), 404);

        handle.close().await;
        assert!(c
            .get(format!("{}/healthz", handle.url))
            .send()
            .await
            .is_err());
    }

    #[tokio::test]
    async fn setup_page_serves_html_without_embedding_token() {
        let token = "xy_unit_test_token_do_not_use";
        let (handle, _dir, _) = spawn_server(
            Arc::new(MockService { fail_health: false }),
            HttpServerOptions::default(),
            false,
        )
        .await;
        let c = client();
        for path in ["/setup", "/"] {
            let r = c
                .get(format!("{}{}", handle.url, path))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            assert!(r
                .headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("text/html"));
            let body = r.text().await.unwrap();
            assert!(body.contains("location.hash"));
            assert!(
                !body.contains(token),
                "page HTML must never embed server token"
            );
        }
        let post = c
            .post(format!("{}/setup", handle.url))
            .send()
            .await
            .unwrap();
        assert_eq!(post.status(), 405);
        handle.close().await;
    }

    #[tokio::test]
    async fn health_error_states_and_idle_sweep_and_batch() {
        let token = "xy_unit_test_token_do_not_use";
        let (handle, _dir, _) = spawn_server(
            Arc::new(MockService { fail_health: true }),
            HttpServerOptions {
                session_idle_timeout_ms: Some(500),
                session_sweep_interval_ms: Some(30),
            },
            true,
        )
        .await;
        let c = client();
        let h = c
            .get(format!("{}/healthz", handle.url))
            .send()
            .await
            .unwrap();
        assert_eq!(h.status(), 503);
        let hb: Value = h.json().await.unwrap();
        assert_eq!(hb["inbox"], "error");
        assert_eq!(hb["ego"], "error");
        assert!(hb["inboxError"]
            .as_str()
            .unwrap()
            .contains("Failed to load Xianyu inbox store"));
        assert!(!hb["egoError"].as_str().unwrap().contains("abcdef123456"));

        // Use a non-corrupt server for session sweep test
        let (h2, _d2, _) = spawn_server(
            Arc::new(MockService { fail_health: false }),
            HttpServerOptions {
                session_idle_timeout_ms: Some(400),
                session_sweep_interval_ms: Some(30),
            },
            false,
        )
        .await;
        let (sid, _) = init_session(&c, &h2.mcp_url, token).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let batch = auth(c.post(&h2.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(
                json!([
                    {"jsonrpc":"2.0","id":1,"method":"ping"},
                    {"jsonrpc":"2.0","method":"notifications/cancelled","params":{}},
                    {"jsonrpc":"2.0","id":2,"method":"ping"}
                ])
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(batch.status(), 200);
        let bb: Value = batch.json().await.unwrap();
        assert_eq!(bb.as_array().unwrap().len(), 2);

        tokio::time::sleep(Duration::from_millis(700)).await;
        let expired = auth(c.post(&h2.mcp_url), token)
            .header("mcp-session-id", &sid)
            .body(json!({"jsonrpc":"2.0","id":9,"method":"ping"}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(expired.status(), 404);
        let hb: Value = c
            .get(format!("{}/healthz", h2.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(hb["sessions"], 0);

        handle.close().await;
        h2.close().await;
    }

    #[tokio::test]
    async fn workbench_endpoints_require_bearer_and_serve_payloads() {
        let token = "xy_unit_test_token_do_not_use";
        let (handle, _dir, _) = spawn_server(
            Arc::new(MockService { fail_health: false }),
            HttpServerOptions::default(),
            false,
        )
        .await;
        let c = client();

        let wb = c
            .get(format!("{}/workbench", handle.url))
            .send()
            .await
            .unwrap();
        assert_eq!(wb.status(), 200);
        let wb_html = wb.text().await.unwrap();
        assert!(wb_html.contains("login-form"));
        assert!(wb_html.contains("location.hash"));
        assert!(!wb_html.contains(token));
        assert!(!wb_html.contains("window.prompt"));

        for path in [
            "/api/workbench/overview",
            "/api/workbench/login-state",
            "/api/workbench/qr",
            "/api/workbench/qr-status",
            "/api/workbench/logout",
        ] {
            let r = c
                .get(format!("{}{}", handle.url, path))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 401, "GET {path} must require bearer");
            assert!(r.headers().get("www-authenticate").is_none());
            let rp = c
                .post(format!("{}{}", handle.url, path))
                .send()
                .await
                .unwrap();
            assert_eq!(rp.status(), 401, "POST {path} must require bearer");
            assert!(rp.headers().get("www-authenticate").is_none());
        }

        let bad = c
            .post(format!("{}/api/workbench/logout", handle.url))
            .header("authorization", "Bearer wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), 401);

        let ov = auth(
            c.get(format!("{}/api/workbench/overview", handle.url)),
            token,
        )
        .send()
        .await
        .unwrap();
        assert_eq!(ov.status(), 200);
        let ov_body: Value = ov.json().await.unwrap();
        assert_eq!(ov_body["version"], env!("CARGO_PKG_VERSION"));
        assert!(ov_body["inbox"].is_object());
        assert!(!ov_body.to_string().contains(token));

        let ls = auth(
            c.post(format!("{}/api/workbench/login-state", handle.url)),
            token,
        )
        .send()
        .await
        .unwrap();
        assert_eq!(ls.status(), 200);
        let ls_body: Value = ls.json().await.unwrap();
        assert_eq!(ls_body["loggedIn"], json!(true));
        assert_eq!(ls_body["nickname"], json!("测试用户"));

        let qr = auth(c.post(format!("{}/api/workbench/qr", handle.url)), token)
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(qr.status(), 200);
        let qr_body: Value = qr.json().await.unwrap();
        assert_eq!(qr_body["imageBase64"], json!("aGVsbG8="));
        assert_eq!(qr_body["status"], json!("waiting_scan"));

        let qs = auth(
            c.post(format!("{}/api/workbench/qr-status", handle.url)),
            token,
        )
        .header("content-type", "application/json")
        .body(r#"{"timeoutSeconds": 3}"#)
        .send()
        .await
        .unwrap();
        assert_eq!(qs.status(), 200);
        assert_eq!(qs.json::<Value>().await.unwrap()["loggedIn"], json!(true));

        let out = auth(
            c.post(format!("{}/api/workbench/logout", handle.url)),
            token,
        )
        .send()
        .await
        .unwrap();
        assert_eq!(out.status(), 200);
        assert_eq!(out.json::<Value>().await.unwrap()["loggedOut"], json!(true));

        let wrong_method = auth(c.get(format!("{}/api/workbench/logout", handle.url)), token)
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_method.status(), 405);

        let bad_json = auth(c.post(format!("{}/api/workbench/qr", handle.url)), token)
            .header("content-type", "application/json")
            .body("{not json")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_json.status(), 400);

        handle.close().await;
    }
}
