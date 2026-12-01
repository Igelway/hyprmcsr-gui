use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fs2::FileExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, Notify};
use tracing::{debug, info, warn};

use hyprmcsr_core::commands::{ChildEnv, SpawnedProgram};
use hyprmcsr_core::config::{self, LauncherBackend, Profile};
use hyprmcsr_core::hyprland::Hyprland;
use hyprmcsr_core::mcsrlauncher::{self, McsrContext};
use hyprmcsr_core::observer::{spawn_observer, Engine, ObserverHandle};
use hyprmcsr_core::paths::{self, Paths};
use hyprmcsr_core::prism::PrismContext;
use hyprmcsr_core::{audio, binds, deps, jars, modes, session, version, worlds, Error, Result};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("daemon is not reachable at {0}")]
    Unreachable(PathBuf),
    #[error("daemon RPC {method} failed ({code}): {message}")]
    Rpc {
        method: String,
        code: i32,
        message: String,
        kind: Option<String>,
    },
    #[error("daemon protocol error: {0}")]
    Protocol(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("daemon start failed: {0}")]
    Start(String),
}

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
    started_ms: u128,
}

static CONNECTION_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
struct SessionInfo {
    status: &'static str,
    started_ms: Option<u128>,
}

impl Default for SessionInfo {
    fn default() -> Self {
        Self {
            status: "stopped",
            started_ms: None,
        }
    }
}

impl Shared {
    fn emit(&self, method: &str, params: Value) {
        let _ = self
            .events
            .send(json!({ "method": method, "params": params }));
    }

    fn session_json(&self) -> Value {
        let session = lock(&self.session).clone();
        json!({ "status": session.status, "startedMs": session.started_ms })
    }

    fn profile(&self) -> Profile {
        lock(&self.engine).profile().clone()
    }
}

#[derive(Debug)]
struct RpcError {
    code: i32,
    message: String,
    kind: Option<String>,
}

impl RpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            kind: None,
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }

    fn method(message: impl Into<String>) -> Self {
        Self::new(-32601, message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(-32603, message)
    }
}

impl From<Error> for RpcError {
    fn from(error: Error) -> Self {
        Self {
            code: error.rpc_code(),
            message: error.to_string(),
            kind: Some(error.kind().to_string()),
        }
    }
}

impl From<serde_json::Error> for RpcError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error.to_string())
    }
}

impl From<ClientError> for RpcError {
    fn from(error: ClientError) -> Self {
        Self::new(-32603, error.to_string())
    }
}

pub async fn serve(paths: Paths) -> Result<()> {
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
    let engine = Arc::new(Mutex::new(Engine::new(paths.clone(), profile, hypr)));
    let (events, _) = broadcast::channel(256);
    let shared = Shared {
        paths: paths.clone(),
        engine,
        events,
        shutdown: Arc::new(Notify::new()),
        session: Arc::new(Mutex::new(SessionInfo::default())),
        lease: Arc::new(Mutex::new(None)),
        installed_binds: Arc::new(Mutex::new(Vec::new())),
        started: Instant::now(),
        started_ms: now_millis(),
    };

    let observer = start_observer_thread(&shared);
    info!(socket = %socket.display(), pid, "daemon listening");

    loop {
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
            _ = shared.shutdown.notified() => break,
        }
    }

    shutdown(&shared, observer, pid, &socket).await;
    Ok(())
}

async fn shutdown(shared: &Shared, observer: ObserverHandle, pid: u32, socket: &Path) {
    info!("daemon shutting down");
    {
        let mut engine = lock(&shared.engine);
        engine.set_observing(false);
    }
    observer.stop();
    let running = lock(&shared.session).status == "running";
    if running {
        let mut engine = lock(&shared.engine);
        if engine.reload_profile().is_ok() {
            let profile = engine.profile().clone();
            let paths = engine.paths.clone();
            let store = engine.store.clone();
            if let Err(err) = session::destroy(&paths, &profile, &engine.hypr, &store, Some(pid)) {
                warn!(%err, "could not destroy session on shutdown");
            }
        }
        lock(&shared.session).status = "stopped";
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
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let write_tx = tx.clone();

    let writer = tokio::spawn(async move {
        let mut writer = write_half;
        let mut rx = rx;
        while let Some(line) = rx.recv().await {
            if writer.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if !line.ends_with('\n') && writer.write_all(b"\n").await.is_err() {
                break;
            }
            let _ = writer.flush().await;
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
                    if event_tx.send(notification.to_string()).is_err() {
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
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {err}") }
            }),
            Ok(value) => {
                let id = value.get("id").cloned().unwrap_or(Value::Null);
                let method = value
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let params = value.get("params").cloned().unwrap_or(Value::Null);
                let shared_for_task = shared.clone();
                let result = tokio::task::spawn_blocking(move || {
                    dispatch(&shared_for_task, connection_id, &method, &params)
                })
                .await
                .unwrap_or_else(|err| Err(RpcError::internal(format!("task failed: {err}"))));
                match result {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": err.code,
                            "message": err.message,
                            "data": { "kind": err.kind }
                        }
                    }),
                }
            }
        };
        if write_tx.send(response.to_string()).is_err() {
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
    if lock(&shared.session).status != "running" {
        return;
    }
    let mut engine = lock(&shared.engine);
    if engine.reload_profile().is_err() {
        return;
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
        session.status = "stopped";
        session.started_ms = None;
    }
    shared.emit(
        "event.session",
        json!({ "state": "stopped", "reason": "lease-closed" }),
    );
}

fn refresh_installed_binds(shared: &Shared) -> std::result::Result<Value, RpcError> {
    if lock(&shared.session).status != "running" {
        return Ok(json!({ "refreshed": false, "reason": "no running session" }));
    }
    let engine = lock(&shared.engine);
    let profile = engine.profile().clone();
    let binary = session::binary_path();
    let old = std::mem::take(&mut *lock(&shared.installed_binds));
    for key in old {
        if let Err(err) = engine.hypr.unbind(&key) {
            debug!(%err, key, "could not remove old bind");
        }
    }
    let report = binds::install_binds(&engine.hypr, &profile, &binary, &shared.paths.profile)
        .map_err(RpcError::from)?;
    let keys = binds::planned_binds(&profile, &binary, &shared.paths.profile)
        .into_iter()
        .map(|plan| plan.key)
        .collect::<Vec<_>>();
    *lock(&shared.installed_binds) = keys;
    Ok(json!({
        "refreshed": true,
        "applied": report.applied,
        "errors": report.errors,
    }))
}

fn dispatch(
    shared: &Shared,
    connection_id: u64,
    method: &str,
    params: &Value,
) -> std::result::Result<Value, RpcError> {
    // Pick up profile edits made outside the daemon (advanced JSON, scripts,
    // a mode rename performed by the user). The cached profile is kept when the
    // file is temporarily invalid or mid-write.
    if let Ok(profile) = config::load_profile(&shared.paths) {
        lock(&shared.engine).set_profile(profile);
    }
    match method {
        "version" => Ok(serde_json::to_value(version::information()).unwrap_or(Value::Null)),
        "daemon.status" => Ok(json!({
            "pid": std::process::id(),
            "profile": shared.paths.profile,
            "socket": shared.paths.socket_path().display().to_string(),
            "startedMs": shared.started_ms,
            "uptimeMs": shared.started.elapsed().as_millis(),
            "observing": lock(&shared.engine).observing(),
            "session": shared.session_json(),
            "lease": lock(&shared.lease).is_some(),
            "protocol": version::PROTOCOL,
        })),
        "daemon.stop" => {
            shared.shutdown.notify_waiters();
            Ok(json!({ "stopping": true }))
        }
        "status" => {
            let engine = lock(&shared.engine);
            let status = engine.status(SystemTime::now()).map_err(RpcError::from)?;
            Ok(json!({
                "profile": shared.paths.profile,
                "session": shared.session_json(),
                "liveState": live_json(&status.live),
                "mode": status.mode,
                "availableModes": modes::available_modes(engine.profile()),
                "bindsEnabled": status.binds_enabled,
                "window": {
                    "address": status.snapshot.window_address,
                    "exists": null,
                },
                "minecraftRoot": status.snapshot.minecraft_root,
                "instanceId": status.snapshot.prism_instance_id,
                "observer": { "observing": status.observing, "source": status.source_path },
                "wallLockMs": hyprmcsr_core::state_machine::wall_lock_from_env().as_millis(),
            }))
        }
        "profiles.list" => {
            let names = paths::list_profiles(&shared.paths.env).map_err(RpcError::from)?;
            let default = read_default_profile(shared);
            let mut profiles = Vec::new();
            for name in names {
                let file = shared
                    .paths
                    .config_root
                    .join(format!("{name}.profile.json"));
                let valid = config::load_profile_file(&file).is_ok();
                profiles.push(json!({
                    "name": name,
                    "path": file.display().to_string(),
                    "isCurrent": name == shared.paths.profile,
                    "isDefault": default.as_deref() == Some(name.as_str()),
                    "valid": valid,
                }));
            }
            Ok(json!({ "profiles": profiles, "default": default }))
        }
        "profiles.get" => {
            let name = required_str(params, "name")?;
            let file = shared
                .paths
                .profile_file_for(&name)
                .map_err(RpcError::from)?;
            let profile = config::load_profile_file(&file).map_err(RpcError::from)?;
            let warnings = config::validate_profile(&profile).map_err(RpcError::from)?;
            let value = serde_json::to_value(&profile).map_err(RpcError::from)?;
            Ok(
                json!({ "name": name, "path": file.display().to_string(), "config": value, "warnings": warnings }),
            )
        }
        "profiles.create" => {
            ensure_session_idle(shared, "create a profile")?;
            let name = required_str(params, "name")?;
            paths::validate_profile_name(&name).map_err(RpcError::from)?;
            let target = shared
                .paths
                .profile_file_for(&name)
                .map_err(RpcError::from)?;
            if target.exists() {
                return Err(RpcError::from(Error::Config(format!(
                    "profile {name:?} already exists"
                ))));
            }
            let profile = match optional_str(params, "base") {
                Some(base) => {
                    let base_file = shared
                        .paths
                        .profile_file_for(&base)
                        .map_err(RpcError::from)?;
                    config::load_profile_file(&base_file).map_err(RpcError::from)?
                }
                None => Profile::minimal(),
            };
            let mut named = shared.paths.clone();
            named.profile = name.clone();
            named.profile_file = target.clone();
            config::save_profile(&named, &profile).map_err(RpcError::from)?;
            Ok(json!({ "name": name, "path": target.display().to_string() }))
        }
        "profiles.duplicate" => {
            ensure_session_idle(shared, "duplicate a profile")?;
            let from = required_str(params, "from")?;
            let to = required_str(params, "to")?;
            paths::validate_profile_name(&to).map_err(RpcError::from)?;
            let source = shared
                .paths
                .profile_file_for(&from)
                .map_err(RpcError::from)?;
            let target = shared.paths.profile_file_for(&to).map_err(RpcError::from)?;
            if target.exists() {
                return Err(RpcError::from(Error::Config(format!(
                    "profile {to:?} already exists"
                ))));
            }
            let raw = config::load_raw(&source).map_err(RpcError::from)?;
            let parsed: Profile = serde_json::from_value(raw.clone())
                .map_err(|err| RpcError::from(Error::Config(format!("invalid profile: {err}"))))?;
            config::validate_profile(&parsed).map_err(RpcError::from)?;
            let mut bytes = serde_json::to_vec_pretty(&raw)
                .map_err(|err| RpcError::internal(err.to_string()))?;
            bytes.push(b'\n');
            config::atomic_write(&target, &bytes).map_err(RpcError::from)?;
            Ok(json!({ "name": to, "path": target.display().to_string() }))
        }
        "profiles.delete" => {
            ensure_session_idle(shared, "delete a profile")?;
            let name = required_str(params, "name")?;
            if name == shared.paths.profile {
                return Err(RpcError::from(Error::Config(
                    "cannot delete the active profile".to_string(),
                )));
            }
            let file = shared
                .paths
                .profile_file_for(&name)
                .map_err(RpcError::from)?;
            fs::remove_file(&file)
                .map_err(|source| RpcError::from(Error::Write { path: file, source }))?;
            Ok(json!({ "deleted": true }))
        }
        "profiles.default" => {
            ensure_session_idle(shared, "change the default profile")?;
            let name = required_str(params, "name")?;
            paths::validate_profile_name(&name).map_err(RpcError::from)?;
            let file = shared.paths.config_root.join(".default-profile");
            config::atomic_write(&file, format!("{name}\n").as_bytes()).map_err(RpcError::from)?;
            Ok(json!({ "default": name }))
        }
        "config.validate" => {
            let file = match optional_str(params, "name") {
                Some(name) => shared
                    .paths
                    .profile_file_for(&name)
                    .map_err(RpcError::from)?,
                None => shared.paths.profile_file.clone(),
            };
            match config::load_profile_file(&file) {
                Ok(profile) => match config::validate_profile(&profile) {
                    Ok(warnings) => {
                        Ok(json!({ "valid": true, "warnings": warnings, "errors": [] }))
                    }
                    Err(err) => {
                        Ok(json!({ "valid": false, "warnings": [], "errors": [err.to_string()] }))
                    }
                },
                Err(err) => {
                    Ok(json!({ "valid": false, "warnings": [], "errors": [err.to_string()] }))
                }
            }
        }
        "config.validateValue" => {
            let value = params
                .get("value")
                .cloned()
                .ok_or_else(|| RpcError::invalid("missing value"))?;
            match serde_json::from_value::<Profile>(value) {
                Ok(profile) => match config::validate_profile(&profile) {
                    Ok(warnings) => {
                        Ok(json!({ "valid": true, "warnings": warnings, "errors": [] }))
                    }
                    Err(err) => {
                        Ok(json!({ "valid": false, "warnings": [], "errors": [err.to_string()] }))
                    }
                },
                Err(err) => Ok(json!({
                    "valid": false,
                    "warnings": [],
                    "errors": [format!("invalid profile: {err}")],
                })),
            }
        }
        "config.get" => {
            let value = config::get_value(
                &shared.paths,
                optional_str(params, "name").as_deref(),
                optional_str(params, "path").as_deref(),
            )
            .map_err(RpcError::from)?;
            Ok(json!({ "value": value }))
        }
        "config.set" => {
            ensure_session_idle(shared, "edit the profile")?;
            let path = required_str(params, "path")?;
            let value = params
                .get("value")
                .cloned()
                .ok_or_else(|| RpcError::invalid("missing value"))?;
            let name = optional_str(params, "name");
            let value = config::set_value(&shared.paths, name.as_deref(), &path, value)
                .map_err(RpcError::from)?;
            if name.is_none() || name.as_deref() == Some(shared.paths.profile.as_str()) {
                let mut engine = lock(&shared.engine);
                if let Ok(profile) = config::load_profile(&shared.paths) {
                    engine.set_profile(profile);
                }
                drop(engine);
                if path == "binds"
                    || path.starts_with("binds.")
                    || path == "modeSwitch"
                    || path.starts_with("modeSwitch.")
                {
                    let refresh = refresh_installed_binds(shared)
                        .unwrap_or_else(|err| json!({ "refreshed": false, "error": err.message }));
                    return Ok(json!({ "value": value, "refresh": refresh }));
                }
            }
            Ok(json!({ "value": value }))
        }
        "config.replace" => {
            ensure_session_idle(shared, "edit the profile")?;
            let name = optional_str(params, "name");
            let value = params
                .get("value")
                .cloned()
                .ok_or_else(|| RpcError::invalid("missing value"))?;
            let profile: Profile = serde_json::from_value(value.clone())
                .map_err(|err| RpcError::from(Error::Config(format!("invalid profile: {err}"))))?;
            config::validate_profile(&profile).map_err(RpcError::from)?;
            let file = match &name {
                Some(name) => shared
                    .paths
                    .profile_file_for(name)
                    .map_err(RpcError::from)?,
                None => shared.paths.profile_file.clone(),
            };
            let mut bytes = serde_json::to_vec_pretty(&value)
                .map_err(|err| RpcError::internal(err.to_string()))?;
            bytes.push(b'\n');
            config::atomic_write(&file, &bytes).map_err(RpcError::from)?;
            if name.is_none() || name.as_deref() == Some(shared.paths.profile.as_str()) {
                lock(&shared.engine).set_profile(profile);
                let refresh = refresh_installed_binds(shared)
                    .unwrap_or_else(|err| json!({ "refreshed": false, "error": err.message }));
                return Ok(json!({ "value": value, "refresh": refresh }));
            }
            Ok(json!({ "value": value }))
        }
        "instances.list" => {
            let profile = shared.profile();
            match profile.minecraft.launcher() {
                LauncherBackend::Mcsr => {
                    let ctx = McsrContext::resolve(&profile, &shared.paths.env);
                    let instances = mcsrlauncher::list_instances(&ctx);
                    Ok(json!({
                        "launcher": LauncherBackend::Mcsr.as_str(),
                        "base": ctx.base_dir.display().to_string(),
                        "prefix": "",
                        "flatpak": false,
                        "instances": instances,
                    }))
                }
                LauncherBackend::Prism => {
                    let ctx = PrismContext::resolve(&profile, &shared.paths.env);
                    let instances = hyprmcsr_core::prism::list_instances(&ctx);
                    Ok(json!({
                        "launcher": LauncherBackend::Prism.as_str(),
                        "base": ctx.prefix.display().to_string(),
                        "prefix": ctx.prefix.display().to_string(),
                        "flatpak": ctx.flatpak,
                        "instances": instances,
                    }))
                }
            }
        }
        "deps.check" => {
            let report = deps::check(&shared.profile());
            Ok(serde_json::to_value(report).unwrap_or(Value::Null))
        }
        "session.start" => {
            let mut engine = lock(&shared.engine);
            if lock(&shared.session).status == "running" {
                return Err(RpcError::from(Error::Session(
                    "a session is already running".to_string(),
                )));
            }
            *lock(&shared.lease) = None;
            engine.reload_profile().map_err(RpcError::from)?;
            let profile = engine.profile().clone();
            let options = session::StartOptions {
                start_tools: optional_bool(params, "startTools").unwrap_or(true),
                close_prism: optional_bool(params, "closePrism").unwrap_or(false),
            };
            let report = session::start(
                &engine.paths,
                &profile,
                &engine.hypr,
                &engine.store,
                &options,
            )
            .map_err(RpcError::from)?;
            let binary = session::binary_path();
            *lock(&shared.installed_binds) =
                binds::planned_binds(&profile, &binary, &shared.paths.profile)
                    .into_iter()
                    .map(|plan| plan.key)
                    .collect();
            engine.set_observing(report.observe_state);
            if report.observe_state {
                let _ = session::write_observer_pid(&engine.store, std::process::id());
            } else {
                let _ = engine.store.remove(hyprmcsr_core::state::OBSERVE_STATE_PID);
            }
            {
                let mut session = lock(&shared.session);
                session.status = "running";
                session.started_ms = Some(now_millis());
            }
            shared.emit(
                "event.session",
                json!({ "state": "running", "profile": shared.paths.profile }),
            );
            Ok(json!({
                "session": shared.session_json(),
                "warnings": report.warnings,
                "bindsApplied": report.binds_applied,
                "bindsErrors": report.binds_errors,
                "wrapperUpdated": report.wrapper_updated,
                "autolaunch": report.autolaunch,
                "observeState": report.observe_state,
                "monitorsApplied": report.monitors_applied,
            }))
        }
        "session.stop" => {
            let mut engine = lock(&shared.engine);
            engine.reload_profile().map_err(RpcError::from)?;
            let profile = engine.profile().clone();
            engine.set_observing(false);
            let report = session::destroy(
                &engine.paths,
                &profile,
                &engine.hypr,
                &engine.store,
                Some(std::process::id()),
            )
            .map_err(RpcError::from)?;
            {
                let mut session = lock(&shared.session);
                session.status = "stopped";
                session.started_ms = None;
            }
            *lock(&shared.lease) = None;
            lock(&shared.installed_binds).clear();
            shared.emit("event.session", json!({ "state": "stopped" }));
            Ok(
                json!({ "session": shared.session_json(), "warnings": report.warnings, "bindsRemoved": report.binds_removed, "monitorsRestored": report.monitors_restored }),
            )
        }
        "session.lease" => {
            info!(connection_id, "session lease acquired");
            if lock(&shared.session).status != "running" {
                return Err(RpcError::from(Error::Session(
                    "no running session to lease".to_string(),
                )));
            }
            *lock(&shared.lease) = Some(connection_id);
            Ok(json!({ "leased": true, "owner": connection_id, "session": shared.session_json() }))
        }
        "session.status" => Ok(json!({ "session": shared.session_json() })),
        "binds.list" => {
            let profile = shared.profile();
            Ok(json!({
                "toggleBinds": profile.binds.toggle_binds,
                "modeSwitch": profile.binds.mode_switch,
                "custom": profile.binds.custom,
            }))
        }
        "binds.set" => {
            ensure_session_idle(shared, "edit binds")?;
            let kind = required_str(params, "kind")?;
            let key = required_str(params, "key")?;
            let mut profile = shared.profile();
            match kind.as_str() {
                "toggle" => {
                    config::validate_bind_spec(&key).map_err(RpcError::from)?;
                    profile.binds.toggle_binds = Some(key);
                }
                "mode" => {
                    let value = required_str(params, "value")?;
                    config::validate_bind_spec(&value).map_err(RpcError::from)?;
                    profile.binds.mode_switch.insert(key, value);
                }
                "custom" => {
                    config::validate_bind_spec(&key).map_err(RpcError::from)?;
                    let value = params
                        .get("value")
                        .cloned()
                        .ok_or_else(|| RpcError::invalid("missing value"))?;
                    let commands: config::BindCommands =
                        serde_json::from_value(value).map_err(|err| {
                            RpcError::invalid(format!("invalid custom bind value: {err}"))
                        })?;
                    profile.binds.custom.insert(key, commands);
                }
                other => return Err(RpcError::invalid(format!("unknown bind kind {other:?}"))),
            }
            config::validate_profile(&profile).map_err(RpcError::from)?;
            config::save_profile(&shared.paths, &profile).map_err(RpcError::from)?;
            lock(&shared.engine).set_profile(profile.clone());
            shared.emit("event.binds", json!({ "reason": "config-changed" }));
            let refresh = refresh_installed_binds(shared)
                .unwrap_or_else(|err| json!({ "refreshed": false, "error": err.message }));
            Ok(
                json!({ "toggleBinds": profile.binds.toggle_binds, "modeSwitch": profile.binds.mode_switch, "custom": profile.binds.custom, "refresh": refresh }),
            )
        }
        "binds.remove" => {
            ensure_session_idle(shared, "edit binds")?;
            let kind = required_str(params, "kind")?;
            let key = optional_str(params, "key").unwrap_or_default();
            let mut profile = shared.profile();
            match kind.as_str() {
                "toggle" => profile.binds.toggle_binds = None,
                "mode" => {
                    profile.binds.mode_switch.remove(&key);
                }
                "custom" => {
                    profile.binds.custom.remove(&key);
                }
                other => return Err(RpcError::invalid(format!("unknown bind kind {other:?}"))),
            }
            config::validate_profile(&profile).map_err(RpcError::from)?;
            config::save_profile(&shared.paths, &profile).map_err(RpcError::from)?;
            lock(&shared.engine).set_profile(profile.clone());
            shared.emit("event.binds", json!({ "reason": "config-changed" }));
            let refresh = refresh_installed_binds(shared)
                .unwrap_or_else(|err| json!({ "refreshed": false, "error": err.message }));
            Ok(
                json!({ "toggleBinds": profile.binds.toggle_binds, "modeSwitch": profile.binds.mode_switch, "custom": profile.binds.custom, "refresh": refresh }),
            )
        }
        "binds.toggle" => {
            let enabled = optional_bool(params, "enabled");
            let mut engine = lock(&shared.engine);
            let outcome = engine.toggle_binds(enabled).map_err(RpcError::from)?;
            shared.emit(
                "event.binds",
                json!({ "enabled": outcome.enabled, "reason": "toggle" }),
            );
            Ok(json!({ "enabled": outcome.enabled, "changed": outcome.changed }))
        }
        "binds.custom" => {
            let key = required_str(params, "key")?;
            let mut engine = lock(&shared.engine);
            let ran = engine.custom_bind(&key).map_err(RpcError::from)?;
            Ok(json!({ "ran": ran, "key": key }))
        }
        "mode.get" => {
            let engine = lock(&shared.engine);
            let mode = engine.store.current_mode().map_err(RpcError::from)?;
            Ok(json!({ "mode": mode, "available": modes::available_modes(engine.profile()) }))
        }
        "mode.set" => {
            let requested = required_str(params, "mode")?;
            let force = optional_bool(params, "force").unwrap_or(false);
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
            Ok(json!({
                "previous": outcome.previous,
                "mode": outcome.next,
                "changed": outcome.changed,
                "blocked": outcome.blocked,
            }))
        }
        "mode.apply" => {
            let requested = required_str(params, "mode")?;
            let mut engine = lock(&shared.engine);
            let outcome = engine
                .apply_mode_exact(&requested)
                .map_err(RpcError::from)?;
            shared.emit(
                "event.mode",
                json!({ "previous": outcome.previous, "mode": outcome.next, "forced": true }),
            );
            Ok(json!({
                "applied": true,
                "previous": outcome.previous,
                "mode": outcome.next,
                "changed": outcome.changed,
            }))
        }
        "state.get" => {
            let engine = lock(&shared.engine);
            let status = engine.status(SystemTime::now()).map_err(RpcError::from)?;
            let raw = status
                .source_path
                .as_deref()
                .and_then(|path| fs::read_to_string(path).ok());
            Ok(json!({
                "liveState": live_json(&status.live),
                "source": status.source_path,
                "raw": raw,
            }))
        }
        "state.watch" | "events.subscribe" => Ok(json!({ "subscribed": true })),
        "observer.start" => {
            let mut engine = lock(&shared.engine);
            engine.reload_profile().map_err(RpcError::from)?;
            engine.set_observing(true);
            let _ = session::write_observer_pid(&engine.store, std::process::id());
            Ok(json!({ "observing": true }))
        }
        "observer.stop" => {
            let mut engine = lock(&shared.engine);
            engine.set_observing(false);
            let _ = engine.store.remove(hyprmcsr_core::state::OBSERVE_STATE_PID);
            Ok(json!({ "observing": false }))
        }
        "monitors.get" => {
            let engine = lock(&shared.engine);
            let profile = engine.profile();
            let config_value = profile
                .monitors
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|err| RpcError::internal(err.to_string()))?;
            let (monitors, error) = match engine.hypr.monitors() {
                Ok(monitors) => (
                    monitors
                        .into_iter()
                        .map(|monitor| {
                            json!({
                                "id": monitor.id,
                                "name": monitor.name,
                                "x": monitor.x,
                                "y": monitor.y,
                                "width": monitor.width,
                                "height": monitor.height,
                                "scale": monitor.scale,
                                "refreshRate": monitor.refresh_rate,
                                "disabled": monitor.disabled,
                                "focused": monitor.focused,
                                "mode": hyprmcsr_core::monitors::monitor_mode(&monitor),
                                "availableModes": monitor.available_modes,
                            })
                        })
                        .collect::<Vec<_>>(),
                    Value::Null,
                ),
                Err(err) => (Vec::new(), Value::String(err.to_string())),
            };
            let saved =
                hyprmcsr_core::monitors::saved_secondary(&engine.store).map_err(RpcError::from)?;
            let layouts =
                hyprmcsr_core::monitors::effective_layouts(&engine.hypr, &engine.store, profile)
                    .ok()
                    .and_then(|layouts| serde_json::to_value(layouts).ok())
                    .unwrap_or(Value::Null);
            Ok(json!({
                "config": config_value,
                "defaults": config::Monitors::defaults(),
                "enabled": profile.monitors.as_ref().is_some_and(|value| value.enabled()),
                "monitors": monitors,
                "layouts": layouts,
                "saved": saved,
                "error": error,
            }))
        }
        "monitors.set" => {
            ensure_session_idle(shared, "edit monitors")?;
            let value = params.get("config").cloned().unwrap_or(Value::Null);
            let monitors: Option<config::Monitors> =
                if value.is_null() {
                    None
                } else {
                    Some(serde_json::from_value(value).map_err(|err| {
                        RpcError::invalid(format!("invalid monitors config: {err}"))
                    })?)
                };
            let mut profile = shared.profile();
            profile.monitors = monitors;
            config::validate_profile(&profile).map_err(RpcError::from)?;
            config::save_profile(&shared.paths, &profile).map_err(RpcError::from)?;
            lock(&shared.engine).set_profile(profile.clone());
            Ok(json!({ "config": profile.monitors }))
        }
        "monitors.apply" => {
            let engine = lock(&shared.engine);
            let profile = engine.profile().clone();
            let report =
                hyprmcsr_core::monitors::apply_start(&engine.hypr, &engine.store, &profile)
                    .map_err(RpcError::from)?;
            Ok(serde_json::to_value(report).unwrap_or(Value::Null))
        }
        "monitors.restore" => {
            let engine = lock(&shared.engine);
            let profile = engine.profile().clone();
            let report =
                hyprmcsr_core::monitors::apply_restore(&engine.hypr, &engine.store, &profile)
                    .map_err(RpcError::from)?;
            Ok(serde_json::to_value(report).unwrap_or(Value::Null))
        }
        "programs.preview" => {
            let command = required_str(params, "command")?;
            let name = optional_str(params, "name").unwrap_or_default();
            let remember_pid = optional_bool(params, "rememberPid").unwrap_or(false);
            let plan = hyprmcsr_core::programs::preview(&name, &command, remember_pid)
                .map_err(RpcError::from)?;
            Ok(serde_json::to_value(plan).unwrap_or(Value::Null))
        }
        "repositories.add" => {
            let name = required_str(params, "name")?;
            let repository = required_str(params, "repository")?;
            config::validate_repository_name(&name).map_err(RpcError::from)?;
            config::validate_repository_slug(&repository).map_err(RpcError::from)?;
            let mut repos = jars::ensure_repositories(&shared.paths).map_err(RpcError::from)?;
            if repository_key(&repos.jar, &name).is_some() {
                return Err(RpcError::from(Error::Config(format!(
                    "repository {name:?} already exists"
                ))));
            }
            repos.jar.insert(name, repository);
            config::save_repositories(&shared.paths, &repos).map_err(RpcError::from)?;
            Ok(json!({ "repositories": repos.jar }))
        }
        "repositories.update" => {
            let original = required_str(params, "name")?;
            let new_name = optional_str(params, "newName").unwrap_or_else(|| original.clone());
            let repository = required_str(params, "repository")?;
            config::validate_repository_name(&new_name).map_err(RpcError::from)?;
            config::validate_repository_slug(&repository).map_err(RpcError::from)?;
            let mut repos = jars::ensure_repositories(&shared.paths).map_err(RpcError::from)?;
            let Some(key) = repository_key(&repos.jar, &original) else {
                return Err(RpcError::from(Error::Config(format!(
                    "repository {original:?} does not exist"
                ))));
            };
            if let Some(existing) = repository_key(&repos.jar, &new_name) {
                if existing != key {
                    return Err(RpcError::from(Error::Config(format!(
                        "repository {new_name:?} already exists"
                    ))));
                }
            }
            repos.jar.remove(&key);
            repos.jar.insert(new_name, repository);
            config::save_repositories(&shared.paths, &repos).map_err(RpcError::from)?;
            Ok(json!({ "repositories": repos.jar }))
        }
        "repositories.remove" => {
            let name = required_str(params, "name")?;
            let mut repos = jars::ensure_repositories(&shared.paths).map_err(RpcError::from)?;
            let Some(key) = repository_key(&repos.jar, &name) else {
                return Err(RpcError::from(Error::Config(format!(
                    "repository {name:?} does not exist"
                ))));
            };
            repos.jar.remove(&key);
            config::save_repositories(&shared.paths, &repos).map_err(RpcError::from)?;
            Ok(json!({ "repositories": repos.jar }))
        }
        "jars.list" => {
            let profile = shared.profile();
            let repos = jars::ensure_repositories(&shared.paths).map_err(RpcError::from)?;
            let dir = jars::jars_dir(&shared.paths, &profile).map_err(RpcError::from)?;
            let installed: Vec<String> = fs::read_dir(&dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|entry| entry.file_name().to_str().map(ToOwned::to_owned))
                        .filter(|name| name.ends_with(".jar"))
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({ "repositories": repos.jar, "installed": installed }))
        }
        "jars.run" => {
            let name = required_str(params, "name")?;
            let args: Vec<String> = params
                .get("args")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let profile = shared.profile();
            let (jar, _key) =
                jars::ensure_jar(&shared.paths, &profile, &name).map_err(RpcError::from)?;
            let workdir = jars::workdir(&shared.paths);
            fs::create_dir_all(&workdir).map_err(|source| {
                RpcError::from(Error::Write {
                    path: workdir.clone(),
                    source,
                })
            })?;
            let mut child_args = vec!["-jar".to_string(), jar.display().to_string()];
            child_args.extend(args);
            let env = ChildEnv::from_state(
                &shared.paths,
                &lock(&shared.engine).store.snapshot().unwrap_or_default(),
            );
            let spawned: SpawnedProgram = hyprmcsr_core::commands::spawn_detached(
                "java",
                &child_args,
                &env,
                Some(&workdir),
                None,
                true,
            )
            .map_err(RpcError::from)?;
            Ok(json!({ "pid": spawned.pid, "jar": jar.display().to_string() }))
        }
        "audio.status" => {
            let status = audio::status(&shared.paths.env).map_err(RpcError::from)?;
            Ok(serde_json::to_value(status).unwrap_or(Value::Null))
        }
        "audio.enable" => {
            let target = optional_str(params, "target");
            let status =
                audio::enable(&shared.paths.env, target.as_deref()).map_err(RpcError::from)?;
            Ok(serde_json::to_value(status).unwrap_or(Value::Null))
        }
        "audio.disable" => {
            let status = audio::disable(&shared.paths.env).map_err(RpcError::from)?;
            Ok(serde_json::to_value(status).unwrap_or(Value::Null))
        }
        "wrapper.configure" => {
            let close = optional_bool(params, "closeIfRunning").unwrap_or(false);
            let mut engine = lock(&shared.engine);
            engine.reload_profile().map_err(RpcError::from)?;
            let profile = engine.profile().clone();
            let binary = session::binary_path();
            match profile.minecraft.launcher() {
                LauncherBackend::Mcsr => {
                    let outcome = mcsrlauncher::configure_wrapper(&engine.paths, &profile, &binary)
                        .map_err(RpcError::from)?;
                    Ok(json!({
                        "updated": outcome.updated,
                        "warning": outcome.warning,
                    }))
                }
                LauncherBackend::Prism => {
                    let ctx = PrismContext::resolve(&profile, &engine.paths.env);
                    let updated = hyprmcsr_core::prism::configure_wrapper(
                        &engine.paths,
                        &profile,
                        &ctx,
                        &engine.hypr,
                        &binary,
                        close,
                    )
                    .map_err(RpcError::from)?;
                    Ok(json!({ "updated": updated }))
                }
            }
        }
        "worlds.delete" => {
            let pattern = required_str(params, "regex")?;
            let keep = params
                .get("keep")
                .and_then(Value::as_u64)
                .ok_or_else(|| RpcError::invalid("missing keep"))? as usize;
            let root = match optional_str(params, "minecraftRoot") {
                Some(root) => PathBuf::from(root),
                None => {
                    let profile;
                    let paths;
                    let stored;
                    {
                        let engine = lock(&shared.engine);
                        profile = engine.profile().clone();
                        paths = engine.paths.clone();
                        stored = engine
                            .store
                            .read(hyprmcsr_core::state::MINECRAFT_ROOT)
                            .map_err(RpcError::from)?
                            .filter(|value| !value.is_empty());
                    }
                    if let Some(root) = stored {
                        PathBuf::from(root)
                    } else {
                        let ids = hyprmcsr_core::prism::resolve_instance_ids(&paths, &profile)
                            .map_err(RpcError::from)?;
                        let ctx = PrismContext::resolve(&profile, &paths.env);
                        ids.first()
                            .map(|id| ctx.minecraft_root(id))
                            .ok_or_else(|| {
                                RpcError::from(Error::WorldCleanup(
                                    "minecraft_root is not set; start a session first".to_string(),
                                ))
                            })?
                    }
                }
            };
            let deleted =
                worlds::delete_old_worlds(&root, &pattern, keep).map_err(RpcError::from)?;
            Ok(json!({ "deleted": deleted }))
        }
        "log.tail" => {
            let file = required_str(params, "file")?;
            let lines = params.get("lines").and_then(Value::as_u64).unwrap_or(200) as usize;
            let log_dir = shared.paths.log_dir().map_err(RpcError::from)?;
            let name = Path::new(&file)
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| RpcError::invalid("invalid log file"))?;
            let content = fs::read_to_string(log_dir.join(name)).unwrap_or_default();
            let collected: Vec<&str> = content.lines().rev().take(lines).collect();
            let collected: Vec<&str> = collected.into_iter().rev().collect();
            Ok(json!({ "lines": collected }))
        }
        other => Err(RpcError::method(format!("unknown method {other:?}"))),
    }
}

fn live_json(live: &hyprmcsr_core::observer::LiveStatus) -> Value {
    json!({
        "source": live.source,
        "world": live.world,
        "screen": live.screen,
        "pause": live.pause,
        "legacy": live.legacy,
        "wallLockActive": live.wall_lock_active,
        "modifiedMs": live.modified_ms,
    })
}

fn required_str(params: &Value, key: &str) -> std::result::Result<String, RpcError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| RpcError::invalid(format!("missing string parameter {key:?}")))
}

fn optional_str(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn optional_bool(params: &Value, key: &str) -> Option<bool> {
    params.get(key).and_then(Value::as_bool)
}

fn repository_key(
    repositories: &std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<String> {
    repositories
        .keys()
        .find(|key| key.eq_ignore_ascii_case(name))
        .cloned()
}

fn read_default_profile(shared: &Shared) -> Option<String> {
    fs::read_to_string(shared.paths.config_root.join(".default-profile"))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn ensure_session_idle(shared: &Shared, action: &str) -> std::result::Result<(), RpcError> {
    if lock(&shared.session).status == "running" {
        return Err(RpcError::from(Error::Config(format!(
            "cannot {action} while a session is running; stop the session first"
        ))));
    }
    Ok(())
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn simple_hash(raw: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    raw.hash(&mut hasher);
    hasher.finish()
}

// ---------------------------------------------------------------------------
// Client helpers used by the CLI

pub fn call(
    socket: &Path,
    method: &str,
    params: Value,
    timeout: Duration,
) -> std::result::Result<Value, ClientError> {
    let stream = std::os::unix::net::UnixStream::connect(socket)
        .map_err(|_| ClientError::Unreachable(socket.to_path_buf()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let mut writer = stream.try_clone()?;
    writer.write_all(request.to_string().as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            return Err(ClientError::Protocol("empty response".to_string()));
        }
        let response: Value = serde_json::from_str(line.trim())?;
        // Server events are interleaved with responses; skip notifications.
        if response.get("id").is_none() && response.get("method").is_some() {
            continue;
        }
        if let Some(error) = response.get("error") {
            return Err(ClientError::Rpc {
                method: method.to_string(),
                code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603) as i32,
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_string(),
                kind: error
                    .get("data")
                    .and_then(|data| data.get("kind"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            });
        }
        return Ok(response.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// Holds a connection open for the lifetime of a foreground `hyprmcsr run`.
/// If the client dies (including SIGKILL), the daemon sees EOF and destroys the
/// session when `autoDestroyOnExit` is true.
pub struct Lease {
    stream: std::os::unix::net::UnixStream,
    stop: Arc<AtomicBool>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

pub fn acquire_lease(socket: &Path, timeout: Duration) -> std::result::Result<Lease, ClientError> {
    let stream = std::os::unix::net::UnixStream::connect(socket)
        .map_err(|_| ClientError::Unreachable(socket.to_path_buf()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session.lease",
        "params": {},
    });
    let mut writer = stream.try_clone()?;
    writer.write_all(request.to_string().as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;

    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            return Err(ClientError::Protocol("empty lease response".to_string()));
        }
        let response: Value = serde_json::from_str(line.trim())?;
        if response.get("id").is_none() && response.get("method").is_some() {
            continue;
        }
        if let Some(error) = response.get("error") {
            return Err(ClientError::Rpc {
                method: "session.lease".to_string(),
                code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603) as i32,
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_string(),
                kind: error
                    .get("data")
                    .and_then(|data| data.get("kind"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            });
        }
        break;
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let drain = stream.try_clone()?;
    drain.set_read_timeout(Some(Duration::from_millis(200)))?;
    let _ = std::thread::Builder::new()
        .name("hyprmcsr-lease".to_string())
        .spawn(move || {
            let mut reader = BufReader::new(drain);
            let mut line = String::new();
            while !stop_thread.load(Ordering::SeqCst) {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue
                    }
                    Err(_) => break,
                }
            }
        });
    Ok(Lease { stream, stop })
}

pub fn is_running(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

/// Starts a daemon as a detached child of the current binary when the socket
/// is not answering. Polls until the socket accepts connections.
pub fn ensure_daemon(paths: &Paths, timeout: Duration) -> std::result::Result<(), ClientError> {
    let exe = std::env::current_exe()
        .map_err(|err| ClientError::Start(format!("cannot locate executable: {err}")))?;
    ensure_daemon_with(&exe, paths, timeout)
}

pub fn ensure_daemon_with(
    exe: &Path,
    paths: &Paths,
    timeout: Duration,
) -> std::result::Result<(), ClientError> {
    let socket = paths.socket_path();
    if is_running(&socket) {
        return Ok(());
    }
    let log_dir = paths
        .log_dir()
        .map_err(|err| ClientError::Start(err.to_string()))?;
    fs::create_dir_all(&log_dir)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_dir.join("daemon.log"))?;
    let stderr = log.try_clone()?;
    let mut command = Command::new(exe);
    command
        .arg("__daemon")
        .env("HYPRMCSR_PROFILE", &paths.profile)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(stderr);
    // SAFETY: setsid is async-signal-safe and has no preconditions.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let _child = command
        .spawn()
        .map_err(|err| ClientError::Start(format!("cannot spawn daemon: {err}")))?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if is_running(&socket) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(ClientError::Unreachable(socket))
}

pub fn stop(socket: &Path, timeout: Duration) -> std::result::Result<(), ClientError> {
    call(socket, "daemon.stop", json!({}), timeout)?;
    let deadline = Instant::now() + timeout.max(Duration::from_secs(5));
    while Instant::now() < deadline {
        if !is_running(socket) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub async fn serve_default() -> Result<()> {
    let env = paths::Env::from_process();
    let paths = Paths::discover(None, env)?;
    serve(paths).await
}

pub fn spawn_blocking_server(paths: Paths) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::Daemon(format!("cannot create runtime: {err}")))?;
    runtime.block_on(serve(paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable() {
        assert_eq!(simple_hash("abc"), simple_hash("abc"));
        assert_ne!(simple_hash("abc"), simple_hash("abd"));
    }
}
