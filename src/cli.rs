use clap::{Args, Parser, Subcommand};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "xianyu-mcp",
    version,
    about = "HTTP MCP server for searching Xianyu listings and messaging sellers via ego-bridge"
)]
pub struct Cli {
    /// Path to config.yaml. Default: config.yaml next to the executable (or XIANYU_MCP_CONFIG).
    #[arg(long, global = true, env = "XIANYU_MCP_CONFIG")]
    pub config: Option<PathBuf>,

    /// Internal marker set when relaunched inside an existing Windows Terminal tab.
    #[arg(long = "inside-wt-tab", global = true, hide = true)]
    pub inside_wt_tab: bool,

    #[command(flatten)]
    pub serve_args: ServeArgs,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Commands {
    /// Start the HTTP MCP server (same as running with no subcommand).
    Serve(ServeArgs),
    /// Run as a stdio MCP server (JSON-RPC lines over stdin/stdout; no config.yaml by default).
    Stdio(ServeArgs),
}

#[derive(Debug, Clone, Default, Args)]
pub struct ServeArgs {
    /// Address to listen on, host:port. Defaults to config.yaml, then 0.0.0.0:8788.
    #[arg(long, env = "XIANYU_MCP_LISTEN")]
    pub listen: Option<String>,

    /// Bearer token clients must send. Auto-generated into config.yaml when empty.
    #[arg(long, env = "XIANYU_MCP_TOKEN")]
    pub token: Option<String>,

    /// ego-bridge MCP endpoint URL (default http://127.0.0.1:8787/mcp).
    #[arg(long, env = "EGO_MCP_URL")]
    pub ego_mcp_url: Option<String>,

    /// ego-bridge execute token. Empty means auto-discover from local ego-bridge.
    #[arg(long, env = "EGO_MCP_TOKEN")]
    pub ego_mcp_token: Option<String>,

    /// Local inbox JSON file path (relative paths resolve against config.yaml's directory).
    #[arg(long, env = "XIANYU_INBOX_PATH")]
    pub inbox_path: Option<String>,

    /// Background watch interval in milliseconds (integer >= 10000).
    #[arg(long, env = "XIANYU_WATCH_INTERVAL_MS")]
    pub watch_interval_ms: Option<String>,

    /// Log level filter (warn default; e.g. warn, info, debug). RUST_LOG env overrides it.
    #[arg(long = "log-level", env = "XIANYU_MCP_LOG_LEVEL")]
    pub log_level: Option<String>,

    /// Open the local setup page in the default browser when ready (default false).
    #[arg(
        long = "open-browser",
        env = "XIANYU_MCP_OPEN_BROWSER",
        action = clap::ArgAction::Set,
        num_args = 0..=1,
        default_missing_value = "true"
    )]
    pub open_browser: Option<bool>,

    /// Generate a new MCP bearer token and write it back to config.yaml.
    #[arg(long = "rotate-token", visible_aliases = ["new-token", "rotate"])]
    pub rotate_token: bool,
}

impl ServeArgs {
    pub fn merge(&self, sub: &ServeArgs) -> ServeArgs {
        fn pick(a: &Option<String>, b: &Option<String>) -> Option<String> {
            b.clone().or_else(|| a.clone())
        }
        ServeArgs {
            listen: pick(&self.listen, &sub.listen),
            token: pick(&self.token, &sub.token),
            ego_mcp_url: pick(&self.ego_mcp_url, &sub.ego_mcp_url),
            ego_mcp_token: pick(&self.ego_mcp_token, &sub.ego_mcp_token),
            inbox_path: pick(&self.inbox_path, &sub.inbox_path),
            watch_interval_ms: pick(&self.watch_interval_ms, &sub.watch_interval_ms),
            log_level: pick(&self.log_level, &sub.log_level),
            open_browser: if sub.open_browser.is_some() {
                sub.open_browser
            } else {
                self.open_browser
            },
            rotate_token: self.rotate_token || sub.rotate_token,
        }
    }

    pub fn write_env_overrides(&self, env: &mut HashMap<String, String>) {
        let pairs = [
            ("XIANYU_MCP_LISTEN", &self.listen),
            ("XIANYU_MCP_TOKEN", &self.token),
            ("EGO_MCP_URL", &self.ego_mcp_url),
            ("EGO_MCP_TOKEN", &self.ego_mcp_token),
            ("XIANYU_INBOX_PATH", &self.inbox_path),
            ("XIANYU_WATCH_INTERVAL_MS", &self.watch_interval_ms),
            ("XIANYU_MCP_LOG_LEVEL", &self.log_level),
        ];
        for (key, val) in pairs {
            if let Some(v) = val {
                env.insert(key.to_string(), v.clone());
            }
        }
        if let Some(b) = self.open_browser {
            env.insert("XIANYU_MCP_OPEN_BROWSER".to_string(), b.to_string());
        }
    }
}

impl Cli {
    pub fn effective_serve_args(&self) -> ServeArgs {
        match &self.command {
            None => self.serve_args.clone(),
            Some(Commands::Serve(sub)) | Some(Commands::Stdio(sub)) => self.serve_args.merge(sub),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn supports_root_and_serve_subcommand_and_rotate_aliases() {
        let c = Cli::try_parse_from(["xianyu-mcp", "--listen", "127.0.0.1:9000", "--rotate-token"])
            .unwrap();
        assert!(c.effective_serve_args().rotate_token);
        assert_eq!(
            c.effective_serve_args().listen.as_deref(),
            Some("127.0.0.1:9000")
        );

        let c2 = Cli::try_parse_from([
            "xianyu-mcp",
            "serve",
            "--new-token",
            "--ego-mcp-token",
            "egb_x",
            "--config",
            r"C:\tmp\c.yaml",
        ])
        .unwrap();
        assert!(c2.effective_serve_args().rotate_token);
        assert_eq!(
            c2.effective_serve_args().ego_mcp_token.as_deref(),
            Some("egb_x")
        );
        assert!(c2.config.is_some());

        let c3 = Cli::try_parse_from(["xianyu-mcp", "serve", "--rotate"]).unwrap();
        assert!(c3.effective_serve_args().rotate_token);
    }

    #[test]
    fn help_version_and_bad_subcommands_exit_before_runtime() {
        for args in [
            vec!["xianyu-mcp", "--help"],
            vec!["xianyu-mcp", "--version"],
            vec!["xianyu-mcp", "token", "list"],
        ] {
            assert!(Cli::try_parse_from(args).is_err());
        }
        let help = Cli::try_parse_from(["xianyu-mcp", "--help"]).unwrap_err();
        assert_eq!(help.exit_code(), 0);
    }

    #[test]
    fn serve_subcommand_flags_override_root_flags() {
        let c = Cli::try_parse_from([
            "xianyu-mcp",
            "--listen",
            "127.0.0.1:1111",
            "serve",
            "--listen",
            "127.0.0.1:2222",
        ])
        .unwrap();
        assert_eq!(
            c.effective_serve_args().listen.as_deref(),
            Some("127.0.0.1:2222")
        );
    }
    #[test]
    fn open_browser_and_log_level_flags_work() {
        let a =
            Cli::try_parse_from(["xianyu-mcp", "--open-browser", "--log-level", "info"]).unwrap();
        assert_eq!(a.effective_serve_args().open_browser, Some(true));
        assert_eq!(a.effective_serve_args().log_level.as_deref(), Some("info"));

        let b = Cli::try_parse_from(["xianyu-mcp", "serve", "--open-browser", "false"]).unwrap();
        assert_eq!(b.effective_serve_args().open_browser, Some(false));
        assert_eq!(b.effective_serve_args().log_level, None);

        let c = Cli::try_parse_from(["xianyu-mcp"]).unwrap();
        assert_eq!(c.effective_serve_args().open_browser, None);
        assert_eq!(c.effective_serve_args().log_level, None);
    }
}
