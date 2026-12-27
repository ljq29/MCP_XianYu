use serde_yaml::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;

const DEFAULT_EGO_PORT: u16 = 8787;

#[derive(Debug, Clone, Default)]
pub struct BridgeDiscovery {
    pub tokens: Vec<String>,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeYamlInfo {
    pub token: Option<String>,
    pub url: Option<String>,
    pub is_readonly: bool,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn decode_token_file_bytes(text: &str) -> Option<Vec<u8>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() % 2 == 0 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = Vec::with_capacity(trimmed.len() / 2);
        let chars: Vec<char> = trimmed.chars().collect();
        for pair in chars.chunks_exact(2) {
            let hex: String = pair.iter().collect();
            out.push(u8::from_str_radix(&hex, 16).ok()?);
        }
        return Some(out);
    }
    Some(trimmed.as_bytes().to_vec())
}

pub fn decode_unprotected_plaintext(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let looks_utf16 = bytes.len() % 2 == 0
        && bytes[..bytes.len().min(16)]
            .chunks_exact(2)
            .filter(|pair| pair[1] == 0 && pair[0] != 0)
            .count()
            >= bytes.len().min(16) / 4;
    if looks_utf16 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_string()
    } else {
        String::from_utf8_lossy(bytes)
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_string()
    }
}

fn listen_to_local_url(listen: &str) -> Option<String> {
    let trimmed = listen.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let (host, port) = if let Some(rest) = trimmed.strip_prefix('[') {
        let end = rest.find(']')?;
        let port = rest[end + 1..].strip_prefix(':')?;
        ("127.0.0.1".to_string(), port.parse::<u16>().ok()?)
    } else {
        let idx = trimmed.rfind(':')?;
        (
            trimmed[..idx].to_string(),
            trimmed[idx + 1..].parse::<u16>().ok()?,
        )
    };
    if port == 0 {
        return None;
    }
    let host = match host.as_str() {
        "" | "0.0.0.0" | "::" | "0:0:0:0:0:0:0:0" => "127.0.0.1".to_string(),
        other => other.to_string(),
    };
    Some(format!("http://{host}:{port}/mcp"))
}

pub fn parse_bridge_config_yaml(text: &str) -> Option<BridgeYamlInfo> {
    let val: Value = serde_yaml::from_str(text).ok()?;
    let map = val.as_mapping()?;
    let get_str = |key: &str| {
        map.get(Value::String(key.to_string()))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let is_readonly = get_str("token_scope")
        .map(|s| s.eq_ignore_ascii_case("readonly"))
        .unwrap_or(false);
    Some(BridgeYamlInfo {
        token: get_str("token"),
        url: get_str("listen").and_then(|l| listen_to_local_url(&l)),
        is_readonly,
    })
}

pub fn parse_settings_listen_json(text: &str) -> Option<String> {
    let val: Value = serde_yaml::from_str(text).ok()?;
    let listen = val.get("listen")?.as_str().map(|s| s.to_string())?;
    listen_to_local_url(&listen)
}

pub fn token_matches_store(json_text: &str, token: &str, expected_name: Option<&str>) -> bool {
    if token.trim().is_empty() {
        return false;
    }
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_text) else {
        return false;
    };
    let Some(clients) = val.get("clients").and_then(|c| c.as_array()) else {
        return false;
    };
    let hash = sha256_hex(token.as_bytes());
    let matches_client = |c: &serde_json::Value, check_name: bool| {
        let scope_ok = c
            .get("scope")
            .and_then(|s| s.as_str())
            .map(|s| s.eq_ignore_ascii_case("execute") || s.eq_ignore_ascii_case("admin"))
            .unwrap_or(false);
        if !scope_ok {
            return false;
        }
        if check_name {
            if let Some(name) = expected_name {
                if c.get("name").and_then(|n| n.as_str()) != Some(name) {
                    return false;
                }
            }
        }
        c.get("token_sha256")
            .and_then(|h| h.as_str())
            .map(|h| h.eq_ignore_ascii_case(&hash))
            .unwrap_or(false)
    };
    if expected_name.is_some() && clients.iter().any(|c| matches_client(c, true)) {
        return true;
    }
    clients.iter().any(|c| matches_client(c, false))
}

fn push_unique(list: &mut Vec<String>, item: String, limit: usize) {
    if list.len() >= limit || item.trim().is_empty() || list.contains(&item) {
        return;
    }
    list.push(item);
}

fn merge_urls_from_discovery(urls: &mut Vec<String>, bridge_urls: &[String], limit: usize) {
    for u in bridge_urls {
        push_unique(urls, u.clone(), limit);
    }
    push_unique(
        urls,
        format!("http://127.0.0.1:{DEFAULT_EGO_PORT}/mcp"),
        limit,
    );
}

fn bridge_home_dirs(overrides: &std::collections::HashMap<String, String>) -> Vec<PathBuf> {
    let lookup = |key: &str| -> Option<String> {
        overrides.get(key).cloned().or_else(|| env::var(key).ok())
    };
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push_dir = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(home) = lookup("EGO_BRIDGE_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        push_dir(home);
    }
    let user_home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(home) = user_home {
        push_dir(home.join(".config").join("ego-bridge"));
    }
    out
}

pub fn discover_bridge_credentials() -> BridgeDiscovery {
    discover_bridge_credentials_with(&std::collections::HashMap::new())
}

pub fn discover_bridge_credentials_with(
    overrides: &std::collections::HashMap<String, String>,
) -> BridgeDiscovery {
    let mut tokens: Vec<String> = Vec::new();
    let mut urls: Vec<String> = Vec::new();

    let mut config_candidates: BTreeSet<PathBuf> = BTreeSet::new();
    let bridge_cfg_env = overrides
        .get("EGO_BRIDGE_CONFIG")
        .cloned()
        .or_else(|| env::var("EGO_BRIDGE_CONFIG").ok());
    if let Some(cfg) = bridge_cfg_env
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        config_candidates.insert(cfg);
    }
    for dir in running_bridge_dirs() {
        config_candidates.insert(dir.join("config.yaml"));
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            if dir.join("ego-bridge.exe").is_file() {
                config_candidates.insert(dir.join("config.yaml"));
            }
        }
    }
    for home in bridge_home_dirs(overrides) {
        config_candidates.insert(home.join("config.yaml"));
        if let Ok(settings) = fs::read_to_string(home.join("settings.json")) {
            if let Some(url) = parse_settings_listen_json(&settings) {
                push_unique(&mut urls, url, 8);
            }
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            config_candidates.insert(parent.join("..").join("ego-bridge").join("config.yaml"));
        }
    }

    for path in config_candidates.into_iter().take(10) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(info) = parse_bridge_config_yaml(&text) {
            if let Some(u) = info.url {
                push_unique(&mut urls, u, 8);
            }
            if !info.is_readonly {
                if let Some(t) = info.token {
                    push_unique(&mut tokens, t, 8);
                }
            }
        }
    }

    for home in bridge_home_dirs(overrides).into_iter().take(4) {
        let Ok(tokens_json) = fs::read_to_string(home.join("tokens.json")) else {
            continue;
        };
        let Ok(entries) = fs::read_dir(&home) else {
            continue;
        };
        for entry in entries.flatten().take(32) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".token.dpapi") || !path.is_file() {
                continue;
            }
            let client_name = name.strip_suffix(".token.dpapi").map(|s| s.to_string());
            let Ok(raw_text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(blob) = decode_token_file_bytes(&raw_text) else {
                continue;
            };
            let Some(plain) = unprotect_dpapi(&blob) else {
                continue;
            };
            let token = decode_unprotected_plaintext(&plain);
            if token_matches_store(&tokens_json, &token, client_name.as_deref()) {
                push_unique(&mut tokens, token, 8);
            }
        }
    }

    let mut merged_urls: Vec<String> = Vec::new();
    merge_urls_from_discovery(&mut merged_urls, &urls, 8);
    BridgeDiscovery {
        tokens,
        urls: merged_urls,
    }
}

pub fn candidate_urls(explicit_url: Option<&str>, discovery_urls: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(u) = explicit_url.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        push_unique(&mut out, u.to_string(), 6);
    }
    merge_urls_from_discovery(&mut out, discovery_urls, 6);
    out
}

pub fn explicit_env_token(
    env_overrides: &std::collections::HashMap<String, String>,
) -> Option<String> {
    env_overrides
        .get("EGO_MCP_TOKEN")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

#[cfg(windows)]
fn unprotect_dpapi(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    if data.is_empty() {
        return None;
    }
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as HLOCAL);
        Some(out)
    }
}

#[cfg(not(windows))]
fn unprotect_dpapi(_data: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
fn running_bridge_dirs() -> Vec<PathBuf> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    CloseHandle(self.0);
                }
            }
        }
    }

    let mut dirs = Vec::new();
    unsafe {
        let snap = HandleGuard(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        if snap.0.is_null() || snap.0 as isize == -1 {
            return dirs;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap.0, &mut entry) == 0 {
            return dirs;
        }
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case("ego-bridge.exe") {
                let proc = HandleGuard(OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    entry.th32ProcessID,
                ));
                if !proc.0.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(proc.0, 0, buf.as_mut_ptr(), &mut size) != 0 {
                        let path = PathBuf::from(String::from_utf16_lossy(&buf[..size as usize]));
                        if let Some(parent) = path.parent() {
                            let p = parent.to_path_buf();
                            if !dirs.contains(&p) {
                                dirs.push(p);
                            }
                        }
                    }
                }
            }
            if Process32NextW(snap.0, &mut entry) == 0 {
                break;
            }
        }
    }
    dirs
}

#[cfg(not(windows))]
fn running_bridge_dirs() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_hex_dpapi_blob_text() {
        let blob = decode_token_file_bytes("01000000d08c9ddf0115d111\n").unwrap();
        assert_eq!(&blob[..4], &[1, 0, 0, 0]);
        assert_eq!(decode_token_file_bytes("   "), None);
    }

    #[test]
    fn decodes_utf16le_plaintext_correctly() {
        let s = "egb_example_token_123";
        let bytes: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_unprotected_plaintext(&bytes), s);
        assert_eq!(decode_unprotected_plaintext(s.as_bytes()), s);
    }

    #[test]
    fn token_store_requires_execute_or_admin_scope_and_matching_sha() {
        let token = "egb_valid_execute_token";
        let hash = sha256_hex(token.as_bytes());
        let json = serde_json::json!({
            "clients": [
                { "name": "ro", "token_sha256": sha256_hex(b"egb_ro"), "scope": "readonly" },
                { "name": "start-bat-agent", "token_sha256": hash, "scope": "execute" }
            ]
        })
        .to_string();
        assert!(token_matches_store(&json, token, Some("start-bat-agent")));
        assert!(
            !token_matches_store(&json, "egb_ro", Some("ro")),
            "readonly token must never be used"
        );
        assert!(!token_matches_store(
            &json,
            "wrong",
            Some("start-bat-agent")
        ));
    }

    #[test]
    fn bridge_yaml_parsing_maps_wildcard_listen_and_respects_readonly() {
        let info = parse_bridge_config_yaml(
            "listen: \"0.0.0.0:9797\"\ntoken: \"egb_abc\"\ntoken_scope: execute\n",
        )
        .unwrap();
        assert_eq!(info.token.as_deref(), Some("egb_abc"));
        assert_eq!(info.url.as_deref(), Some("http://127.0.0.1:9797/mcp"));
        assert!(!info.is_readonly);

        let ro = parse_bridge_config_yaml("token: \"x\"\ntoken_scope: readonly\n").unwrap();
        assert!(ro.is_readonly);
    }

    #[test]
    fn candidate_urls_prioritize_explicit_then_discovered_then_default() {
        let urls = candidate_urls(
            Some("http://localhost:9999/mcp"),
            &[
                "http://127.0.0.1:9999/mcp".into(),
                "http://127.0.0.1:7777/mcp".into(),
            ],
        );
        assert_eq!(urls[0], "http://localhost:9999/mcp");
        assert!(urls.contains(&"http://127.0.0.1:7777/mcp".to_string()));
        assert_eq!(urls.last().unwrap(), "http://127.0.0.1:8787/mcp");
    }
}
