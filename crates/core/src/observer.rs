use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tracing::{debug, info, warn};

use crate::binds;
use crate::commands::ChildEnv;
use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;
use crate::kanata;
use crate::modes::{self, ModeOutcome};
use crate::paths::Paths;
use crate::session;
use crate::state::{self, StateSnapshot, StateStore};
use crate::state_machine::{
    Action, HermesSnapshot, LiveRead, ObserverMemory, SourceDetection, StateSource, detect_source,
    hermes_transition, legacy_transition, read_live, wall_lock_from_env,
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
    pub wall_lock_active: bool,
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

/// Control messages for the event-driven observer loop. Both variants make the
/// loop re-check its watches and state; `Wake` is additionally sent when the
/// `observing` gate changes so the loop can (un)register watches immediately.
enum Signal {
    Change,
    Wake,
}

/// Bounded control queue. When it is full a signal is already pending and the
/// loop will re-read the latest state on that one, so dropping is safe.
const SIGNAL_QUEUE: usize = 16;

/// Cheap `stat` snapshot of everything a tick reads. notify's inotify backend
/// also reports `IN_OPEN`, so a tick that opens `state.json` or `mods/` would
/// otherwise trigger the next tick forever. Comparing this fingerprint first
/// breaks that feedback loop without opening anything.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    ino: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct Fingerprint {
    hermes: Option<Stamp>,
    legacy: Option<Stamp>,
    mods: Option<Stamp>,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(Stamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
        ino: metadata.ino(),
    })
}

fn fingerprint(root: &Path) -> Fingerprint {
    Fingerprint {
        hermes: stamp(&root.join("hermes/state.json")),
        legacy: stamp(&root.join("wpstateout.txt")),
        mods: stamp(&root.join("mods")),
    }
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
    fingerprint: Option<(PathBuf, Fingerprint)>,
    root_cache: Option<(Option<Stamp>, Option<PathBuf>)>,
    wake: Option<SyncSender<Signal>>,
    kanata_loaded: Option<kanata::LoadedConfig>,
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
            fingerprint: None,
            root_cache: None,
            wake: None,
            kanata_loaded: None,
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub fn reload_profile(&mut self) -> Result<()> {
        self.profile = config::load_profile(&self.paths)?;
        Ok(())
    }

    /// Reloads the profile but keeps the cached one when the file on disk is
    /// invalid. Cleanup paths use this so a broken config can never block a
    /// session stop; they report the returned error as a warning.
    pub fn reload_profile_lenient(&mut self) -> Option<String> {
        match config::load_profile(&self.paths) {
            Ok(profile) => {
                self.profile = profile;
                None
            }
            Err(err) => {
                warn!(%err, "could not reload profile, using cached config");
                Some(err.to_string())
            }
        }
    }

    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = profile;
    }

    pub fn kanata_loaded(&self) -> Option<&kanata::LoadedConfig> {
        self.kanata_loaded.as_ref()
    }

    pub fn set_kanata_loaded(&mut self, loaded: kanata::LoadedConfig) {
        self.kanata_loaded = Some(loaded);
    }

    pub fn set_observing(&mut self, observing: bool) {
        self.observing = observing;
        if !observing {
            self.memory.reset();
            self.last_raw = None;
            self.source = None;
            self.fingerprint = None;
            self.root_cache = None;
        }
        // Let the observer loop re-evaluate its watches. A full queue already
        // holds a pending signal, so a dropped wake-up cannot be lost.
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(Signal::Wake);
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

    /// Like [`Engine::minecraft_root`], but reuses the cached value while the
    /// state file's metadata is unchanged. The observer watches the state
    /// directory, and reading the file would otherwise emit another `IN_OPEN`
    /// event and keep the loop awake.
    fn observed_root(&mut self) -> Result<Option<PathBuf>> {
        let current = stamp(&self.store.path(state::MINECRAFT_ROOT));
        if let Some((cached_stamp, cached_root)) = &self.root_cache {
            if cached_stamp == &current {
                return Ok(cached_root.clone());
            }
        }
        let root = self.minecraft_root()?;
        self.root_cache = Some((current, root.clone()));
        Ok(root)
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

        let Some(root) = self.observed_root()? else {
            self.memory.reset();
            self.last_raw = None;
            self.source = None;
            self.fingerprint = None;
            return Ok(None);
        };

        let print = fingerprint(&root);
        if let Some((last_root, last_print)) = &self.fingerprint {
            if last_root == &root && last_print == &print {
                return Ok(None);
            }
        }
        self.fingerprint = Some((root.clone(), print));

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
                });
            }
        };

        let modified_ms = state::modified_millis(source.path());
        let wall_lock = wall_lock_from_env();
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
                wall_lock_active: parsed.is_wall() && is_fresh(modified_ms, now, wall_lock),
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
                wall_lock_active: trimmed.trim() == "wall" && is_fresh(modified_ms, now, wall_lock),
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

fn is_fresh(modified_ms: Option<u128>, now: SystemTime, lock: Duration) -> bool {
    let Some(now_ms) = now
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis())
    else {
        return false;
    };
    match modified_ms.and_then(|modified_ms| now_ms.checked_sub(modified_ms)) {
        Some(age) => age < lock.as_millis(),
        None => false,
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
    wake: SyncSender<Signal>,
    join: Option<JoinHandle<()>>,
}

impl ObserverHandle {
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // If this fails the bounded queue is full, so `recv` returns at once and
        // the loop sees the stop flag on the next iteration.
        let _ = self.wake.try_send(Signal::Wake);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }
}

/// The paths currently watched, so a root change or an appearing `hermes/` or
/// `mods/` directory re-registers watches without leaking stale ones.
#[derive(Default)]
struct WatchSet {
    root: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

impl WatchSet {
    fn reconcile(
        &mut self,
        watcher: &mut RecommendedWatcher,
        observing: bool,
        desired: Option<&Path>,
        control: &Path,
    ) {
        if !observing {
            for path in self.paths.drain(..) {
                let _ = watcher.unwatch(&path);
            }
            self.root = None;
            return;
        }

        if self.root.as_deref() != desired {
            // Drop root-derived watches but keep the state directory: the
            // observer still needs it to learn `minecraft_root`.
            let mut remaining = Vec::with_capacity(self.paths.len());
            for path in self.paths.drain(..) {
                if path.as_path() == control {
                    remaining.push(path);
                } else {
                    let _ = watcher.unwatch(&path);
                }
            }
            self.paths = remaining;
            self.root = desired.map(Path::to_path_buf);
        }

        // Always watch the state directory while observing. The Prism wrapper
        // writes `minecraft_root` only after launch (and session start clears
        // the stale file), so without this watch the loop would never wake to
        // learn the root and would stay inert for the whole session.
        self.ensure(watcher, control);

        let Some(root) = desired else {
            return;
        };

        // Drop watches whose directory disappeared (for example an instance
        // switch that removes the old `hermes/` folder).
        let mut kept = Vec::with_capacity(self.paths.len());
        for path in self.paths.drain(..) {
            if path.as_path() == control || path.exists() {
                kept.push(path);
            } else {
                let _ = watcher.unwatch(&path);
            }
        }
        self.paths = kept;

        // Non-recursive watches only: the instance root for `wpstateout.txt`
        // and the creation of `hermes/`/`mods/`, plus the two subfolders
        // themselves. Watching the whole tree recursively is what caused the
        // event storm from `logs/` and `saves/`.
        for path in [root.to_path_buf(), root.join("hermes"), root.join("mods")] {
            self.ensure(watcher, &path);
        }
    }

    fn ensure(&mut self, watcher: &mut RecommendedWatcher, path: &Path) {
        if !path.is_dir() || self.paths.iter().any(|existing| existing.as_path() == path) {
            return;
        }
        match watcher.watch(path, RecursiveMode::NonRecursive) {
            Ok(()) => {
                debug!(path = %path.display(), "watching path");
                self.paths.push(path.to_path_buf());
            }
            Err(err) => warn!(path = %path.display(), %err, "could not watch path"),
        }
    }
}

/// Whether an event touches something the state machine cares about.
/// `hermes/alive` heartbeats and other noisy files are ignored so they never
/// trigger a full tick.
fn is_relevant(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name == "state.json" || name == "wpstateout.txt" || name == "minecraft_root" {
        return true;
    }
    if name == "hermes" || name == "mods" {
        return true;
    }
    // Anything directly inside `mods/` can change the Hermes-JAR situation.
    path.parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        == Some("mods")
}

/// Whether the event kind can change file contents or directory entries.
/// inotify also reports `IN_OPEN`/`IN_ACCESS`/`IN_CLOSE_NOWRITE`, which our own
/// reads cause; only a close after writing is relevant among access events.
fn is_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        _ => true,
    }
}

/// Event-driven observer. Blocks on the watcher channel instead of polling,
/// and watches only the instance root plus `hermes/` and `mods/` non-recursively.
///
/// Events are not debounced: a pause-menu change must center the cursor right
/// away, and a trailing debounce delays every state change by its timeout.
/// Bursts are coalesced by draining queued signals before a tick, and
/// [`Engine::tick`] skips unchanged files by their `stat` fingerprint and
/// ignores partial JSON, so a burst costs at most a few cheap ticks.
pub fn spawn_observer<F>(engine: Arc<Mutex<Engine>>, mut on_event: F) -> ObserverHandle
where
    F: FnMut(ObserverEvent) + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let (wake, rx) = mpsc::sync_channel::<Signal>(SIGNAL_QUEUE);
    let handle_wake = wake.clone();
    let join = thread::spawn(move || {
        let handler = wake.clone();
        let mut watcher =
            match notify::recommended_watcher(move |res: notify::Result<Event>| match res {
                Ok(event) => {
                    if is_change(&event.kind) && event.paths.iter().any(|path| is_relevant(path)) {
                        let _ = handler.try_send(Signal::Change);
                    }
                }
                Err(err) => {
                    debug!(%err, "file watcher error");
                    let _ = handler.try_send(Signal::Wake);
                }
            }) {
                Ok(watcher) => watcher,
                Err(err) => {
                    warn!(%err, "could not start file watcher");
                    return;
                }
            };

        {
            let mut engine = lock(&engine);
            engine.wake = Some(wake.clone());
        }
        let mut watches = WatchSet::default();
        // Reconcile once at startup (covers `hyprmcsr observe`, where observing
        // is already enabled before the thread starts).
        let _ = wake.try_send(Signal::Wake);

        while !stop_thread.load(Ordering::SeqCst) {
            let Ok(_signal) = rx.recv() else {
                break;
            };
            // Coalesce a burst (for example truncate + write + close) into one
            // tick; the tick reads the latest state anyway.
            while rx.try_recv().is_ok() {}
            if stop_thread.load(Ordering::SeqCst) {
                break;
            }

            let (observing, root, state_dir) = {
                let mut engine = lock(&engine);
                (
                    engine.observing(),
                    engine.observed_root().ok().flatten(),
                    engine.store.dir().to_path_buf(),
                )
            };
            watches.reconcile(&mut watcher, observing, root.as_deref(), &state_dir);
            if !observing {
                continue;
            }

            let event = {
                let mut engine = lock(&engine);
                match engine.tick(SystemTime::now()) {
                    Ok(event) => event,
                    Err(err) => {
                        warn!(%err, "observer tick failed");
                        None
                    }
                }
            };
            if let Some(event) = event {
                on_event(event);
            }
        }
        // Dropping the watcher stops its inotify thread.
        drop(watcher);
    });

    ObserverHandle {
        stop,
        wake: handle_wake,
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

    #[test]
    fn observer_sees_atomically_replaced_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mc = dir.path().join("mc");
        std::fs::create_dir_all(mc.join("hermes")).unwrap();
        let state = mc.join("hermes/state.json");
        std::fs::write(&state, r#"{"world":null,"screen":null}"#).unwrap();
        {
            let mut e = engine.lock().unwrap();
            e.store.set_minecraft_root(mc.to_str().unwrap()).unwrap();
            e.set_observing(true);
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let handle = spawn_observer(engine, move |event| {
            let _ = tx.send(event);
        });

        // Drain the startup tick so the next event can only come from a watch.
        let initial = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("startup tick");
        assert!(initial.actions.is_empty());

        // Hermes replaces `state.json` via temp file + rename; the parent
        // directory watch must still report the final name.
        let tmp = mc.join("hermes/state.json.tmp");
        std::fs::write(&tmp, r#"{"world":{"path":"/saves/a"},"screen":null}"#).unwrap();
        std::fs::rename(&tmp, &state).unwrap();

        let event = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("event after atomic state replacement");
        assert!(event.actions.contains(&Action::ForceMode("normal".into())));
        handle.stop();
    }
}
