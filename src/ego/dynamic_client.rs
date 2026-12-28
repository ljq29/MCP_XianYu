use crate::config::{parse_file_config, FileConfig};
use crate::ego::client::{EgoClientError, EgoMcpClient, NodejsCaller};
use crate::ego::discovery::{
    candidate_urls, discover_bridge_credentials_with, explicit_env_token, BridgeDiscovery,
};
use crate::mcp::redact_secrets;
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const FAIL_RETRY_TTL_SECS: u64 = 2;
const CONNECT_TIMEOUT_SECS: u64 = 6;

struct ActiveClient {
    url: String,
    client: Arc<EgoMcpClient>,
    explicit_token: Option<String>,
    explicit_url: Option<String>,
}

#[derive(Default)]
struct DynamicState {
    active: Option<ActiveClient>,
    last_error_at: Option<Instant>,
    last_error: Option<String>,
    failure_warned: bool,
}

pub struct DynamicEgoClient {
    config_path: PathBuf,
    base_overrides: HashMap<String, String>,
    use_config_file: bool,
    state: Mutex<DynamicState>,
}

struct ActiveHandle {
    url: String,
    client: Arc<EgoMcpClient>,
}

fn nonempty(s: Option<&str>) -> Option<String> {
    s.map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|s| s.to_string())
}

fn err_msg(msg: impl Into<String>) -> EgoClientError {
    EgoClientError {
        message: msg.into(),
        tool: None,
        output: None,
    }
}

impl DynamicEgoClient {
    pub fn new(config_path: impl Into<PathBuf>, base_overrides: HashMap<String, String>) -> Self {
        Self::new_with_options(config_path.into(), base_overrides, true)
    }

    pub fn new_with_options(
        config_path: PathBuf,
        base_overrides: HashMap<String, String>,
        use_config_file: bool,
    ) -> Self {
        Self {
            config_path,
            base_overrides,
            use_config_file,
            state: Mutex::new(DynamicState::default()),
        }
    }

    fn read_file_cfg(&self) -> FileConfig {
        if !self.use_config_file {
            return FileConfig::default();
        }
        std::fs::read_to_string(&self.config_path)
            .ok()
            .and_then(|text| parse_file_config(&text, &self.config_path).ok())
            .unwrap_or_default()
    }

    fn explicit_token(&self, file_cfg: &FileConfig) -> Option<String> {
        explicit_env_token(&self.base_overrides)
            .or_else(|| nonempty(file_cfg.ego_mcp_token.as_deref()))
    }

    fn explicit_url(&self, file_cfg: &FileConfig) -> Option<String> {
        self.base_overrides
            .get("EGO_MCP_URL")
            .and_then(|v| nonempty(Some(v.as_str())))
            .or_else(|| nonempty(file_cfg.ego_mcp_url.as_deref()))
    }

    async fn invalidate(&self, handle: &ActiveHandle) {
        let old = {
            let mut state = self.state.lock().await;
            if let Some(active) = &state.active {
                if Arc::ptr_eq(&active.client, &handle.client) {
                    state.active.take()
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(old) = old {
            tokio::spawn(async move {
                let _ = old.client.close().await;
            });
        }
    }

    async fn ensure_client(&self, force: bool) -> Result<ActiveHandle, EgoClientError> {
        let file_cfg = self.read_file_cfg();
        let explicit_token = self.explicit_token(&file_cfg);
        let explicit_url = self.explicit_url(&file_cfg);

        let mut state = self.state.lock().await;

        let replace_active = match &state.active {
            Some(active) => {
                active.explicit_token != explicit_token || active.explicit_url != explicit_url
            }
            None => false,
        };
        if replace_active {
            if let Some(old) = state.active.take() {
                tokio::spawn(async move {
                    let _ = old.client.close().await;
                });
            }
        }
        if let Some(active) = &state.active {
            return Ok(ActiveHandle {
                url: active.url.clone(),
                client: active.client.clone(),
            });
        }

        if !force {
            if let (Some(at), Some(msg)) = (state.last_error_at, &state.last_error) {
                if at.elapsed() < Duration::from_secs(FAIL_RETRY_TTL_SECS) {
                    return Err(err_msg(msg.clone()));
                }
            }
        }

        let need_discovery = explicit_token.is_none() || explicit_url.is_none();
        let need_discovery_owned = need_discovery;
        let overrides_clone = self.base_overrides.clone();
        let discovery = if need_discovery_owned {
            tokio::task::spawn_blocking(move || discover_bridge_credentials_with(&overrides_clone))
                .await
                .unwrap_or_default()
        } else {
            BridgeDiscovery::default()
        };
        let urls = candidate_urls(explicit_url.as_deref(), &discovery.urls);
        let tokens: Vec<String> = match &explicit_token {
            Some(t) => vec![t.clone()],
            None => discovery.tokens.clone(),
        };

        if tokens.is_empty() {
            let msg = if self.use_config_file {
                format!(
                    "ego_mcp_token is not set and auto-discovery found no verified execute token (checked ego-bridge config.yaml and DPAPI token files); start ego-bridge or set ego_mcp_token in {}",
                    self.config_path.display()
                )
            } else {
                "ego_mcp_token is not set and auto-discovery found no verified execute token; start ego-bridge or set EGO_MCP_TOKEN (or --ego-mcp-token) in stdio env".to_string()
            };
            state.last_error_at = Some(Instant::now());
            state.last_error = Some(msg.clone());
            if !state.failure_warned {
                tracing::warn!(reason = %msg, "ego-bridge credentials unavailable");
                state.failure_warned = true;
            } else {
                tracing::debug!(reason = %msg, "ego-bridge credentials still unavailable");
            }
            return Err(err_msg(msg));
        }

        let mut errs: Vec<String> = Vec::new();
        let mut tried = 0;
        for token in tokens.iter().take(3) {
            for url in urls.iter().take(5) {
                if tried >= 8 {
                    break;
                }
                tried += 1;
                let attempt = async {
                    let client = EgoMcpClient::new(url, token)?;
                    client.connect().await.map(|()| client)
                };
                match tokio::time::timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS), attempt).await
                {
                    Ok(Ok(client)) => {
                        let arc_client = Arc::new(client);
                        state.active = Some(ActiveClient {
                            url: url.clone(),
                            client: arc_client.clone(),
                            explicit_token: explicit_token.clone(),
                            explicit_url: explicit_url.clone(),
                        });
                        if state.failure_warned {
                            tracing::info!(url = %url, "reconnected to ego-bridge");
                        } else {
                            tracing::info!(url = %url, "connected to ego-bridge");
                        }
                        state.failure_warned = false;
                        state.last_error = None;
                        state.last_error_at = None;
                        return Ok(ActiveHandle {
                            url: url.clone(),
                            client: arc_client,
                        });
                    }
                    Ok(Err(e)) => {
                        let item = format!("{url}: {}", redact_secrets(&e.message));
                        if errs.len() < 4 && !errs.contains(&item) {
                            errs.push(item);
                        }
                    }
                    Err(_) => {
                        let item =
                            format!("{url}: timed out after {CONNECT_TIMEOUT_SECS}s connecting");
                        if errs.len() < 4 && !errs.contains(&item) {
                            errs.push(item);
                        }
                    }
                }
            }
        }

        let summary = errs.join(" | ");
        let msg = format!(
            "could not connect to ego-bridge with the configured/discovered credentials: {summary}; will retry automatically"
        );
        state.last_error_at = Some(Instant::now());
        state.last_error = Some(msg.clone());
        if !state.failure_warned {
            tracing::warn!(reason = %msg, "failed to connect to ego-bridge");
            state.failure_warned = true;
        } else {
            tracing::debug!(reason = %msg, "ego-bridge still unreachable");
        }
        Err(err_msg(msg))
    }

    pub async fn describe_status(&self) -> String {
        match self.ensure_client(true).await {
            Ok(handle) => format!("connected at {}", handle.url),
            Err(e) => format!(
                "not connected yet ({}); staying up and retrying automatically",
                redact_secrets(&e.message)
            ),
        }
    }

    pub async fn call_nodejs(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<String, EgoClientError> {
        <Self as NodejsCaller>::call_nodejs(self, script, timeout_ms).await
    }

    pub async fn check_health(&self) -> Result<(), EgoClientError> {
        <Self as NodejsCaller>::check_health(self).await
    }

    pub async fn close(&self) -> Result<(), EgoClientError> {
        <Self as NodejsCaller>::close(self).await
    }
}

#[async_trait]
impl NodejsCaller for DynamicEgoClient {
    async fn call_nodejs(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<String, EgoClientError> {
        let handle = self.ensure_client(false).await?;
        match handle.client.call_nodejs(script, timeout_ms).await {
            Ok(out) => Ok(out),
            Err(err) => {
                if err.tool.is_none() {
                    self.invalidate(&handle).await;
                }
                Err(err)
            }
        }
    }

    async fn check_health(&self) -> Result<(), EgoClientError> {
        let handle = self.ensure_client(false).await?;
        match handle.client.check_health().await {
            Ok(()) => Ok(()),
            Err(err) => {
                self.invalidate(&handle).await;
                Err(err)
            }
        }
    }

    async fn close(&self) -> Result<(), EgoClientError> {
        let old = self.state.lock().await.active.take();
        if let Some(old) = old {
            old.client.close().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_overrides_win_over_file_and_empty_means_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.yaml");
        std::fs::write(
            &cfg,
            "ego_mcp_token: \"file-token\"\nego_mcp_url: \"http://127.0.0.1:9000/mcp\"\n",
        )
        .unwrap();
        let mut env = HashMap::new();
        let client = DynamicEgoClient::new(&cfg, env.clone());
        let file_cfg = client.read_file_cfg();
        assert_eq!(
            client.explicit_token(&file_cfg).as_deref(),
            Some("file-token")
        );

        env.insert("EGO_MCP_TOKEN".into(), " env-token ".into());
        env.insert("EGO_MCP_URL".into(), "http://127.0.0.1:9999/mcp".into());
        let client2 = DynamicEgoClient::new(&cfg, env);
        let fc2 = client2.read_file_cfg();
        assert_eq!(client2.explicit_token(&fc2).as_deref(), Some("env-token"));
        assert_eq!(
            client2.explicit_url(&fc2).as_deref(),
            Some("http://127.0.0.1:9999/mcp")
        );
    }

    #[tokio::test]
    async fn missing_token_returns_clear_retryable_error_not_exit() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.yaml");
        std::fs::write(&cfg, "ego_mcp_token: \"\"\n").unwrap();
        // Point override token to empty string and EGO_MCP_URL to closed local port so
        // no external bridge is accidentally contacted during this unit test.
        let env = HashMap::from([("EGO_MCP_URL".into(), "http://127.0.0.1:1/mcp".into())]);
        let client = DynamicEgoClient::new(&cfg, env);
        let err = client.check_health().await.unwrap_err();
        assert!(
            err.message.contains("auto-discovery") || err.message.contains("could not connect"),
            "{}",
            err.message
        );
    }
}
