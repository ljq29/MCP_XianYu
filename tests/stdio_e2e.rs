use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::any;
use axum::Router;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const EGO_TOKEN: &str = "stdio-test-ego-token";

async fn mock_ego(
    State(_s): State<Arc<()>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some(&format!("Bearer {EGO_TOKEN}"))
    {
        return axum::http::StatusCode::UNAUTHORIZED.into_response();
    }
    let msg: Value = serde_json::from_slice(&body).unwrap();
    if msg.get("id").is_none() || msg.get("id") == Some(&Value::Null) {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }
    let id = msg["id"].clone();
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"],
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "mock-ego", "version": "1" }
        }),
        "tools/list" => {
            json!({ "tools": [{ "name": "nodejs", "inputSchema": { "type": "object" } }] })
        }
        "tools/call" => {
            let script = msg["params"]["arguments"]["script"].as_str().unwrap_or("");
            let payload = if script.contains("search-container--") {
                json!({
                    "status": "ok", "requestedPage": 1, "reachedPage": 1, "totalPages": 1,
                    "noResults": true, "pageOutOfRange": false, "cards": []
                })
            } else {
                json!({ "ok": true })
            };
            json!({
                "content": [{ "type": "text", "text": format!("__XIANYU_MCP_EGO_RESULT__{}", json!({ "spaceId": 42, "result": payload })) }],
                "isError": false
            })
        }
        _ => json!({}),
    };
    axum::http::StatusCode::OK
        .json(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
        .into_response()
}

trait StatusJson {
    fn json(self, v: &Value) -> axum::response::Response;
}
impl StatusJson for axum::http::StatusCode {
    fn json(self, v: &Value) -> axum::response::Response {
        let mut r = (self, v.to_string()).into_response();
        r.headers_mut()
            .insert("content-type", "application/json".parse().unwrap());
        r
    }
}

struct StdioClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl StdioClient {
    async fn send(&mut self, v: &Value) {
        let line = serde_json::to_string(v).unwrap();
        self.stdin.write_all(line.as_bytes()).await.unwrap();
        self.stdin.write_all(b"\n").await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn recv(&mut self) -> Value {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(10), self.stdout.read_line(&mut line))
            .await
            .expect("stdout response within 10s")
            .expect("read stdout line");
        assert!(
            line.ends_with('\n'),
            "protocol lines must end with newline: {line:?}"
        );
        assert!(!line.trim().is_empty(), "empty line on protocol stdout");
        serde_json::from_str(line.trim())
            .unwrap_or_else(|e| panic!("stdout line is NOT valid JSON: {line:?} err={e}"))
    }

    async fn close_cleanly(mut self) {
        drop(self.stdin);
        let status = tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("process exits promptly on stdin EOF")
            .unwrap();
        assert_eq!(status.code(), Some(0), "stdio process exits 0 on stdin EOF");
    }
}

async fn spawn_client(extra_env: &[(&str, &str)], cwd: &std::path::Path) -> StdioClient {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xianyu-mcp"));
    cmd.kill_on_drop(true)
        .arg("stdio")
        .current_dir(cwd)
        .env("XIANYU_MCP_NO_WT_TAB", "1")
        .env_remove("XIANYU_MCP_CONFIG")
        .env_remove("XIANYU_INBOX_PATH")
        .env_remove("XIANYU_MCP_TOKEN")
        .env_remove("EGO_MCP_TOKEN")
        .env_remove("EGO_MCP_URL")
        .env_remove("RUST_LOG")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(*k, *v);
    }
    let mut child = cmd.spawn().expect("spawn stdio binary");
    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    StdioClient {
        child,
        stdin,
        stdout,
    }
}

#[tokio::test]
async fn stdio_without_config_file_handshakes_lists_and_exits_cleanly_on_eof() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = spawn_client(
        &[
            ("EGO_MCP_URL", "http://127.0.0.1:1/mcp"),
            ("EGO_BRIDGE_HOME", "/nonexistent-empty-dir-for-stdio-test"),
        ],
        dir.path(),
    )
    .await;

    client
        .send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "stdio-test", "version": "1" } }
        }))
        .await;
    let init = client.recv().await;
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "xianyu");

    client
        .send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    client
        .send(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}))
        .await;
    let pong = client.recv().await;
    assert_eq!(pong, json!({"jsonrpc": "2.0", "id": 2, "result": {}}));

    client
        .send(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}))
        .await;
    let list = client.recv().await;
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 13);

    // Missing ego token: handshake succeeded; tool call must return isError without killing process.
    client
        .send(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "xianyu_search", "arguments": { "keyword": "相机" } }}))
        .await;
    let failed = client.recv().await;
    assert_eq!(
        failed["result"]["isError"], true,
        "expected isError for missing ego token: {failed}"
    );
    assert!(
        client.child.try_wait().unwrap().is_none(),
        "process stays alive after tool error"
    );

    // In-memory inbox status works over stdio without touching disk.
    client.send(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "xianyu_watch_status", "arguments": {} }})).await;
    let st = client.recv().await;
    assert_eq!(st["result"]["structuredContent"]["pendingCount"], 0);

    client.close_cleanly().await;
    assert!(
        !dir.path().join("config.yaml").exists(),
        "stdio default must NOT create config.yaml"
    );
    assert!(
        !dir.path().join("data").exists(),
        "stdio default must NOT create data directory"
    );
}

#[tokio::test]
async fn stdio_with_env_ego_token_calls_tools_via_mock_bridge_and_batch() {
    let dir = tempfile::tempdir().unwrap();
    let app = Router::new()
        .route("/mcp", any(mock_ego))
        .with_state(Arc::new(()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let url = format!("http://127.0.0.1:{port}/mcp");
    let mut client = spawn_client(
        &[("EGO_MCP_URL", &url), ("EGO_MCP_TOKEN", EGO_TOKEN)],
        dir.path(),
    )
    .await;

    client
        .send(&json!({
            "jsonrpc": "2.0", "id": 10, "method": "initialize",
            "params": { "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
        }))
        .await;
    assert_eq!(
        client.recv().await["result"]["protocolVersion"],
        "2025-11-25"
    );

    // Batch of two requests on one line -> one JSON array response.
    client
        .send(&json!([
            { "jsonrpc": "2.0", "id": 11, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/cancelled", "params": {} }
        ]))
        .await;
    let batch = client.recv().await;
    assert!(batch.is_array());

    client
        .send(&json!({"jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": { "name": "xianyu_search", "arguments": { "keyword": "相机" } }}))
        .await;
    let r = client.recv().await;
    assert_ne!(
        r["result"]["isError"],
        json!(true),
        "search should succeed: {r}"
    );
    assert_eq!(r["result"]["structuredContent"]["keyword"], "相机");

    client.close_cleanly().await;
    assert!(!dir.path().join("config.yaml").exists());
    srv.abort();
}
