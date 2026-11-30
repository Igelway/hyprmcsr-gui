#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use hyprmcsr_core::paths::{Env, Paths};

#[tauri::command]
async fn daemon_call(
    profile: Option<String>,
    method: String,
    params: Value,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut env = Env::from_process();
        if let Some(profile) = profile {
            env.profile = Some(profile);
        }
        let paths = Paths::discover(None, env).map_err(|err| err.to_string())?;
        if !hyprmcsr_daemon::is_running(&paths.socket_path()) {
            let exe = find_cli_binary()?;
            hyprmcsr_daemon::ensure_daemon_with(&exe, &paths, Duration::from_secs(12))
                .map_err(|err| err.to_string())?;
        }
        hyprmcsr_daemon::call(
            &paths.socket_path(),
            &method,
            params,
            Duration::from_secs(120),
        )
        .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("daemon task failed: {err}"))?
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) URLs can be opened".to_string());
    }
    Command::new("xdg-open")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("cannot open browser: {err}"))
}

#[tauri::command]
fn gui_version() -> Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": hyprmcsr_core::version::PROTOCOL,
    })
}

fn find_cli_binary() -> Result<PathBuf, String> {
    if let Ok(path) = std::env::var("HYPRMCSR_BIN") {
        let path = PathBuf::from(path);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    // Prefer a sibling binary from the same build. This keeps `tauri dev` and
    // packaged bundles on the matching daemon version even when an older
    // hyprmcsr is earlier in PATH.
    if let Ok(current) = std::env::current_exe() {
        if let Some(parent) = current.parent() {
            let candidate = parent.join("hyprmcsr");
            if is_executable(&candidate) {
                return Ok(candidate);
            }
            let candidate = parent.join("hyprmcsr-daemon");
            if is_executable(&candidate) {
                return Ok(candidate);
            }
        }
    }
    if let Some(path) = dev_cli_candidate() {
        return Ok(path);
    }
    if let Some(path) = search_path("hyprmcsr") {
        return Ok(path);
    }
    for candidate in ["/usr/bin/hyprmcsr", "/usr/local/bin/hyprmcsr"] {
        let candidate = PathBuf::from(candidate);
        if is_executable(&candidate) {
            return Ok(candidate);
        }
    }
    Err("hyprmcsr CLI not found; set HYPRMCSR_BIN or install hyprmcsr in PATH".to_string())
}

/// When the GUI runs from a Cargo target directory (`tauri dev`), look for the
/// workspace-built CLI before falling back to PATH, which may contain an older
/// installed binary.
fn dev_cli_candidate() -> Option<PathBuf> {
    let current = std::env::current_exe().ok()?;
    let mut dir = current.parent()?;
    if !dir.components().any(|part| part.as_os_str() == "target") {
        return None;
    }
    while let Some(parent) = dir.parent() {
        for relative in ["target/debug/hyprmcsr", "target/release/hyprmcsr"] {
            let candidate = parent.join(relative);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        dir = parent;
    }
    None
}

fn search_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn main() {
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![daemon_call, gui_version, open_url])
        .run(tauri::generate_context!());
    if let Err(err) = result {
        eprintln!("hyprmcsr-gui: {err}");
        std::process::exit(1);
    }
}
