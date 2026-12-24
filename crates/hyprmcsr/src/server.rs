use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fs2::FileExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, broadcast, mpsc, oneshot};
use tokio::time::MissedTickBehavior;
use tracing::{debug, info, warn};

use hyprmcsr_core::binary_watch::{self, BinaryWatch};
use hyprmcsr_core::config::{self, Profile};
use hyprmcsr_core::hyprland::Hyprland;
use hyprmcsr_core::observer::{Engine, ObserverHandle, spawn_observer};
use hyprmcsr_core::paths::{self, Paths};
use hyprmcsr_core::protocol::{
    AudioStatusReport, BindsCustomReport, BindsToggleReport, ConfigValue, DaemonStatus,
    DependencyCheckReport, LeaseReport, MinecraftLaunchReport, ModeApplyReport, ModeGetReport,
    ModeSetReport, ObserverReport, ProgramsPreviewReport, Request, SessionInfo, SessionStartReport,
    SessionStatus, SessionStatusReport, SessionStopReport, SubscribedReport, VersionReport,
    WorldsDeleteReport,
};
use hyprmcsr_core::state::{self, StateStore};
use hyprmcsr_core::{
    Error, Result, audio, binds, deps, instances, jars, kanata, log, modes, monitors, profiles,
    programs, repositories, session, settings, status, version, worlds, wrapper,
};

#[derive(Clone)]
struct Shared {
    paths: Paths,
    engine: Arc<Mutex<Engine>>,
    events: broadcast::Sender<Value>,
    shutdown: Arc<Notify>,
    session: Arc<Mutex<SessionInfo>>,
    lease: Arc<Mutex<Option<u64>>>,
    installed_binds: Arc<Mutex<Vec<String>>>,
    started: Instant,
    started_ms: u64,
}

static CONNECTION_SEQ: AtomicU64 = AtomicU64::new(1);

impl Shared {
    fn emit(&self, method: &str, params: Value) {
        let _ = self
            .events
            .send(json!({ "method": method, "params": params }));
    }
}

/// Immutable engine values a long-running operation needs. Capturing them takes
/// the engine lock only for the clone, so downloads and recursive deletes run
/// without blocking the observer or other requests.
struct EngineSnapshot {
    paths: Paths,
    profile: Profile,
    store: StateStore,
}

impl EngineSnapshot {
    fn capture(engine: &Mutex<Engine>) -> Self {
        let engine = lock(engine);
        Self {
            paths: engine.paths.clone(),
            profile: engine.profile().clone(),
            store: engine.store.clone(),
        }
    }
}

#[derive(Debug)]
struct RpcError {
    code: i32,
    message: String,
    kind: String,
}

impl RpcError {
    fn new(code: i32, kind: &str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            kind: kind.to_string(),
        }
    }

    fn parse_error(message: impl Into<String>) -> Self {
        Self::new(-32700, "parse_error", message)
    }

    fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(-32600, "invalid_request", message)
    }

    fn method_not_found(message: impl Into<String>) -> Self {
        Self::new(-32601, "method_not_found", message)
    }

    fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, "invalid_params", message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(-32603, "internal_error", message)
    }
}

impl From<Error> for RpcError {
    fn from(error: Error) -> Self {
        Self {
            code: error.rpc_code(),
            message: error.to_string(),
            kind: error.kind().to_string(),
        }
    }
}

impl From<serde_json::Error> for RpcError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error.to_string())
    }
}

/// `monitors.set` only replaces the `monitors` value, so a semantic validation
/// failure there is an invalid parameter, not a whole-config failure.
fn monitor_set_error(error: Error) -> RpcError {
    match error {
        Error::Config(message) => RpcError::invalid_params(message),
        error => RpcError::from(error),
    }
}

#[derive(Debug, serde::Deserialize)]
struct WireRequest {
    method: String,
    #[serde(default)]
    params: Option<Value>,
}

impl WireRequest {
    /// Types the raw envelope. `params` is optional in JSON-RPC 2.0, so a
    /// missing or `null` value is treated like `{}`; only known methods are
    /// typed, and an unknown tag is reported as `-32601` instead of surfacing
    /// serde's variant list.
    fn into_request(self) -> std::result::Result<Request, RpcError> {
        let method = self.method;
        // Probe the tag without params. For an unknown tag serde selects the
        // `Unknown` marker; for a known tag the missing required params make it
        // fail instead, which is the `-32602` path below.
        if matches!(
            serde_json::from_value::<Request>(json!({ "method": method.clone() })),
            Ok(Request::Unknown)
        ) {
            return Err(RpcError::method_not_found(format!(
                "method not found: {method}"
            )));
        }
        let params = self
            .params
            .filter(|value| !value.is_null())
            .unwrap_or_else(|| Value::Object(Default::default()));
        let candidate = json!({ "method": method.clone(), "params": params });
        match serde_json::from_value::<Request>(candidate) {
            Ok(request) => Ok(request),
            Err(err) => Err(RpcError::invalid_params(format!(
                "invalid params for {method}: {err}"
            ))),
        }
    }
}

fn error_response(id: Value, error: RpcError) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": error.code,
            "message": error.message,
            "data": { "kind": error.kind }
        }
    })
}

fn parse_request(value: Value) -> std::result::Result<Request, RpcError> {
    let wire: WireRequest = serde_json::from_value(value)
        .map_err(|err| RpcError::invalid_request(format!("invalid request: {err}")))?;
    wire.into_request()
}

/// How a daemon run ended. `Restart` means the executable on disk was
/// replaced while no session was active; the caller `exec`s it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    Stopped,
    Restart(PathBuf),
}

/// A session may only be interrupted by the self-restart when it is fully
/// stopped and no foreground client holds the lease.
fn may_restart(status: SessionStatus, lease_held: bool) -> bool {
    status == SessionStatus::Stopped && !lease_held
}

pub async fn serve(paths: Paths) -> Result<Exit> {
    let socket = paths.socket_path();
    if let Some(parent) = socket.parent() {
        fs::create_dir_all(parent).map_err(|source| Error::Write {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let _lock_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(paths.lock_path())
        .map_err(|source| Error::Write {
            path: paths.lock_path(),
            source,
        })?;
    if _lock_file.try_lock_exclusive().is_err() {
        return Err(Error::Daemon(
            "another daemon is already running".to_string(),
        ));
    }

    if socket.exists() {
        let alive = std::os::unix::net::UnixStream::connect(&socket).is_ok();
        if alive {
            return Err(Error::Daemon(
                "another daemon is already listening".to_string(),
            ));
        }
        let _ = fs::remove_file(&socket);
    }

    // Finish first-install bootstrap before binding the socket so a listening
    // socket means the profile is ready for clients immediately.
    if let Err(err) = profiles::bootstrap_fresh_install(&paths) {
        warn!(%err, "could not initialize the default profile on a fresh install");
    }

    let listener = UnixListener::bind(&socket)
        .map_err(|err| Error::Daemon(format!("cannot bind {}: {err}", socket.display())))?;
    let _ = fs::set_permissions(&socket, fs::Permissions::from_mode(0o600));
    let pid = std::process::id();
    let _ = config::atomic_write(&paths.pid_path(), format!("{pid}\n").as_bytes());

    let profile = match config::load_profile(&paths) {
        Ok(profile) => profile,
        Err(err) => {
            warn!(%err, "starting daemon without a valid profile");
            Profile::default()
        }
    };
    let hypr = Hyprland::process();
    // A previous daemon may have died with the game on a headless output.
    let store = StateStore::from_paths(&paths);
    if let Err(err) = hyprmcsr_core::virtual_output::restore(&hypr, &store) {
        warn!(%err, "could not clean up a stale virtual output");
    }
    let engine = Arc::new(Mutex::new(Engine::new(paths.clone(), profile, hypr)));
    let (events, _) = broadcast::channel(256);
    let shared = Shared {
        paths: paths.clone(),
        engine,
        events,
        shutdown: Arc::new(Notify::new()),
        // A surviving `profile` marker means the previous daemon was killed or
        // could not clean up. Keep the session running so the GUI can still
        // stop it instead of hiding the binds/monitors/projector leftovers.
        session: Arc::new(Mutex::new(restored_session(&store))),
        lease: Arc::new(Mutex::new(None)),
        installed_binds: Arc::new(Mutex::new(Vec::new())),
        started: Instant::now(),
        started_ms: now_millis(),
    };

    let observer = start_observer_thread(&shared);
    info!(socket = %socket.display(), pid, "daemon listening");

    // `watched_path` is resolved once here: after a replacement Linux reports
    // the old executable as "(deleted)" and the path would drift.
    let mut watch = binary_watch::watched_path().and_then(BinaryWatch::new);
    if watch.is_none() {
        debug!("binary watch disabled: cannot stamp the executable");
    }
    let mut restart_pending = false;
    let mut ticker = tokio::time::interval(binary_watch::SETTLE);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    let exit = loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let shared = shared.clone();
                        let connection_id = CONNECTION_SEQ.fetch_add(1, Ordering::Relaxed);
                        tokio::spawn(async move {
                            if let Err(err) = handle_connection(stream, shared, connection_id).await {
                                debug!(%err, "client connection ended");
                            }
                        });
                    }
                    Err(err) => warn!(%err, "accept failed"),
                }
            }
            _ = shared.shutdown.notified() => break Exit::Stopped,
            _ = ticker.tick() => {
                if let Some(watch) = watch.as_mut() {
                    if watch.poll(Instant::now()) {
                        if !restart_pending {
                            restart_pending = true;
                            info!(
                                path = %watch.path().display(),
                                "daemon binary changed, restarting when idle"
                            );
                        }
                        // Starting, Running and Stopping all keep the old
                        // binary until the session really is over.
                        let idle = may_restart(
                            lock(&shared.session).status,
                            lock(&shared.lease).is_some(),
                        );
                        if idle {
                            let binary = watch.path().to_path_buf();
                            shared.emit("event.daemon", json!({ "state": "restarting" }));
                            break Exit::Restart(binary);
                        }
                    }
                }
            }
        }
    };

    // A client may spawn a second daemon in the short gap between this socket
    // being removed and the exec below. That is fine: the daemon lock
    // (`try_lock_exclusive`) lets exactly one win and the loser exits with
    // "another daemon is already running". Do not add more locking.
    shutdown(&shared, observer, pid, &socket).await;
    Ok(exit)
}

/// A session is either running or its state dir still holds the leftovers of an
/// interrupted one. Both must be cleaned up by the stop path, otherwise a
/// broken profile or a killed daemon can strand binds, monitors and the
/// projector.
fn has_session_work(session: &SessionInfo, store: &StateStore) -> bool {
    session.status == SessionStatus::Running
        || matches!(store.read(state::PROFILE), Ok(Some(marker)) if !marker.trim().is_empty())
}

/// Rebuilds the in-memory session from the state dir after a daemon start.
/// `session::start` writes the `profile` marker first and a clean stop removes
/// it with the other transient files, so it is the durable "session applied"
/// flag across a crash or a daemon restart.
fn restored_session(store: &StateStore) -> SessionInfo {
    if has_session_work(&SessionInfo::default(), store) {
        info!("restored an interrupted session from the state dir");
        SessionInfo {
            status: SessionStatus::Running,
            started_ms: None,
        }
    } else {
        SessionInfo::default()
    }
}

async fn shutdown(shared: &Shared, observer: ObserverHandle, pid: u32, socket: &Path) {
    info!("daemon shutting down");
    {
        let mut engine = lock(&shared.engine);
        engine.set_observing(false);
    }
    observer.stop();
    let running = {
        let session = lock(&shared.session);
        has_session_work(&session, &StateStore::from_paths(&shared.paths))
    };
    if running {
        let mut engine = lock(&shared.engine);
        if let Some(warning) = engine.reload_profile_lenient() {
            warn!(%warning, "session cleanup uses the cached profile");
        }
        let profile = engine.profile().clone();
        let paths = engine.paths.clone();
        let store = engine.store.clone();
        if let Err(err) = session::destroy(&paths, &profile, &engine.hypr, &store, Some(pid)) {
            warn!(%err, "could not destroy session on shutdown");
        }
        lock(&shared.session).status = SessionStatus::Stopped;
    }
    let _ = fs::remove_file(socket);
    if let Ok(raw) = fs::read_to_string(shared.paths.pid_path()) {
        if raw.trim().parse::<u32>().ok() == Some(pid) {
            let _ = fs::remove_file(shared.paths.pid_path());
        }
    }
}

fn start_observer_thread(shared: &Shared) -> ObserverHandle {
    let event_sender = shared.events.clone();
    let engine = Arc::clone(&shared.engine);
    spawn_observer(engine, move |event| {
        let raw_hash = simple_hash(&event.raw);
        let payload = json!({
            "source": event.source,
            "world": event.world,
            "screen": event.screen,
            "pause": event.pause,
            "legacy": event.legacy,
            "wallLockActive": event.wall_lock_active,
            "actions": event.actions,
            "rawHash": raw_hash,
            "modifiedMs": event.modified_ms,
        });
        let _ = event_sender.send(json!({ "method": "event.state", "params": payload }));
    })
}

async fn handle_connection(
    stream: UnixStream,
    shared: Shared,
    connection_id: u64,
) -> std::io::Result<()> {
    let (read_half, write_half) = stream.into_split();
    let (tx, rx) = mpsc::unbounded_channel::<(String, Option<oneshot::Sender<()>>)>();
    let write_tx = tx.clone();

    let writer = tokio::spawn(async move {
        let mut writer = write_half;
        let mut rx = rx;
        loop {
            let Some((line, ack)) = rx.recv().await else {
                break;
            };
            let written = async {
                writer.write_all(line.as_bytes()).await?;
                if !line.ends_with('\n') {
                    writer.write_all(b"\n").await?;
                }
                writer.flush().await
            }
            .await;
            if let Some(ack) = ack {
                let _ = ack.send(());
            }
            if written.is_err() {
                break;
            }
        }
    });

    let mut events = shared.events.subscribe();
    let event_tx = tx.clone();
    let forwarder = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(value) => {
                    let notification = json!({
                        "jsonrpc": "2.0",
                        "method": value["method"],
                        "params": value["params"],
                    });
                    if event_tx.send((notification.to_string(), None)).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let mut reader = AsyncBufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).await?;
        if read == 0 {
            break;
        }
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let parsed: std::result::Result<Value, _> = serde_json::from_str(raw);
        let response = match parsed {
            Err(err) => error_response(
                Value::Null,
                RpcError::parse_error(format!("parse error: {err}")),
            ),
            Ok(value) => {
                let id = value.get("id").cloned().unwrap_or(Value::Null);
                match parse_request(value) {
                    Err(err) => error_response(id, err),
                    Ok(request) => {
                        let is_stop = matches!(&request, Request::DaemonStop {});
                        let shared_for_task = shared.clone();
                        let result = tokio::task::spawn_blocking(move || {
                            dispatch(&shared_for_task, connection_id, request)
                        })
                        .await
                        .unwrap_or_else(|err| {
                            Err(RpcError::internal(format!("task failed: {err}")))
                        });
                        let response = match result {
                            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                            Err(err) => error_response(id, err),
                        };
                        // A stop reply must reach the client before the runtime
                        // is dropped, otherwise `daemon stop` sees an EOF.
                        let (ack, ack_rx) = if is_stop {
                            let (ack, rx) = oneshot::channel();
                            (Some(ack), Some(rx))
                        } else {
                            (None, None)
                        };
                        if write_tx.send((response.to_string(), ack)).is_err() {
                            if is_stop {
                                shared.shutdown.notify_one();
                            }
                            break;
                        }
                        if let Some(ack_rx) = ack_rx {
                            let _ = ack_rx.await;
                            shared.shutdown.notify_one();
                        }
                        continue;
                    }
                }
            }
        };
        if write_tx.send((response.to_string(), None)).is_err() {
            break;
        }
    }

    drop(write_tx);
    forwarder.abort();
    let _ = forwarder.await;
    drop(tx);
    let _ = writer.await;
    release_lease(&shared, connection_id).await;
    Ok(())
}

async fn release_lease(shared: &Shared, connection_id: u64) {
    let owns = {
        let mut lease = lock(&shared.lease);
        if *lease == Some(connection_id) {
            *lease = None;
            true
        } else {
            false
        }
    };
    if !owns {
        return;
    }
    info!(connection_id, "session lease connection closed");
    let shared = shared.clone();
    let _ = tokio::task::spawn_blocking(move || lease_closed(&shared)).await;
}

fn lease_closed(shared: &Shared) {
    if lock(&shared.session).status != SessionStatus::Running {
        return;
    }
    let mut engine = lock(&shared.engine);
    if let Some(warning) = engine.reload_profile_lenient() {
        warn!(%warning, "lease cleanup uses the cached profile");
    }
    let profile = engine.profile().clone();
    if !profile.auto_destroy_on_exit() {
        shared.emit(
            "event.session",
            json!({ "state": "running", "reason": "lease-closed-autoDestroyOff" }),
        );
        return;
    }
    engine.set_observing(false);
    match session::destroy(
        &engine.paths,
        &profile,
        &engine.hypr,
        &engine.store,
        Some(std::process::id()),
    ) {
        Ok(report) => {
            if !report.warnings.is_empty() {
                warn!(warnings = ?report.warnings, "lease cleanup warnings");
            }
        }
        Err(err) => warn!(%err, "lease cleanup failed"),
    }
    lock(&shared.installed_binds).clear();
    {
        let mut session = lock(&shared.session);
        session.status = SessionStatus::Stopped;
        session.started_ms = None;
    }
    shared.emit(
        "event.session",
        json!({ "state": "stopped", "reason": "lease-closed" }),
    );
}

fn dispatch(
    shared: &Shared,
    connection_id: u64,
    request: Request,
) -> std::result::Result<Value, RpcError> {
    // Pick up profile edits made outside the daemon (advanced JSON, scripts,
    // a mode rename performed by the user). The cached profile is kept when the
    // file is temporarily invalid or mid-write.
    if let Ok(profile) = config::load_profile(&shared.paths) {
        lock(&shared.engine).set_profile(profile);
    }
    let session_running = lock(&shared.session).status == SessionStatus::Running;
    match request {
        Request::Unknown => Err(RpcError::method_not_found("method not found")),
        Request::Version {} => {
            let report: VersionReport = version::information();
            Ok(serde_json::to_value(report)?)
        }
        Request::DaemonStatus {} => {
            let report = DaemonStatus {
                pid: std::process::id(),
                profile: shared.paths.profile.clone(),
                socket: shared.paths.socket_path().display().to_string(),
                started_ms: shared.started_ms,
                uptime_ms: shared.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                observing: lock(&shared.engine).observing(),
                session: lock(&shared.session).clone(),
                lease: lock(&shared.lease).is_some(),
                protocol: version::PROTOCOL,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::DaemonStop {} => Ok(json!({ "stopping": true })),
        Request::Status {} => {
            let session = lock(&shared.session).clone();
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(status::collect(&engine, session)?)?)
        }
        Request::ProfilesList {} => Ok(serde_json::to_value(profiles::list(&shared.paths)?)?),
        Request::ProfilesGet { name } => {
            Ok(serde_json::to_value(profiles::get(&shared.paths, &name)?)?)
        }
        Request::ProfilesCreate { name, base } => Ok(serde_json::to_value(profiles::create(
            &shared.paths,
            session_running,
            &name,
            base.as_deref(),
        )?)?),
        Request::ProfilesDuplicate { from, to } => Ok(serde_json::to_value(profiles::duplicate(
            &shared.paths,
            session_running,
            &from,
            &to,
        )?)?),
        Request::ProfilesDelete { name } => Ok(serde_json::to_value(profiles::delete(
            &shared.paths,
            session_running,
            &name,
        )?)?),
        Request::ProfilesDefault { name } => Ok(serde_json::to_value(profiles::set_default(
            &shared.paths,
            session_running,
            &name,
        )?)?),
        Request::ConfigValidate { name } => Ok(serde_json::to_value(config::validate_file(
            &shared.paths,
            name.as_deref(),
        ))?),
        Request::ConfigValidateValue { value } => {
            Ok(serde_json::to_value(config::validate_value(&value))?)
        }
        Request::ConfigGet { name, path } => {
            let report = ConfigValue {
                value: config::get_value(&shared.paths, name.as_deref(), path.as_deref())?,
                refresh: None,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::ConfigSet { path, value, name } => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            let report = settings::set(
                &mut engine,
                session_running,
                &mut installed,
                &path,
                value,
                name.as_deref(),
            )?;
            Ok(serde_json::to_value(report)?)
        }
        Request::ConfigReplace { value, name } => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            let report = settings::replace(
                &mut engine,
                session_running,
                &mut installed,
                value,
                name.as_deref(),
            )?;
            Ok(serde_json::to_value(report)?)
        }
        Request::InstancesList {} => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(instances::list(
                &engine.paths,
                engine.profile(),
            ))?)
        }
        Request::DepsCheck {} => {
            let engine = lock(&shared.engine);
            let report: DependencyCheckReport = deps::check(engine.profile());
            Ok(serde_json::to_value(report)?)
        }
        Request::SessionStart {
            start_tools,
            close_prism,
        } => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            let mut session = lock(&shared.session);
            if session.status == SessionStatus::Running {
                return Err(RpcError::from(Error::Session(
                    "a session is already running".to_string(),
                )));
            }
            *lock(&shared.lease) = None;
            let options = session::StartOptions {
                start_tools: start_tools.unwrap_or(true),
                close_prism: close_prism.unwrap_or(false),
            };
            let started = session::start_session(&mut engine, false, &mut installed, &options)?;
            session.status = SessionStatus::Running;
            session.started_ms = Some(now_millis());
            let info = session.clone();
            drop(session);
            drop(installed);
            drop(engine);
            shared.emit(
                "event.session",
                json!({ "state": "running", "profile": shared.paths.profile }),
            );
            let report = SessionStartReport {
                session: info,
                warnings: started.warnings,
                binds_applied: started.binds_applied,
                binds_errors: started.binds_errors,
                wrapper_updated: started.wrapper_updated,
                autolaunch: started.autolaunch,
                observe_state: started.observe_state,
                monitors_applied: started.monitors_applied,
                kanata_config_hash: started.kanata_config_hash,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::SessionStop {} => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            // Stop must be safe to press at any time. Only run the cleanup when
            // a session is running or its state dir still has leftovers, so an
            // idle profile does not run onDestroy or delete worlds.
            let work = {
                let session = lock(&shared.session);
                has_session_work(&session, &engine.store)
            };
            let stopped = if work {
                session::stop_session(&mut engine, &mut installed)?
            } else {
                session::DestroyReport::default()
            };
            let session = {
                let mut session = lock(&shared.session);
                session.status = SessionStatus::Stopped;
                session.started_ms = None;
                session.clone()
            };
            *lock(&shared.lease) = None;
            drop(installed);
            drop(engine);
            shared.emit("event.session", json!({ "state": "stopped" }));
            let report = SessionStopReport {
                session,
                warnings: stopped.warnings,
                binds_removed: stopped.binds_removed,
                monitors_restored: stopped.monitors_restored,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::SessionLease {} => {
            info!(connection_id, "session lease acquired");
            if !session_running {
                return Err(RpcError::from(Error::Session(
                    "no running session to lease".to_string(),
                )));
            }
            *lock(&shared.lease) = Some(connection_id);
            let report = LeaseReport {
                leased: true,
                owner: connection_id,
                session: lock(&shared.session).clone(),
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::SessionStatus {} => {
            let report = SessionStatusReport {
                session: lock(&shared.session).clone(),
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::MinecraftLaunch {} => {
            let mut engine = lock(&shared.engine);
            let launched = session::launch_minecraft_session(&mut engine, session_running)?;
            let report = MinecraftLaunchReport {
                instance_id: launched.instance_id,
                warnings: launched.warnings,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::BindsList {} => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(binds::summary(engine.profile()))?)
        }
        Request::BindsSet { kind, key, value } => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            let report = binds::set(
                &mut engine,
                session_running,
                &mut installed,
                &kind,
                &key,
                value,
            )?;
            drop(installed);
            drop(engine);
            shared.emit("event.binds", json!({ "reason": "config-changed" }));
            Ok(serde_json::to_value(report)?)
        }
        Request::BindsRemove { kind, key } => {
            let mut engine = lock(&shared.engine);
            let mut installed = lock(&shared.installed_binds);
            let report = binds::remove(
                &mut engine,
                session_running,
                &mut installed,
                &kind,
                key.as_deref(),
            )?;
            drop(installed);
            drop(engine);
            shared.emit("event.binds", json!({ "reason": "config-changed" }));
            Ok(serde_json::to_value(report)?)
        }
        Request::BindsToggle { enabled } => {
            let mut engine = lock(&shared.engine);
            let outcome = engine.toggle_binds(enabled).map_err(RpcError::from)?;
            drop(engine);
            shared.emit(
                "event.binds",
                json!({ "enabled": outcome.enabled, "reason": "toggle" }),
            );
            let report = BindsToggleReport {
                enabled: outcome.enabled,
                changed: outcome.changed,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::BindsCustom { key } => {
            let mut engine = lock(&shared.engine);
            let report = BindsCustomReport {
                ran: engine.custom_bind(&key).map_err(RpcError::from)?,
                key,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::ModeGet {} => {
            let engine = lock(&shared.engine);
            let report = ModeGetReport {
                mode: engine.store.current_mode().map_err(RpcError::from)?,
                available: modes::available_modes(engine.profile()),
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::ModeSet {
            mode: requested,
            force,
        } => {
            let force = force.unwrap_or(false);
            let mut engine = lock(&shared.engine);
            let outcome = engine
                .user_set_mode(&requested, force)
                .map_err(RpcError::from)?;
            if outcome.changed {
                shared.emit(
                    "event.mode",
                    json!({ "previous": outcome.previous, "mode": outcome.next, "forced": force }),
                );
            }
            let report = ModeSetReport {
                previous: outcome.previous,
                mode: outcome.next,
                changed: outcome.changed,
                blocked: outcome.blocked,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::ModeApply { mode: requested } => {
            let mut engine = lock(&shared.engine);
            let outcome = engine
                .apply_mode_exact(&requested)
                .map_err(RpcError::from)?;
            shared.emit(
                "event.mode",
                json!({ "previous": outcome.previous, "mode": outcome.next, "forced": true }),
            );
            let report = ModeApplyReport {
                applied: true,
                previous: outcome.previous,
                mode: outcome.next,
                changed: outcome.changed,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::StateGet {} => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(status::state(&engine)?)?)
        }
        Request::StateWatch {} | Request::EventsSubscribe {} => {
            Ok(serde_json::to_value(SubscribedReport { subscribed: true })?)
        }
        Request::ObserverStart {} => {
            let mut engine = lock(&shared.engine);
            session::start_observer(&mut engine)?;
            Ok(serde_json::to_value(ObserverReport { observing: true })?)
        }
        Request::ObserverStop {} => {
            let mut engine = lock(&shared.engine);
            session::stop_observer(&mut engine)?;
            Ok(serde_json::to_value(ObserverReport { observing: false })?)
        }
        Request::MonitorsGet {} => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(monitors::get(&engine)?)?)
        }
        Request::MonitorsSet { config } => {
            let mut engine = lock(&shared.engine);
            let report =
                monitors::set(&mut engine, session_running, config).map_err(monitor_set_error)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::MonitorsApply {} => {
            let engine = lock(&shared.engine);
            let profile = engine.profile().clone();
            let report = monitors::apply_start(&engine.hypr, &engine.store, &profile)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::MonitorsRestore {} => {
            let engine = lock(&shared.engine);
            let profile = engine.profile().clone();
            let report = monitors::apply_restore(&engine.hypr, &engine.store, &profile)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::ProgramsPreview {
            command,
            name,
            remember_pid,
        } => {
            let name = name.unwrap_or_default();
            let remember_pid = remember_pid.unwrap_or(false);
            let report: ProgramsPreviewReport = programs::preview(&name, &command, remember_pid)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataStatus {} => {
            let mut engine = lock(&shared.engine);
            let report = kanata::status(&engine.paths, engine.profile());
            engine.set_kanata_loaded(kanata::LoadedConfig {
                setup: report.setup.clone(),
                config_hash: report.config_hash.clone(),
            });
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataValidate { setup } => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(kanata::check(&engine.paths, &setup))?)
        }
        Request::KanataApply { setup, config_hash } => {
            let mut engine = lock(&shared.engine);
            let report =
                kanata::apply(&mut engine, session_running, &setup, config_hash.as_deref())?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataDisable {} => {
            let mut engine = lock(&shared.engine);
            let report = kanata::disable(&mut engine, session_running)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataExport { path, setup } => {
            let engine = lock(&shared.engine);
            let report = kanata::export(&engine.paths, &setup, &path)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataSetEnabled { enabled } => {
            let mut engine = lock(&shared.engine);
            let report = kanata::set_enabled(&mut engine, session_running, enabled)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataSetExecutable { path } => {
            let engine = lock(&shared.engine);
            let report = kanata::set_executable(&engine.paths, &path)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::KanataStop {} => {
            let engine = lock(&shared.engine);
            let stopped = kanata::stop(&engine.paths)?;
            Ok(serde_json::to_value(stopped)?)
        }
        Request::KanataImport { path } => {
            let engine = lock(&shared.engine);
            let report = kanata::import(&engine.paths, &path)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::RepositoriesAdd { name, repository } => Ok(serde_json::to_value(
            repositories::add(&shared.paths, &name, &repository)?,
        )?),
        Request::RepositoriesUpdate {
            name: original,
            repository,
            new_name,
        } => Ok(serde_json::to_value(repositories::update(
            &shared.paths,
            &original,
            &repository,
            new_name.as_deref(),
        )?)?),
        Request::RepositoriesRemove { name } => Ok(serde_json::to_value(repositories::remove(
            &shared.paths,
            &name,
        )?)?),
        Request::JarsList {} => {
            let engine = lock(&shared.engine);
            Ok(serde_json::to_value(jars::list(
                &engine.paths,
                engine.profile(),
            )?)?)
        }
        Request::JarsRun { name, args } => {
            let args = args.unwrap_or_default();
            let snapshot = EngineSnapshot::capture(&shared.engine);
            let report = jars::run_detached(
                &snapshot.paths,
                &snapshot.profile,
                &snapshot.store,
                &name,
                &args,
            )?;
            Ok(serde_json::to_value(report)?)
        }
        Request::AudioStatus {} => {
            let report: AudioStatusReport = audio::status(&shared.paths.env)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::AudioEnable { target } => {
            let report: AudioStatusReport = audio::enable(&shared.paths.env, target.as_deref())?;
            Ok(serde_json::to_value(report)?)
        }
        Request::AudioDisable {} => {
            let report: AudioStatusReport = audio::disable(&shared.paths.env)?;
            Ok(serde_json::to_value(report)?)
        }
        Request::WrapperConfigure {
            close_if_running: close,
        } => {
            let mut engine = lock(&shared.engine);
            let report = wrapper::configure(&mut engine, close.unwrap_or(false))?;
            Ok(serde_json::to_value(report)?)
        }
        Request::WorldsDelete {
            regex: pattern,
            keep,
            minecraft_root,
        } => {
            let snapshot = EngineSnapshot::capture(&shared.engine);
            let report = WorldsDeleteReport {
                deleted: worlds::delete(
                    &snapshot.paths,
                    &snapshot.profile,
                    &snapshot.store,
                    &pattern,
                    keep as usize,
                    minecraft_root.as_deref(),
                )?,
            };
            Ok(serde_json::to_value(report)?)
        }
        Request::LogTail { file, lines } => Ok(serde_json::to_value(log::tail(
            &shared.paths,
            &file,
            lines,
        )?)?),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn simple_hash(raw: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    raw.hash(&mut hasher);
    hasher.finish()
}

pub async fn serve_default() -> Result<Exit> {
    let env = paths::Env::from_process();
    let paths = Paths::discover(None, env)?;
    serve(paths).await
}

pub fn spawn_blocking_server(paths: Paths) -> Result<Exit> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::Daemon(format!("cannot create runtime: {err}")))?;
    runtime.block_on(serve(paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hash_is_stable() {
        assert_eq!(simple_hash("abc"), simple_hash("abc"));
        assert_ne!(simple_hash("abc"), simple_hash("abd"));
    }

    #[test]
    fn restart_waits_for_a_stopped_session_without_a_lease() {
        assert!(may_restart(SessionStatus::Stopped, false));
        assert!(!may_restart(SessionStatus::Stopped, true));
        for status in [
            SessionStatus::Starting,
            SessionStatus::Running,
            SessionStatus::Stopping,
        ] {
            assert!(!may_restart(status, false), "{status} must not restart");
            assert!(!may_restart(status, true), "{status} must not restart");
        }
    }

    #[test]
    fn stop_work_covers_running_sessions_and_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        let store = StateStore::from_paths(&lock(&engine).paths);
        let stopped = SessionInfo::default();
        assert!(!has_session_work(&stopped, &store));

        store.write(state::PROFILE, "test").unwrap();
        assert!(has_session_work(&stopped, &store));

        store.write(state::PROFILE, "").unwrap();
        assert!(!has_session_work(&stopped, &store));

        store.remove(state::PROFILE).unwrap();
        let running = SessionInfo {
            status: SessionStatus::Running,
            started_ms: None,
        };
        assert!(has_session_work(&running, &store));
    }

    #[test]
    fn daemon_start_restores_an_interrupted_session() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        let store = StateStore::from_paths(&lock(&engine).paths);
        assert_eq!(restored_session(&store).status, SessionStatus::Stopped);

        store.write(state::PROFILE, "test").unwrap();
        let restored = restored_session(&store);
        assert_eq!(restored.status, SessionStatus::Running);
        assert_eq!(restored.started_ms, None);
    }

    fn test_engine(dir: &Path) -> Arc<Mutex<Engine>> {
        let env = paths::Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("test".into()),
        };
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let paths = Paths::discover(Some("test"), env).unwrap();
        Arc::new(Mutex::new(Engine::new(
            paths,
            Profile::template(),
            Hyprland::process(),
        )))
    }

    fn touch(dir: &Path, name: &str, age_secs: u64) {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age_secs);
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// The delete must run on the captured snapshot while another thread holds
    /// the engine lock: that is what keeps the observer and keybind RPCs live.
    #[test]
    fn worlds_delete_runs_without_the_engine_lock() {
        let dir = tempfile::tempdir().unwrap();
        let engine = test_engine(dir.path());
        let mc = dir.path().join("mc");
        let saves = mc.join("saves");
        touch(&saves, "world old", 300);
        touch(&saves, "world new", 100);
        lock(&engine)
            .store
            .set_minecraft_root(mc.to_str().unwrap())
            .unwrap();

        let snapshot = EngineSnapshot::capture(&engine);

        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let holder = {
            let engine = Arc::clone(&engine);
            std::thread::spawn(move || {
                let _guard = lock(&engine);
                locked_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            })
        };
        locked_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("engine lock was not released before the delete");

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let deleter = std::thread::spawn(move || {
            let result = worlds::delete(
                &snapshot.paths,
                &snapshot.profile,
                &snapshot.store,
                "^world ",
                1,
                None,
            );
            let _ = done_tx.send(());
            result
        });
        let finished = done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        let deleted = deleter.join().unwrap().unwrap();

        assert!(finished, "worlds::delete waited for the engine lock");
        assert_eq!(deleted, vec!["world old"]);
        assert!(saves.join("world new").is_dir());
    }
}
