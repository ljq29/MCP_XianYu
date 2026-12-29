use clap::Parser;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use xianyu_mcp::cli::{Cli, Commands};
use xianyu_mcp::config::{parse_listen_address, resolve_app_config, resolve_stdio_config};
use xianyu_mcp::ego::browser::BrowserSession;
use xianyu_mcp::ego::client::NodejsCaller;
use xianyu_mcp::ego::dynamic_client::DynamicEgoClient;
use xianyu_mcp::http_server::{start_http_server, HttpServerOptions};
use xianyu_mcp::mcp::McpServer;
use xianyu_mcp::xianyu::inbox::{InboxController, InboxOptions, ReadChatFn};
use xianyu_mcp::xianyu::service::XianyuService;
use xianyu_mcp::xianyu::types::{ChatInput, ChatReadOptions};

#[tokio::main]
async fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::try_parse_from(
        std::iter::once("xianyu-mcp".to_string()).chain(raw_args.iter().cloned()),
    ) {
        Ok(c) => c,
        Err(err) => {
            let code = err.exit_code();
            let _ = err.print();
            std::process::exit(code);
        }
    };

    if matches!(cli.command, Some(Commands::Stdio(_))) {
        if let Err(err) = run_stdio_mode(cli).await {
            eprintln!("[xianyu-mcp] stdio error: {err}");
            std::process::exit(1);
        }
        return;
    }

    if xianyu_mcp::wt_tab::maybe_rehost_into_wt(&raw_args) {
        return;
    }

    if let Err(err) = run(cli).await {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    if let Some(cfg_path) = &cli.config {
        env.insert(
            "XIANYU_MCP_CONFIG".to_string(),
            cfg_path.to_string_lossy().into_owned(),
        );
    }
    let serve_args = cli.effective_serve_args();
    serve_args.write_env_overrides(&mut env);

    let resolved = resolve_app_config(&env, serve_args.rotate_token)?;
    let config = resolved.config;
    xianyu_mcp::logging::init_logging(&config.log_level);

    println!(
        "Config: {}{}",
        resolved.config_path.display(),
        if resolved.config_created {
            " (template created)"
        } else {
            ""
        }
    );
    if resolved.token_generated {
        println!(
            "{}",
            if serve_args.rotate_token {
                "Rotated the MCP token in config.yaml."
            } else {
                "Generated a new MCP token and wrote it into config.yaml."
            }
        );
    }

    let dynamic = Arc::new(DynamicEgoClient::new(resolved.config_path.clone(), env));
    let warm = dynamic.clone();
    tokio::spawn(async move {
        let _ = warm.check_health().await;
    });

    let caller: Arc<dyn NodejsCaller> = dynamic.clone();
    let browser = Arc::new(BrowserSession::new(caller));
    let service = Arc::new(XianyuService::new(browser.clone()));
    let service_for_chat = service.clone();

    let read_chat: ReadChatFn = Arc::new(move |item_id, conversation_id| {
        let svc = service_for_chat.clone();
        Box::pin(async move {
            svc.get_chat_inner(
                ChatInput {
                    id_or_url: item_id,
                    limit: Some(50),
                },
                ChatReadOptions {
                    page_label: Some("p4".to_string()),
                    conversation_id,
                },
            )
            .await
        })
    });

    let mut inbox_options = InboxOptions::new(&config.xianyu_inbox_path, read_chat);
    inbox_options.poll_interval_ms = config.xianyu_watch_interval_ms;
    let inbox = InboxController::new(inbox_options);
    inbox.start().await;

    let tool_service: Arc<dyn xianyu_mcp::xianyu::types::XianyuToolService> = service.clone();
    let http = match start_http_server(
        &config.xianyu_listen,
        &config.xianyu_token,
        tool_service,
        inbox.clone(),
        HttpServerOptions::default(),
    )
    .await
    {
        Ok(h) => h,
        Err(e) => {
            inbox.stop().await;
            browser.close().await;
            return Err(e);
        }
    };

    let listen_addr = parse_listen_address(&config.xianyu_listen).map_err(|e| e.to_string())?;
    let display_host = match listen_addr.host.as_str() {
        "0.0.0.0" | "::" => "127.0.0.1".to_string(),
        other => other.to_string(),
    };
    let mcp_url = format!("http://{}:{}/mcp", display_host, http.port);

    println!("xianyu-mcp listening on {}:{}", listen_addr.host, http.port);
    println!("MCP: {mcp_url}");
    println!("Health: http://{}:{}/healthz", display_host, http.port);
    println!(
        "Inbox: {} (watch interval {}ms)",
        config.xianyu_inbox_path, config.xianyu_watch_interval_ms
    );
    println!("MCP token (Bearer): {}", config.xianyu_token);
    println!(
        "Ego bridge MCP: {} (token: {})",
        config.ego_mcp_url,
        if config.ego_mcp_token.trim().is_empty() {
            "auto-discover from local ego-bridge"
        } else {
            "from config/env"
        }
    );
    println!(
        "Ego bridge connects lazily in the background; /healthz reflects live state and recovers without restarting this process."
    );
    println!("MCP client config (add under \"mcpServers\"):");
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "xianyu": {
                "type": "http",
                "url": mcp_url,
                "headers": { "Authorization": format!("Bearer {}", config.xianyu_token) }
            }
        }))
        .unwrap()
    );
    let setup_base = format!("http://{}:{}/setup", display_host, http.port);
    println!(
        "Workbench page: {} (open_browser: {})",
        setup_base, config.open_browser
    );
    println!("Keep this console private: anyone who can read the token can search Xianyu as you.");

    if should_open_browser(
        config.open_browser,
        std::env::var("XIANYU_MCP_NO_BROWSER").ok().as_deref(),
    ) {
        let setup_url = format!("{setup_base}#token={}", config.xianyu_token);
        std::thread::spawn(move || {
            if let Err(msg) = open_in_browser(&setup_url) {
                eprintln!("[xianyu-mcp] warning: could not open browser: {msg}");
            }
        });
    }

    wait_for_shutdown_signal().await;

    inbox.stop().await;
    http.close().await;
    browser.close().await;
    Ok(())
}

fn should_open_browser(open_browser: bool, no_browser_env: Option<&str>) -> bool {
    if let Some(v) = no_browser_env {
        let t = v.trim();
        if !t.is_empty() && t != "0" {
            return false;
        }
    }
    open_browser
}

fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut sigint = signal(SignalKind::interrupt()).expect("install SIGINT handler");
    let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = sigint.recv() => {}
        _ = sigterm.recv() => {}
    }
}

#[cfg(windows)]
async fn wait_for_shutdown_signal() {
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

async fn run_stdio_mode(cli: Cli) -> Result<(), String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    if let Some(cfg_path) = &cli.config {
        env.insert(
            "XIANYU_MCP_CONFIG".to_string(),
            cfg_path.to_string_lossy().into_owned(),
        );
    }
    let serve_args = cli.effective_serve_args();
    serve_args.write_env_overrides(&mut env);

    let use_config_file = cli.config.is_some();
    let (config, in_memory) = resolve_stdio_config(&env, cli.config.as_deref())?;
    xianyu_mcp::logging::init_logging(&config.log_level);

    let display_cfg_path = cli
        .config
        .clone()
        .unwrap_or_else(|| PathBuf::from("config.yaml"));
    let dynamic = Arc::new(DynamicEgoClient::new_with_options(
        display_cfg_path,
        env,
        use_config_file,
    ));
    let caller: Arc<dyn NodejsCaller> = dynamic.clone();
    let browser = Arc::new(BrowserSession::new(caller));
    let service = Arc::new(XianyuService::new(browser.clone()));
    let service_for_chat = service.clone();

    let read_chat: ReadChatFn = Arc::new(move |item_id, conversation_id| {
        let svc = service_for_chat.clone();
        Box::pin(async move {
            svc.get_chat_inner(
                ChatInput {
                    id_or_url: item_id,
                    limit: Some(50),
                },
                ChatReadOptions {
                    page_label: Some("p4".to_string()),
                    conversation_id,
                },
            )
            .await
        })
    });

    let inbox_target = if in_memory {
        PathBuf::from("in-memory-inbox")
    } else {
        PathBuf::from(&config.xianyu_inbox_path)
    };
    let mut inbox_options = InboxOptions::new(inbox_target, read_chat);
    inbox_options.poll_interval_ms = config.xianyu_watch_interval_ms;
    inbox_options.in_memory = in_memory;
    let inbox = InboxController::new(inbox_options);
    inbox.start().await;

    let tool_service: Arc<dyn xianyu_mcp::xianyu::types::XianyuToolService> = service;
    let mcp = McpServer::new(tool_service, inbox.clone());

    eprintln!(
        "[xianyu-mcp] stdio ready (config file: {}; inbox: {}; ego token: explicit or auto-discover)",
        if use_config_file { "read-only explicit" } else { "none" },
        if in_memory {
            "in-memory".to_string()
        } else {
            config.xianyu_inbox_path.clone()
        }
    );

    xianyu_mcp::stdio::run_stdio(mcp, inbox, browser).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_open_browser_defaults_false_and_no_browser_env_wins() {
        assert!(!should_open_browser(false, None));
        assert!(should_open_browser(true, None));
        assert!(!should_open_browser(true, Some("1")));
        assert!(!should_open_browser(true, Some("true")));
        assert!(should_open_browser(true, Some("0")));
    }
}
