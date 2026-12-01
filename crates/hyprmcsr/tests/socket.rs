use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use hyprmcsr_core::config::{self, Profile};
use hyprmcsr_core::paths::{Env, Paths};
use hyprmcsr_core::protocol::{
    DaemonStatus, Profiles, Request, SessionStartReport, SessionStatusReport, StateGetReport,
    Status, VersionInfo,
};
use hyprmcsr_core::state::StateStore;

fn fixture() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = root.join("cfg");
    let home = root.join("home");
    let run = root.join("run");
    let cache = root.join("cache");
    let data = root.join("data");
    for path in [&cfg, &home, &run, &cache, &data] {
        std::fs::create_dir_all(path).unwrap();
    }
    let env = Env {
        config_home: Some(cfg),
        home: Some(home),
        runtime_dir: Some(run),
        cache_home: Some(cache),
        data_home: Some(data),
        uid: 1000,
        profile: Some("test".into()),
    };
    let paths = Paths::discover(Some("test"), env).unwrap();
    config::save_profile(&paths, &Profile::template()).unwrap();
    (dir, paths)
}

#[test]
fn daemon_serves_rpc_and_stops_cleanly() {
    let (dir, paths) = fixture();
    let socket = paths.socket_path();
    let paths_for_thread = paths.clone();
    let handle =
        std::thread::spawn(move || hyprmcsr::server::spawn_blocking_server(paths_for_thread));

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !hyprmcsr_core::client::is_running(&socket) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        hyprmcsr_core::client::is_running(&socket),
        "daemon socket did not come up"
    );

    let version = hyprmcsr_core::client::request::<VersionInfo>(
        &socket,
        &Request::Version {},
        Duration::from_secs(5),
    )
    .expect("version rpc");
    assert!(!version.version.is_empty());

    let status = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status rpc");
    assert_eq!(status.profile, "test");
    assert_eq!(status.session.status, "stopped");

    let profiles = hyprmcsr_core::client::request::<Profiles>(
        &socket,
        &Request::ProfilesList {},
        Duration::from_secs(5),
    )
    .expect("profiles rpc");
    assert_eq!(profiles.profiles[0].name, "test");

    let daemon_status = hyprmcsr_core::client::request::<DaemonStatus>(
        &socket,
        &Request::DaemonStatus {},
        Duration::from_secs(5),
    )
    .expect("daemon.status rpc");
    assert_eq!(daemon_status.profile, "test");
    assert!(!daemon_status.lease);

    // session.lease without a running session is a typed error.
    let error =
        hyprmcsr_core::client::call(&socket, &Request::SessionLease {}, Duration::from_secs(5))
            .expect_err("lease must fail without a session");
    assert!(error.to_string().contains("no running session"), "{error}");

    hyprmcsr_core::client::stop(&socket, Duration::from_secs(10)).expect("daemon stop");
    handle
        .join()
        .expect("daemon thread")
        .expect("daemon result");
    assert!(!socket.exists(), "socket was not removed");
    assert!(!paths.pid_path().exists(), "pid file was not removed");
    assert!(dir.path().exists());
}

#[test]
fn lease_close_destroys_session_when_auto_destroy_is_on() {
    let (_dir, paths) = fixture();
    let socket = paths.socket_path();
    let paths_for_thread = paths.clone();
    let handle =
        std::thread::spawn(move || hyprmcsr::server::spawn_blocking_server(paths_for_thread));

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !hyprmcsr_core::client::is_running(&socket) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(hyprmcsr_core::client::is_running(&socket));

    hyprmcsr_core::client::request::<SessionStartReport>(
        &socket,
        &Request::SessionStart {
            start_tools: Some(false),
            close_prism: None,
        },
        Duration::from_secs(10),
    )
    .expect("session start");
    let status = hyprmcsr_core::client::request::<SessionStatusReport>(
        &socket,
        &Request::SessionStatus {},
        Duration::from_secs(5),
    )
    .expect("session status");
    assert_eq!(status.session.status, "running");

    {
        let _lease = hyprmcsr_core::client::acquire_lease(&socket, Duration::from_secs(5))
            .expect("acquire lease");
        let daemon_status = hyprmcsr_core::client::request::<DaemonStatus>(
            &socket,
            &Request::DaemonStatus {},
            Duration::from_secs(5),
        )
        .expect("daemon status");
        assert!(daemon_status.lease);
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stopped = false;
    while Instant::now() < deadline {
        let status = hyprmcsr_core::client::request::<SessionStatusReport>(
            &socket,
            &Request::SessionStatus {},
            Duration::from_secs(5),
        )
        .expect("session status");
        if status.session.status == "stopped" {
            stopped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(stopped, "lease cleanup did not stop the session");

    hyprmcsr_core::client::stop(&socket, Duration::from_secs(10)).expect("daemon stop");
    handle
        .join()
        .expect("daemon thread")
        .expect("daemon result");
}

type DaemonHandle = std::thread::JoinHandle<hyprmcsr_core::Result<()>>;

fn start_daemon(paths: &Paths) -> (std::path::PathBuf, DaemonHandle) {
    let socket = paths.socket_path();
    let paths = paths.clone();
    let handle = std::thread::spawn(move || hyprmcsr::server::spawn_blocking_server(paths));
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !hyprmcsr_core::client::is_running(&socket) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        hyprmcsr_core::client::is_running(&socket),
        "daemon socket did not come up"
    );
    (socket, handle)
}

fn stop_daemon(socket: &Path, handle: DaemonHandle) {
    hyprmcsr_core::client::stop(socket, Duration::from_secs(10)).expect("daemon stop");
    handle
        .join()
        .expect("daemon thread")
        .expect("daemon result");
}

/// Sends one raw request line and returns the first response (notifications are
/// skipped), so tests can exercise the wire format without `wire_request`.
fn send_raw(socket: &Path, request: &str) -> Value {
    let stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    let mut writer = stream.try_clone().expect("clone stream");
    writer.write_all(request.as_bytes()).expect("write request");
    writer.write_all(b"\n").expect("write newline");
    writer.flush().expect("flush");
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read response");
        assert!(read > 0, "daemon closed the connection");
        let value: Value = serde_json::from_str(line.trim()).expect("response json");
        if value.get("id").is_none() && value.get("method").is_some() {
            continue;
        }
        return value;
    }
}

struct EnvGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

#[test]
fn json_rpc_params_tolerates_absent_and_rejects_unknown_method() {
    let (_dir, paths) = fixture();
    let (socket, handle) = start_daemon(&paths);

    let version = send_raw(&socket, r#"{"jsonrpc":"2.0","id":1,"method":"version"}"#);
    assert!(version.get("result").is_some(), "{version}");

    let version_null = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":2,"method":"version","params":null}"#,
    );
    assert!(version_null.get("result").is_some(), "{version_null}");

    let unknown = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":3,"method":"gibt.es.nicht"}"#,
    );
    assert_eq!(unknown["error"]["code"], -32601);
    assert_eq!(unknown["error"]["data"]["kind"], "method_not_found");
    let message = unknown["error"]["message"].as_str().expect("message");
    assert!(message.contains("gibt.es.nicht"), "{message}");
    assert!(!message.contains("expected one of"), "{message}");
    assert!(message.len() < 200, "message is not short: {message}");

    let bad_params = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":4,"method":"config.set","params":{"path":123}}"#,
    );
    assert_eq!(bad_params["error"]["code"], -32602);
    assert_eq!(bad_params["error"]["data"]["kind"], "invalid_params");

    // Optional params of the wrong type are ignored, as in the old daemon.
    let lenient = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":5,"method":"binds.toggle","params":{"enabled":"yes"}}"#,
    );
    assert!(lenient.get("result").is_some(), "{lenient}");

    stop_daemon(&socket, handle);
}

#[test]
fn bind_validation_errors_are_invalid_params() {
    let (_dir, paths) = fixture();
    let (socket, handle) = start_daemon(&paths);

    let unknown_kind = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":10,"method":"binds.set","params":{"kind":"nope","key":",F1","value":"echo hi"}}"#,
    );
    assert_eq!(unknown_kind["error"]["code"], -32602);
    assert_eq!(unknown_kind["error"]["data"]["kind"], "invalid_params");

    let missing_value = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":11,"method":"binds.set","params":{"kind":"custom","key":",F1"}}"#,
    );
    assert_eq!(missing_value["error"]["code"], -32602);
    assert_eq!(missing_value["error"]["data"]["kind"], "invalid_params");

    let invalid_custom = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":12,"method":"binds.set","params":{"kind":"custom","key":",F1","value":123}}"#,
    );
    assert_eq!(invalid_custom["error"]["code"], -32602);
    assert_eq!(invalid_custom["error"]["data"]["kind"], "invalid_params");

    stop_daemon(&socket, handle);
}

#[test]
fn config_validate_with_unknown_profile_reports_invalid() {
    let (_dir, paths) = fixture();
    let (socket, handle) = start_daemon(&paths);

    // A validation endpoint stays a report: an unknown/invalid profile name is
    // `{valid: false}` rather than an RPC error.
    let result = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":20,"method":"config.validate","params":{"name":"../nope"}}"#,
    );
    assert!(result.get("error").is_none(), "{result}");
    assert_eq!(result["result"]["valid"], false);
    assert!(
        !result["result"]["errors"]
            .as_array()
            .expect("errors array")
            .is_empty(),
        "{result}"
    );

    stop_daemon(&socket, handle);
}

#[test]
fn live_state_and_state_watch_expose_legacy_fields() {
    let _lock = EnvGuard::set("HYPRMCSR_WALL_LOCK_MS", "600000");
    let (dir, paths) = fixture();
    let mc = dir.path().join("mc");
    std::fs::create_dir_all(&mc).unwrap();
    std::fs::write(mc.join("wpstateout.txt"), "wall\n").unwrap();
    StateStore::from_paths(&paths)
        .set_minecraft_root(mc.to_str().unwrap())
        .unwrap();

    let (socket, handle) = start_daemon(&paths);

    let status = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status rpc");
    assert_eq!(status.live_state.legacy.as_deref(), Some("wall\n"));
    assert!(status.live_state.wall_lock_active);
    assert!(status.live_state.modified_ms.is_some());

    let state = hyprmcsr_core::client::request::<StateGetReport>(
        &socket,
        &Request::StateGet {},
        Duration::from_secs(5),
    )
    .expect("state.get rpc");
    assert_eq!(state.live_state.legacy.as_deref(), Some("wall\n"));
    assert!(state.live_state.wall_lock_active);
    assert!(state.live_state.modified_ms.is_some());

    // `state watch` is fed by `event.state`, so the event payload must carry the
    // same fields as `state.get`.
    let stream = UnixStream::connect(&socket).expect("connect watch");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    let mut writer = stream.try_clone().expect("clone watch");
    let mut reader = BufReader::new(stream);
    for request in [
        json!({"jsonrpc": "2.0", "id": 30, "method": "state.watch"}),
        json!({"jsonrpc": "2.0", "id": 31, "method": "observer.start"}),
    ] {
        writer
            .write_all(request.to_string().as_bytes())
            .expect("write watch");
        writer.write_all(b"\n").expect("write newline");
    }
    writer.flush().expect("flush watch");

    let params = loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read event");
        assert!(read > 0, "daemon closed the watch connection");
        let value: Value = serde_json::from_str(line.trim()).expect("watch json");
        if value.get("method").and_then(Value::as_str) == Some("event.state") {
            break value["params"].clone();
        }
    };
    assert_eq!(params["legacy"], "wall", "{params}");
    assert_eq!(params["wallLockActive"], true, "{params}");
    assert!(params["modifiedMs"].is_number(), "{params}");

    stop_daemon(&socket, handle);
}
