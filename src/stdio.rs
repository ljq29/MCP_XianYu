//! stdio MCP transport (newline-delimited JSON-RPC over stdin/stdout).
//!
//! Call via uvx using wheels published on every GitHub Release:
//!   uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.*" xianyu-mcp stdio
//! or a pinned release wheel URL directly:
//!   uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-win_amd64.whl xianyu-mcp stdio
//!
//! Defaults in stdio mode: no config.yaml read/written (unless --config is given),
//! no HTTP bearer token, in-memory inbox unless XIANYU_INBOX_PATH is set, and
//! stdout carries only JSON-RPC protocol lines.

use crate::ego::browser::BrowserSession;
use crate::mcp::{rpc_error, McpServer};
use crate::xianyu::inbox::InboxController;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Stdout};

async fn write_json_line(out: &mut Stdout, value: &Value) -> Result<(), String> {
    let text =
        serde_json::to_string(value).map_err(|e| format!("serialize JSON-RPC message: {e}"))?;
    out.write_all(text.as_bytes())
        .await
        .map_err(|e| format!("write stdout: {e}"))?;
    out.write_all(b"\n")
        .await
        .map_err(|e| format!("write newline: {e}"))?;
    out.flush().await.map_err(|e| format!("flush stdout: {e}"))
}

pub async fn run_stdio(
    mcp: Arc<McpServer>,
    inbox: Arc<InboxController>,
    browser: Arc<BrowserSession>,
) -> Result<(), String> {
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut out = tokio::io::stdout();

    let loop_fut = async {
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| format!("read stdin: {e}"))?
        {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(trimmed) {
                Err(_) => {
                    write_json_line(&mut out, &rpc_error(Value::Null, -32700, "Parse error"))
                        .await?;
                }
                Ok(Value::Array(items)) => {
                    if items.is_empty() {
                        write_json_line(
                            &mut out,
                            &rpc_error(Value::Null, -32600, "Invalid Request"),
                        )
                        .await?;
                    } else {
                        let mut responses = Vec::new();
                        for item in &items {
                            if let Some(resp) = mcp.handle_rpc(item).await {
                                responses.push(resp);
                            }
                        }
                        if !responses.is_empty() {
                            write_json_line(&mut out, &Value::Array(responses)).await?;
                        }
                    }
                }
                Ok(value) => {
                    if let Some(resp) = mcp.handle_rpc(&value).await {
                        write_json_line(&mut out, &resp).await?;
                    }
                }
            }
        }
        Ok::<(), String>(())
    };

    tokio::select! {
        res = loop_fut => res?,
        _ = wait_stdio_signal() => {}
    }

    inbox.stop().await;
    let _ = tokio::time::timeout(Duration::from_secs(3), browser.close()).await;
    let _ = out.flush().await;
    Ok(())
}

#[cfg(unix)]
async fn wait_stdio_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut sigint = signal(SignalKind::interrupt()).expect("install SIGINT handler");
    let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = sigint.recv() => {}
        _ = sigterm.recv() => {}
    }
}

#[cfg(windows)]
async fn wait_stdio_signal() {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown};
    let mut c = ctrl_c().expect("install CTRL_C handler");
    let mut brk = ctrl_break().expect("install CTRL_BREAK handler");
    let mut close = ctrl_close().expect("install CTRL_CLOSE handler");
    let mut shutdown = ctrl_shutdown().expect("install CTRL_SHUTDOWN handler");
    tokio::select! {
        _ = c.recv() => {}
        _ = brk.recv() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
    }
}
