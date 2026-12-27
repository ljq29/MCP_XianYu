use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use serde_json::{json, Value};
use std::net::TcpListener as StdTcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Mutex;

const EXE_TOKEN: &str = "xy_exe_e2e_token_1234567890";
const EGO_TOKEN: &str = "ego-test-token-123";

#[derive(Default)]
struct MockEgoState {
    script_calls: AtomicUsize,
    auth_failures: AtomicUsize,
    initialized_headers: Mutex<Vec<String>>,
}

fn marker_response(payload: Value) -> String {
    let inner = serde_json::json!({ "spaceId": 4242, "result": payload });
    format!(
        "some browser console output\n__XIANYU_MCP_EGO_RESULT__{}\n",
        inner
    )
}

async fn mock_ego_handler(
    State(state): State<Arc<MockEgoState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let expected_auth = format!("Bearer {EGO_TOKEN}");
    let auth_ok = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == expected_auth)
        .unwrap_or(false);
    if !auth_ok {
        state.auth_failures.fetch_add(1, Ordering::SeqCst);
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }

    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return (StatusCode::BAD_REQUEST, "bad json").into_response(),
    };
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = msg.get("id").cloned().unwrap_or(Value::Null);

    if method.starts_with("notifications/") || id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }

    let result = match method {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"],
            "capabilities": { "tools": { "listChanged": true } },
            "serverInfo": { "name": "mock-ego-bridge", "version": "1.0.0" }
        }),
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": [{ "name": "nodejs", "description": "run js", "inputSchema": { "type": "object" } }]
        }),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            if name != "nodejs" {
                return StatusCode::OK
                    .json_body(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "unknown tool" } }));
            }
            let script = msg["params"]["arguments"]["script"].as_str().unwrap_or("");
            state.script_calls.fetch_add(1, Ordering::SeqCst);
            if script.contains("task.finish({ keep: [] })") {
                mcp_text_result(&marker_response(json!(true)))
            } else if script.contains("search-container--") {
                let inner = json!({
                    "status": "ok", "requestedPage": 1, "reachedPage": 1, "totalPages": 1,
                    "noResults": false, "pageOutOfRange": false,
                    "cards": [{
                        "href": "https://www.goofish.com/item?id=123456789012&categoryId=500",
                        "titleAttr": "索尼微单相机",
                        "titleText": "索尼微单相机 九成新",
                        "price": { "sign": "¥", "number": "2999", "decimal": "", "text": "¥2999" },
                        "notes": [{ "text": "5人想要", "title": "5人想要", "strikeThrough": false }],
                        "sellerText": "上海",
                        "sellerLabels": ["个人闲置"],
                        "imageSrc": null
                    }]
                });
                mcp_text_result(&marker_response(inner))
            } else {
                mcp_text_result(&marker_response(json!({
                    "status": "ok", "requestedId": "123456789012",
                    "data": { "sellerId": "s1", "sellerName": "卖家", "url": "", "messages": [] }
                })))
            }
        }
        _ => json!({}),
    };

    if method == "initialize" {
        state
            .initialized_headers
            .lock()
            .await
            .push(format!("{:?}", headers.get("mcp-session-id")));
    }
    let mut resp =
        StatusCode::OK.json_body(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    if method == "initialize" {
        resp.headers_mut().insert(
            header::HeaderName::from_static("mcp-session-id"),
            header::HeaderValue::from_static("mock-ego-session-1"),
        );
    }
    resp
}

fn mcp_text_result(text: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

trait StatusJson {
    fn json_body(self, value: &Value) -> Response;
}
impl StatusJson for StatusCode {
    fn json_body(self, value: &Value) -> Response {
        let mut resp = (self, value.to_string()).into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json"),
        );
        resp
    }
}

fn free_port() -> u16 {
    StdTcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn exe_help_and_version_exit_without_creating_config_or_rehosting() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.yaml");
    for flag in ["--help", "--version"] {
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"))
                .kill_on_drop(true)
                .arg(flag)
                .env("XIANYU_MCP_CONFIG", &cfg_path)
                .env_remove("XIANYU_MCP_NO_WT_TAB")
                .output(),
        )
        .await
        .expect("help/version must exit quickly even when no opt-out env is set")
        .unwrap();
        assert_eq!(output.status.code(), Some(0), "flag {flag}");
        assert!(!cfg_path.exists(), "{flag} must not create config.yaml");
    }
    assert!(!cfg_path.exists());
}

#[tokio::test]
async fn exe_without_ego_token_stays_running_and_recovers_on_live_config_edit() {
    // Mock ego-bridge instance that serves MCP and nodejs.
    let state = Arc::new(MockEgoState::default());
    let app = Router::new()
        .route("/mcp", any(mock_ego_handler))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ego_port = listener.local_addr().unwrap().port();
    let ego_server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Closed port used initially so initial health check is unhealthy (503).
    let closed_port = {
        let l = StdTcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.yaml");
    // Seed only ego_mcp_url; the exe must write its own token without wiping this.
    std::fs::write(
        &cfg_path,
        format!("ego_mcp_url: \"http://127.0.0.1:{closed_port}/mcp\"\n"),
    )
    .unwrap();
    let server_port = free_port();
    let log_path = dir.path().join("server.log");
    let log_file = std::fs::File::create(&log_path).unwrap();
    let err_file = log_file.try_clone().unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"))
        .kill_on_drop(true)
        .env("XIANYU_MCP_CONFIG", &cfg_path)
        .env("XIANYU_MCP_NO_WT_TAB", "1")
        .env("EGO_BRIDGE_HOME", dir.path().join("nonexistent-ego-home"))
        .env(
            "EGO_MCP_CONFIG",
            dir.path().join("nonexistent-bridge-cfg.yaml"),
        )
        .env_remove("EGO_MCP_TOKEN")
        .env_remove("XIANYU_MCP_TOKEN")
        .env("XIANYU_MCP_LISTEN", format!("127.0.0.1:{server_port}"))
        .env("XIANYU_INBOX_PATH", dir.path().join("inbox.json"))
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .spawn()
        .expect("spawn xianyu-mcp binary");

    let base_url = format!("http://127.0.0.1:{server_port}");
    let client = reqwest::Client::new();

    let mut initial_503 = false;
    for _ in 0..100 {
        if let Ok(resp) = client.get(format!("{base_url}/healthz")).send().await {
            if resp.status() == 503 {
                let body: Value = resp.json().await.unwrap();
                assert_eq!(body["inbox"], "ok");
                assert_eq!(body["ego"], "error");
                initial_503 = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        initial_503,
        "server must start and report 503 ego=error rather than exiting"
    );

    let written = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(
        regex_lite_find_token(&written).is_some(),
        "token written back into config: {written}"
    );
    assert!(written.contains(&format!(
        "ego_mcp_url: \"http://127.0.0.1:{closed_port}/mcp\""
    )));

    // Live edit config.yaml to point at the mock ego-bridge with a valid token.
    let file_token = regex_lite_find_token(&written).expect("generated token in config.yaml");
    let mut updated = written.replace(
        &format!("ego_mcp_url: \"http://127.0.0.1:{closed_port}/mcp\""),
        &format!("ego_mcp_url: \"http://127.0.0.1:{ego_port}/mcp\""),
    );
    updated.push_str(&format!("\nego_mcp_token: \"{EGO_TOKEN}\"\n"));
    std::fs::write(&cfg_path, updated).unwrap();

    let mut recovered = false;
    for _ in 0..120 {
        if let Ok(resp) = client.get(format!("{base_url}/healthz")).send().await {
            if resp.status() == 200 {
                let body: Value = resp.json().await.unwrap();
                if body["ego"] == "ok" && body["status"] == "ok" {
                    recovered = true;
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        recovered,
        "running process must recover after config edit without restart"
    );
    assert!(
        child.try_wait().unwrap().is_none(),
        "process must never have exited"
    );

    // Make sure the recovered MCP server works end-to-end.
    let init = client
        .post(format!("{base_url}/mcp"))
        .header("authorization", format!("Bearer {file_token}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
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
    assert_eq!(init.status(), 200);
    let sid = init
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let call = client
        .post(format!("{base_url}/mcp"))
        .header("authorization", format!("Bearer {file_token}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .header("mcp-session-id", &sid)
        .body(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"xianyu_search","arguments":{"keyword":"相机"}}}).to_string(),
        )
        .send()
        .await
        .unwrap();
    let body: Value = call.json().await.unwrap();
    assert_eq!(
        body["result"]["structuredContent"]["count"], 1,
        "call response: {body}"
    );

    let _ = child.kill().await;
    let _ = child.wait().await;
    ego_server.abort();
}

#[tokio::test]
async fn compiled_exe_serves_health_and_mcp_end_to_end_against_mock_ego() {
    let state = Arc::new(MockEgoState::default());
    let app = Router::new()
        .route("/mcp", any(mock_ego_handler))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ego_port = listener.local_addr().unwrap().port();
    let ego_server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.yaml");
    let log_path = dir.path().join("server.log");
    let server_port = free_port();

    let log_file = std::fs::File::create(&log_path).unwrap();
    let err_file = log_file.try_clone().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"))
        .kill_on_drop(true)
        .env("XIANYU_MCP_CONFIG", &cfg_path)
        .env("XIANYU_MCP_NO_WT_TAB", "1")
        .env("EGO_MCP_URL", format!("http://127.0.0.1:{ego_port}/mcp"))
        .env("EGO_MCP_TOKEN", EGO_TOKEN)
        .env("XIANYU_MCP_LISTEN", format!("127.0.0.1:{server_port}"))
        .env("XIANYU_MCP_TOKEN", EXE_TOKEN)
        .env("XIANYU_INBOX_PATH", dir.path().join("inbox.json"))
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .spawn()
        .expect("spawn xianyu-mcp binary");

    let base_url = format!("http://127.0.0.1:{server_port}");
    let client = reqwest::Client::new();
    let mut healthy = false;
    for _ in 0..100 {
        if let Ok(resp) = client.get(format!("{base_url}/healthz")).send().await {
            if resp.status() == 200 {
                let body: Value = resp.json().await.unwrap();
                if body["ego"] == "ok" && body["status"] == "ok" {
                    healthy = true;
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    if !healthy {
        let _ = child.kill().await;
        let logs = std::fs::read_to_string(&log_path).unwrap_or_default();
        panic!("server did not become healthy; log:\n{logs}");
    }

    let init = client
        .post(format!("{base_url}/mcp"))
        .header("authorization", format!("Bearer {EXE_TOKEN}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .body(
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": { "name": "exe-e2e", "version": "1.0" }
                }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(init.status(), 200);
    let session_id = init
        .headers()
        .get("mcp-session-id")
        .expect("mcp-session-id header")
        .to_str()
        .unwrap()
        .to_string();

    let notif = client
        .post(format!("{base_url}/mcp"))
        .header("authorization", format!("Bearer {EXE_TOKEN}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .header("mcp-session-id", &session_id)
        .body(json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(notif.status(), 202);

    let call = client
        .post(format!("{base_url}/mcp"))
        .header("authorization", format!("Bearer {EXE_TOKEN}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .header("mcp-session-id", &session_id)
        .body(
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "xianyu_search", "arguments": { "keyword": "索尼相机" } }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(call.status(), 200);
    let body: Value = call.json().await.unwrap();
    assert!(
        body["result"].get("isError").is_none(),
        "call failed: {body}"
    );
    let sc = &body["result"]["structuredContent"];
    assert_eq!(sc["keyword"], "索尼相机");
    assert_eq!(sc["count"], 1);
    assert_eq!(sc["items"][0]["id"], "123456789012");
    assert_eq!(sc["items"][0]["price"], 2999);
    assert_eq!(sc["items"][0]["wantText"], "5人想要");
    assert!(state.script_calls.load(Ordering::SeqCst) >= 1);
    assert_eq!(state.auth_failures.load(Ordering::SeqCst), 0);

    let _ = child.kill().await;
    let _ = child.wait().await;
    ego_server.abort();
}

#[tokio::test]
async fn exe_config_flag_controls_config_file_location() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("nested").join("custom.yaml");
    let port = free_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"))
        .kill_on_drop(true)
        .arg("--config")
        .arg(&cfg_path)
        .arg("--listen")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--log-level")
        .arg("warn")
        .arg("--open-browser")
        .arg("false")
        .env("XIANYU_MCP_NO_WT_TAB", "1")
        .env("EGO_MCP_URL", "http://127.0.0.1:1/mcp")
        .env_remove("EGO_MCP_TOKEN")
        .env("XIANYU_INBOX_PATH", dir.path().join("inbox.json"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let base = format!("http://127.0.0.1:{port}");
    let mut ok = false;
    for _ in 0..80 {
        if let Ok(r) = reqwest::get(format!("{base}/healthz")).await {
            if r.status() == 503 || r.status() == 200 {
                ok = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(ok, "server did not start with --config target");
    assert!(
        cfg_path.exists(),
        "--config path must receive generated config.yaml"
    );
    let text = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(text.contains("open_browser: false") && text.contains("log_level"));

    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn regex_lite_find_token(yaml: &str) -> Option<String> {
    for line in yaml.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("token:") {
            let t = rest.trim().trim_matches('"').trim_matches('\'');
            if t.starts_with("xy_") {
                return Some(t.to_string());
            }
        }
    }
    None
}

#[tokio::test]
async fn inside_wt_marker_never_rehosts_even_without_wt_session_env() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.yaml");
    let closed_port = {
        let l = StdTcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let port = free_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"))
        .kill_on_drop(true)
        .arg("--inside-wt-tab")
        .env("XIANYU_MCP_CONFIG", &cfg_path)
        .env_remove("XIANYU_MCP_NO_WT_TAB")
        .env_remove("WT_SESSION")
        .env_remove("EGO_MCP_TOKEN")
        .env("EGO_MCP_URL", format!("http://127.0.0.1:{closed_port}/mcp"))
        .env("EGO_BRIDGE_HOME", dir.path().join("no-ego-home"))
        .env("XIANYU_MCP_LISTEN", format!("127.0.0.1:{port}"))
        .env("XIANYU_MCP_TOKEN", "xy_marker_inline_token_123")
        .env("XIANYU_INBOX_PATH", dir.path().join("inbox.json"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();

    let mut saw_server = false;
    for _ in 0..80 {
        if let Ok(r) = reqwest::get(format!("http://127.0.0.1:{port}/healthz")).await {
            if r.status() == 503 || r.status() == 200 {
                saw_server = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        saw_server,
        "child with --inside-wt-tab must serve in-process without rehosting"
    );
    assert!(child.try_wait().unwrap().is_none());
    assert!(cfg_path.exists());
    let _ = child.kill().await;
    let _ = child.wait().await;
}
