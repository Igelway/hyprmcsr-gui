use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use hyprmcsr_core::config::{self, Profile};
use hyprmcsr_core::kanata;
use hyprmcsr_core::paths::{Env, Paths};
use hyprmcsr_core::protocol::{
    BindsToggleReport, ConfigValue, DaemonStatus, DeletedProfile, KanataStatusReport,
    ModeGetReport, ProfileDetail, Profiles, Request, SessionStartReport, SessionStatus,
    SessionStatusReport, StateGetReport, Status, SubscribedReport, VersionInfo, WorldsDeleteReport,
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

fn fresh_fixture() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = root.join("cfg");
    let home = root.join("home");
    let run = root.join("run");
    let cache = root.join("cache");
    let data = root.join("data");
    for path in [&home, &run, &cache, &data] {
        std::fs::create_dir_all(path).unwrap();
    }
    let env = Env {
        config_home: Some(cfg),
        home: Some(home),
        runtime_dir: Some(run),
        cache_home: Some(cache),
        data_home: Some(data),
        uid: 1000,
        profile: None,
    };
    let paths = Paths::discover(None, env).unwrap();
    (dir, paths)
}

#[test]
fn fresh_install_bootstraps_editable_default_profile_and_does_not_recreate_after_delete() {
    let (_dir, paths) = fresh_fixture();
    let profile_file = paths.profile_file_for("default").unwrap();
    assert!(!profile_file.exists());
    assert!(config::load_profile(&paths).is_err());

    let (socket, handle) = start_daemon(&paths);
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&profile_file).unwrap())
        .expect("default profile JSON");
    assert_eq!(raw["modeSwitch"]["default"]["size"], "fullscreen");
    assert_eq!(raw["modeSwitch"]["default"]["sensitivity"], "-0.895");
    assert!(raw["modeSwitch"]["default"]["sensitivity"].is_string());
    let modes = &raw["modeSwitch"]["modes"];
    assert_eq!(modes["normal"], json!({}));
    assert_eq!(modes["tall"], json!({"size": "350x1080"}));
    assert_eq!(modes["wide"], json!({"size": "1920x300"}));
    assert_eq!(
        modes["boat-eye"],
        json!({
            "size": "384x16384",
            "sensitivity": -0.96875,
            "virtualOutput": true
        })
    );
    assert!(modes["boat-eye"]["sensitivity"].is_number());
    assert_eq!(
        raw["binds"]["modeSwitch"],
        json!({
            "tall": ",XF86Launch7",
            "boat-eye": ",XF86Launch8",
            "wide": ",XF86Launch9"
        })
    );
    assert_eq!(raw["binds"]["toggleBinds"], ",F9");
    for absent in [
        "projector",
        "monitors",
        "color",
        "onStart",
        "onDestroy",
        "onToggleBinds",
    ] {
        assert!(raw.get(absent).is_none(), "unexpected {absent} in {raw}");
    }
    assert_eq!(
        raw["minecraft"]["prismLauncher"]["autoReplaceWrapperCommand"]["enabled"],
        true
    );
    assert_eq!(raw["minecraft"]["observeState"]["enabled"], true);

    let profiles = hyprmcsr_core::client::request::<Profiles>(
        &socket,
        &Request::ProfilesList {},
        Duration::from_secs(5),
    )
    .expect("profiles.list on fresh install");
    assert_eq!(profiles.profiles.len(), 1);
    assert_eq!(profiles.profiles[0].name, "default");
    assert!(profiles.profiles[0].is_current);
    assert!(profiles.profiles[0].is_default);
    assert!(profiles.profiles[0].valid);
    assert_eq!(profiles.default.as_deref(), Some("default"));

    let status = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status on fresh install");
    assert_eq!(status.profile, "default");
    assert_eq!(status.session.status, SessionStatus::Stopped);

    // Edit through the same config.replace/get path the GUI uses.
    let detail = hyprmcsr_core::client::request::<ProfileDetail>(
        &socket,
        &Request::ProfilesGet {
            name: "default".to_string(),
        },
        Duration::from_secs(5),
    )
    .expect("profiles.get");
    let mut edited = serde_json::to_value(&detail.config).unwrap();
    edited["binds"]["toggleBinds"] = json!(",F8");
    let saved = hyprmcsr_core::client::request::<ConfigValue>(
        &socket,
        &Request::ConfigReplace {
            value: edited,
            name: None,
        },
        Duration::from_secs(5),
    )
    .expect("config.replace default profile");
    assert_eq!(saved.value["binds"]["toggleBinds"], ",F8");
    let reloaded = hyprmcsr_core::client::request::<ProfileDetail>(
        &socket,
        &Request::ProfilesGet {
            name: "default".to_string(),
        },
        Duration::from_secs(5),
    )
    .expect("profiles.get after save");
    assert_eq!(reloaded.config.binds.toggle_binds.as_deref(), Some(",F8"));
    assert_eq!(
        reloaded.config.mode_switch.default.size.as_deref(),
        Some("fullscreen")
    );
    assert_eq!(
        reloaded
            .config
            .mode_switch
            .modes
            .get("tall")
            .and_then(|mode| mode.size.as_deref()),
        Some("350x1080")
    );

    // The active default profile is deletable like any ordinary profile.
    let deleted = hyprmcsr_core::client::request::<DeletedProfile>(
        &socket,
        &Request::ProfilesDelete {
            name: "default".to_string(),
        },
        Duration::from_secs(5),
    )
    .expect("profiles.delete");
    assert!(deleted.deleted);
    assert!(!profile_file.exists());
    let profiles = hyprmcsr_core::client::request::<Profiles>(
        &socket,
        &Request::ProfilesList {},
        Duration::from_secs(5),
    )
    .expect("profiles.list after delete");
    assert!(profiles.profiles.is_empty());

    stop_daemon(&socket, handle);

    // A new GUI/daemon start must keep the deleted state instead of recreating
    // the default profile.
    let (socket, handle) = start_daemon(&paths);
    let profiles = hyprmcsr_core::client::request::<Profiles>(
        &socket,
        &Request::ProfilesList {},
        Duration::from_secs(5),
    )
    .expect("profiles.list after restart");
    assert!(profiles.profiles.is_empty());
    assert!(!profile_file.exists());
    stop_daemon(&socket, handle);
}

#[test]
fn wrapper_monitor_initializes_tracing_and_logs_search() {
    let (dir, paths) = fixture();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let hyprctl = bin.join("hyprctl");
    std::fs::write(
        &hyprctl,
        r#"#!/bin/sh
case "$1" in
  systeminfo) echo "configProvider: hyprlang" ;;
  clients) echo "[]" ;;
  monitors) echo "[]" ;;
  getoption) echo '{"float": 0.5}' ;;
  *) exit 0 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(
        &hyprctl,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let path = format!("{}:{}", bin.display(), old_path.to_string_lossy());
    let mut child = Command::new(env!("CARGO_BIN_EXE_hyprmcsr"))
        .args(["-h", "test", "__wrapper-monitor"])
        .env("HOME", paths.env.home.as_ref().unwrap())
        .env("XDG_CONFIG_HOME", paths.env.config_home.as_ref().unwrap())
        .env("XDG_RUNTIME_DIR", paths.env.runtime_dir.as_ref().unwrap())
        .env("XDG_CACHE_HOME", paths.env.cache_home.as_ref().unwrap())
        .env("XDG_DATA_HOME", paths.env.data_home.as_ref().unwrap())
        .env("PATH", path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wrapper monitor");
    std::thread::sleep(Duration::from_millis(1500));
    let _ = child.kill();
    let output = child.wait_with_output().expect("wrapper monitor output");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(log.contains("wrapper monitor started"), "{log}");
    assert!(log.contains("searching for Minecraft window"), "{log}");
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
    assert_eq!(status.session.status, SessionStatus::Stopped);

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

    // minecraft.launch is a real method and refuses without a session.
    let error = hyprmcsr_core::client::call(
        &socket,
        &Request::MinecraftLaunch {},
        Duration::from_secs(5),
    )
    .expect_err("launch must fail without a session");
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
    assert_eq!(status.session.status, SessionStatus::Running);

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
        if status.session.status == SessionStatus::Stopped {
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

type DaemonHandle = std::thread::JoinHandle<hyprmcsr_core::Result<hyprmcsr::server::Exit>>;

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
    let exit = handle
        .join()
        .expect("daemon thread")
        .expect("daemon result");
    assert_eq!(exit, hyprmcsr::server::Exit::Stopped);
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

#[test]
fn kanata_status_exposes_config_hash_and_apply_conflicts_on_external_edits() {
    let (_dir, paths) = fixture();
    let path = kanata::config_path(&paths);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let setup = kanata::Setup {
        toggle_key: "f8".to_string(),
        remaps: vec![kanata::Remap {
            source: "caps".to_string(),
            target: "ret".to_string(),
        }],
        raw: None,
    };
    let config = kanata::render(&setup).unwrap();
    std::fs::write(&path, &config).unwrap();
    let (socket, handle) = start_daemon(&paths);

    let status = hyprmcsr_core::client::request::<KanataStatusReport>(
        &socket,
        &Request::KanataStatus {},
        Duration::from_secs(5),
    )
    .expect("kanata.status rpc");
    let baseline = status.config_hash.expect("config hash");
    assert_eq!(baseline, kanata::config_hash(&config));

    let external = format!("{config};; lalt -> f\n");
    std::fs::write(&path, &external).unwrap();
    let request = json!({
        "jsonrpc": "2.0",
        "id": 21,
        "method": "kanata.apply",
        "params": {
            "setup": {
                "toggleKey": "f8",
                "remaps": [{ "source": "caps", "target": "ret" }]
            },
            "configHash": baseline
        }
    });
    let response = send_raw(&socket, &request.to_string());
    assert_eq!(response["error"]["code"], -32014, "{response}");
    assert_eq!(response["error"]["data"]["kind"], "Conflict", "{response}");
    let message = response["error"]["message"].as_str().expect("message");
    assert!(message.contains("changed on disk"), "{message}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
    assert!(!path.with_file_name("hyprmcsr.kbd.bak").exists());

    let reloaded = hyprmcsr_core::client::request::<KanataStatusReport>(
        &socket,
        &Request::KanataStatus {},
        Duration::from_secs(5),
    )
    .expect("kanata.status after external edit");
    assert_eq!(
        reloaded.config_hash.as_deref(),
        Some(kanata::config_hash(&external).as_str())
    );
    assert_ne!(reloaded.config_hash.as_deref(), Some(baseline.as_str()));

    stop_daemon(&socket, handle);
}

#[test]
fn status_rpc_refreshes_compact_kanata_state_without_input_tab() {
    let (_dir, paths) = fixture();
    let path = kanata::config_path(&paths);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let setup = kanata::Setup {
        toggle_key: "f8".to_string(),
        remaps: vec![kanata::Remap {
            source: "caps".to_string(),
            target: "ret".to_string(),
        }],
        raw: None,
    };
    std::fs::write(&path, kanata::render(&setup).unwrap()).unwrap();
    let (socket, handle) = start_daemon(&paths);

    let status = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status rpc");
    assert!(status.kanata.configured);
    assert!(status.kanata.enabled);
    assert!(!status.kanata.applied);
    assert!(status.kanata.not_applied());

    hyprmcsr_core::client::request::<serde_json::Value>(
        &socket,
        &Request::KanataSetEnabled { enabled: true },
        Duration::from_secs(5),
    )
    .expect("enable kanata");
    let active = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status rpc after enable");
    assert!(active.kanata.active());

    hyprmcsr_core::client::request::<serde_json::Value>(
        &socket,
        &Request::KanataSetEnabled { enabled: false },
        Duration::from_secs(5),
    )
    .expect("disable kanata");
    let disabled = hyprmcsr_core::client::request::<Status>(
        &socket,
        &Request::Status {},
        Duration::from_secs(5),
    )
    .expect("status rpc after disable");
    assert!(disabled.kanata.configured);
    assert!(!disabled.kanata.enabled);
    assert!(disabled.kanata.disabled());
    assert!(!disabled.kanata.active());

    stop_daemon(&socket, handle);
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        // SAFETY: the test holds ENV_LOCK while this guard is alive.
        unsafe { std::env::set_var(key, value) };
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            // SAFETY: the test holds ENV_LOCK while this guard is alive.
            Some(value) => unsafe { std::env::set_var(self.key, value) },
            // SAFETY: the test holds ENV_LOCK while this guard is alive.
            None => unsafe { std::env::remove_var(self.key) },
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
fn monitor_validation_errors_are_invalid_params_only_for_monitors_set() {
    let (_dir, paths) = fixture();
    let (socket, handle) = start_daemon(&paths);

    // The same invalid monitors value: config validation reports it,
    // monitors.set treats it as an invalid parameter.
    let validate = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":13,"method":"config.validateValue","params":{"value":{"monitors":{"gameMonitor":"DP 1"}}}}"#,
    );
    assert!(validate.get("error").is_none(), "{validate}");
    assert_eq!(validate["result"]["valid"], false, "{validate}");

    let bad_name = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":14,"method":"monitors.set","params":{"config":{"gameMonitor":"DP 1"}}}"#,
    );
    assert_eq!(bad_name["error"]["code"], -32602);
    assert_eq!(bad_name["error"]["data"]["kind"], "invalid_params");

    let bad_mode = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":15,"method":"monitors.set","params":{"config":{"startLayout":{"outputs":{"DP-1":{"mode":"nope"}}}}}}"#,
    );
    assert_eq!(bad_mode["error"]["code"], -32602);
    assert_eq!(bad_mode["error"]["data"]["kind"], "invalid_params");

    // config.replace validates a whole profile and stays a Config error.
    let replace = send_raw(
        &socket,
        r#"{"jsonrpc":"2.0","id":16,"method":"config.replace","params":{"value":{"monitors":{"gameMonitor":"DP 1"}}}}"#,
    );
    assert_eq!(replace["error"]["code"], -32002);
    assert_eq!(replace["error"]["data"]["kind"], "Config");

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
fn config_validate_rejects_invalid_bind_specs() {
    let (_dir, paths) = fixture();
    let (socket, handle) = start_daemon(&paths);

    for value in [
        json!({"binds": {"toggleBinds": "bad hotkey"}}),
        json!({"binds": {"modeSwitch": {"tall": "not a hotkey!"}}}),
        json!({"binds": {"custom": {",,": "echo hi"}}}),
    ] {
        let validate = send_raw(
            &socket,
            &json!({
                "jsonrpc": "2.0",
                "id": 30,
                "method": "config.validateValue",
                "params": {"value": value}
            })
            .to_string(),
        );
        assert!(validate.get("error").is_none(), "{validate}");
        assert_eq!(validate["result"]["valid"], false, "{validate}");
    }

    let valid = send_raw(
        &socket,
        &json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "config.validateValue",
            "params": {"value": {
                "binds": {
                    "toggleBinds": ",F9",
                    "modeSwitch": {"tall": "SUPER SHIFT, Q"},
                    "custom": {",F1": "echo hi"}
                }
            }}
        })
        .to_string(),
    );
    assert!(valid.get("error").is_none(), "{valid}");
    assert_eq!(valid["result"]["valid"], true, "{valid}");

    let replace = send_raw(
        &socket,
        &json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "config.replace",
            "params": {"value": {"binds": {"custom": {"bad hotkey": "echo hi"}}}}
        })
        .to_string(),
    );
    assert_eq!(replace["error"]["code"], -32002);
    assert_eq!(replace["error"]["data"]["kind"], "Config");

    stop_daemon(&socket, handle);
}

#[test]
fn live_state_and_state_watch_expose_legacy_fields() {
    let _env = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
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

#[test]
fn typed_reports_decode_from_socket() {
    let (dir, paths) = fixture();
    let mc = dir.path().join("mc");
    std::fs::create_dir_all(mc.join("saves")).unwrap();
    StateStore::from_paths(&paths)
        .set_minecraft_root(mc.to_str().unwrap())
        .unwrap();
    let (socket, handle) = start_daemon(&paths);

    let mode = hyprmcsr_core::client::request::<ModeGetReport>(
        &socket,
        &Request::ModeGet {},
        Duration::from_secs(5),
    )
    .expect("mode.get rpc");
    assert!(!mode.available.is_empty(), "{mode:?}");

    let toggle = hyprmcsr_core::client::request::<BindsToggleReport>(
        &socket,
        &Request::BindsToggle {
            enabled: Some(true),
        },
        Duration::from_secs(5),
    )
    .expect("binds.toggle rpc");
    assert!(toggle.enabled);

    let config = hyprmcsr_core::client::request::<ConfigValue>(
        &socket,
        &Request::ConfigGet {
            name: None,
            path: Some("binds".to_string()),
        },
        Duration::from_secs(5),
    )
    .expect("config.get rpc");
    assert!(config.value.is_object(), "{config:?}");
    assert!(config.refresh.is_none());

    let subscribed = hyprmcsr_core::client::request::<SubscribedReport>(
        &socket,
        &Request::StateWatch {},
        Duration::from_secs(5),
    )
    .expect("state.watch rpc");
    assert!(subscribed.subscribed);

    let worlds = hyprmcsr_core::client::request::<WorldsDeleteReport>(
        &socket,
        &Request::WorldsDelete {
            regex: "^does-not-exist$".to_string(),
            keep: 0,
            minecraft_root: None,
        },
        Duration::from_secs(5),
    )
    .expect("worlds.delete rpc");
    assert!(worlds.deleted.is_empty(), "{worlds:?}");

    stop_daemon(&socket, handle);
}

struct SlowJarServer {
    base: String,
    download_started: Receiver<()>,
}

/// Minimal HTTP server that answers the GitHub release lookup immediately and
/// then delays the asset response. The test uses the delay to keep `jars.run`
/// inside its download while another RPC has to get through.
impl SlowJarServer {
    fn start(delay: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test HTTP server");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asset = format!("{base}/slow.jar");
        let (download_started, started) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let asset = asset.clone();
                let started = download_started.clone();
                std::thread::spawn(move || handle_http(stream, &asset, delay, &started));
            }
        });
        Self {
            base,
            download_started: started,
        }
    }
}

fn handle_http(mut stream: TcpStream, asset: &str, delay: Duration, started: &Sender<()>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone test request"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) => break,
            Ok(_) if header == "\r\n" || header == "\n" => break,
            Ok(_) => {}
            Err(_) => return,
        }
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if path.starts_with("/repos/") {
        let body =
            format!(r#"{{"assets":[{{"name":"slow.jar","browser_download_url":"{asset}"}}]}}"#);
        respond(&mut stream, 200, body.as_bytes());
    } else if path == "/slow.jar" {
        let _ = started.send(());
        std::thread::sleep(delay);
        // Invalid ZIP: the run must end as a typed JAR error, never spawn java.
        respond(&mut stream, 200, b"not a zip");
    } else {
        respond(&mut stream, 404, b"not found");
    }
}

fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[test]
fn jars_run_keeps_daemon_responsive_during_a_slow_download() {
    let (_dir, paths) = fixture();
    let mut repositories = config::Repositories::default();
    repositories.jar.insert("Slow".into(), "owner/slow".into());
    config::save_repositories(&paths, &repositories).unwrap();

    let _env = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let server = SlowJarServer::start(Duration::from_secs(5));
    let _api = EnvGuard::set("HYPRMCSR_GITHUB_API", &server.base);
    let _no_proxy = EnvGuard::set("NO_PROXY", "127.0.0.1,localhost");
    let (socket, handle) = start_daemon(&paths);

    let jar_socket = socket.clone();
    let jar_call = std::thread::spawn(move || {
        hyprmcsr_core::client::call(
            &jar_socket,
            &Request::JarsRun {
                name: "slow".into(),
                args: None,
            },
            Duration::from_secs(20),
        )
    });

    server
        .download_started
        .recv_timeout(Duration::from_secs(5))
        .expect("jars.run never reached the slow download");

    // With the old code this held the engine lock and would wait out the delay.
    let started = Instant::now();
    let status = hyprmcsr_core::client::request::<DaemonStatus>(
        &socket,
        &Request::DaemonStatus {},
        Duration::from_secs(3),
    )
    .expect("daemon.status while a download is running");
    assert_eq!(status.profile, "test");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "daemon.status was blocked by the download"
    );

    let result = jar_call.join().unwrap();
    assert!(result.is_err(), "invalid download must fail: {result:?}");

    stop_daemon(&socket, handle);
}
