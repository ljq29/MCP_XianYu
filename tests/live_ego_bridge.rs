use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

// Live test against the real Rust ego-bridge and real ego lite browser.
// Requires local DPAPI token store (or bridge config.yaml token) on this user account.
// Run explicitly with:
//   EGO_BRIDGE_BIN=C:\MyWork\ego-bridge\target\release\ego-bridge.exe cargo test --test live_ego_bridge -- --ignored --nocapture
#[tokio::test]
#[ignore = "requires local ego-bridge.exe and ego lite browser"]
async fn real_ego_bridge_autodiscovers_dpapi_token_and_runs_browser_script() {
    let home_user = std::env::var("USERPROFILE").unwrap();
    let real_ego_home = PathBuf::from(&home_user).join(".config").join("ego-bridge");
    if !real_ego_home.join("tokens.json").exists() {
        eprintln!("no user tokens.json found, skipping live test");
        return;
    }

    let bridge_bin = std::env::var("EGO_BRIDGE_BIN").unwrap_or_else(|_| {
        let candidates = [
            PathBuf::from(r"C:\MyWork\ego-bridge\target\release\ego-bridge.exe"),
            std::env::temp_dir().join("nonexistent"),
        ];
        candidates
            .iter()
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    if bridge_bin.is_empty() || !PathBuf::from(&bridge_bin).exists() {
        eprintln!("ego-bridge.exe not found; skipping live test");
        return;
    }

    // Temporary ego-bridge instance with isolated config & home (copies hash store + dpapi files).
    let dir = tempfile::tempdir().unwrap();
    let bridge_home = dir.path().join("ego-home");
    std::fs::create_dir_all(&bridge_home).unwrap();
    std::fs::copy(
        real_ego_home.join("tokens.json"),
        bridge_home.join("tokens.json"),
    )
    .unwrap();
    for entry in std::fs::read_dir(&real_ego_home).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".token.dpapi") {
            std::fs::copy(entry.path(), bridge_home.join(&name)).unwrap();
        }
    }

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let bridge_cfg = dir.path().join("bridge-config.yaml");
    std::fs::write(
        &bridge_cfg,
        format!(
            "listen: \"127.0.0.1:{port}\"\nhome: \"{}\"\ntoken: \"\"\ntoken_scope: execute\nopen_browser: false\n",
            bridge_home.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();

    let mut bridge = tokio::process::Command::new(&bridge_bin)
        .kill_on_drop(true)
        .arg("serve")
        .arg("--config")
        .arg(&bridge_cfg)
        .arg("--listen")
        .arg(format!("127.0.0.1:{port}"))
        .env("EGO_BRIDGE_NO_WT_TAB", "1")
        .env("EGO_BRIDGE_NO_BROWSER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn real ego-bridge.exe");

    // Give bridge a moment to start listening.
    let mut up = false;
    for _ in 0..60 {
        if let Ok(r) = reqwest::get(format!("http://127.0.0.1:{port}/v1/capabilities")).await {
            if r.status().as_u16() > 0 {
                up = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(up, "real ego-bridge test instance did not start");

    // 1) DynamicEgoClient with NO explicit token and NO explicit URL -> must auto-discover DPAPI token
    //    and bridge URL via overrides, then execute real browser nodejs code and verify output.
    let mut overrides = HashMap::new();
    overrides.insert(
        "EGO_BRIDGE_CONFIG".into(),
        bridge_cfg.to_string_lossy().into_owned(),
    );
    overrides.insert(
        "EGO_BRIDGE_HOME".into(),
        bridge_home.to_string_lossy().into_owned(),
    );
    let mcp_cfg = dir.path().join("xianyu-config.yaml");
    std::fs::write(&mcp_cfg, "token: \"xy_test\"\nego_mcp_token: \"\"\n").unwrap();

    let dynamic = std::sync::Arc::new(xianyu_mcp::ego::dynamic_client::DynamicEgoClient::new(
        &mcp_cfg,
        overrides.clone(),
    ));

    // Verify real nodejs roundtrip first.
    let raw = dynamic
        .call_nodejs("console.log('XY_LIVE_PROBE_' + (40 + 2));", Some(20_000))
        .await
        .expect("real ego-bridge nodejs call succeeds using auto-discovered DPAPI token");
    println!("raw nodejs output: {raw}");
    assert!(
        raw.contains("XY_LIVE_PROBE_42"),
        "unexpected nodejs output: {raw}"
    );

    // 2) Full BrowserSession -> XianyuService chain on a real read-only search script (only taskSpace creation, closed afterwards).
    let browser = xianyu_mcp::ego::browser::BrowserSession::new(dynamic.clone());
    let browser_script = r#"
const spaces = await listTaskSpaces();
return { spaceCount: spaces.length, pageLabels: (await taskSpace("xianyu-mcp")).pages().then(p => p.map(x => x.label)) };
"#;
    let result = browser
        .execute(browser_script, Some(30_000), "p1")
        .await
        .expect("BrowserSession wrapper script succeeds on real ego-bridge");
    println!("browser session result: {result}");
    assert!(result.get("spaceCount").is_some());

    browser.close().await;
    dynamic.close().await.ok();

    // Force pure legacy DPAPI path: point EGO_MCP_URL at test bridge, EGO_BRIDGE_HOME at the copied
    // DPAPI + tokens.json dir, and EGO_BRIDGE_CONFIG at a nonexistent file (no plaintext config token).
    let mut dpapi_overrides = HashMap::new();
    dpapi_overrides.insert("EGO_MCP_URL".into(), format!("http://127.0.0.1:{port}/mcp"));
    dpapi_overrides.insert(
        "EGO_BRIDGE_HOME".into(),
        bridge_home.to_string_lossy().into_owned(),
    );
    dpapi_overrides.insert(
        "EGO_BRIDGE_CONFIG".into(),
        dir.path()
            .join("missing-bridge-config.yaml")
            .to_string_lossy()
            .into_owned(),
    );
    let dyn_dpapi =
        xianyu_mcp::ego::dynamic_client::DynamicEgoClient::new(&mcp_cfg, dpapi_overrides);
    let out_dpapi = dyn_dpapi
        .call_nodejs("console.log('DPAPI_ONLY_' + (10 + 5));", Some(20_000))
        .await
        .expect("pure DPAPI auto-discovery must connect and execute nodejs");
    assert!(
        out_dpapi.contains("DPAPI_ONLY_15"),
        "dpapi output: {out_dpapi}"
    );
    dyn_dpapi.close().await.ok();
    let _ = bridge.kill().await;
    let _ = bridge.wait().await;
}
