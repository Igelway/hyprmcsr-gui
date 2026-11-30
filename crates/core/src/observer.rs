use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tracing::{debug, info, warn};

use crate::binds;
use crate::commands::ChildEnv;
use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::modes::{self, ModeOutcome};
use crate::paths::Paths;
use crate::session;
use crate::state::{self, StateSnapshot, StateStore};
use crate::state_machine::{
    detect_source, hermes_transition, legacy_transition, read_live, wall_lock_from_env, Action,
    HermesSnapshot, LiveRead, ObserverMemory, SourceDetection, StateSource,
};

#[derive(Debug, Clone)]
pub struct ObserverEvent {
    pub source: String,
    pub world: Option<String>,
    pub screen: Option<String>,
    pub pause: Option<bool>,
    pub legacy: Option<String>,
    pub actions: Vec<Action>,
    pub raw: String,
    pub modified_ms: Option<u128>,
}

#[derive(Debug, Clone, Default)]
pub struct LiveStatus {
    pub source: String,
    pub world: Option<String>,
    pub screen: Option<String>,
    pub pause: Option<bool>,
    pub legacy: Option<String>,
    pub raw: Option<String>,
    pub modified_ms: Option<u128>,
    pub wall_lock_active: bool,
}

#[derive(Debug, Clone, Default)]
pub struct EngineStatus {
    pub live: LiveStatus,
    pub mode: String,
    pub binds_enabled: bool,
    pub snapshot: StateSnapshot,
    pub observing: bool,
    pub source_path: Option<String>,
}

pub struct Engine {
    pub paths: Paths,
    pub store: StateStore,
    pub hypr: Hyprland,
    profile: Profile,
    memory: ObserverMemory,
    last_raw: Option<String>,
    source: Option<StateSource>,
    observing: bool,
}

impl Engine {
    pub fn new(paths: Paths, profile: Profile, hypr: Hyprland) -> Self {
        let store = StateStore::from_paths(&paths);
        Self {
            paths,
            store,
            hypr,
            profile,
            memory: ObserverMemory::default(),
            last_raw: None,
            source: None,
            observing: false,
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub fn reload_profile(&mut self) -> Result<()> {
        self.profile = config::load_profile(&self.paths)?;
        Ok(())
    }

    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = profile;
    }

    pub fn set_observing(&mut self, observing: bool) {
        self.observing = observing;
        if !observing {
            self.memory.reset();
            self.last_raw = None;
            self.source = None;
        }
    }

    pub fn observing(&self) -> bool {
        self.observing
    }

    pub fn source(&self) -> Option<&StateSource> {
        self.source.as_ref()
    }

    pub fn minecraft_root(&self) -> Result<Option<PathBuf>> {
        Ok(self
            .store
            .read(state::MINECRAFT_ROOT)?
            .filter(|value| !value.is_empty())
            .map(PathBuf::from))
    }

    pub fn env_base(&self) -> ChildEnv {
        let snapshot = self.store.snapshot().unwrap_or_default();
        ChildEnv::from_state(&self.paths, &snapshot)
    }

    /// Processes the current state file once. Returns an event only when the
    /// raw state changed. Partial JSON is never remembered.
    pub fn tick(&mut self, now: SystemTime) -> Result<Option<ObserverEvent>> {
        if let Err(err) = self.reload_profile() {
            warn!(%err, "could not reload profile, using cached config");
        }

        let Some(root) = self.minecraft_root()? else {
            self.memory.reset();
            self.last_raw = None;
            self.source = None;
            return Ok(None);
        };

        let source = match detect_source(&root) {
            SourceDetection::Ready(source) => source,
            SourceDetection::WaitingForHermes(path) => {
                debug!(path = %path.display(), "waiting for Hermes state.json");
                return Ok(None);
            }
            SourceDetection::WaitingAny => return Ok(None),
        };

        let changed_source = self
            .source
            .as_ref()
            .map(|s| s.path() != source.path())
            .unwrap_or(true);
        if changed_source {
            info!(source = %source.path().display(), "observing state file");
            self.memory.reset();
            self.last_raw = None;
            self.source = Some(source.clone());
        }

        let raw = match fs::read_to_string(source.path()) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(Error::Read {
                    path: source.path().to_path_buf(),
                    source: err,
                })
            }
        };

        let modified_ms = state::modified_millis(source.path());
        let (actions, event) = if source.is_hermes() {
            let parsed = match HermesSnapshot::parse(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    debug!(error = %err, "ignoring partial/invalid Hermes state");
                    return Ok(None);
                }
            };
            if self.last_raw.as_deref() == Some(raw.as_str()) {
                return Ok(None);
            }
            self.last_raw = Some(raw.clone());
            let actions = hermes_transition(&mut self.memory, &parsed);
            let event = ObserverEvent {
                source: "hermes".to_string(),
                world: parsed.world.clone(),
                screen: parsed.screen_class.clone(),
                pause: parsed.is_pause,
                legacy: None,
                actions: actions.clone(),
                raw: raw.clone(),
                modified_ms,
            };
            (actions, event)
        } else {
            let trimmed = raw.trim_end_matches(['\n', '\r']).to_string();
            if self.last_raw.as_deref() == Some(trimmed.as_str()) {
                return Ok(None);
            }
            self.last_raw = Some(trimmed.clone());
            let actions = legacy_transition(&trimmed);
            let event = ObserverEvent {
                source: "legacy".to_string(),
                world: None,
                screen: None,
                pause: None,
                legacy: Some(trimmed.clone()),
                actions: actions.clone(),
                raw: raw.clone(),
                modified_ms,
            };
            (actions, event)
        };

        for action in &actions {
            if let Err(err) = self.apply_action(action, now) {
                warn!(action = ?action, %err, "observer action failed");
            }
        }

        Ok(Some(event))
    }

    fn apply_action(&mut self, action: &Action, now: SystemTime) -> Result<()> {
        let _ = now;
        match action {
            Action::ForceMode(mode) => {
                let env = self.env_base();
                modes::switch_mode(&self.hypr, &self.store, &self.profile, mode, true, &env)?;
            }
            Action::SetBinds(enabled) => {
                let env = self.env_base();
                binds::toggle_binds(&self.store, &self.profile, Some(*enabled), &env)?;
            }
            Action::CenterCursor => {
                session::center_cursor(&self.hypr, &self.store)?;
            }
        }
        Ok(())
    }

    pub fn user_set_mode(&mut self, requested: &str, force: bool) -> Result<ModeOutcome> {
        self.reload_profile()?;
        let env = self.env_base();
        modes::switch_mode(
            &self.hypr,
            &self.store,
            &self.profile,
            requested,
            force,
            &env,
        )
    }

    pub fn apply_mode_exact(&mut self, requested: &str) -> Result<ModeOutcome> {
        self.reload_profile()?;
        let env = self.env_base();
        modes::apply_exact(&self.hypr, &self.store, &self.profile, requested, &env)
    }

    pub fn toggle_binds(&mut self, explicit: Option<bool>) -> Result<binds::ToggleOutcome> {
        self.reload_profile()?;
        let env = self.env_base();
        binds::toggle_binds(&self.store, &self.profile, explicit, &env)
    }

    pub fn custom_bind(&mut self, key: &str) -> Result<bool> {
        self.reload_profile()?;
        let env = self.env_base();
        binds::custom_bind(&self.store, &self.profile, key, &env)
    }

    pub fn live_status(&self, now: SystemTime) -> Result<LiveStatus> {
        let root = self.minecraft_root()?;
        let live = read_live(root.as_deref());
        Ok(live_status(live, now))
    }

    pub fn status(&self, now: SystemTime) -> Result<EngineStatus> {
        let snapshot = self.store.snapshot()?;
        let root = snapshot
            .minecraft_root
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let live = live_status(read_live(root.as_deref()), now);
        Ok(EngineStatus {
            live,
            mode: snapshot.current_mode.clone().unwrap_or_default(),
            binds_enabled: snapshot.binds_enabled,
            snapshot,
            observing: self.observing,
            source_path: self.source.as_ref().map(|s| s.path().display().to_string()),
        })
    }
}

fn live_status(live: LiveRead, now: SystemTime) -> LiveStatus {
    let lock = wall_lock_from_env();
    match live {
        LiveRead::Hermes { parsed, modified } => match parsed {
            Ok(state) => {
                let fresh = modified
                    .and_then(|m| now.duration_since(m).ok())
                    .map(|age| age < lock)
                    .unwrap_or(false);
                let wall_lock_active = state.is_wall() && fresh;
                LiveStatus {
                    source: "hermes".to_string(),
                    world: state.world,
                    screen: state.screen_class,
                    pause: state.is_pause,
                    legacy: None,
                    raw: None,
                    modified_ms: modified.and_then(to_millis),
                    wall_lock_active,
                }
            }
            Err(err) => LiveStatus {
                source: "hermes-invalid".to_string(),
                raw: Some(err),
                modified_ms: modified.and_then(to_millis),
                ..LiveStatus::default()
            },
        },
        LiveRead::Legacy { value, modified } => {
            let fresh = modified
                .and_then(|m| now.duration_since(m).ok())
                .map(|age| age < lock)
                .unwrap_or(false);
            LiveStatus {
                source: "legacy".to_string(),
                wall_lock_active: value.trim() == "wall" && fresh,
                legacy: Some(value),
                modified_ms: modified.and_then(to_millis),
                ..LiveStatus::default()
            }
        }
        LiveRead::Missing => LiveStatus {
            source: "none".to_string(),
            ..LiveStatus::default()
        },
        LiveRead::Unreadable => LiveStatus {
            source: "unreadable".to_string(),
            ..LiveStatus::default()
        },
    }
}

fn to_millis(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis())
}

pub struct ObserverHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl ObserverHandle {
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }
}

/// Inotify-backed loop. Watches the Minecraft root recursively so atomic
/// replacements and the appearance of `hermes/state.json` are observed. A
/// 500 ms timeout acts as a fallback when inotify is unavailable.
pub fn spawn_observer<F>(engine: Arc<Mutex<Engine>>, mut on_event: F) -> ObserverHandle
where
    F: FnMut(ObserverEvent) + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let join = thread::spawn(move || {
        let mut watched_root: Option<PathBuf> = None;
        let mut watcher: Option<RecommendedWatcher> = None;
        let mut receiver: Option<Receiver<()>> = None;

        while !stop_thread.load(Ordering::SeqCst) {
            let root = {
                let engine = lock(&engine);
                engine.minecraft_root().ok().flatten()
            };

            if root != watched_root {
                let (tx, rx) = mpsc::channel();
                let new_watcher =
                    notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                        if result.is_ok() {
                            let _ = tx.send(());
                        }
                    })
                    .ok();
                let mut new_watcher = new_watcher;
                if let (Some(w), Some(root)) = (new_watcher.as_mut(), root.as_ref()) {
                    if let Err(err) = w.watch(root, RecursiveMode::Recursive) {
                        debug!(%err, root = %root.display(), "cannot watch state root");
                    }
                }
                watcher = new_watcher;
                receiver = Some(rx);
                watched_root = root;
            }

            let tick = match receiver.as_ref() {
                Some(rx) => match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(()) => true,
                    Err(RecvTimeoutError::Timeout) => true,
                    Err(RecvTimeoutError::Disconnected) => {
                        receiver = None;
                        true
                    }
                },
                None => {
                    thread::sleep(Duration::from_millis(500));
                    true
                }
            };

            if !tick {
                continue;
            }

            let event = {
                let mut engine = lock(&engine);
                if !engine.observing() {
                    None
                } else {
                    match engine.tick(SystemTime::now()) {
                        Ok(event) => event,
                        Err(err) => {
                            warn!(%err, "observer tick failed");
                            None
                        }
                    }
                }
            };
            if let Some(event) = event {
                on_event(event);
            }
        }
        drop(watcher);
    });

    ObserverHandle {
        stop,
        join: Some(join),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::hyprland::{HyprctlRunner, IpcMode};
    use std::sync::Mutex;

    struct Noop;
    impl HyprctlRunner for Noop {
        fn run(&self, _args: &[String]) -> Result<String> {
            Ok("[]".to_string())
        }
    }

    fn engine(dir: &std::path::Path) -> Arc<Mutex<Engine>> {
        let env = crate::paths::Env {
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
        config::save_profile(&paths, &Profile::template()).unwrap();
        let engine = Engine::new(
            paths,
            Profile::template(),
            Hyprland::with_runner(IpcMode::Legacy, Box::new(Noop)),
        );
        Arc::new(Mutex::new(engine))
    }

    #[test]
    fn observer_dedupes_and_resets_world() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mc = dir.path().join("mc");
        std::fs::create_dir_all(mc.join("hermes")).unwrap();
        std::fs::write(
            mc.join("hermes/state.json"),
            r#"{"world":null,"screen":null}"#,
        )
        .unwrap();
        {
            let mut e = engine.lock().unwrap();
            e.store.set_minecraft_root(mc.to_str().unwrap()).unwrap();
            e.set_observing(true);
            e.tick(SystemTime::now()).unwrap();
        }
        let first = {
            let mut e = engine.lock().unwrap();
            e.tick(SystemTime::now()).unwrap()
        };
        assert!(first.is_none(), "identical state is deduped");

        std::fs::write(
            mc.join("hermes/state.json"),
            r#"{"world":{"path":"/saves/a"},"screen":null}"#,
        )
        .unwrap();
        let event = {
            let mut e = engine.lock().unwrap();
            e.tick(SystemTime::now()).unwrap()
        }
        .expect("world change event");
        assert!(event.actions.contains(&Action::ForceMode("normal".into())));
        assert!(event.actions.contains(&Action::SetBinds(true)));
    }

    #[test]
    fn partial_json_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mc = dir.path().join("mc");
        std::fs::create_dir_all(mc.join("hermes")).unwrap();
        let state = mc.join("hermes/state.json");
        std::fs::write(&state, r#"{"world":{"path":"/s"#).unwrap();
        {
            let mut e = engine.lock().unwrap();
            e.store.set_minecraft_root(mc.to_str().unwrap()).unwrap();
            e.set_observing(true);
            assert!(e.tick(SystemTime::now()).unwrap().is_none());
        }
        std::fs::write(&state, r#"{"world":{"path":"/s"},"screen":null}"#).unwrap();
        let event = {
            let mut e = engine.lock().unwrap();
            e.tick(SystemTime::now()).unwrap()
        };
        assert!(event.is_some());
    }
}
