use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::paths::Paths;
use crate::protocol::Request;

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

fn wire_request(request: &Request) -> std::result::Result<Value, ClientError> {
    let mut value = serde_json::to_value(request)?;
    let Some(object) = value.as_object_mut() else {
        return Err(ClientError::Protocol(
            "request is not an object".to_string(),
        ));
    };
    object.insert("jsonrpc".to_string(), json!("2.0"));
    object.insert("id".to_string(), json!(1));
    if !object.contains_key("params") {
        object.insert("params".to_string(), json!({}));
    }
    Ok(value)
}

pub fn call(
    socket: &Path,
    request: &Request,
    timeout: Duration,
) -> std::result::Result<Value, ClientError> {
    let stream = std::os::unix::net::UnixStream::connect(socket)
        .map_err(|_| ClientError::Unreachable(socket.to_path_buf()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = wire_request(request)?;
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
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
                method: method.clone(),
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

/// Sends a typed request and decodes the JSON result into a typed response.
pub fn request<T: DeserializeOwned>(
    socket: &Path,
    request: &Request,
    timeout: Duration,
) -> std::result::Result<T, ClientError> {
    let value = call(socket, request, timeout)?;
    Ok(serde_json::from_value(value)?)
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
    let request = wire_request(&Request::SessionLease {})?;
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
    call(socket, &Request::DaemonStop {}, timeout)?;
    let deadline = Instant::now() + timeout.max(Duration::from_secs(5));
    while Instant::now() < deadline {
        if !is_running(socket) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
