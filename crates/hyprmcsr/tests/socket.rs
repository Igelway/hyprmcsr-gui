use std::time::{Duration, Instant};

use hyprmcsr_core::config::{self, McsrLauncher, Profile};
use hyprmcsr_core::paths::{Env, Paths};
use hyprmcsr_core::protocol::{
    DaemonStatus, Instances, Profiles, Request, SessionStartReport, SessionStatusReport, Status,
    VersionInfo, WrapperReport,
};
use serde_json::json;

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
fn mcsr_instances_list_and_wrapper_configure() {
    let (dir, paths) = fixture();
    let base = dir.path().join("mcsr");
    let instance_dir = base.join("launcher/instances/rsg");
    std::fs::create_dir_all(instance_dir.join("minecraft")).unwrap();
    std::fs::write(
        instance_dir.join("instance.json"),
        r#"{
          "id": "rsg",
          "displayName": "Ranked RSG",
          "minecraftVersion": "1.16.1",
          "unknownTop": true,
          "options": {"wrapperCommand": "old", "useLauncherWorkarounds": true, "keep": 3}
        }"#,
    )
    .unwrap();

    let mut profile = config::load_profile(&paths).unwrap();
    profile.minecraft.launcher = Some("mcsr".to_string());
    profile.minecraft.mcsr_launcher = Some(McsrLauncher {
        base_dir: Some(base.display().to_string()),
        launcher: Some(format!("hyprmcsr-test-launcher-{}.jar", std::process::id())),
        instance_id: Some("rsg".to_string()),
        auto_launch: Some(false),
        manage_wrapper: Some(true),
        wrapper_inner_command: None,
        ..Default::default()
    });
    config::save_profile(&paths, &profile).unwrap();

    let socket = paths.socket_path();
    let paths_for_thread = paths.clone();
    let handle =
        std::thread::spawn(move || hyprmcsr::server::spawn_blocking_server(paths_for_thread));

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !hyprmcsr_core::client::is_running(&socket) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(hyprmcsr_core::client::is_running(&socket));

    let instances = hyprmcsr_core::client::request::<Instances>(
        &socket,
        &Request::InstancesList {},
        Duration::from_secs(5),
    )
    .expect("instances.list rpc");
    assert_eq!(instances.launcher, "mcsr");
    assert_eq!(instances.instances[0].id, "rsg");
    assert_eq!(instances.instances[0].name, "Ranked RSG");
    assert_eq!(
        instances.instances[0].minecraft_root,
        instance_dir.join("minecraft").display().to_string()
    );

    let configured = hyprmcsr_core::client::request::<WrapperReport>(
        &socket,
        &Request::WrapperConfigure {
            close_if_running: Some(false),
        },
        Duration::from_secs(5),
    )
    .expect("wrapper.configure rpc");
    assert_eq!(configured.updated, json!(1));

    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(instance_dir.join("instance.json")).unwrap())
            .unwrap();
    let wrapper = value["options"]["wrapperCommand"].as_str().unwrap();
    assert!(wrapper.contains("-h test instance-wrapper"), "{wrapper}");
    assert_eq!(value["options"]["useLauncherWorkarounds"], false);
    assert_eq!(value["options"]["keep"], 3);
    assert_eq!(value["unknownTop"], true);

    let again = hyprmcsr_core::client::request::<WrapperReport>(
        &socket,
        &Request::WrapperConfigure {
            close_if_running: Some(false),
        },
        Duration::from_secs(5),
    )
    .expect("wrapper.configure rpc");
    assert_eq!(again.updated, json!(0));

    hyprmcsr_core::client::stop(&socket, Duration::from_secs(10)).expect("daemon stop");
    handle
        .join()
        .expect("daemon thread")
        .expect("daemon result");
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
