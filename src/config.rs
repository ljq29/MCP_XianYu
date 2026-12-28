use base64::Engine;
use rand::RngCore;
use regex::Regex;
use serde_yaml::{Mapping, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const CONFIG_FILE_NAME: &str = "config.yaml";

pub const CONFIG_TEMPLATE: &str = r#"# xianyu-mcp configuration
#
# This file is created next to xianyu-mcp.exe on first run. Values here are
# used by the HTTP MCP server. Environment variables override these values;
# built-in defaults apply when a key is missing or empty.

# Address to listen on.
# Default: "0.0.0.0:8788" (all IPv4 interfaces).
# Use "127.0.0.1:8788" to keep the listener on loopback only.
# WARNING: binding 0.0.0.0 exposes the server to every interface that can route
# here, and anyone holding the bearer token can search Xianyu and message
# sellers on this account. Restrict access with a firewall or loopback binding.
listen: "0.0.0.0:8788"

# Bearer token clients must send as "Authorization: Bearer <token>".
# Empty: a token is generated on startup and written back into this file with
# all comments preserved, then reused on later restarts. XIANYU_MCP_TOKEN
# overrides it. WARNING: this token is stored here in PLAINTEXT. Keep the
# folder private, and pass --rotate-token (or delete the value) if it leaks.
token: ""

# ego-bridge MCP endpoint that drives the browser (required).
ego_mcp_url: "http://127.0.0.1:8787/mcp"

# ego-bridge execute token (ego-bridge /mcp must expose the nodejs tool).
# Empty (default): auto-discover a verified execute token from local ego-bridge
# config.yaml or DPAPI token files and keep retrying until connected. Filling a
# value pins that token. Edits are picked up while the server is running.
ego_mcp_token: ""

# Local inbox file for watched conversations. Relative paths resolve against
# the directory containing this config.yaml.
inbox_path: "data/xianyu-inbox.json"

# Background watch interval in milliseconds (integer >= 10000).
watch_interval_ms: 30000

# Log filter level for runtime logs (written to stderr). Default: "warn" (quiet,
# no per-request INFO spam). Values: "error", "warn", "info", "debug", "trace",
# or tracing EnvFilter directives like "warn,xianyu_mcp=debug".
# Priority: RUST_LOG env > --log-level / XIANYU_MCP_LOG_LEVEL > this key.
log_level: "warn"

# Open a local setup page (/setup#token=...) in your default browser once the
# server is ready. Default: false (never auto-open a browser on startup).
# CLI `--open-browser` / `--open-browser false` and XIANYU_MCP_OPEN_BROWSER
# override it. XIANYU_MCP_NO_BROWSER=1 always suppresses opening a browser.
open_browser: false

# ===================== uvx 一行自动下载运行（每次发版发布 wheel） =====================
# 每次 Release 都会发布内嵌原生二进制的 wheel（并同步生成 GitHub Pages 索引），
# 通过 --no-index 确保只使用官方 GitHub 资产，绝不访问 PyPI 上的同名包。
#
# 1) 直接 wheel URL 方式（锁定当前版本，命中 uv 缓存后最快最稳，不支持 * 通配）：
#    Windows stdio（在 Windows 客户端可直接用 command="uvx"）:
#    uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/{{TAG}}/xianyu_mcp-{{VERSION}}-py3-none-win_amd64.whl xianyu-mcp stdio
#    Linux stdio（内含 musl 静态二进制，glibc/musl Linux 都能跑）:
#    uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/{{TAG}}/xianyu_mcp-{{VERSION}}-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64.whl xianyu-mcp stdio
#
# 2) GitHub Pages 索引方式（支持 PEP 440 版本通配 =={{MAJOR_MINOR}}.* 自动跟最新小版本）：
#    uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp=={{MAJOR_MINOR}}.*" xianyu-mcp stdio
#    （锁死精确版就把 --from 改成 "xianyu-mcp=={{VERSION}}"；跑 HTTP 服务把最后的 stdio 换成 serve）
#
# 3) MCP 客户端 stdio 配置示例（token 建议放 env；stdio 默认不使用本 config.yaml）：
#    {
#      "mcpServers": {
#        "xianyu": {
#          "command": "uvx",
#          "args": ["--no-index", "--find-links", "https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/", "--from", "xianyu-mcp=={{MAJOR_MINOR}}.*", "xianyu-mcp", "stdio"],
#          "env": { "EGO_MCP_URL": "http://127.0.0.1:8787/mcp", "EGO_MCP_TOKEN": "<按需填写-ego-token>" }
#        }
#      }
#    }
# =================================================================================
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub xianyu_listen: String,
    pub xianyu_token: String,
    pub ego_mcp_url: String,
    pub ego_mcp_token: String,
    pub xianyu_inbox_path: String,
    pub xianyu_watch_interval_ms: u64,
    pub log_level: String,
    pub open_browser: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenAddress {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Default)]
pub struct FileConfig {
    pub listen: Option<String>,
    pub token: Option<String>,
    pub ego_mcp_url: Option<String>,
    pub ego_mcp_token: Option<String>,
    pub inbox_path: Option<String>,
    pub watch_interval_ms: Option<u64>,
    pub log_level: Option<String>,
    pub open_browser: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct LoadConfigOptions {
    pub base_dir: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ResolvedAppConfig {
    pub config: AppConfig,
    pub config_path: PathBuf,
    pub config_created: bool,
    pub token_generated: bool,
}

pub fn parse_listen_address(value: &str) -> Result<ListenAddress, String> {
    let re = Regex::new(r"^(.*):(\d+)$").unwrap();
    let caps = re
        .captures(value)
        .ok_or_else(|| format!("Invalid XIANYU_MCP_LISTEN value: {value}"))?;
    let host = caps[1].to_string();
    let port_num = caps[2].parse::<u32>().ok();
    if host.is_empty() || port_num.is_none() || port_num == Some(0) || port_num.unwrap() > 65535 {
        return Err(format!("Invalid XIANYU_MCP_LISTEN value: {value}"));
    }
    Ok(ListenAddress {
        host,
        port: port_num.unwrap() as u16,
    })
}

fn first_non_empty(values: &[Option<&str>]) -> Option<String> {
    for v in values.iter().flatten() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn file_string(mapping: &Mapping, key: &str, config_path: &Path) -> Result<Option<String>, String> {
    let Some(value) = mapping.get(Value::String(key.to_string())) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(text) = value.as_str() else {
        return Err(format!(
            "Invalid {key} in {}: expected a string",
            config_path.display()
        ));
    };
    let trimmed = text.trim();
    Ok(if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    })
}

pub fn render_config_template() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let major_minor = version
        .rsplit_once('.')
        .map(|(mm, _)| mm)
        .unwrap_or(version);
    CONFIG_TEMPLATE
        .replace("{{TAG}}", &format!("v{version}"))
        .replace("{{VERSION}}", version)
        .replace("{{MAJOR_MINOR}}", major_minor)
}

pub fn parse_file_config(text: &str, config_path: &Path) -> Result<FileConfig, String> {
    let raw: Value = serde_yaml::from_str(text)
        .map_err(|err| format!("Failed to parse {}: {err}", config_path.display()))?;
    if raw.is_null() {
        return Ok(FileConfig::default());
    }
    let Value::Mapping(map) = raw else {
        return Err(format!(
            "Invalid {}: expected a YAML mapping",
            config_path.display()
        ));
    };
    let watch_key = Value::String("watch_interval_ms".to_string());
    let mut watch_interval_ms = None;
    if let Some(value) = map.get(&watch_key) {
        if !value.is_null() {
            let parsed = match value {
                Value::Number(n) if n.is_i64() || n.is_u64() => {
                    n.as_i64().and_then(|v| u64::try_from(v).ok())
                }
                _ => None,
            };
            match parsed {
                Some(n) if n >= 10_000 => watch_interval_ms = Some(n),
                _ => {
                    return Err(format!(
                        "Invalid watch_interval_ms in {}: must be an integer >= 10000",
                        config_path.display()
                    ))
                }
            }
        }
    }

    let mut open_browser = None;
    if let Some(value) = map.get(Value::String("open_browser".to_string())) {
        if !value.is_null() {
            open_browser = Some(value.as_bool().ok_or_else(|| {
                format!(
                    "Invalid open_browser in {}: expected a boolean",
                    config_path.display()
                )
            })?);
        }
    }

    Ok(FileConfig {
        listen: file_string(&map, "listen", config_path)?,
        token: file_string(&map, "token", config_path)?,
        ego_mcp_url: file_string(&map, "ego_mcp_url", config_path)?,
        ego_mcp_token: file_string(&map, "ego_mcp_token", config_path)?,
        inbox_path: file_string(&map, "inbox_path", config_path)?,
        watch_interval_ms,
        log_level: file_string(&map, "log_level", config_path)?,
        open_browser,
    })
}

fn lexical_absolute(path: &Path, base: Option<&Path>) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let root = match base {
            Some(b) if b.is_absolute() => b.to_path_buf(),
            _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        root.join(path)
    };
    normalize_path(&joined)
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn default_config_path(env: &HashMap<String, String>) -> PathBuf {
    if let Some(override_path) = env
        .get("XIANYU_MCP_CONFIG")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return lexical_absolute(Path::new(override_path), None);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join(CONFIG_FILE_NAME);
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(CONFIG_FILE_NAME)
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    format!("xy_{encoded}")
}

fn write_file_0600(path: &Path, content: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        std::io::Write::write_all(&mut file, content.as_bytes())?;
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, content)
    }
}

fn write_token_to_config(
    config_path: &Path,
    current_text: &str,
    token: &str,
) -> Result<(), String> {
    use std::str::FromStr;
    let doc = match yaml_edit::Document::from_str(current_text) {
        Ok(d) if d.as_mapping().is_some() => d,
        _ => yaml_edit::Document::from_str(&render_config_template()).map_err(|e| e.to_string())?,
    };
    if let Some(mapping) = doc.as_mapping() {
        mapping.set("token", token);
    }
    write_file_0600(config_path, &doc.to_string()).map_err(|e| e.to_string())
}

fn load_or_create_config_file(config_path: &Path) -> Result<(String, FileConfig, bool), String> {
    let mut created = false;
    let text = if !config_path.exists() {
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let rendered = render_config_template();
        write_file_0600(config_path, &rendered).map_err(|e| e.to_string())?;
        created = true;
        rendered
    } else {
        fs::read_to_string(config_path).map_err(|e| e.to_string())?
    };
    let file_config = if text.trim().is_empty() {
        FileConfig::default()
    } else {
        parse_file_config(&text, config_path)?
    };
    Ok((text, file_config, created))
}

pub fn load_config(
    env: &HashMap<String, String>,
    file: &FileConfig,
    options: &LoadConfigOptions,
) -> Result<AppConfig, String> {
    let config_hint = options
        .config_path
        .as_ref()
        .map(|p| format!(" (edit {})", p.display()))
        .unwrap_or_default();

    let xianyu_listen = first_non_empty(&[
        env.get("XIANYU_MCP_LISTEN").map(|s| s.as_str()),
        file.listen.as_deref(),
    ])
    .unwrap_or_else(|| "0.0.0.0:8788".to_string());
    parse_listen_address(&xianyu_listen)?;

    let xianyu_token = first_non_empty(&[
        env.get("XIANYU_MCP_TOKEN").map(|s| s.as_str()),
        file.token.as_deref(),
    ])
    .ok_or_else(|| format!("XIANYU_MCP_TOKEN is required{config_hint}"))?;

    let ego_mcp_token = first_non_empty(&[
        env.get("EGO_MCP_TOKEN").map(|s| s.as_str()),
        file.ego_mcp_token.as_deref(),
    ])
    .unwrap_or_default();

    let ego_mcp_url = first_non_empty(&[
        env.get("EGO_MCP_URL").map(|s| s.as_str()),
        file.ego_mcp_url.as_deref(),
    ])
    .unwrap_or_else(|| "http://127.0.0.1:8787/mcp".to_string());

    let mut inbox_path_str = first_non_empty(&[
        env.get("XIANYU_INBOX_PATH").map(|s| s.as_str()),
        file.inbox_path.as_deref(),
    ])
    .unwrap_or_else(|| "data/xianyu-inbox.json".to_string());
    if let Some(base_dir) = &options.base_dir {
        let p = Path::new(&inbox_path_str);
        if !p.is_absolute() {
            inbox_path_str = lexical_absolute(p, Some(base_dir))
                .to_string_lossy()
                .into_owned();
        }
    }

    let mut watch_interval = file.watch_interval_ms.unwrap_or(30_000);
    if let Some(raw) = first_non_empty(&[env.get("XIANYU_WATCH_INTERVAL_MS").map(|s| s.as_str())]) {
        let parsed = raw.parse::<f64>().ok();
        match parsed {
            Some(n) if n.is_finite() && n.fract() == 0.0 && n >= 10_000.0 => {
                watch_interval = n as u64;
            }
            _ => {
                return Err(
                    "Invalid XIANYU_WATCH_INTERVAL_MS value: must be an integer >= 10000"
                        .to_string(),
                )
            }
        }
    }

    let log_level = first_non_empty(&[
        env.get("XIANYU_MCP_LOG_LEVEL").map(|s| s.as_str()),
        file.log_level.as_deref(),
    ])
    .unwrap_or_else(|| "warn".to_string());

    let open_browser =
        match first_non_empty(&[env.get("XIANYU_MCP_OPEN_BROWSER").map(|s| s.as_str())]) {
            Some(raw) => match raw.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => {
                    return Err(
                        "Invalid XIANYU_MCP_OPEN_BROWSER value: must be true or false".to_string(),
                    )
                }
            },
            None => file.open_browser.unwrap_or(false),
        };

    Ok(AppConfig {
        xianyu_listen,
        xianyu_token,
        ego_mcp_url,
        ego_mcp_token,
        xianyu_inbox_path: inbox_path_str,
        xianyu_watch_interval_ms: watch_interval,
        log_level,
        open_browser,
    })
}

/// Resolve configuration for stdio mode WITHOUT creating or writing a config.yaml.
/// When explicit_config_path is Some (user passed --config or XIANYU_MCP_CONFIG), the file
/// is read-only loaded as defaults below CLI/env values; when None, no config file is read.
/// Returns (config, inbox_in_memory). Bearer token for HTTP is not used in stdio.
pub fn resolve_stdio_config(
    env: &HashMap<String, String>,
    explicit_config_path: Option<&Path>,
) -> Result<(AppConfig, bool), String> {
    let (file_cfg, base_dir, file_inbox_explicit) = match explicit_config_path {
        Some(path) => {
            let text = fs::read_to_string(path).map_err(|e| {
                format!(
                    "Failed to read explicitly specified config {}: {e}",
                    path.display()
                )
            })?;
            let parsed = if text.trim().is_empty() {
                FileConfig::default()
            } else {
                parse_file_config(&text, path)?
            };
            let explicit_inbox = parsed.inbox_path.is_some();
            let base = path.parent().map(|p| p.to_path_buf());
            (parsed, base, explicit_inbox)
        }
        None => (FileConfig::default(), None, false),
    };

    let mut env_load = env.clone();
    let has_env_token =
        first_non_empty(&[env_load.get("XIANYU_MCP_TOKEN").map(|s| s.as_str())]).is_some();
    if !has_env_token {
        env_load.insert(
            "XIANYU_MCP_TOKEN".to_string(),
            "stdio-no-bearer-token".to_string(),
        );
    }
    let mut config = load_config(
        &env_load,
        &file_cfg,
        &LoadConfigOptions {
            base_dir,
            config_path: explicit_config_path.map(|p| p.to_path_buf()),
        },
    )?;
    config.xianyu_token.clear();

    let env_inbox_explicit =
        first_non_empty(&[env.get("XIANYU_INBOX_PATH").map(|s| s.as_str())]).is_some();
    let in_memory = !(env_inbox_explicit || file_inbox_explicit);
    Ok((config, in_memory))
}

pub fn resolve_app_config(
    env: &HashMap<String, String>,
    rotate_token: bool,
) -> Result<ResolvedAppConfig, String> {
    let config_path = default_config_path(env);
    let (text, mut file_config, created) = load_or_create_config_file(&config_path)?;

    let env_token = first_non_empty(&[env.get("XIANYU_MCP_TOKEN").map(|s| s.as_str())]);
    let mut token = env_token.clone().or_else(|| file_config.token.clone());
    let mut token_generated = false;
    if rotate_token || token.is_none() {
        let generated = generate_token();
        write_token_to_config(&config_path, &text, &generated)?;
        token = Some(generated);
        token_generated = true;
    }
    file_config.token = token;

    let mut effective_env = env.clone();
    if rotate_token && env_token.is_some() {
        effective_env.remove("XIANYU_MCP_TOKEN");
    }
    let config = load_config(
        &effective_env,
        &file_config,
        &LoadConfigOptions {
            base_dir: config_path.parent().map(|p| p.to_path_buf()),
            config_path: Some(config_path.clone()),
        },
    )?;

    Ok(ResolvedAppConfig {
        config,
        config_path,
        config_created: created,
        token_generated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn base_env() -> HashMap<String, String> {
        HashMap::from([
            ("XIANYU_MCP_TOKEN".into(), "server-token".into()),
            ("EGO_MCP_TOKEN".into(), "ego-token".into()),
        ])
    }

    #[test]
    fn applies_defaults_and_overrides() {
        let c = load_config(
            &base_env(),
            &FileConfig::default(),
            &LoadConfigOptions::default(),
        )
        .unwrap();
        assert_eq!(c.xianyu_listen, "0.0.0.0:8788");
        assert_eq!(c.ego_mcp_url, "http://127.0.0.1:8787/mcp");
        assert_eq!(c.xianyu_inbox_path, "data/xianyu-inbox.json");
        assert_eq!(c.xianyu_watch_interval_ms, 30_000);

        let mut env = base_env();
        env.insert("XIANYU_INBOX_PATH".into(), " custom/inbox.json ".into());
        env.insert("XIANYU_WATCH_INTERVAL_MS".into(), "15000".into());
        let c = load_config(&env, &FileConfig::default(), &LoadConfigOptions::default()).unwrap();
        assert_eq!(c.xianyu_inbox_path, "custom/inbox.json");
        assert_eq!(c.xianyu_watch_interval_ms, 15_000);

        for bad in ["5000", "abc", "10000.5"] {
            env.insert("XIANYU_WATCH_INTERVAL_MS".into(), bad.into());
            assert!(
                load_config(&env, &FileConfig::default(), &LoadConfigOptions::default()).is_err()
            );
        }
    }

    #[test]
    fn requires_tokens_and_valid_listen() {
        let mut env = HashMap::new();
        env.insert("EGO_MCP_TOKEN".into(), "ego".into());
        assert!(
            load_config(&env, &FileConfig::default(), &LoadConfigOptions::default())
                .unwrap_err()
                .contains("XIANYU_MCP_TOKEN")
        );
        env = HashMap::from([("XIANYU_MCP_TOKEN".into(), "tok".into())]);
        let cfg = load_config(&env, &FileConfig::default(), &LoadConfigOptions::default()).unwrap();
        assert_eq!(cfg.ego_mcp_token, "");
        assert_eq!(
            parse_listen_address("0.0.0.0:9000").unwrap(),
            ListenAddress {
                host: "0.0.0.0".into(),
                port: 9000
            }
        );
        for bad in ["127.0.0.1", ":0", "127.0.0.1:65536", "127.0.0.1:abc"] {
            assert!(parse_listen_address(bad).is_err());
        }
    }

    #[test]
    fn creates_template_writes_token_and_preserves_comments() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut env = HashMap::from([
            (
                "XIANYU_MCP_CONFIG".into(),
                path.to_string_lossy().into_owned(),
            ),
            ("EGO_MCP_TOKEN".into(), "ego-token".into()),
        ]);
        let first = resolve_app_config(&env, false).unwrap();
        assert!(first.config_created && first.token_generated);
        assert!(Regex::new(r"^xy_[A-Za-z0-9_-]{20,}$")
            .unwrap()
            .is_match(&first.config.xianyu_token));
        assert_eq!(
            PathBuf::from(&first.config.xianyu_inbox_path),
            dir.path().join("data").join("xianyu-inbox.json")
        );
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("# xianyu-mcp configuration") && written.contains("PLAINTEXT"));
        assert!(Regex::new(&format!(
            r#"(?m)^token:\s*["']?{}"#,
            regex::escape(&first.config.xianyu_token)
        ))
        .unwrap()
        .is_match(&written));

        let second = resolve_app_config(&env, false).unwrap();
        assert!(!second.config_created && !second.token_generated);
        assert_eq!(second.config.xianyu_token, first.config.xianyu_token);

        let custom = CONFIG_TEMPLATE.replace(
            "# Background watch interval in milliseconds (integer >= 10000).\nwatch_interval_ms: 30000",
            "# my custom note\nwatch_interval_ms: 45000",
        );
        fs::write(&path, custom).unwrap();
        env.remove("XIANYU_MCP_TOKEN");
        let third = resolve_app_config(&env, false).unwrap();
        assert_eq!(third.config.xianyu_watch_interval_ms, 45_000);
        let written = fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("# my custom note") && written.contains("watch_interval_ms: 45000")
        );
        assert!(written.contains(&third.config.xianyu_token));

        let rotated = resolve_app_config(&env, true).unwrap();
        assert!(rotated.token_generated);
        assert_ne!(rotated.config.xianyu_token, third.config.xianyu_token);
    }

    #[test]
    fn env_overrides_file_and_rejects_bad_yaml() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        fs::write(
            &path,
            "listen: \"127.0.0.1:9000\"\ntoken: \"file-token\"\nego_mcp_url: \"http://127.0.0.1:9999/mcp\"\nego_mcp_token: \"file-ego-token\"\ninbox_path: \"custom/inbox.json\"\nwatch_interval_ms: 20000\n",
        )
        .unwrap();
        let mut env = HashMap::from([(
            "XIANYU_MCP_CONFIG".into(),
            path.to_string_lossy().into_owned(),
        )]);
        let from_file = resolve_app_config(&env, false).unwrap();
        assert_eq!(from_file.config.xianyu_token, "file-token");
        assert_eq!(from_file.config.xianyu_listen, "127.0.0.1:9000");
        assert_eq!(from_file.config.xianyu_watch_interval_ms, 20_000);
        assert_eq!(
            PathBuf::from(&from_file.config.xianyu_inbox_path),
            dir.path().join("custom").join("inbox.json")
        );

        env.insert("XIANYU_MCP_LISTEN".into(), "127.0.0.1:9100".into());
        env.insert("XIANYU_MCP_TOKEN".into(), "env-token".into());
        env.insert("XIANYU_WATCH_INTERVAL_MS".into(), "15000".into());
        let from_env = resolve_app_config(&env, false).unwrap();
        assert_eq!(from_env.config.xianyu_token, "env-token");
        assert_eq!(from_env.config.xianyu_listen, "127.0.0.1:9100");

        for (content, needle) in [
            ("watch_interval_ms: 5000\n", "watch_interval_ms"),
            ("listen: 123\n", "listen"),
            ("- one\n- two\n", "YAML mapping"),
            ("token: [unclosed\n", "Failed to parse"),
        ] {
            fs::write(&path, content).unwrap();
            let err = resolve_app_config(&env, false).unwrap_err();
            assert!(err.contains(needle), "expected {needle} in {err}");
        }
    }

    #[test]
    fn rotate_ignores_env_token_for_run() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let env = HashMap::from([
            (
                "XIANYU_MCP_CONFIG".into(),
                path.to_string_lossy().into_owned(),
            ),
            ("EGO_MCP_TOKEN".into(), "ego-token".into()),
        ]);
        let first = resolve_app_config(&env, false).unwrap();
        let mut rotated_env = env.clone();
        rotated_env.insert("XIANYU_MCP_TOKEN".into(), "env-token".into());
        let rotated = resolve_app_config(&rotated_env, true).unwrap();
        assert_ne!(rotated.config.xianyu_token, first.config.xianyu_token);
        assert_ne!(rotated.config.xianyu_token, "env-token");
    }
    #[test]
    fn log_level_and_open_browser_defaults_and_overrides() {
        let mut env = base_env();
        let c = load_config(&env, &FileConfig::default(), &LoadConfigOptions::default()).unwrap();
        assert_eq!(c.log_level, "warn");
        assert!(!c.open_browser);

        let f = FileConfig {
            log_level: Some("info".into()),
            open_browser: Some(true),
            ..FileConfig::default()
        };
        let c2 = load_config(&env, &f, &LoadConfigOptions::default()).unwrap();
        assert_eq!(c2.log_level, "info");
        assert!(c2.open_browser);

        env.insert("XIANYU_MCP_LOG_LEVEL".into(), "debug".into());
        env.insert("XIANYU_MCP_OPEN_BROWSER".into(), "false".into());
        let c3 = load_config(&env, &f, &LoadConfigOptions::default()).unwrap();
        assert_eq!(c3.log_level, "debug");
        assert!(!c3.open_browser);

        env.insert("XIANYU_MCP_OPEN_BROWSER".into(), "abc".into());
        assert!(load_config(&env, &f, &LoadConfigOptions::default()).is_err());

        let bad_yaml = r#"open_browser: "yes""#;
        assert!(parse_file_config(bad_yaml, Path::new("c.yaml")).is_err());
    }
    #[test]
    fn stdio_config_never_writes_file_and_uses_memory_inbox_by_default() {
        let dir = tempdir().unwrap();
        let env = HashMap::from([
            ("EGO_MCP_TOKEN".into(), "env-ego".into()),
            ("XIANYU_MCP_TOKEN".into(), "should-be-cleared".into()),
        ]);
        let (cfg, in_memory) = resolve_stdio_config(&env, None).unwrap();
        assert_eq!(cfg.ego_mcp_token, "env-ego");
        assert!(cfg.xianyu_token.is_empty());
        assert!(in_memory);
        assert!(!dir.path().join("config.yaml").exists());

        let explicit = dir.path().join("given.yaml");
        fs::write(
            &explicit,
            "ego_mcp_token: \"file-ego\"\ninbox_path: \"custom.json\"\n",
        )
        .unwrap();
        let (cfg2, in_mem2) = resolve_stdio_config(&HashMap::new(), Some(&explicit)).unwrap();
        assert_eq!(cfg2.ego_mcp_token, "file-ego");
        assert!(!in_mem2);
        let text_after = fs::read_to_string(&explicit).unwrap();
        assert!(
            !text_after.contains("should-be-cleared"),
            "explicit config never rewritten"
        );
    }
    #[test]
    fn rendered_template_has_uvx_commands_and_parses_cleanly() {
        let rendered = render_config_template();
        assert!(rendered.contains("uvx --no-index"));
        assert!(!rendered.contains("{{"));
        let cfg = parse_file_config(&rendered, Path::new("config.yaml")).unwrap();
        assert_eq!(cfg.log_level.as_deref(), Some("warn"));
        assert_eq!(cfg.open_browser, Some(false));
    }
}
