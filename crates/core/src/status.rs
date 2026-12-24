use std::fs;
use std::time::SystemTime;

use crate::error::Result;
use crate::modes;
use crate::observer::Engine;
use crate::protocol::{LiveState, ObserverInfo, SessionInfo, StateGetReport, Status, WindowInfo};
use crate::state_machine::wall_lock_from_env;

pub fn collect(engine: &Engine, session: SessionInfo) -> Result<Status> {
    let status = engine.status(SystemTime::now())?;
    let address = status.snapshot.window_address;
    let exists = address
        .as_deref()
        .filter(|address| !address.is_empty())
        .map(|address| engine.hypr.window_exists(address).unwrap_or(false))
        .unwrap_or(false);
    Ok(Status {
        profile: engine.paths.profile.clone(),
        session,
        live_state: live_state(&status.live),
        mode: Some(status.mode),
        available_modes: modes::available_modes(engine.profile()),
        binds_enabled: status.binds_enabled,
        kanata: crate::kanata::state(&engine.paths, engine.profile()),
        window: WindowInfo {
            address,
            exists: Some(exists),
        },
        minecraft_root: status.snapshot.minecraft_root,
        instance_id: status.snapshot.prism_instance_id,
        minecraft_launchable: crate::session::minecraft_launch_configured(engine.profile()),
        observer: ObserverInfo {
            observing: status.observing,
            source: status.source_path,
        },
        wall_lock_ms: wall_lock_from_env().as_millis() as u64,
    })
}

pub fn state(engine: &Engine) -> Result<StateGetReport> {
    let status = engine.status(SystemTime::now())?;
    let raw = status
        .source_path
        .as_deref()
        .and_then(|path| fs::read_to_string(path).ok());
    Ok(StateGetReport {
        live_state: live_state(&status.live),
        source: status.source_path,
        raw,
    })
}

fn live_state(live: &crate::observer::LiveStatus) -> LiveState {
    LiveState {
        source: Some(live.source.clone()),
        world: live.world.clone(),
        screen: live.screen.clone(),
        pause: live.pause,
        legacy: live.legacy.clone(),
        wall_lock_active: live.wall_lock_active,
        modified_ms: live
            .modified_ms
            .map(|value| value.min(u64::MAX as u128) as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::hyprland::{HyprctlRunner, Hyprland, IpcMode};
    use crate::paths::{Env, Paths};
    use std::sync::Mutex;

    struct FakeHypr {
        clients: std::sync::Arc<Mutex<String>>,
    }

    impl HyprctlRunner for FakeHypr {
        fn run(&self, args: &[String]) -> Result<String> {
            match args.first().map(String::as_str) {
                Some("clients") => Ok(self.clients.lock().unwrap().clone()),
                _ => Ok("[]".to_string()),
            }
        }
    }

    fn engine(dir: &std::path::Path) -> (Engine, std::sync::Arc<Mutex<String>>) {
        let env = Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("default".into()),
        };
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let paths = Paths::discover(None, env).unwrap();
        let clients = std::sync::Arc::new(Mutex::new("[]".to_string()));
        let hypr = Hyprland::with_runner(
            IpcMode::Legacy,
            Box::new(FakeHypr {
                clients: std::sync::Arc::clone(&clients),
            }),
        );
        (Engine::new(paths, Profile::template(), hypr), clients)
    }

    #[test]
    fn window_exists_follows_the_stored_address() {
        let dir = tempfile::tempdir().unwrap();
        let (engine, clients) = engine(dir.path());

        let status = collect(&engine, SessionInfo::default()).unwrap();
        assert_eq!(status.window.address, None);
        assert_eq!(status.window.exists, Some(false));

        engine.store.set_window_address("0xabc").unwrap();
        *clients.lock().unwrap() = r#"[{"address":"0xabc","class":"Minecraft"}]"#.to_string();
        let status = collect(&engine, SessionInfo::default()).unwrap();
        assert_eq!(status.window.address.as_deref(), Some("0xabc"));
        assert_eq!(status.window.exists, Some(true));

        *clients.lock().unwrap() = "[]".to_string();
        let status = collect(&engine, SessionInfo::default()).unwrap();
        assert_eq!(status.window.exists, Some(false), "stale window is gone");
    }

    #[test]
    fn collect_reports_kanata_state_without_input_tab_recalculation() {
        let dir = tempfile::tempdir().unwrap();
        let (mut engine, _) = engine(dir.path());
        let paths = engine.paths.clone();

        let hidden = collect(&engine, SessionInfo::default()).unwrap();
        assert!(!hidden.kanata.configured);

        let path = crate::kanata::config_path(&paths);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let setup = crate::kanata::Setup {
            toggle_key: "f8".into(),
            remaps: vec![crate::kanata::Remap {
                source: "caps".into(),
                target: "ret".into(),
            }],
            raw: None,
        };
        std::fs::write(&path, crate::kanata::render(&setup).unwrap()).unwrap();
        crate::kanata::set_enabled(&mut engine, false, true).unwrap();

        let active = collect(&engine, SessionInfo::default()).unwrap();
        assert!(active.kanata.configured);
        assert!(active.kanata.enabled);
        assert!(active.kanata.applied);
        assert!(active.kanata.active());

        engine.set_profile(Profile::template());
        let not_applied = collect(&engine, SessionInfo::default()).unwrap();
        assert!(not_applied.kanata.configured);
        assert!(not_applied.kanata.enabled);
        assert!(!not_applied.kanata.applied);
        assert!(not_applied.kanata.not_applied());

        crate::kanata::set_enabled(&mut engine, false, false).unwrap();
        let disabled = collect(&engine, SessionInfo::default()).unwrap();
        assert!(disabled.kanata.configured);
        assert!(!disabled.kanata.enabled);
        assert!(disabled.kanata.disabled());
        assert!(!disabled.kanata.active());
    }
}
