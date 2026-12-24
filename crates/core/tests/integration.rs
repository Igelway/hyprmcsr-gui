use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use hyprmcsr_core::binds;
use hyprmcsr_core::commands::ChildEnv;
use hyprmcsr_core::config::{
    self, BindCommands, McsrLauncher, ModeConfig, ModeProjector, Profile, ProjectorWidget,
    Sensitivity,
};
use hyprmcsr_core::hyprland::Hyprland;
use hyprmcsr_core::modes;
use hyprmcsr_core::observer::Engine;
use hyprmcsr_core::paths::{Env, Paths};
use hyprmcsr_core::protocol::SessionInfo;
use hyprmcsr_core::session::{self, StartOptions};
use hyprmcsr_core::settings;
use hyprmcsr_core::state::{self, StateStore};
use hyprmcsr_core::state_machine::{Action, binds_allowed, read_live, wall_lock_from_env};
use hyprmcsr_core::status;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn set(pairs: &[(&'static str, OsString)]) -> Self {
        let mut saved = Vec::new();
        for (key, value) in pairs {
            saved.push((*key, std::env::var_os(key)));
            // SAFETY: the test holds ENV_LOCK while this guard mutates and restores the environment.
            unsafe { std::env::set_var(key, value) };
        }
        Self { saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..).rev() {
            match value {
                // SAFETY: the test holds ENV_LOCK while this guard mutates and restores the environment.
                Some(value) => unsafe { std::env::set_var(key, value) },
                // SAFETY: the test holds ENV_LOCK while this guard mutates and restores the environment.
                None => unsafe { std::env::remove_var(key) },
            }
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Paths,
    _guard: EnvGuard,
    calls: PathBuf,
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn fixture(profile_setup: impl FnOnce(&mut Profile)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = root.join("cfg");
    let home = root.join("home");
    let run = root.join("run");
    let cache = root.join("cache");
    let data = root.join("data");
    let bin = root.join("bin");
    for path in [&cfg, &home, &run, &cache, &data, &bin] {
        fs::create_dir_all(path).unwrap();
    }

    let calls = root.join("calls.log");
    let clients = root.join("clients.json");
    let clients_base = root.join("clients-base.json");
    let clients_virtual = root.join("clients-virtual.json");
    let monitors = root.join("monitors.json");
    let monitors_base = root.join("monitors-base.json");
    let monitors_virtual = root.join("monitors-virtual.json");
    fs::write(
        &clients,
        r#"[{"address":"0x1","pid":42,"class":"Minecraft","title":"Minecraft 1.16.1","monitor":0}]"#,
    )
    .unwrap();
    fs::write(&clients_base, fs::read(&clients).unwrap()).unwrap();
    fs::write(
        &clients_virtual,
        r#"[{"address":"0x1","pid":42,"class":"Minecraft","title":"Minecraft 1.16.1","monitor":1}]"#,
    )
    .unwrap();
    fs::write(
        &monitors,
        r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"refreshRate":60}]"#,
    )
    .unwrap();
    fs::write(&monitors_base, fs::read(&monitors).unwrap()).unwrap();
    fs::write(
        &monitors_virtual,
        r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"refreshRate":60},
            {"id":1,"name":"HEADLESS-1","x":2048,"y":0,"width":384,"height":16384,"scale":1.0,"refreshRate":60}]"#,
    )
    .unwrap();
    write_executable(
        &bin.join("hyprctl"),
        r#"#!/bin/sh
if [ "$1" = "-q" ]; then
  printf '%s\n' "$*" >> "$FAKE_CALLS"
  case "$*" in
    *movewindow\ mon:HEADLESS-1*) cp "$FAKE_CLIENTS_VIRTUAL" "$FAKE_CLIENTS" ;;
    *movewindow\ mon:*) cp "$FAKE_CLIENTS_BASE" "$FAKE_CLIENTS" ;;
  esac
  exit 0
fi
case "$1" in
  systeminfo) echo "configProvider: ${FAKE_PROVIDER:-hyprlang}" ;;
  clients) cat "$FAKE_CLIENTS" ;;
  monitors) cat "$FAKE_MONITORS" ;;
  getoption) echo '{"float": 0.5}' ;;
  output)
    printf '%s\n' "$*" >> "$FAKE_CALLS"
    case "$2" in
      create) cp "$FAKE_MONITORS_VIRTUAL" "$FAKE_MONITORS" ;;
      remove) cp "$FAKE_MONITORS_BASE" "$FAKE_MONITORS" ;;
    esac
    ;;
  *) printf '%s\n' "$*" >> "$FAKE_CALLS" ;;
esac
exit 0
"#,
    );
    for name in ["prismlauncher", "pactl", "wpctl", "java"] {
        write_executable(&bin.join(name), "#!/bin/sh\nexit 0\n");
    }

    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let new_path = format!("{}:{}", bin.display(), old_path.to_string_lossy());
    let guard = EnvGuard::set(&[
        ("HOME", home.clone().into_os_string()),
        ("XDG_CONFIG_HOME", cfg.clone().into_os_string()),
        ("XDG_RUNTIME_DIR", run.clone().into_os_string()),
        ("XDG_CACHE_HOME", cache.clone().into_os_string()),
        ("XDG_DATA_HOME", data.clone().into_os_string()),
        ("PATH", OsString::from(new_path)),
        ("FAKE_CALLS", calls.clone().into_os_string()),
        ("FAKE_CLIENTS", clients.clone().into_os_string()),
        ("FAKE_CLIENTS_BASE", clients_base.into_os_string()),
        ("FAKE_CLIENTS_VIRTUAL", clients_virtual.into_os_string()),
        ("FAKE_MONITORS", monitors.clone().into_os_string()),
        ("FAKE_MONITORS_BASE", monitors_base.into_os_string()),
        ("FAKE_MONITORS_VIRTUAL", monitors_virtual.into_os_string()),
        ("FAKE_PROVIDER", OsString::from("hyprlang")),
    ]);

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
    let mut profile = Profile::template();
    profile.mode_switch.default.size = Some("800x600".into());
    profile.mode_switch.default.sensitivity = Some(Sensitivity::Text("0.5".into()));
    profile.mode_switch.modes.get_mut("tall").unwrap().size = Some("350x750".into());
    profile
        .mode_switch
        .modes
        .get_mut("boat-eye")
        .unwrap()
        .virtual_output = None;
    profile.binds.mode_switch.insert("tall".into(), ",H".into());
    profile.binds.toggle_binds = Some(",HOME".into());
    profile.minecraft.prism_launcher = Some(config::PrismLauncher {
        instance_id: Some("1.16.1".into()),
        auto_launch: Some(false),
        ..Default::default()
    });
    profile_setup(&mut profile);
    config::save_profile(&paths, &profile).unwrap();

    Fixture {
        _dir: dir,
        paths,
        _guard: guard,
        calls,
    }
}

fn set_monitor_scale(fixture: &Fixture, scale: f64) {
    fs::write(
        fixture._dir.path().join("monitors.json"),
        format!(
            r#"[{{"id":0,"name":"DP-1","x":0,"y":0,"width":1920,"height":1080,"scale":{scale}}}]"#
        ),
    )
    .unwrap();
}

fn hermes_state(root: &Path, raw: &str) {
    fs::create_dir_all(root.join("hermes")).unwrap();
    fs::write(root.join("hermes/state.json"), raw).unwrap();
}

fn prism_fixture(profile_setup: impl FnOnce(&mut Profile)) -> (Fixture, PathBuf) {
    let fixture = fixture(|_| {});
    write_executable(
        &fixture._dir.path().join("bin").join("pgrep"),
        "#!/bin/sh\nexit 1\n",
    );
    let prism = fixture._dir.path().join("prism");
    let instance_dir = prism.join("instances/1.16.1");
    fs::create_dir_all(instance_dir.join("minecraft")).unwrap();
    fs::write(
        instance_dir.join("instance.cfg"),
        "[General]\nInstanceType=OneSix\nname=1.16.1\nWrapperCommand=/old/hyprmcsr -h default instance-wrapper\n",
    )
    .unwrap();
    let mut profile = Profile::template();
    let launcher = profile.minecraft.prism_launcher.as_mut().unwrap();
    launcher.prism_prefix = Some(prism.display().to_string());
    launcher.instance_id = Some("1.16.1".into());
    launcher.auto_launch = Some(false);
    profile_setup(&mut profile);
    config::save_profile(&fixture.paths, &profile).unwrap();
    (fixture, instance_dir)
}

fn tick(engine: &mut Engine) -> Option<hyprmcsr_core::observer::ObserverEvent> {
    engine.tick(SystemTime::now()).unwrap()
}

#[test]
fn mode_switch_refuses_boat_eye_on_scaled_monitor() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    set_monitor_scale(&fixture, 1.25);

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let err = modes::switch_mode(&hypr, &store, &profile, "boat-eye", true, &env)
        .expect_err("384x16384 at scale 1.25 must be refused");
    let message = err.to_string();
    assert!(message.contains("384x16384"), "{message}");
    assert!(message.contains("DP-1"), "{message}");
    assert!(message.contains("1.25"), "{message}");
    assert!(message.contains("307.2x13107.2"), "{message}");
    assert!(message.contains("scale 1.0"), "{message}");
    assert_eq!(store.current_mode().unwrap(), "tall");

    let calls = fs::read_to_string(&fixture.calls).unwrap_or_default();
    assert!(!calls.contains("resizewindowpixel"), "{calls}");
    assert!(!calls.contains("focuswindow"), "{calls}");
}

#[test]
fn mode_switch_allows_tall_on_scaled_monitor() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    set_monitor_scale(&fixture, 1.25);

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("normal").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "tall", true, &env).unwrap();
    assert_eq!(outcome.next, "tall");
    assert_eq!(store.current_mode().unwrap(), "tall");

    let calls = fs::read_to_string(&fixture.calls).unwrap();
    // 350x750 game pixels are 280x600 logical pixels at scale 1.25.
    assert!(
        calls.contains("resizewindowpixel exact 280 600,address:0x1"),
        "{calls}"
    );
}

#[test]
fn mode_switch_allows_boat_eye_at_scale_one() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    set_monitor_scale(&fixture, 1.0);

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("normal").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "boat-eye", true, &env).unwrap();
    assert_eq!(outcome.next, "boat-eye");
    assert_eq!(store.current_mode().unwrap(), "boat-eye");

    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(
        calls.contains("resizewindowpixel exact 384 16384,address:0x1"),
        "{calls}"
    );
}

#[test]
fn fullscreen_mode_still_uses_logical_size() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.default.size = Some("fullscreen".into());
    });
    set_monitor_scale(&fixture, 1.25);

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "normal", true, &env).unwrap();
    assert_eq!(outcome.next, "normal");
    assert_eq!(store.current_mode().unwrap(), "normal");

    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(
        calls.contains("resizewindowpixel exact 1536 864,address:0x1"),
        "{calls}"
    );
}

#[test]
fn a_virtual_mode_moves_the_game_onto_a_headless_output() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.default.size = Some("384x16384".into());
        profile.mode_switch.default.virtual_output = Some(true);
    });

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "normal", true, &env).unwrap();
    assert_eq!(outcome.next, "normal");

    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(calls.contains("output create headless"), "{calls}");
    assert!(
        calls.contains("keyword monitor HEADLESS-1,384x16384@60,2048x0,1"),
        "{calls}"
    );
    assert!(
        calls.contains("movewindow mon:HEADLESS-1,address:0x1"),
        "{calls}"
    );
    assert!(
        calls.contains("resizewindowpixel exact 384 16384,address:0x1"),
        "{calls}"
    );
    // Anchored at the output's corner, not centred in its usable area.
    assert!(
        calls.contains("movewindowpixel exact 2048 0,address:0x1"),
        "{calls}"
    );

    assert_eq!(
        store.read("virtual_output").unwrap().as_deref(),
        Some("HEADLESS-1")
    );
    // The physical monitor is remembered for the way back.
    assert_eq!(store.read("last_monitor").unwrap().as_deref(), Some("0"));
}

#[test]
fn a_virtual_to_virtual_switch_keeps_the_physical_monitor() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        for (mode, size) in [("boat", "384x16384"), ("boat2", "384x16384")] {
            profile.mode_switch.modes.insert(
                mode.into(),
                ModeConfig {
                    size: Some(size.into()),
                    virtual_output: Some(true),
                    ..Default::default()
                },
            );
        }
    });
    let root = fixture._dir.path();
    fs::copy(root.join("clients-virtual.json"), root.join("clients.json")).unwrap();
    fs::copy(
        root.join("monitors-virtual.json"),
        root.join("monitors.json"),
    )
    .unwrap();

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("boat").unwrap();
    store.set_last_monitor("0").unwrap();
    store.write("virtual_output", "HEADLESS-1").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "boat2", true, &env).unwrap();
    assert_eq!(outcome.next, "boat2");
    // The origin is the headless output; the physical monitor is not replaced.
    assert_eq!(store.read("last_monitor").unwrap().as_deref(), Some("0"));
}

#[test]
fn leaving_a_virtual_mode_moves_the_game_back() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.modes.insert(
            "boat".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..Default::default()
            },
        );
    });
    let root = fixture._dir.path();
    fs::copy(root.join("clients-virtual.json"), root.join("clients.json")).unwrap();
    fs::copy(
        root.join("monitors-virtual.json"),
        root.join("monitors.json"),
    )
    .unwrap();

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("boat").unwrap();
    store.set_last_monitor("0").unwrap();
    store.write("virtual_output", "HEADLESS-1").unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "normal", true, &env).unwrap();
    assert_eq!(outcome.next, "normal");

    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(calls.contains("movewindow mon:DP-1,address:0x1"), "{calls}");
    assert!(
        calls.contains("resizewindowpixel exact 800 600,address:0x1"),
        "{calls}"
    );
    // The output is reused for the next virtual mode instead of being removed.
    assert!(!calls.contains("output remove"), "{calls}");
    assert_eq!(
        store.read("virtual_output").unwrap().as_deref(),
        Some("HEADLESS-1")
    );
}

#[test]
fn wall_world_and_loading_transitions_with_fake_hyprctl() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let mc = fixture._dir.path().join("mc");
    fs::create_dir_all(&mc).unwrap();
    hermes_state(&mc, r#"{"world":null,"screen":null}"#);

    let store = StateStore::from_paths(&fixture.paths);
    store.set_minecraft_root(mc.to_str().unwrap()).unwrap();
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    store.set_binds_enabled(true).unwrap();

    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile, Hyprland::process());
    engine.set_observing(true);
    assert!(tick(&mut engine).is_some());

    hermes_state(
        &mc,
        r#"{"world":null,"screen":{"class":"me.contaria.seedqueue.gui.wall.SeedQueueWallScreen"}}"#,
    );
    let event = tick(&mut engine).expect("wall event");
    assert!(
        event
            .actions
            .iter()
            .any(|action| matches!(action, Action::SetBinds(false)))
    );
    assert_eq!(store.current_mode().unwrap(), "normal");
    assert!(!store.binds_enabled().unwrap());
    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(calls.contains("resizewindowpixel exact 800 600,address:0x1"));
    assert!(calls.contains("input:sensitivity 0.5"));
    assert!(calls.contains("movecursor 960 540"));

    // Wall updates alone must not undo a deliberate change.
    let again = tick(&mut engine);
    assert!(again.is_none(), "identical raw state is deduped");

    // Loading a world forces normal and enables binds.
    hermes_state(
        &mc,
        r#"{"world":{"path":"/saves/a"},"screen":{"class":"net.minecraft.class_435"}}"#,
    );
    let event = tick(&mut engine).expect("world loading event");
    assert!(
        event
            .actions
            .iter()
            .any(|action| matches!(action, Action::ForceMode(mode) if mode == "normal"))
    );
    assert!(store.binds_enabled().unwrap());

    // Loading another world from a user mode again forces normal.
    store.set_current_mode("tall").unwrap();
    hermes_state(
        &mc,
        r#"{"world":{"path":"/saves/b"},"screen":{"class":"net.minecraft.class_435"}}"#,
    );
    let _ = tick(&mut engine).expect("second world event");
    assert_eq!(store.current_mode().unwrap(), "normal");
}

#[test]
fn wall_lock_and_legacy_source() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let mc = fixture._dir.path().join("mc");
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("wpstateout.txt"), "wall\n").unwrap();
    let store = StateStore::from_paths(&fixture.paths);
    store.set_minecraft_root(mc.to_str().unwrap()).unwrap();
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    store.set_binds_enabled(true).unwrap();

    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile, Hyprland::process());
    engine.set_observing(true);
    let event = tick(&mut engine).expect("legacy wall event");
    assert!(
        event
            .actions
            .iter()
            .any(|action| matches!(action, Action::SetBinds(false)))
    );
    assert_eq!(store.current_mode().unwrap(), "normal");

    // Keypress guard: the wall file is fresh → blocked.
    let live = read_live(Some(&mc));
    assert!(!binds_allowed(
        true,
        &live,
        SystemTime::now(),
        wall_lock_from_env()
    ));
    std::thread::sleep(Duration::from_millis(1100));
    let live = read_live(Some(&mc));
    assert!(binds_allowed(
        true,
        &live,
        SystemTime::now(),
        wall_lock_from_env()
    ));

    fs::write(mc.join("wpstateout.txt"), "generating,0\n").unwrap();
    let _ = tick(&mut engine).expect("legacy generating event");
    assert!(store.binds_enabled().unwrap());
}

#[test]
fn mcsr_autolaunch_uses_base_dir_and_launch_flag() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let base = fixture._dir.path().join("mcsr");
    let instance_dir = base.join("launcher/instances/rsg");
    fs::create_dir_all(instance_dir.join("minecraft")).unwrap();
    fs::write(
        instance_dir.join("instance.json"),
        r#"{"id":"rsg","displayName":"RSG"}"#,
    )
    .unwrap();

    let log = fixture._dir.path().join("java-launch.log");
    let script = format!(
        "#!/bin/sh\n{{ printf 'cwd=%s\\n' \"$PWD\"; printf 'args=%s\\n' \"$*\"; }} > \"{}\"\n",
        log.display()
    );
    write_executable(&fixture._dir.path().join("bin/java"), &script);

    let mut profile = config::load_profile(&fixture.paths).unwrap();
    profile.minecraft.launcher = Some("mcsr".to_string());
    profile.minecraft.mcsr_launcher = Some(McsrLauncher {
        base_dir: Some(base.display().to_string()),
        launcher: Some("java -jar /opt/MCSRLauncher.jar".to_string()),
        instance_id: Some("rsg".to_string()),
        auto_launch: Some(true),
        manage_wrapper: Some(false),
        wrapper_inner_command: None,
        ..Default::default()
    });
    config::save_profile(&fixture.paths, &profile).unwrap();

    let store = StateStore::from_paths(&fixture.paths);
    let hypr = Hyprland::process();
    let report = hyprmcsr_core::session::start(
        &fixture.paths,
        &profile,
        &hypr,
        &store,
        &hyprmcsr_core::session::StartOptions {
            start_tools: false,
            close_prism: false,
        },
    )
    .unwrap();
    assert_eq!(report.autolaunch.as_deref(), Some("rsg"));

    let deadline = Instant::now() + Duration::from_secs(8);
    while !log.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let content = fs::read_to_string(&log).expect("fake java was not launched");
    assert!(
        content.contains(&format!("cwd={}", base.display())),
        "{content}"
    );
    assert!(content.contains("--launch rsg"), "{content}");
    assert!(content.contains("/opt/MCSRLauncher.jar"), "{content}");
}

#[test]
fn generates_legacy_and_lua_binds() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let profile = config::load_profile(&fixture.paths).unwrap();

    let hypr = Hyprland::process();
    assert_eq!(hypr.mode(), hyprmcsr_core::hyprland::IpcMode::Legacy);
    hyprmcsr_core::binds::install_binds(&hypr, &profile, "/bin/hyprmcsr", "test").unwrap();
    hyprmcsr_core::binds::unbind_all(&hypr, &profile).unwrap();
    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(calls.contains("-q keyword bindni ,H,exec,/bin/hyprmcsr -h test toggle_mode tall"));
    assert!(calls.contains("-q keyword bind ,HOME,exec,/bin/hyprmcsr -h test toggle-binds"));
    assert!(calls.contains("-q keyword unbind ,H"));

    // SAFETY: the test holds ENV_LOCK while this guard mutates and restores the environment.
    unsafe { std::env::set_var("FAKE_PROVIDER", "lua") };
    fs::write(&fixture.calls, "").unwrap();
    let hypr = Hyprland::process();
    assert_eq!(hypr.mode(), hyprmcsr_core::hyprland::IpcMode::Lua);
    hyprmcsr_core::binds::install_binds(&hypr, &profile, "/bin/hyprmcsr", "test").unwrap();
    hyprmcsr_core::binds::unbind_all(&hypr, &profile).unwrap();
    let calls = fs::read_to_string(&fixture.calls).unwrap();
    assert!(calls.contains("hl.bind([==[H]==], hl.dsp.exec_cmd([==[/bin/hyprmcsr -h test toggle_mode tall]==]), { non_consuming = true, ignore_mods = true })"));
    assert!(calls.contains("hl.unbind([==[HOME]==])"));
}

#[test]
fn session_start_enables_binds_and_guards_until_stop() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile
            .binds
            .custom
            .insert(",F1".into(), BindCommands::One("true".into()));
    });
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let store = StateStore::from_paths(&fixture.paths);
    let mut engine = Engine::new(fixture.paths.clone(), profile.clone(), Hyprland::process());
    let mut installed = Vec::new();
    let options = StartOptions {
        start_tools: false,
        close_prism: false,
    };

    assert!(!store.binds_enabled().unwrap());
    session::start_session(&mut engine, false, &mut installed, &options).unwrap();
    assert!(engine.store.binds_enabled().unwrap());
    assert!(
        status::collect(&engine, SessionInfo::default())
            .unwrap()
            .binds_enabled
    );

    // Custom binds and the mode-switch guard work right away, without F9.
    let env = ChildEnv::new();
    assert!(binds::custom_bind(&store, &profile, ",F1", &env).unwrap());
    store.set_window_address("0x1").unwrap();
    let outcome = modes::switch_mode(&hypr, &store, &profile, "tall", false, &env).unwrap();
    assert_eq!(outcome.blocked, None);
    assert_eq!(outcome.next, "tall");
    assert_eq!(store.current_mode().unwrap(), "tall");

    // Toggling off blocks both; toggling back on restores them.
    assert!(
        !binds::toggle_binds(&store, &profile, None, &env)
            .unwrap()
            .enabled
    );
    assert!(!store.binds_enabled().unwrap());
    assert!(!binds::custom_bind(&store, &profile, ",F1", &env).unwrap());
    let outcome = modes::switch_mode(&hypr, &store, &profile, "normal", false, &env).unwrap();
    assert_eq!(outcome.blocked.as_deref(), Some("binds disabled"));
    assert!(!outcome.changed);

    assert!(
        binds::toggle_binds(&store, &profile, None, &env)
            .unwrap()
            .enabled
    );
    assert!(store.binds_enabled().unwrap());
    assert!(binds::custom_bind(&store, &profile, ",F1", &env).unwrap());

    // Stop clears the session-scoped flag and status follows.
    session::stop_session(&mut engine, &mut installed).unwrap();
    assert!(!engine.store.binds_enabled().unwrap());
    assert!(engine.store.read(state::BINDS_ENABLED).unwrap().is_none());
    assert!(installed.is_empty());
    assert!(
        !status::collect(&engine, SessionInfo::default())
            .unwrap()
            .binds_enabled
    );

    // A new session starts enabled again.
    session::start_session(&mut engine, false, &mut installed, &options).unwrap();
    assert!(engine.store.binds_enabled().unwrap());
    session::stop_session(&mut engine, &mut installed).unwrap();
    assert!(!engine.store.binds_enabled().unwrap());
}

#[test]
fn session_start_reloads_the_kanata_setup_and_hash_from_disk() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let path = hyprmcsr_core::kanata::config_path(&fixture.paths);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let stored = hyprmcsr_core::kanata::Setup {
        toggle_key: "f9".to_string(),
        remaps: vec![hyprmcsr_core::kanata::Remap {
            source: "caps".to_string(),
            target: "ret".to_string(),
        }],
        raw: None,
    };
    let first = hyprmcsr_core::kanata::render(&stored).unwrap();
    fs::write(&path, &first).unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile, Hyprland::process());
    engine.set_kanata_loaded(hyprmcsr_core::kanata::LoadedConfig {
        setup: stored.clone(),
        config_hash: Some(hyprmcsr_core::kanata::config_hash(&first)),
    });

    let mut external = stored;
    external.toggle_key = "f8".to_string();
    external.remaps.push(hyprmcsr_core::kanata::Remap {
        source: "lalt".to_string(),
        target: "f".to_string(),
    });
    let second = hyprmcsr_core::kanata::render(&external).unwrap();
    fs::write(&path, &second).unwrap();

    let mut installed = Vec::new();
    let options = StartOptions {
        start_tools: false,
        close_prism: false,
    };
    let report = session::start_session(&mut engine, false, &mut installed, &options).unwrap();
    let expected = hyprmcsr_core::kanata::config_hash(&second);
    assert_eq!(
        report.kanata_config_hash.as_deref(),
        Some(expected.as_str())
    );
    let loaded = engine
        .kanata_loaded()
        .expect("session start loaded Kanata state");
    assert_eq!(loaded.config_hash.as_deref(), Some(expected.as_str()));
    assert_eq!(loaded.setup, external);
    session::stop_session(&mut engine, &mut installed).unwrap();
}

#[test]
fn prism_profile_configures_wrapper_on_session_start() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (fixture, instance_dir) = prism_fixture(|_| {});
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let store = StateStore::from_paths(&fixture.paths);
    let report = session::start(
        &fixture.paths,
        &profile,
        &hypr,
        &store,
        &StartOptions {
            start_tools: false,
            close_prism: false,
        },
    )
    .unwrap();
    assert_eq!(report.wrapper_updated, 1);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let cfg = fs::read_to_string(instance_dir.join("instance.cfg")).unwrap();
    let expected = format!(
        "WrapperCommand={} -h test instance-wrapper",
        session::binary_path()
    );
    assert!(cfg.contains(&expected), "{cfg}");
    assert!(!cfg.contains("-h default"), "{cfg}");
}

#[test]
fn quick_launch_configures_prism_wrapper_before_starting() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (fixture, instance_dir) = prism_fixture(|_| {});
    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile, Hyprland::process());
    let report = session::launch_minecraft_session(&mut engine, true).unwrap();
    assert_eq!(report.instance_id, "1.16.1");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let cfg = fs::read_to_string(instance_dir.join("instance.cfg")).unwrap();
    assert!(
        cfg.contains("-h test instance-wrapper"),
        "quick-launch must configure the wrapper for the session profile: {cfg}"
    );
    assert!(!cfg.contains("-h default"), "{cfg}");
}

#[test]
fn quick_launch_reports_running_prism_warning() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (fixture, instance_dir) = prism_fixture(|_| {});
    fs::write(
        fixture._dir.path().join("clients.json"),
        r#"[{"address":"0x9","pid":7,"class":"org.prismlauncher.PrismLauncher","title":"Prism Launcher","monitor":0}]"#,
    )
    .unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile, Hyprland::process());
    let report = session::launch_minecraft_session(&mut engine, true).unwrap();
    assert_eq!(report.instance_id, "1.16.1");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("PrismLauncher is running")),
        "expected a PrismRunning warning in {:?}",
        report.warnings
    );
    let cfg = fs::read_to_string(instance_dir.join("instance.cfg")).unwrap();
    assert!(cfg.contains("-h default instance-wrapper"), "{cfg}");
}

#[test]
fn wrapper_monitor_detects_running_minecraft_window() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    write_executable(
        &fixture._dir.path().join("bin").join("pgrep"),
        "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = \"java\" ]; then echo 4242; exit 0; fi\ndone\nexit 1\n",
    );
    fs::write(
        fixture._dir.path().join("clients.json"),
        r#"[{"address":"0x2","pid":4242,"class":"Minecraft* 1.16.1","title":"Minecraft* 1.16.1","monitor":0}]"#,
    )
    .unwrap();
    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    hyprmcsr_core::wrapper::monitor(&fixture.paths, &profile, &hypr).unwrap();
    let store = StateStore::from_paths(&fixture.paths);
    assert_eq!(
        store.window_address().unwrap().as_deref(),
        Some("0x2"),
        "wrapper monitor must persist the detected Minecraft window"
    );
}

#[test]
fn mcsr_instances_list_and_wrapper_configure() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let base = fixture._dir.path().join("mcsr");
    let instance_dir = base.join("launcher/instances/rsg");
    fs::create_dir_all(instance_dir.join("minecraft")).unwrap();
    fs::write(base.join("launcher/_app.lock"), "").unwrap();
    fs::write(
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

    let mut profile = config::load_profile(&fixture.paths).unwrap();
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
    config::save_profile(&fixture.paths, &profile).unwrap();

    let instances = hyprmcsr_core::instances::list(&fixture.paths, &profile);
    assert_eq!(instances.launcher, "mcsr");
    assert_eq!(instances.instances[0].id, "rsg");
    assert_eq!(instances.instances[0].name, "Ranked RSG");
    assert_eq!(
        instances.instances[0].minecraft_root,
        instance_dir.join("minecraft").display().to_string()
    );

    let mut engine = Engine::new(fixture.paths.clone(), profile.clone(), Hyprland::process());
    let configured =
        hyprmcsr_core::wrapper::configure(&mut engine, false).expect("wrapper configure");
    assert_eq!(configured.updated, serde_json::json!(1));

    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(instance_dir.join("instance.json")).unwrap())
            .unwrap();
    let wrapper = value["options"]["wrapperCommand"].as_str().unwrap();
    assert!(wrapper.contains("-h test instance-wrapper"), "{wrapper}");
    assert_eq!(value["options"]["useLauncherWorkarounds"], false);
    assert_eq!(value["options"]["keep"], 3);
    assert_eq!(value["unknownTop"], true);

    let again = hyprmcsr_core::wrapper::configure(&mut engine, false).expect("wrapper configure");
    assert_eq!(again.updated, serde_json::json!(0));
}

#[test]
fn sudo_destroy_failure_explains_nopasswd_requirement() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.on_destroy = vec![config::Command::Simple(
            "sudo input-remapper-control --command reload".to_string(),
        )];
    });
    write_executable(
        &fixture._dir.path().join("bin").join("sudo"),
        "#!/bin/sh\nexit 1\n",
    );

    let profile = config::load_profile(&fixture.paths).unwrap();
    let store = StateStore::from_paths(&fixture.paths);
    let hypr = Hyprland::process();
    let report = hyprmcsr_core::session::destroy(&fixture.paths, &profile, &hypr, &store, None)
        .expect("destroy should report the failed command as a warning");

    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.contains("sudo"))
        .unwrap_or_else(|| panic!("no sudo warning in {:?}", report.warnings));
    assert!(warning.contains("NOPASSWD"), "{warning}");
    assert!(
        warning.contains("cannot ask for a sudo password"),
        "{warning}"
    );
}

#[test]
fn dependency_check_sees_fake_tools() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|_| {});
    let profile = config::load_profile(&fixture.paths).unwrap();
    let report = hyprmcsr_core::deps::check(&profile);
    assert!(report.ok, "fake hyprctl must satisfy the required deps");
    assert_eq!(
        report
            .required
            .iter()
            .map(|dep| dep.name.as_str())
            .collect::<Vec<_>>(),
        ["hyprctl"]
    );
    assert!(
        report
            .optional
            .iter()
            .any(|dep| dep.name == "pactl" && dep.found)
    );
    assert!(
        report
            .optional
            .iter()
            .any(|dep| dep.name == "java" && dep.found)
    );
}

#[test]
fn a_projector_mode_writes_the_control_file_and_goes_black_again() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.modes.insert(
            "boat".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(ModeProjector {
                    widgets: vec![
                        ProjectorWidget {
                            name: "game".into(),
                            ..ProjectorWidget::default()
                        },
                        ProjectorWidget {
                            name: "eyeZoom".into(),
                            ..ProjectorWidget::default()
                        },
                    ],
                    background: Some("/home/player/projector.png".into()),
                    ..ModeProjector::default()
                }),
                ..Default::default()
            },
        );
    });

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("normal").unwrap();
    // A projector that was started at session start: the mode switch must
    // neither stop nor restart it, so its pid file stays untouched.
    store.write("projector.pid", "999999").unwrap();
    store
        .write("projector.json", r#"{"visible": false, "panes": []}"#)
        .unwrap();

    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();

    let outcome = modes::switch_mode(&hypr, &store, &profile, "boat", true, &env).unwrap();
    assert_eq!(outcome.next, "boat");
    assert_eq!(
        store.read("projector.pid").unwrap().as_deref(),
        Some("999999")
    );

    let control: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(store.path("projector.json")).unwrap()).unwrap();
    assert_eq!(control["visible"], serde_json::json!(true));
    assert_eq!(control["capture"], serde_json::json!("HEADLESS-1"));
    assert_eq!(control["captureSize"], serde_json::json!([384, 16384]));
    assert_eq!(
        control["background"],
        serde_json::json!("/home/player/projector.png")
    );
    let panes = control["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2, "{control}");
    assert_eq!(panes[0]["name"], serde_json::json!("game"));
    assert_eq!(panes[0]["src"], serde_json::json!([0, 7652, 384, 1080]));
    assert_eq!(panes[0]["dst"], serde_json::json!([768, 0]));
    assert_eq!(panes[0]["cursor"], serde_json::json!(true));
    assert_eq!(panes[1]["name"], serde_json::json!("eyeZoom"));
    assert_eq!(panes[1]["src"], serde_json::json!([177, 7542, 30, 1300]));
    assert_eq!(panes[1]["dst"], serde_json::json!([77, 135]));
    assert_eq!(panes[1]["size"], serde_json::json!([616, 810]));
    assert_eq!(panes[1]["overlay"], serde_json::json!("eyezoom"));
    assert_eq!(panes[1]["overlayBoxHeight"], serde_json::json!(50));

    // Leaving the mode puts the projector back to black without touching it.
    let outcome = modes::switch_mode(&hypr, &store, &profile, "normal", true, &env).unwrap();
    assert_eq!(outcome.next, "normal");
    let control: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(store.path("projector.json")).unwrap()).unwrap();
    assert_eq!(control["visible"], serde_json::json!(false));
    assert_eq!(control["panes"], serde_json::json!([]));
    assert_eq!(
        store.read("projector.pid").unwrap().as_deref(),
        Some("999999")
    );
}

#[test]
fn projector_runtime_matches_the_effective_flow_at_the_configured_gui_scale() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.modes.insert(
            "flat".into(),
            ModeConfig {
                size: Some("1280x720".into()),
                projector: Some(ModeProjector {
                    widgets: ["eCounter", "cCounter", "coords", "pie", "piePercent"]
                        .iter()
                        .map(|name| ProjectorWidget {
                            name: (*name).to_string(),
                            ..ProjectorWidget::default()
                        })
                        .collect(),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        );
    });
    let mc = fixture._dir.path().join("mc");
    fs::create_dir_all(&mc).unwrap();
    fs::write(
        mc.join("options.txt"),
        "guiScale:2\nforceUnicodeFont:false\n",
    )
    .unwrap();

    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("normal").unwrap();
    store.set_minecraft_root(mc.to_str().unwrap()).unwrap();

    let profile = config::load_profile(&fixture.paths).unwrap();
    let hypr = Hyprland::process();
    let env = ChildEnv::new();
    modes::apply_exact(&hypr, &store, &profile, "flat", &env).unwrap();

    let actual: hyprmcsr_core::projector::ControlFile =
        serde_json::from_str(&fs::read_to_string(store.path("projector.json")).unwrap()).unwrap();
    let geometry = hyprmcsr_core::projector::Geometry {
        window: (1280, 720),
        capture: (1920, 1080),
        origin: (320, 180),
        projector: (1920, 1080),
    };
    let client = hyprmcsr_core::projector::read_client_options(Some(&mc));
    let scale = hyprmcsr_core::projector::effective_gui_scale(1280, 720, client);
    assert_eq!(scale, 2);
    let setup = profile.projector_setup("flat").unwrap();
    let layout = profile.projector_layout("flat");
    let game = hyprmcsr_core::projector::reserved_game_rect(&geometry, false, false, true);
    let specs = hyprmcsr_core::projector::widget_specs(&setup, &geometry, scale);
    let flow =
        hyprmcsr_core::projector_flow::effective_flow(&setup, geometry.projector, game, layout)
            .expect("an automatic flow for a non-manual mode");
    let (placed, _) = hyprmcsr_core::projector_flow::place_with_flow(
        "flat",
        geometry.projector,
        game,
        &specs,
        &flow,
        layout,
    );
    let (expected, _) = hyprmcsr_core::projector::control(&placed, &geometry, "DP-1", None);
    assert_eq!(actual, expected);

    let sources = hyprmcsr_core::projector::sources(1280, 720, scale);
    let counter = actual
        .panes
        .iter()
        .find(|pane| pane.name == "eCounter")
        .expect("eCounter pane");
    assert_eq!(counter.src, [348, 256, 46, 14]);
    assert_eq!(
        counter.src[2..],
        [sources.e_counter.w() as i32, sources.e_counter.h() as i32]
    );
}

#[test]
fn saving_projector_settings_refreshes_the_active_mode_control_file() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = fixture(|profile| {
        profile.mode_switch.modes.insert(
            "tall".into(),
            ModeConfig {
                size: Some("350x750".into()),
                projector: Some(ModeProjector {
                    background: Some("/home/player/old.png".into()),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        );
    });
    let store = StateStore::from_paths(&fixture.paths);
    store.set_window_address("0x1").unwrap();
    store.set_current_mode("tall").unwrap();
    store
        .write(
            "projector.json",
            &hyprmcsr_core::projector::ControlFile::hidden().to_json(),
        )
        .unwrap();

    let profile = config::load_profile(&fixture.paths).unwrap();
    let mut engine = Engine::new(fixture.paths.clone(), profile.clone(), Hyprland::process());
    let mut installed = Vec::new();

    let mut updated = profile.clone();
    updated.mode_switch.modes.get_mut("tall").unwrap().projector = Some(ModeProjector {
        background: Some("/home/player/new.png".into()),
        ..ModeProjector::default()
    });
    let value = serde_json::to_value(&updated).unwrap();
    settings::replace(&mut engine, false, &mut installed, value, None).unwrap();

    let control: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(store.path("projector.json")).unwrap()).unwrap();
    assert_eq!(control["visible"], serde_json::json!(true), "{control}");
    assert_eq!(
        control["background"],
        serde_json::json!("/home/player/new.png"),
        "{control}"
    );
    assert_eq!(control["panes"], serde_json::json!([]), "{control}");

    // A single-path config.set also refreshes the same control file.
    settings::set(
        &mut engine,
        false,
        &mut installed,
        "modeSwitch.modes.tall.projector.background",
        serde_json::json!("/home/player/set.png"),
        None,
    )
    .unwrap();
    let control: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(store.path("projector.json")).unwrap()).unwrap();
    assert_eq!(control["visible"], serde_json::json!(true), "{control}");
    assert_eq!(
        control["background"],
        serde_json::json!("/home/player/set.png"),
        "{control}"
    );
}
