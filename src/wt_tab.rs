use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const WT_CHILD_FLAG: &str = "--inside-wt-tab";
pub const WT_DISABLE_ENV: &str = "XIANYU_MCP_NO_WT_TAB";
pub const WT_PATH_OVERRIDE_ENV: &str = "XIANYU_MCP_WT_PATH";
const WT_SPAWN_TIMEOUT_MS: u64 = 3_000;

#[derive(Debug, Clone, Default)]
pub struct HostWindowInfo {
    pub hwnd: Option<u64>,
    pub console_class: String,
    pub last_owner: u64,
}

/// Startup topology decision. Pure data so the policy is unit-testable on all OSes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WtStartupAction {
    RunHere,
    JoinExistingTab {
        wt_command: PathBuf,
        target_hwnd: u64,
    },
    CreateNewWtWindow {
        wt_command: PathBuf,
    },
}

/// `visible_wt_hwnds_zorder` lists visible top-level WT window HWNDs in EnumWindows Z-order
/// (front-most first). `our_hosting_hwnd` is the top-level WT window HWND that currently
/// hosts our own console (from GetConsoleWindow -> GW_OWNER), or None if we are not in WT.
pub fn decide_wt_action(
    is_server_args: bool,
    is_child_flag: bool,
    disabled_by_env: bool,
    in_wt_session: bool,
    our_hosting_hwnd: Option<u64>,
    visible_wt_hwnds_zorder: &[u64],
    wt_command: Option<PathBuf>,
) -> WtStartupAction {
    if !is_server_args || is_child_flag || disabled_by_env {
        return WtStartupAction::RunHere;
    }
    let Some(wt) = wt_command else {
        return WtStartupAction::RunHere;
    };

    if our_hosting_hwnd.is_some() {
        let mut other_windows: Vec<u64> = Vec::new();
        for h in visible_wt_hwnds_zorder {
            if Some(*h) != our_hosting_hwnd && !other_windows.contains(h) {
                other_windows.push(*h);
            }
        }
        if let Some(target) = other_windows.first().copied() {
            return WtStartupAction::JoinExistingTab {
                wt_command: wt,
                target_hwnd: target,
            };
        }
        return WtStartupAction::RunHere;
    }

    if in_wt_session {
        return WtStartupAction::RunHere;
    }

    let mut visible: Vec<u64> = Vec::new();
    for h in visible_wt_hwnds_zorder {
        if !visible.contains(h) {
            visible.push(*h);
        }
    }
    if let Some(target) = visible.first().copied() {
        return WtStartupAction::JoinExistingTab {
            wt_command: wt,
            target_hwnd: target,
        };
    }

    WtStartupAction::CreateNewWtWindow { wt_command: wt }
}

pub fn is_host_serve_args(user_args: &[String]) -> bool {
    let value_opts = [
        "--config",
        "--listen",
        "--token",
        "--ego-mcp-url",
        "--ego-mcp-token",
        "--inbox-path",
        "--watch-interval-ms",
        "--log-level",
    ];
    let mut i = 0;
    let mut seen_serve = false;
    while i < user_args.len() {
        let a = user_args[i].as_str();
        if matches!(a, "--help" | "-h" | "--version" | "-V") {
            return false;
        }
        if a == "--open-browser" {
            if let Some(next) = user_args.get(i + 1) {
                if matches!(next.as_str(), "true" | "false" | "1" | "0" | "yes" | "no") {
                    i += 2;
                    continue;
                }
            }
            i += 1;
            continue;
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

pub fn build_wt_join_tab_args(
    exe_path: &Path,
    current_dir: &Path,
    user_args: &[String],
) -> Vec<String> {
    build_wt_command_args("last", exe_path, current_dir, user_args)
}

pub fn build_wt_new_window_args(
    exe_path: &Path,
    current_dir: &Path,
    user_args: &[String],
) -> Vec<String> {
    build_wt_command_args("new", exe_path, current_dir, user_args)
}

fn build_wt_command_args(
    target: &str,
    exe_path: &Path,
    current_dir: &Path,
    user_args: &[String],
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-w".into(),
        target.into(),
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

pub fn maybe_rehost_into_wt(user_args: &[String]) -> bool {
    let is_server_args = is_host_serve_args(user_args);
    let is_child_flag = user_args.iter().any(|a| a == WT_CHILD_FLAG);
    let disabled = is_truthy_env(env::var(WT_DISABLE_ENV).ok());
    if !is_server_args || is_child_flag || disabled {
        return false;
    }

    let our_info = our_hosting_wt_info();
    let our_hosting = our_info.hwnd;
    let visible_windows = visible_wt_hwnds();
    let wt_command = find_wt_exe();
    let wt_session_set = env::var("WT_SESSION")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let action = decide_wt_action(
        is_server_args,
        is_child_flag,
        disabled,
        wt_session_set,
        our_hosting,
        &visible_windows,
        wt_command,
    );

    let line = format!(
        "[xianyu-mcp] wt check: WT_SESSION={} console_class={} hosting={:?} last_owner={} visible={:?} decision={}",
        wt_session_set,
        our_info.console_class,
        our_hosting,
        our_info.last_owner,
        visible_windows,
        match &action {
            WtStartupAction::RunHere => "run-here".to_string(),
            WtStartupAction::JoinExistingTab { target_hwnd, .. } =>
                format!("join-tab({target_hwnd})"),
            WtStartupAction::CreateNewWtWindow { .. } => "new-window".to_string(),
        }
    );
    eprintln!("{line}");
    if let Some(debug_file) = env::var_os("XIANYU_MCP_WT_DEBUG_FILE").filter(|s| !s.is_empty()) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(debug_file)
        {
            let _ = writeln!(f, "{line}");
        }
    }

    match action {
        WtStartupAction::RunHere => false,
        WtStartupAction::JoinExistingTab {
            wt_command,
            target_hwnd,
        } => {
            focus_window(target_hwnd);
            run_wt_handoff(&wt_command, user_args, false)
        }
        WtStartupAction::CreateNewWtWindow { wt_command } => {
            run_wt_handoff(&wt_command, user_args, true)
        }
    }
}

fn run_wt_handoff(wt_command: &Path, user_args: &[String], new_window: bool) -> bool {
    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[xianyu-mcp] cannot resolve current exe path for WT launch: {e}");
            return false;
        }
    };
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let wt_args = if new_window {
        build_wt_new_window_args(&exe, &cwd, user_args)
    } else {
        build_wt_join_tab_args(&exe, &cwd, user_args)
    };

    match try_spawn_wt(wt_command, &wt_args) {
        Ok(()) => {
            if new_window {
                eprintln!(
                    "[xianyu-mcp] opened a new Windows Terminal window for the server; exiting this console."
                );
            } else {
                eprintln!(
                    "[xianyu-mcp] opened a tab in an existing Windows Terminal window; exiting this console."
                );
            }
            true
        }
        Err(msg) => {
            eprintln!(
                "[xianyu-mcp] failed to launch Windows Terminal ({msg}); continuing in the current console."
            );
            false
        }
    }
}

fn try_spawn_wt(wt_command: &Path, args: &[String]) -> Result<(), String> {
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
                    return Err("timed out waiting for wt.exe to hand off".to_string());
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
fn window_class_name(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

#[cfg(windows)]
fn visible_wt_hwnds() -> Vec<u64> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        if IsWindowVisible(hwnd) != 0 && window_class_name(hwnd) == "CASCADIA_HOSTING_WINDOW_CLASS"
        {
            let vec = &mut *(lparam as *mut Vec<u64>);
            let id = hwnd as usize as u64;
            if !vec.contains(&id) {
                vec.push(id);
            }
        }
        1
    }
    let mut out: Vec<u64> = Vec::new();
    unsafe {
        EnumWindows(Some(cb), (&mut out as *mut Vec<u64>) as LPARAM);
    }
    out
}

#[cfg(windows)]
fn our_hosting_wt_info() -> HostWindowInfo {
    use std::collections::HashMap;
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
    };

    fn is_valid_wt_top(hwnd: HWND) -> bool {
        unsafe {
            !hwnd.is_null()
                && IsWindowVisible(hwnd) != 0
                && window_class_name(hwnd) == "CASCADIA_HOSTING_WINDOW_CLASS"
        }
    }

    unsafe {
        let ch = GetConsoleWindow();
        let console_class = window_class_name(ch);
        if !ch.is_null() && console_class == "PseudoConsoleWindow" {
            let mut prev_owner: Option<u64> = None;
            let mut last_owner = 0u64;
            for _ in 0..15 {
                let owner = GetWindow(ch, GW_OWNER);
                last_owner = owner as usize as u64;
                if is_valid_wt_top(owner) {
                    let id = owner as usize as u64;
                    if prev_owner == Some(id) {
                        return HostWindowInfo {
                            hwnd: Some(id),
                            console_class,
                            last_owner,
                        };
                    }
                    prev_owner = Some(id);
                } else {
                    prev_owner = None;
                }
                thread::sleep(Duration::from_millis(80));
            }

            struct Guard(HANDLE);
            impl Drop for Guard {
                fn drop(&mut self) {
                    if !self.0.is_null() {
                        unsafe { CloseHandle(self.0) };
                    }
                }
            }
            let snap = Guard(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
            if !snap.0.is_null() && snap.0 != INVALID_HANDLE_VALUE {
                let mut parents: HashMap<u32, (String, u32)> = HashMap::new();
                let mut entry: PROCESSENTRY32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                if Process32FirstW(snap.0, &mut entry) != 0 {
                    loop {
                        let len = entry
                            .szExeFile
                            .iter()
                            .position(|c| *c == 0)
                            .unwrap_or(entry.szExeFile.len());
                        parents.insert(
                            entry.th32ProcessID,
                            (
                                String::from_utf16_lossy(&entry.szExeFile[..len]),
                                entry.th32ParentProcessID,
                            ),
                        );
                        if Process32NextW(snap.0, &mut entry) == 0 {
                            break;
                        }
                    }
                }
                let mut cur = std::process::id();
                let mut wt_pid = None;
                for _ in 0..10 {
                    let Some((name, parent)) = parents.get(&cur) else {
                        break;
                    };
                    if name.eq_ignore_ascii_case("WindowsTerminal.exe") {
                        wt_pid = Some(cur);
                        break;
                    }
                    if *parent == 0 || *parent == cur {
                        break;
                    }
                    cur = *parent;
                }
                if let Some(pid) = wt_pid {
                    let mut matches: Vec<u64> = Vec::new();
                    for id in visible_wt_hwnds() {
                        let hwnd = id as usize as HWND;
                        let mut wp = 0u32;
                        GetWindowThreadProcessId(hwnd, &mut wp);
                        if wp == pid && !matches.contains(&id) {
                            matches.push(id);
                        }
                    }
                    if matches.len() == 1 {
                        return HostWindowInfo {
                            hwnd: Some(matches[0]),
                            console_class,
                            last_owner,
                        };
                    }
                }
            }
            return HostWindowInfo {
                hwnd: None,
                console_class,
                last_owner,
            };
        }
        HostWindowInfo {
            hwnd: None,
            console_class,
            last_owner: 0,
        }
    }
}

#[cfg(windows)]
fn focus_window(hwnd_u64: u64) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::keybd_event;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, SetForegroundWindow,
    };
    let h = hwnd_u64 as usize as windows_sys::Win32::Foundation::HWND;
    unsafe {
        for _ in 0..2 {
            keybd_event(0x12, 0, 0, 0);
            keybd_event(0x12, 0, 2, 0);
            BringWindowToTop(h);
            SetForegroundWindow(h);
            thread::sleep(Duration::from_millis(150));
            if GetForegroundWindow() == h {
                break;
            }
        }
    }
}

#[cfg(not(windows))]
fn visible_wt_hwnds() -> Vec<u64> {
    Vec::new()
}

#[cfg(not(windows))]
fn our_hosting_wt_info() -> HostWindowInfo {
    HostWindowInfo::default()
}

#[cfg(not(windows))]
fn focus_window(_hwnd_u64: u64) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn wt() -> Option<PathBuf> {
        Some(PathBuf::from(r"C:\WindowsApps\wt.exe"))
    }

    #[test]
    fn conhost_with_existing_wt_joins_existing_window_not_new_window() {
        let action = decide_wt_action(true, false, false, false, None, &[526942], wt());
        assert_eq!(
            action,
            WtStartupAction::JoinExistingTab {
                wt_command: PathBuf::from(r"C:\WindowsApps\wt.exe"),
                target_hwnd: 526942,
            }
        );
    }

    #[test]
    fn system_created_new_wt_window_escapes_into_other_preexisting_window() {
        let action = decide_wt_action(
            true,
            false,
            false,
            true,
            Some(999999),
            &[999999, 526942],
            wt(),
        );
        assert_eq!(
            action,
            WtStartupAction::JoinExistingTab {
                wt_command: PathBuf::from(r"C:\WindowsApps\wt.exe"),
                target_hwnd: 526942,
            }
        );
    }

    #[test]
    fn in_wt_but_host_unknown_never_guesses_from_zorder() {
        let action = decide_wt_action(true, false, false, true, None, &[999999, 526942], wt());
        assert_eq!(action, WtStartupAction::RunHere);
    }

    #[test]
    fn already_in_existing_wt_tab_with_no_other_windows_runs_here() {
        let action = decide_wt_action(true, false, false, true, Some(526942), &[526942], wt());
        assert_eq!(action, WtStartupAction::RunHere);
    }

    #[test]
    fn no_preexisting_window_and_not_in_wt_creates_new_wt_window() {
        let action = decide_wt_action(true, false, false, false, None, &[], wt());
        assert_eq!(
            action,
            WtStartupAction::CreateNewWtWindow {
                wt_command: PathBuf::from(r"C:\WindowsApps\wt.exe")
            }
        );
    }

    #[test]
    fn system_created_new_wt_window_with_no_other_windows_runs_here_without_duplicating() {
        let action = decide_wt_action(true, false, false, true, Some(999999), &[999999], wt());
        assert_eq!(action, WtStartupAction::RunHere);
    }

    #[test]
    fn child_marker_env_optout_and_non_server_args_never_rehost() {
        assert_eq!(
            decide_wt_action(true, true, false, false, None, &[1], wt()),
            WtStartupAction::RunHere
        );
        assert_eq!(
            decide_wt_action(true, false, true, false, None, &[1], wt()),
            WtStartupAction::RunHere
        );
        assert_eq!(
            decide_wt_action(false, false, false, false, None, &[1], wt()),
            WtStartupAction::RunHere
        );
        assert_eq!(
            decide_wt_action(true, false, false, false, None, &[1], None),
            WtStartupAction::RunHere
        );
    }

    #[test]
    fn non_server_and_meta_invocations_never_rehost() {
        for args in [
            vec!["stdio"],
            vec!["token", "list"],
            vec!["unknown"],
            vec!["--help"],
            vec!["-h"],
            vec!["--version"],
            vec!["-V"],
            vec!["serve", "--help"],
        ] {
            let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            assert!(!is_host_serve_args(&owned), "must reject {args:?}");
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
        }
    }

    #[test]
    fn join_and_new_window_args_have_correct_window_flags_and_marker_once() {
        let join = build_wt_join_tab_args(
            Path::new(r"C:\My Tools\xianyu-mcp.exe"),
            Path::new(r"C:\Work Dir"),
            &["--rotate-token".to_string(), WT_CHILD_FLAG.to_string()],
        );
        assert_eq!(&join[0..3], ["-w", "last", "new-tab"]);
        assert_eq!(join[8], r"C:\My Tools\xianyu-mcp.exe");
        assert!(join.contains(&"--rotate-token".to_string()));
        assert_eq!(join.iter().filter(|a| *a == WT_CHILD_FLAG).count(), 1);
        assert_eq!(join.last(), Some(&WT_CHILD_FLAG.to_string()));

        let new_w =
            build_wt_new_window_args(Path::new(r"C:\xianyu-mcp.exe"), Path::new(r"C:\work"), &[]);
        assert_eq!(&new_w[0..3], ["-w", "new", "new-tab"]);
        assert_eq!(new_w.last(), Some(&WT_CHILD_FLAG.to_string()));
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
}
