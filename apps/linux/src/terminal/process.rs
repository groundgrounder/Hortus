// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 终端环境构造、`hortus` CLI 路径发现与子进程组安全清理。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
        CString::new(path.as_os_str().as_bytes())
            .is_ok_and(|cstr| unsafe { libc::access(cstr.as_ptr(), libc::X_OK) == 0 })
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// 发现可用 `hortus` CLI 目录：先查同级可执行文件目录，再查 `HORTUS_CLI_DIR`。
pub fn discover_hortus_cli_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("hortus");
        if is_executable_file(&sibling) {
            return Some(dir.to_path_buf());
        }
    }
    if let Some(dir) = std::env::var_os("HORTUS_CLI_DIR").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(dir);
        if is_executable_file(&path.join("hortus")) {
            return Some(path);
        }
    }
    None
}

/// 校验并解析用户默认 Shell：必须为绝对路径且指向可执行普通文件，否则回退 `/bin/sh`。
pub fn resolve_shell_program(shell_env: Option<&str>) -> String {
    shell_env
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| {
            let path = Path::new(s);
            path.is_absolute() && is_executable_file(path)
        })
        .map(str::to_string)
        .unwrap_or_else(|| "/bin/sh".to_string())
}

/// 解析用户默认 Shell（读取 `$SHELL`，兜底 `/bin/sh`）。
pub fn user_shell_program() -> String {
    let env_shell = std::env::var("SHELL").ok();
    resolve_shell_program(env_shell.as_deref())
}

/// 带超时的子进程标准输出读取：Unix 下为子进程建立独立进程组，超时或出错时向整组发 `SIGKILL`
/// 并回收直接子进程，避免 Shell 衍生子命令继续持有 stdout 写端导致阻塞。
pub fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let reader = child.stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        })
    });
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                return status.success().then_some(bytes);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    kill_child_process_group_and_wait(&mut child);
                    if let Some(handle) = reader {
                        let _ = handle.join();
                    }
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(_) => {
                kill_child_process_group_and_wait(&mut child);
                if let Some(handle) = reader {
                    let _ = handle.join();
                }
                return None;
            }
        }
    }
}

fn kill_child_process_group_and_wait(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        if let Ok(pgid) = i32::try_from(child.id()) {
            unsafe {
                let self_pgid = libc::getpgid(0);
                if should_signal_pgid(pgid, self_pgid) {
                    let _ = libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub const PROXY_ENV_KEYS: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

const LOGIN_ENV_BEGIN_SENTINEL: &str = "__HORTUS_ENV_BEGIN__";
const LOGIN_ENV_END_SENTINEL: &str = "__HORTUS_ENV_END__";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginShellEnvironment {
    pub path: Option<String>,
    pub proxy_env: BTreeMap<String, String>,
}

#[cfg(test)]
pub(crate) fn login_path_command_args(shell_name: &str) -> Option<&'static [&'static str]> {
    match shell_name {
        "fish" => Some(&["-lc", "string join : -- $PATH"]),
        "sh" | "bash" | "zsh" => Some(&["-lc", "printf '%s' \"$PATH\""]),
        _ => None,
    }
}

pub(crate) fn login_env_command_args(shell_name: &str) -> Option<&'static [&'static str]> {
    match shell_name {
        "fish" => Some(&[
            "-lc",
            "printf '\\n__HORTUS_ENV_BEGIN__\\nPATH=%s\\n' (string join : -- $PATH); for k in HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy; if set -q $k; printf '%s=%s\\n' $k (string join ',' -- $$k); end; end; printf '__HORTUS_ENV_END__\\n'",
        ]),
        "sh" | "bash" | "zsh" => Some(&[
            "-lc",
            "printf '\\n__HORTUS_ENV_BEGIN__\\nPATH=%s\\nHTTP_PROXY=%s\\nHTTPS_PROXY=%s\\nALL_PROXY=%s\\nNO_PROXY=%s\\nhttp_proxy=%s\\nhttps_proxy=%s\\nall_proxy=%s\\nno_proxy=%s\\n__HORTUS_ENV_END__\\n' \"${PATH-}\" \"${HTTP_PROXY-}\" \"${HTTPS_PROXY-}\" \"${ALL_PROXY-}\" \"${NO_PROXY-}\" \"${http_proxy-}\" \"${https_proxy-}\" \"${all_proxy-}\" \"${no_proxy-}\"",
        ]),
        _ => None,
    }
}

pub(crate) fn parse_login_shell_env_output(raw: &str) -> LoginShellEnvironment {
    let mut env = LoginShellEnvironment::default();
    let lines: Vec<&str> = raw.lines().collect();
    let Some(begin_idx) = lines
        .iter()
        .rposition(|line| line.trim() == LOGIN_ENV_BEGIN_SENTINEL)
    else {
        return env;
    };
    let Some(end_rel) = lines[begin_idx + 1..]
        .iter()
        .position(|line| line.trim() == LOGIN_ENV_END_SENTINEL)
    else {
        return env;
    };
    for line in &lines[begin_idx + 1..begin_idx + 1 + end_rel] {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if val.is_empty() || val.contains(['\0', '\r', '\n']) {
            continue;
        }
        if key == "PATH" {
            env.path = Some(val.to_string());
        } else if PROXY_ENV_KEYS.contains(&key) {
            env.proxy_env.insert(key.to_string(), val.to_string());
        }
    }
    env
}

/// 单次登录 Shell 探测同时提取 `PATH` 与代理环境变量（零额外子进程开销，1.5s 超时保护）。
pub fn resolve_login_shell_env() -> LoginShellEnvironment {
    let shell = user_shell_program();
    resolve_login_shell_env_for(&shell)
}

pub(crate) fn resolve_login_shell_env_for(shell: &str) -> LoginShellEnvironment {
    let name = Path::new(shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sh");
    let Some(args) = login_env_command_args(name) else {
        return LoginShellEnvironment::default();
    };
    let mut cmd = Command::new(shell);
    cmd.args(args);
    let Some(bytes) = run_command_with_timeout(&mut cmd, std::time::Duration::from_millis(1500))
    else {
        return LoginShellEnvironment::default();
    };
    let Ok(raw) = String::from_utf8(bytes) else {
        return LoginShellEnvironment::default();
    };
    parse_login_shell_env_output(&raw)
}

/// 探测登录 shell PATH（供桌面菜单启动等缺失终端 PATH 的场景使用；非关键路径，1.5s 超时保护）。
#[allow(dead_code)]
pub fn resolve_login_path() -> Option<String> {
    resolve_login_shell_env().path
}

fn has_utf8_locale(val: Option<&String>) -> bool {
    val.is_some_and(|v| {
        let upper = v.to_ascii_uppercase();
        upper.contains("UTF-8") || upper.contains("UTF8")
    })
}

/// 构造纯粹交互终端子进程环境变量列表（`KEY=VALUE`）：
/// 保证 UTF-8、`TERM=xterm-256color`，剥离父进程遗留的 `HORTUS_AGENT_*` 变量，并将 `hortus` CLI 目录追加至 `PATH` 尾部。
pub fn build_terminal_env(vault_root: Option<&str>, effective_path: Option<&str>) -> Vec<String> {
    build_terminal_env_from_vars(std::env::vars_os(), vault_root, effective_path)
}

pub fn build_terminal_env_from_vars(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    vault_root: Option<&str>,
    effective_path: Option<&str>,
) -> Vec<String> {
    let mut env_map: BTreeMap<String, String> = vars
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.into_string().ok()?;
            let val = v.to_string_lossy().into_owned();
            Some((key, val))
        })
        .collect();

    // 剥离父进程遗留的隔离变量，防止污染纯粹交互 Shell 会话
    env_map.remove("HORTUS_AGENT_SESSION");
    env_map.remove("HORTUS_AGENT_GUIDE_FILE");

    env_map.insert("TERM".into(), "xterm-256color".into());
    if !has_utf8_locale(env_map.get("LC_ALL")) && !has_utf8_locale(env_map.get("LANG")) {
        env_map.insert("LANG".into(), "C.UTF-8".into());
    }

    let mut path_parts: Vec<String> = effective_path
        .map(str::to_string)
        .or_else(|| env_map.get("PATH").cloned())
        .unwrap_or_else(|| "/usr/bin:/bin".into())
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    if let Some(cli_dir) = discover_hortus_cli_dir() {
        let cli_str = cli_dir.to_string_lossy().into_owned();
        if !path_parts.iter().any(|p| p == &cli_str) {
            path_parts.push(cli_str);
        }
    }
    env_map.insert("PATH".into(), path_parts.join(":"));

    if let Some(root) = vault_root.filter(|r| !r.is_empty()) {
        env_map.insert("HORTUS_VAULT".into(), root.to_string());
    }

    env_map
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn parse_proc_stat_alive(stat: &str) -> bool {
    let Some(close_paren) = stat.rfind(')') else {
        return false;
    };
    let Some(state) = stat[close_paren + 1..]
        .bytes()
        .find(|b| !b.is_ascii_whitespace())
    else {
        return false;
    };
    !matches!(state, b'Z' | b'X' | b'x')
}

/// 从 `/proc/{pid}/stat` 解析 `(pgrp, tpgid)`（字段 5 与字段 8）。
/// 通过定位最后一个 `)` 兼容含空格与括号的进程名，并排除僵尸/已死亡状态（`Z`/`X`/`x`）。
pub(crate) fn parse_proc_stat_pgrp_and_tpgid(stat: &str) -> Option<(i32, i32)> {
    let close_paren = stat.rfind(')')?;
    let mut fields = stat[close_paren + 1..].split_ascii_whitespace();
    let state = fields.next()?;
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    let _ppid = fields.next()?;
    let pgrp = fields.next()?.parse::<i32>().ok()?;
    let _session = fields.next()?;
    let _tty_nr = fields.next()?;
    let tpgid = fields.next()?.parse::<i32>().ok()?;
    Some((pgrp, tpgid))
}

/// 纯 Linux O(1) 检测指定终端 Shell 是否存在活跃前台任务：
/// 仅当 `tpgid > 0 && tpgid != pgrp` 且前台进程组仍存活时返回 `true`；
/// 停在提示符的空闲 Shell（即便存在后台守护进程）返回 `false`。
pub fn pid_has_foreground_task(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some((pgrp, tpgid)) = parse_proc_stat_pgrp_and_tpgid(&stat) else {
            return false;
        };
        if tpgid <= 0 || tpgid == pgrp {
            return false;
        }
        let rc = unsafe { libc::kill(-tpgid, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub(crate) fn should_signal_pgid(pgid: i32, self_pgid: i32) -> bool {
    pgid > 0 && pgid != self_pgid
}

/// 检查子进程是否仍在存活（排除僵尸进程，且不调用 waitpid 避免与 VTE4 回收器竞态）。
pub fn is_pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => parse_proc_stat_alive(&stat),
            Err(_) => false,
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    unsafe {
        libc::kill(pid, 0) == 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(unix)]
fn send_signal_to_target(pid: i32, sig: libc::c_int) {
    unsafe {
        let self_pid = libc::getpid();
        if pid <= 0 || pid == self_pid {
            return;
        }
        let self_pgid = libc::getpgid(0);
        let pgid = libc::getpgid(pid);
        if should_signal_pgid(pgid, self_pgid) {
            let _ = libc::kill(-pgid, sig);
        }
        if should_signal_pgid(pid, self_pgid) && pid != pgid {
            let _ = libc::kill(-pid, sig);
        }
        let _ = libc::kill(pid, sig);
    }
}

/// 向子进程组发 SIGHUP + SIGTERM（若 `sigkill` 为真则发 SIGKILL），严格避免误伤当前进程组。
pub fn signal_process_group(pid: i32, sigkill: bool) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    {
        if sigkill {
            send_signal_to_target(pid, libc::SIGKILL);
        } else {
            send_signal_to_target(pid, libc::SIGHUP);
            send_signal_to_target(pid, libc::SIGTERM);
        }
    }
}

fn wait_and_force_kill_pids(active: &[i32]) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(180);
    while std::time::Instant::now() < deadline {
        if active.iter().all(|&pid| !is_pid_alive(pid)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    for &pid in active {
        if is_pid_alive(pid) {
            signal_process_group(pid, true);
        }
    }
    let kill_deadline = std::time::Instant::now() + std::time::Duration::from_millis(120);
    while std::time::Instant::now() < kill_deadline {
        if active.iter().all(|&pid| !is_pid_alive(pid)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// 非阻塞终止一组终端子进程：主线程先立即发送 SIGHUP+SIGTERM，等待与 SIGKILL 兜底移交后台线程。
pub fn terminate_pids_async(pids: Vec<i32>) {
    let active: Vec<i32> = pids.into_iter().filter(|&p| is_pid_alive(p)).collect();
    if active.is_empty() {
        return;
    }
    for &pid in &active {
        signal_process_group(pid, false);
    }
    let _ = std::thread::Builder::new()
        .name("hortus-term-reap".into())
        .spawn(move || wait_and_force_kill_pids(&active));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn build_terminal_env_tolerates_non_utf8_os_strings() {
        use std::os::unix::ffi::OsStringExt;

        let vars = vec![
            (
                OsString::from_vec(vec![0xff, b'B', b'A', b'D']),
                OsString::from("ignored"),
            ),
            (
                OsString::from("BAD_VAL"),
                OsString::from_vec(vec![b'a', b'/', 0xfe, b'b']),
            ),
            (OsString::from("OK_VAR"), OsString::from("value")),
        ];
        let env = build_terminal_env_from_vars(vars, Some("/tmp/vault"), Some("/usr/bin:/bin"));
        assert!(env.iter().any(|item| item == "OK_VAR=value"));
        assert!(env.iter().any(|item| item.starts_with("BAD_VAL=a/")));
        assert!(env.iter().any(|item| item == "HORTUS_VAULT=/tmp/vault"));
        assert!(!env.iter().any(|item| item.contains("ignored")));
    }

    #[test]
    fn build_terminal_env_strips_inherited_agent_vars() {
        let inherited = vec![
            (
                OsString::from("HORTUS_AGENT_GUIDE_FILE"),
                OsString::from("/tmp/stale-guide.md"),
            ),
            (
                OsString::from("HORTUS_AGENT_SESSION"),
                OsString::from("stale-session"),
            ),
            (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
        ];

        // 普通 Shell 必须剥离父进程遗留的 HORTUS_AGENT_GUIDE_FILE 与 HORTUS_AGENT_SESSION
        let plain = build_terminal_env_from_vars(inherited, Some("/tmp/vault"), None);
        assert!(
            !plain
                .iter()
                .any(|item| item.starts_with("HORTUS_AGENT_GUIDE_FILE="))
        );
        assert!(
            !plain
                .iter()
                .any(|item| item.starts_with("HORTUS_AGENT_SESSION="))
        );
    }

    #[cfg(unix)]
    #[test]
    fn command_timeout_kills_stalled_process_without_blocking() {
        if !Path::new("/bin/sh").exists() {
            return;
        }
        let mut ok_cmd = Command::new("/bin/sh");
        ok_cmd.args(["-c", "printf 'ok'"]);
        let out = run_command_with_timeout(&mut ok_cmd, std::time::Duration::from_millis(800));
        assert_eq!(out.as_deref(), Some(b"ok".as_slice()));

        let started = std::time::Instant::now();
        let mut slow_cmd = Command::new("/bin/sh");
        slow_cmd.args(["-c", "sleep 5"]);
        let slow_out =
            run_command_with_timeout(&mut slow_cmd, std::time::Duration::from_millis(120));
        assert!(slow_out.is_none());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(1000),
            "sh -c 'sleep 5' should be reaped within 1s, took {:?}",
            started.elapsed()
        );

        let pid_file = tempfile::NamedTempFile::new().expect("pidfile");
        let bg_started = std::time::Instant::now();
        let mut bg_cmd = Command::new("/bin/sh");
        bg_cmd.env("HORTUS_TEST_PID_FILE", pid_file.path());
        bg_cmd.args(["-c", "sleep 5 & echo $! > \"$HORTUS_TEST_PID_FILE\"; wait"]);
        let bg_out = run_command_with_timeout(&mut bg_cmd, std::time::Duration::from_millis(120));
        assert!(bg_out.is_none());
        assert!(
            bg_started.elapsed() < std::time::Duration::from_millis(1000),
            "sh -c 'sleep 5 & wait' should be reaped within 1s, took {:?}",
            bg_started.elapsed()
        );
        let sleep_pid: i32 = std::fs::read_to_string(pid_file.path())
            .expect("read sleep pid file")
            .trim()
            .parse()
            .expect("parse sleep pid");
        assert!(sleep_pid > 0);
        let reap_deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
        while is_pid_alive(sleep_pid) && std::time::Instant::now() < reap_deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            !is_pid_alive(sleep_pid),
            "descendant sleep process {sleep_pid} should be killed on timeout"
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_shell_program_validates_absolute_executable_file() {
        use std::os::unix::fs::PermissionsExt;

        assert_eq!(resolve_shell_program(None), "/bin/sh");
        assert_eq!(resolve_shell_program(Some("")), "/bin/sh");
        assert_eq!(resolve_shell_program(Some("   ")), "/bin/sh");
        assert_eq!(resolve_shell_program(Some("sh")), "/bin/sh");
        assert_eq!(resolve_shell_program(Some("./custom-sh")), "/bin/sh");
        assert_eq!(
            resolve_shell_program(Some("/nonexistent/hortus-shell-bin")),
            "/bin/sh"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        // 目录路径不得作为 shell
        assert_eq!(resolve_shell_program(dir.path().to_str()), "/bin/sh");

        // 不可执行普通文件不得作为 shell
        let non_exec = dir.path().join("plain-file");
        std::fs::write(&non_exec, "#!/bin/sh\n").expect("write non_exec");
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644))
            .expect("chmod 644");
        assert_eq!(resolve_shell_program(non_exec.to_str()), "/bin/sh");

        // 有效绝对可执行路径应保留
        let exec_bin = dir.path().join("ok-sh");
        std::fs::write(&exec_bin, "#!/bin/sh\n").expect("write exec_bin");
        std::fs::set_permissions(&exec_bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        assert_eq!(
            resolve_shell_program(exec_bin.to_str()),
            exec_bin.to_string_lossy()
        );
        if Path::new("/bin/sh").exists() {
            assert_eq!(resolve_shell_program(Some(" /bin/sh ")), "/bin/sh");
        }
    }

    #[test]
    fn l17b_f30_fish_path_args_pgid_guard_proc_stat_and_nonblocking_reap() {
        // 1. fish 登录 PATH 必须使用 `string join : -- $PATH` 而非空格分隔的 "$PATH"
        assert_eq!(
            login_path_command_args("fish"),
            Some(&["-lc", "string join : -- $PATH"][..])
        );
        assert_eq!(
            login_path_command_args("bash"),
            Some(&["-lc", "printf '%s' \"$PATH\""][..])
        );
        assert_eq!(login_path_command_args("nushell"), None);

        // 2. 进程组守卫：绝不向自身进程组发信号
        #[cfg(unix)]
        {
            let self_pgid = unsafe { libc::getpgid(0) };
            assert!(!should_signal_pgid(self_pgid, self_pgid));
            assert!(!should_signal_pgid(0, self_pgid));
            assert!(!should_signal_pgid(-1, self_pgid));
            assert!(should_signal_pgid(self_pgid + 1, self_pgid));
        }

        // 3. Linux /proc/{pid}/stat 存活解析（含带括号的进程名与僵尸 Z 状态）
        #[cfg(target_os = "linux")]
        {
            assert!(parse_proc_stat_alive("1234 (bash) S 1 1234 1234 0"));
            assert!(parse_proc_stat_alive("1234 (my (app)) R 1 1234 1234 0"));
            assert!(!parse_proc_stat_alive("1234 (bash) Z 1 1234 1234 0"));
            assert!(!parse_proc_stat_alive("1234 (bash) X 1 1234 1234 0"));
            assert!(!parse_proc_stat_alive("malformed"));
        }

        // 4. 非阻塞回收：忽略 SIGTERM 的子进程调用 terminate_pids_async 主线程立即返回，且后台完成终止
        #[cfg(unix)]
        if Path::new("/bin/sh").exists() {
            use std::os::unix::process::CommandExt;
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "trap '' TERM; sleep 10"]);
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            let mut child = cmd.spawn().expect("spawn test child");
            let pid = child.id() as i32;
            assert!(is_pid_alive(pid));

            let t0 = std::time::Instant::now();
            terminate_pids_async(vec![pid]);
            let elapsed = t0.elapsed();
            assert!(
                elapsed < std::time::Duration::from_millis(80),
                "terminate_pids_async 不得阻塞主线程，实测 {:?}",
                elapsed
            );

            // 等待后台线程完成 SIGHUP / SIGKILL 清理，再回收直接子进程避免测试留僵尸
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1000);
            let mut exited = false;
            while std::time::Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    exited = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            if !exited {
                let _ = child.kill();
            }
            let _ = child.wait();
            assert!(exited, "后台回收线程应在超时内终止子进程");
            assert!(!is_pid_alive(pid));
        }
        eprintln!(
            "PASS [non-skipped]: l17b_f30_fish_path_args_pgid_guard_proc_stat_and_nonblocking_reap"
        );
    }

    #[test]
    fn proc_stat_pgrp_and_tpgid_handles_parens_spaces_zombies_and_foreground() {
        // 空闲 shell：pgrp == tpgid
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid("1234 (bash) S 100 1234 1234 34816 1234 4194304"),
            Some((1234, 1234))
        );
        // 前台运行子任务且进程名包含空格和嵌套括号
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid(
                "2000 (my (custom) sh 2) S 100 2000 2000 34816 2099 4194304"
            ),
            Some((2000, 2099))
        );
        // 僵尸 / 死亡状态必须拒绝
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid("1234 (bash) Z 100 1234 1234 34816 2099"),
            None
        );
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid("1234 (bash) X 100 1234 1234 34816 2099"),
            None
        );
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid("1234 (bash) x 100 1234 1234 34816 2099"),
            None
        );
        // 无控制终端（tpgid = -1）与残缺内容
        assert_eq!(
            parse_proc_stat_pgrp_and_tpgid("1234 (bash) S 100 1234 1234 0 -1"),
            Some((1234, -1))
        );
        assert_eq!(parse_proc_stat_pgrp_and_tpgid("1234 (bash) S 100"), None);
        assert_eq!(parse_proc_stat_pgrp_and_tpgid("malformed"), None);
        assert!(!pid_has_foreground_task(0));
        assert!(!pid_has_foreground_task(-42));
    }

    #[test]
    fn login_shell_env_parser_extracts_path_and_proxy_keys_ignoring_noise() {
        let raw = concat!(
            "Welcome banner with PATH=/bad\n",
            "__HORTUS_ENV_BEGIN__\n",
            "PATH=/usr/local/bin:/usr/bin\n",
            "HTTP_PROXY=http://127.0.0.1:7890\n",
            "HTTPS_PROXY=\n",
            "ALL_PROXY=socks5://127.0.0.1:7891\n",
            "NO_PROXY=localhost,127.0.0.1,.internal\n",
            "http_proxy=http://127.0.0.1:7890\n",
            "UNRELATED_SECRET=must-be-ignored\n",
            "__HORTUS_ENV_END__\n",
            "trailing noise\n",
        );
        let parsed = parse_login_shell_env_output(raw);
        assert_eq!(parsed.path.as_deref(), Some("/usr/local/bin:/usr/bin"));
        assert_eq!(
            parsed.proxy_env.get("HTTP_PROXY").map(String::as_str),
            Some("http://127.0.0.1:7890")
        );
        assert!(!parsed.proxy_env.contains_key("HTTPS_PROXY"));
        assert_eq!(
            parsed.proxy_env.get("ALL_PROXY").map(String::as_str),
            Some("socks5://127.0.0.1:7891")
        );
        assert_eq!(
            parsed.proxy_env.get("NO_PROXY").map(String::as_str),
            Some("localhost,127.0.0.1,.internal")
        );
        assert_eq!(
            parsed.proxy_env.get("http_proxy").map(String::as_str),
            Some("http://127.0.0.1:7890")
        );
        assert!(!parsed.proxy_env.contains_key("UNRELATED_SECRET"));
        assert!(login_env_command_args("sh").is_some());
        assert!(login_env_command_args("bash").is_some());
        assert!(login_env_command_args("zsh").is_some());
        assert!(login_env_command_args("fish").is_some());
        assert!(login_env_command_args("nushell").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn login_shell_env_single_probe_reads_injected_proxy_vars() {
        if !Path::new("/bin/sh").exists() {
            return;
        }
        let args = login_env_command_args("sh").expect("sh args");
        let mut cmd = Command::new("/bin/sh");
        cmd.args(args);
        cmd.env("HTTP_PROXY", "http://127.0.0.1:8118");
        cmd.env("https_proxy", "http://127.0.0.1:8119");
        cmd.env("NO_PROXY", "localhost,10.0.0.0/8");
        let out =
            run_command_with_timeout(&mut cmd, std::time::Duration::from_millis(1500)).expect("ok");
        let parsed = parse_login_shell_env_output(&String::from_utf8(out).expect("utf8"));
        assert!(parsed.path.is_some());
        assert_eq!(
            parsed.proxy_env.get("HTTP_PROXY").map(String::as_str),
            Some("http://127.0.0.1:8118")
        );
        assert_eq!(
            parsed.proxy_env.get("https_proxy").map(String::as_str),
            Some("http://127.0.0.1:8119")
        );
        assert_eq!(
            parsed.proxy_env.get("NO_PROXY").map(String::as_str),
            Some("localhost,10.0.0.0/8")
        );
    }
}
