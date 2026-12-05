use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::atomic_write;
use crate::error::{Error, Result};
use crate::paths::Paths;

pub const WINDOW_ADDRESS: &str = "window_address";
pub const PRISM_INSTANCE_ID: &str = "prism_instance_id";
pub const MINECRAFT_ROOT: &str = "minecraft_root";
pub const CURRENT_MODE: &str = "current_mode";
pub const BINDS_ENABLED: &str = "binds_enabled";
pub const ORIGINAL_SENSITIVITY: &str = "original_sensitivity";
pub const LAST_MONITOR: &str = "last_monitor";
/// Name of the headless output created for a virtual viewer (Hyprland assigns
/// it, so it has to be remembered between short-lived CLI processes).
pub const VIRTUAL_OUTPUT: &str = "virtual_output";
pub const PROFILE: &str = "profile";
pub const OBSERVE_STATE_PID: &str = "observe_state.pid";

pub const PERSISTENT_FILES: &[&str] = &[WINDOW_ADDRESS, PRISM_INSTANCE_ID, MINECRAFT_ROOT];

#[derive(Debug, Clone, Default)]
pub struct StateSnapshot {
    pub profile: Option<String>,
    pub window_address: Option<String>,
    pub prism_instance_id: Option<String>,
    pub minecraft_root: Option<String>,
    pub current_mode: Option<String>,
    pub binds_enabled: bool,
    pub original_sensitivity: Option<String>,
    pub last_monitor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StateStore {
    dir: PathBuf,
}

impl StateStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn from_paths(paths: &Paths) -> Self {
        Self::new(paths.state_dir.clone())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn read(&self, name: &str) -> Result<Option<String>> {
        read_optional(&self.path(name))
    }

    pub fn write(&self, name: &str, value: &str) -> Result<()> {
        atomic_write(&self.path(name), format!("{value}\n").as_bytes())
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.path(name)) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(Error::Write {
                path: self.path(name),
                source,
            }),
        }
    }

    pub fn snapshot(&self) -> Result<StateSnapshot> {
        Ok(StateSnapshot {
            profile: self.read(PROFILE)?,
            window_address: self.read(WINDOW_ADDRESS)?,
            prism_instance_id: self.read(PRISM_INSTANCE_ID)?,
            minecraft_root: self.read(MINECRAFT_ROOT)?,
            current_mode: self.read(CURRENT_MODE)?,
            binds_enabled: self.binds_enabled()?,
            original_sensitivity: self.read(ORIGINAL_SENSITIVITY)?,
            last_monitor: self.read(LAST_MONITOR)?,
        })
    }

    pub fn binds_enabled(&self) -> Result<bool> {
        Ok(self.read(BINDS_ENABLED)?.as_deref() == Some("1"))
    }

    pub fn set_binds_enabled(&self, enabled: bool) -> Result<()> {
        self.write(BINDS_ENABLED, if enabled { "1" } else { "0" })
    }

    pub fn current_mode(&self) -> Result<String> {
        Ok(self.read(CURRENT_MODE)?.unwrap_or_default())
    }

    pub fn set_current_mode(&self, mode: &str) -> Result<()> {
        self.write(CURRENT_MODE, mode)
    }

    pub fn window_address(&self) -> Result<Option<String>> {
        self.read(WINDOW_ADDRESS)
    }

    pub fn set_window_address(&self, address: &str) -> Result<()> {
        self.write(WINDOW_ADDRESS, address)
    }

    pub fn set_minecraft_root(&self, root: &str) -> Result<()> {
        self.write(MINECRAFT_ROOT, root)
    }

    pub fn set_prism_instance_id(&self, id: &str) -> Result<()> {
        self.write(PRISM_INSTANCE_ID, id)
    }

    pub fn monitor_center(&self, monitor: &str) -> Result<Option<(f64, f64)>> {
        let Some(raw) = self.read(&format!("monitor_center_{monitor}"))? else {
            return Ok(None);
        };
        let mut parts = raw.split_whitespace();
        let x = parts.next().and_then(|v| v.parse::<f64>().ok());
        let y = parts.next().and_then(|v| v.parse::<f64>().ok());
        Ok(match (x, y) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        })
    }

    pub fn set_monitor_center(&self, monitor: &str, x: f64, y: f64) -> Result<()> {
        self.write(&format!("monitor_center_{monitor}"), &format!("{x} {y}"))
    }

    pub fn cache_monitor_centers(&self, centers: &[(String, f64, f64)]) -> Result<()> {
        for (id, x, y) in centers {
            self.set_monitor_center(id, *x, *y)?;
        }
        Ok(())
    }

    pub fn set_last_monitor(&self, monitor: &str) -> Result<()> {
        self.write(LAST_MONITOR, monitor)
    }

    pub fn clear_transient(&self) -> Result<()> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(Error::Read {
                    path: self.dir.clone(),
                    source,
                });
            }
        };
        for entry in entries {
            let entry = entry.map_err(|source| Error::Read {
                path: self.dir.clone(),
                source,
            })?;
            let file_type = entry.file_type().map_err(|source| Error::Read {
                path: entry.path(),
                source,
            })?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if PERSISTENT_FILES.contains(&name) || name.starts_with("daemon.") {
                continue;
            }
            let _ = fs::remove_file(entry.path());
        }
        Ok(())
    }

    pub fn clear_stale_instance_if_missing<F>(&self, exists: F) -> Result<bool>
    where
        F: Fn(&str) -> bool,
    {
        let Some(address) = self.window_address()? else {
            return Ok(false);
        };
        if address.is_empty() || exists(&address) {
            return Ok(false);
        }
        self.remove(WINDOW_ADDRESS)?;
        self.remove(PRISM_INSTANCE_ID)?;
        self.remove(MINECRAFT_ROOT)?;
        Ok(true)
    }
}

pub fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw.trim_end_matches(['\n', '\r']).to_string())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(Error::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

pub fn modified_millis(path: &Path) -> Option<u128> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis())
}

pub fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn age_millis(path: &Path, now: SystemTime) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    match now.duration_since(modified) {
        Ok(age) => Some(age.as_millis().min(i64::MAX as u128) as i64),
        Err(_) => Some(-1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_and_clears_transient() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store.write(WINDOW_ADDRESS, "0xabc").unwrap();
        store.write(PRISM_INSTANCE_ID, "1.16.1").unwrap();
        store.write(MINECRAFT_ROOT, "/mc").unwrap();
        store.set_binds_enabled(true).unwrap();
        store.set_current_mode("tall").unwrap();
        store.set_last_monitor("0").unwrap();
        store.set_monitor_center("0", 12.5, 34.5).unwrap();

        let snap = store.snapshot().unwrap();
        assert_eq!(snap.window_address.as_deref(), Some("0xabc"));
        assert!(snap.binds_enabled);
        assert_eq!(snap.current_mode.as_deref(), Some("tall"));
        assert_eq!(store.monitor_center("0").unwrap(), Some((12.5, 34.5)));

        store.clear_transient().unwrap();
        assert_eq!(store.window_address().unwrap().as_deref(), Some("0xabc"));
        assert!(store.read(PRISM_INSTANCE_ID).unwrap().is_some());
        assert!(store.read(MINECRAFT_ROOT).unwrap().is_some());
        assert!(store.read(CURRENT_MODE).unwrap().is_none());
        assert!(store.read(BINDS_ENABLED).unwrap().is_none());
        assert!(store.read(LAST_MONITOR).unwrap().is_none());
        assert!(store.read("monitor_center_0").unwrap().is_none());
    }

    #[test]
    fn stale_instance_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::new(dir.path());
        store.write(WINDOW_ADDRESS, "0xdead").unwrap();
        store.write(PRISM_INSTANCE_ID, "x").unwrap();
        store.write(MINECRAFT_ROOT, "/mc").unwrap();
        assert!(store.clear_stale_instance_if_missing(|_| false).unwrap());
        assert!(store.window_address().unwrap().is_none());
        assert!(store.read(PRISM_INSTANCE_ID).unwrap().is_none());
    }
}
