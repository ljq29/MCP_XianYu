use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const WT_CHILD_FLAG: &str = "--inside-wt-tab";
pub const WT_DISABLE_ENV: &str = "XIANYU_MCP_NO_WT_TAB";
pub const WT_PATH_OVERRIDE_ENV: &str = "XIANYU_MCP_WT_PATH";
#[cfg(windows)]
const WT_PROCESS_NAME: &str = "WindowsTerminal.exe";
const WT_SPAWN_TIMEOUT_MS: u64 = 3_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupContext {
    pub in_wt_session: bool,
    pub is_child_flag: bool,
    pub disabled_by_env: bool,
    pub preexisting_wt_at_entry: bool,
    pub wt_command: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupDecision {
    RunHere,
    SpawnIntoWt { wt_command: PathBuf },
}

/// Whether arguments represent a server start (no subcommand or `serve`).
/// Meta invocations (`--help`, `--version`) and other subcommands never rehost.
pub fn is_host_serve_args(user_args: &[String]) -> bool {
    let value_opts = [
        "--config",
        "--listen",
        "--token",
        "--ego-mcp-url",
        "--ego-mcp-token",
        "--inbox-path",
        "--watch-interval-ms",
    ];
    let mut i = 0;
    let mut seen_serve = false;
    while i < user_args.len() {
        let a = user_args[i].as_str();
        if matches!(a, "--help" | "-h" | "--version" | "-V") {
            return false;
        }
        if value_opts.contains(&a) {
            i += 2;
            if i > user_args.len() {
                return false;
            }
            continue;
        }
        if value_opts
            .iter()
            .any(|opt| a.starts_with(&format!("{opt}=")))
        {
            i += 1;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        if a == "serve" && !seen_serve {
            seen_serve = true;
            i += 1;
            continue;
        }
        return false;
    }
    true
}

pub fn decide_wt_startup(ctx: &StartupContext, user_args: &[String]) -> StartupDecision {
    if !is_host_serve_args(user_args) {
        return StartupDecision::RunHere;
    }
    if ctx.in_wt_session || ctx.is_child_flag || ctx.disabled_by_env {
        return StartupDecision::RunHere;
    }
    if !ctx.preexisting_wt_at_entry {
        return StartupDecision::RunHere;
    }
    match &ctx.wt_command {
        Some(wt) => StartupDecision::SpawnIntoWt {
            wt_command: wt.clone(),
        },
        None => StartupDecision::RunHere,
    }
}

pub fn build_wt_new_tab_args(
    exe_path: &Path,
    current_dir: &Path,
    user_args: &[String],
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-w".into(),
        "last".into(),
        "new-tab".into(),
        "--title".into(),
        "xianyu-mcp".into(),
        "--inheritEnvironment".into(),
        "-d".into(),
        current_dir.to_string_lossy().into_owned(),
        exe_path.to_string_lossy().into_owned(),
    ];
    for arg in user_args {
        if arg != WT_CHILD_FLAG {
            args.push(arg.clone());
        }
    }
    args.push(WT_CHILD_FLAG.into());
    args
}

fn is_truthy_env(value: Option<String>) -> bool {
    match value {
        Some(v) => {
            let t = v.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("0") && !t.eq_ignore_ascii_case("false")
        }
        None => false,
    }
}

fn build_startup_context(is_child_flag: bool, user_args: &[String]) -> StartupContext {
    let in_wt_session = env::var("WT_SESSION")
        .ok()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let disabled_by_env = is_truthy_env(env::var(WT_DISABLE_ENV).ok());
    let ctx_partial = StartupContext {
        in_wt_session,
        is_child_flag,
        disabled_by_env,
        preexisting_wt_at_entry: false,
        wt_command: None,
    };
    if matches!(
        decide_wt_startup(&ctx_partial, user_args),
        StartupDecision::RunHere
    ) && (!is_host_serve_args(user_args) || in_wt_session || is_child_flag || disabled_by_env)
    {
        return ctx_partial;
    }

    // Snapshot pre-existing WT processes BEFORE anything in our startup runs.
    // Only WT instances whose creation time predates our own process count.
    let preexisting = preexisting_wt_at_entry();
    let wt_command = if preexisting { find_wt_exe() } else { None };
    StartupContext {
        preexisting_wt_at_entry: preexisting,
        wt_command,
        ..ctx_partial
    }
}

pub fn maybe_rehost_into_wt(user_args: &[String]) -> bool {
    let is_child_flag = user_args.iter().any(|a| a == WT_CHILD_FLAG);
    if !is_host_serve_args(user_args) {
        return false;
    }
    let ctx = build_startup_context(is_child_flag, user_args);
    let wt_command = match decide_wt_startup(&ctx, user_args) {
        StartupDecision::RunHere => return false,
        StartupDecision::SpawnIntoWt { wt_command } => wt_command,
    };

    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[xianyu-mcp] cannot resolve current exe path for WT tab: {e}");
            return false;
        }
    };
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let wt_args = build_wt_new_tab_args(&exe, &cwd, user_args);

    match try_spawn_wt_new_tab(&wt_command, &wt_args) {
        Ok(()) => {
            eprintln!("[xianyu-mcp] opened a tab in an existing Windows Terminal window; exiting this console.");
            true
        }
        Err(msg) => {
            eprintln!("[xianyu-mcp] failed to open a Windows Terminal tab ({msg}); continuing in the current console.");
            false
        }
    }
}

fn try_spawn_wt_new_tab(wt_command: &Path, args: &[String]) -> Result<(), String> {
    let mut child = Command::new(wt_command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {} failed: {e}", wt_command.display()))?;

    let deadline = Instant::now() + Duration::from_millis(WT_SPAWN_TIMEOUT_MS);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("wt exited with status {status}")),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timed out waiting for wt.exe to hand off the tab".to_string());
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("failed to poll wt.exe status: {e}")),
        }
    }
}

fn find_wt_exe() -> Option<PathBuf> {
    if let Some(custom) = env::var_os(WT_PATH_OVERRIDE_ENV)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        return custom.exists().then_some(custom);
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("wt.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let fallback = PathBuf::from(local)
            .join("Microsoft")
            .join("WindowsApps")
            .join("wt.exe");
        if fallback.exists() {
            return Some(fallback);
        }
    }
    None
}

#[cfg(windows)]
fn preexisting_wt_at_entry() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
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

    unsafe fn creation_time(h: HANDLE) -> Option<u64> {
        let mut ct = std::mem::zeroed::<FILETIME>();
        let mut et = std::mem::zeroed::<FILETIME>();
        let mut kt = std::mem::zeroed::<FILETIME>();
        let mut ut = std::mem::zeroed::<FILETIME>();
        if GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) == 0 {
            return None;
        }
        Some(((ct.dwHighDateTime as u64) << 32) | ct.dwLowDateTime as u64)
    }

    unsafe {
        let self_start = match creation_time(GetCurrentProcess()) {
            Some(t) => t,
            None => return false,
        };
        let snap = HandleGuard(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        if snap.0.is_null() || snap.0 == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap.0, &mut entry) == 0 {
            return false;
        }
        loop {
            if entry.th32ProcessID != std::process::id() {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case(WT_PROCESS_NAME) {
                    let proc = HandleGuard(OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION,
                        0,
                        entry.th32ProcessID,
                    ));
                    if !proc.0.is_null() {
                        if let Some(wt_start) = creation_time(proc.0) {
                            if wt_start < self_start {
                                return true;
                            }
                        }
                    }
                }
            }
            if Process32NextW(snap.0, &mut entry) == 0 {
                break;
            }
        }
        false
    }
}

#[cfg(not(windows))]
fn preexisting_wt_at_entry() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_ctx() -> StartupContext {
        StartupContext {
            in_wt_session: false,
            is_child_flag: false,
            disabled_by_env: false,
            preexisting_wt_at_entry: true,
            wt_command: Some(PathBuf::from(r"C:\WindowsApps\wt.exe")),
        }
    }

    #[test]
    fn opens_new_tab_only_when_wt_already_existed_before_entry() {
        assert_eq!(
            decide_wt_startup(&base_ctx(), &[]),
            StartupDecision::SpawnIntoWt {
                wt_command: PathBuf::from(r"C:\WindowsApps\wt.exe")
            }
        );
    }

    #[test]
    fn does_not_rehost_when_no_wt_at_entry_even_if_wt_appears_later() {
        let mut ctx = base_ctx();
        ctx.preexisting_wt_at_entry = false;
        assert_eq!(decide_wt_startup(&ctx, &[]), StartupDecision::RunHere);
    }

    #[test]
    fn never_loops_inside_wt_or_its_own_child_tab() {
        let mut inside = base_ctx();
        inside.in_wt_session = true;
        assert_eq!(decide_wt_startup(&inside, &[]), StartupDecision::RunHere);

        let mut child = base_ctx();
        child.is_child_flag = true;
        assert_eq!(decide_wt_startup(&child, &[]), StartupDecision::RunHere);
    }

    #[test]
    fn honors_disable_flag_and_missing_wt_binary() {
        let mut disabled = base_ctx();
        disabled.disabled_by_env = true;
        assert_eq!(decide_wt_startup(&disabled, &[]), StartupDecision::RunHere);

        let mut no_wt_cmd = base_ctx();
        no_wt_cmd.wt_command = None;
        assert_eq!(decide_wt_startup(&no_wt_cmd, &[]), StartupDecision::RunHere);
    }

    #[test]
    fn new_tab_args_forward_user_flags_and_append_marker_once() {
        let args = build_wt_new_tab_args(
            Path::new(r"C:\My Tools\xianyu-mcp.exe"),
            Path::new(r"C:\Work Dir"),
            &["--rotate-token".to_string(), WT_CHILD_FLAG.to_string()],
        );
        assert_eq!(&args[0..3], ["-w", "last", "new-tab"]);
        assert!(args.windows(2).any(|w| w == ["--title", "xianyu-mcp"]));
        assert!(args.windows(2).any(|w| w == ["-d", r"C:\Work Dir"]));
        assert_eq!(args[8], r"C:\My Tools\xianyu-mcp.exe");
        assert!(args.contains(&"--rotate-token".to_string()));
        assert_eq!(args.iter().filter(|a| *a == WT_CHILD_FLAG).count(), 1);
        assert_eq!(args.last(), Some(&WT_CHILD_FLAG.to_string()));
    }

    #[test]
    fn truthy_env_parser_handles_flags() {
        assert!(is_truthy_env(Some("1".into())));
        assert!(is_truthy_env(Some("yes".into())));
        assert!(!is_truthy_env(Some("0".into())));
        assert!(!is_truthy_env(Some("false".into())));
        assert!(!is_truthy_env(Some("  ".into())));
        assert!(!is_truthy_env(None));
    }

    #[test]
    fn non_server_and_meta_invocations_never_rehost() {
        for args in [
            vec!["token", "list"],
            vec!["unknown"],
            vec!["--help"],
            vec!["-h"],
            vec!["--version"],
            vec!["-V"],
            vec!["serve", "--help"],
        ] {
            let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            assert_eq!(
                decide_wt_startup(&base_ctx(), &owned),
                StartupDecision::RunHere
            );
            assert!(!is_host_serve_args(&owned));
        }
        for args in [
            vec![],
            vec!["serve"],
            vec!["--config", "custom.yaml", "serve"],
            vec!["serve", "--listen", "127.0.0.1:9000", "--rotate-token"],
            vec!["--ego-mcp-token=egb_x"],
        ] {
            let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            assert!(is_host_serve_args(&owned), "expected serve args: {args:?}");
            assert!(matches!(
                decide_wt_startup(&base_ctx(), &owned),
                StartupDecision::SpawnIntoWt { .. }
            ));
        }
    }
}
