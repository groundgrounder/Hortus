#![cfg(unix)]

use hortus_agent::*;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

struct TestDirectory(PathBuf);
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unix_process_group_reclaims_root_wrapper_and_grandchild_after_escalation() {
    let suffix = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = TestDirectory(std::env::temp_dir().join(format!(
        "hortus-agent-process-{}-{suffix}",
        std::process::id()
    )));
    fs::create_dir(&dir.0).unwrap();
    let script = r#"
trap '' TERM
/bin/sh -c 'trap "" TERM; sleep 120 & echo "$!" > child.pid; wait' &
printf '%s %s\n' "$$" "$!" > roots.pid
while [ ! -s child.pid ]; do :; done
IFS= read -r initialize
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
IFS= read -r open
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"process-test"}}'
while IFS= read -r line; do :; done
wait
"#;
    let runtime = AgentRuntime::new().with_timeouts(Timeouts {
        exit_grace: Duration::from_millis(50),
        term_grace: Duration::from_secs(1),
        ..Timeouts::default()
    });
    let session = runtime
        .start(SessionConfig {
            adapter: Adapter::Acp,
            command: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: dir.0.clone(),
            env: Default::default(),
            proxy: ProxyPolicy::ForceDirect,
            home_mode: HomeMode::Native,
            permission_mode: PermissionMode::Interactive,
            mcp: vec![],
        })
        .unwrap();
    assert!(matches!(
        session.events().recv().unwrap(),
        AgentEvent::Ready { .. }
    ));
    let ids: Vec<libc::pid_t> = ["roots.pid", "child.pid"]
        .into_iter()
        .flat_map(|path| {
            fs::read_to_string(dir.0.join(path))
                .unwrap()
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        })
        .collect();
    assert_eq!(ids.len(), 3);
    for pid in &ids {
        assert_eq!(unsafe { libc::getpgid(*pid) }, ids[0]);
    }
    session.close().unwrap();
    let AgentEvent::Exited(outcome) = session.events().recv().unwrap() else {
        panic!("expected exit");
    };
    assert!(outcome.requested && outcome.group_reaped);
    assert_eq!(outcome.signal, Some(libc::SIGKILL));
    for pid in ids {
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
}

#[test]
fn short_lived_process_tail_is_drained_before_eof() {
    let config = shell_config(r#"IFS= read -r line; printf '%016384d\nlast-frame\n' 1"#);
    for _ in 0..48 {
        let mut transport = ProcessTransport::spawn(&config).unwrap();
        transport.send(b"{}\n".to_vec()).unwrap();
        let mut output = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            assert!(std::time::Instant::now() < deadline);
            match transport.receive(Duration::from_millis(1)).unwrap() {
                Some(TransportEvent::Bytes(bytes)) => output.extend(bytes),
                Some(TransportEvent::Eof) => break,
                None => {}
            }
        }
        assert_eq!(output.len(), 16_396);
        assert!(output.ends_with(b"1\nlast-frame\n"));
        assert!(
            transport
                .shutdown(&Timeouts::default())
                .unwrap()
                .group_reaped
        );
    }
}

fn shell_config(script: &str) -> SessionConfig {
    SessionConfig {
        adapter: Adapter::Acp,
        command: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: std::env::temp_dir(),
        env: Default::default(),
        proxy: ProxyPolicy::ForceDirect,
        home_mode: HomeMode::Native,
        permission_mode: PermissionMode::Interactive,
        mcp: vec![],
    }
}

#[test]
fn probe_sends_only_initialize_and_reads_server_metadata() {
    let config = shell_config(
        r#"IFS= read -r line
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"Test ACP","version":"1.2"},"agentCapabilities":{"sessionCapabilities":{"resume":true}}}}'
while IFS= read -r line; do :; done"#,
    );
    let outcome = AgentRuntime::new().probe(config).unwrap();
    assert_eq!(outcome.server.name.as_deref(), Some("Test ACP"));
    assert_eq!(outcome.server.version.as_deref(), Some("1.2"));
    assert!(outcome.capabilities.resume_session);
}

#[test]
fn codex_probe_accepts_empty_initialize_capabilities() {
    let mut config = shell_config(
        r#"IFS= read -r line
printf '%s\n' '{"id":1,"result":{"userAgent":"test-app-server/1.2"}}'
while IFS= read -r line; do :; done"#,
    );
    config.adapter = Adapter::Codex;
    let outcome = AgentRuntime::new().probe(config).unwrap();
    assert_eq!(outcome.server.name.as_deref(), Some("test-app-server"));
    assert_eq!(outcome.server.version.as_deref(), Some("1.2"));
    assert!(outcome.capabilities.resume_session && outcome.capabilities.mcp_stdio);
    assert!(outcome.capabilities.interactive_approval && outcome.capabilities.read_only);
}

#[test]
fn cancellable_start_and_resume_reap_a_real_process_group_within_budget() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;
    for resume in [false, true] {
        let dir = TestDirectory(
            std::env::temp_dir().join(format!("hortus-agent-open-{}-{resume}", std::process::id())),
        );
        fs::create_dir(&dir.0).unwrap();
        let mut config = shell_config(if resume {
            r#"IFS= read -r initialize
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}'
IFS= read -r load
printf '%s\n' "$$" > ready
trap '' TERM
while :; do :; done"#
        } else {
            r#"IFS= read -r initialize
printf '%s\n' "$$" > ready
trap '' TERM
while :; do :; done"#
        });
        config.cwd = dir.0.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            let runtime = AgentRuntime::new();
            if resume {
                runtime.resume_cancellable(config, EngineSessionId("prior".into()), worker_cancel)
            } else {
                runtime.start_cancellable(config, worker_cancel)
            }
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let pid = loop {
            if let Ok(data) = fs::read_to_string(dir.0.join("ready"))
                && let Ok(pid) = data.trim().parse::<libc::pid_t>()
            {
                break pid;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        };
        let requested = Instant::now();
        cancel.store(true, Ordering::Release);
        assert_eq!(
            worker.join().unwrap().err().unwrap(),
            RuntimeError::new(ErrorCode::TransportClosed, "cancelled")
        );
        assert!(
            requested.elapsed() <= Duration::from_millis(200),
            "{:?}",
            requested.elapsed()
        );
        assert_eq!(unsafe { libc::kill(-pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
}

#[test]
fn probe_cancellation_and_timeout_reap_the_process_group() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    for cancel_probe in [true, false] {
        let dir = TestDirectory(std::env::temp_dir().join(format!(
            "hortus-probe-group-{}-{cancel_probe}",
            std::process::id()
        )));
        fs::create_dir(&dir.0).unwrap();
        let mut config = shell_config(
            r#"trap '' TERM
IFS= read -r initialize
/bin/sleep 120 &
printf '%s %s\n' "$$" "$!" > ready
wait"#,
        );
        config.cwd = dir.0.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            AgentRuntime::new()
                .with_timeouts(Timeouts {
                    handshake: Duration::from_millis(500),
                    exit_grace: Duration::from_millis(20),
                    term_grace: Duration::from_millis(60),
                    ..Timeouts::default()
                })
                .probe_cancellable(config, worker_cancel)
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let (pid, descendant) = loop {
            if let Ok(data) = fs::read_to_string(dir.0.join("ready"))
                && let Some((pid, descendant)) = data.trim().split_once(' ')
            {
                break (
                    pid.parse::<libc::pid_t>().unwrap(),
                    descendant.parse::<libc::pid_t>().unwrap(),
                );
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        };
        let requested = Instant::now();
        if cancel_probe {
            cancel.store(true, Ordering::Release);
        }
        let error = worker.join().unwrap().unwrap_err();
        if cancel_probe {
            assert_eq!(
                error,
                RuntimeError::new(ErrorCode::TransportClosed, "cancelled")
            );
            assert!(requested.elapsed() < Duration::from_millis(250));
        } else {
            assert_eq!(error, RuntimeError::new(ErrorCode::Timeout, "initialize"));
        }
        for target in [-pid, pid, descendant] {
            assert_eq!(unsafe { libc::kill(target, 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
    }
}
