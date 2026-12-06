use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{Error, Result};

pub const DEFAULT_PROFILE: &str = "default";

#[derive(Debug, Clone, Default)]
pub struct Env {
    pub config_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub runtime_dir: Option<PathBuf>,
    pub cache_home: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
    pub uid: u32,
    pub profile: Option<String>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self {
            config_home: var("XDG_CONFIG_HOME"),
            home: var("HOME"),
            runtime_dir: var("XDG_RUNTIME_DIR"),
            cache_home: var("XDG_CACHE_HOME"),
            data_home: var("XDG_DATA_HOME"),
            uid: uid(),
            profile: var("HYPRMCSR_PROFILE").and_then(|p| p.into_os_string().into_string().ok()),
        }
    }

    pub fn config_root(&self) -> Result<PathBuf> {
        if let Some(root) = &self.config_home {
            return Ok(root.join("hyprmcsr"));
        }
        let home = self
            .home
            .as_ref()
            .ok_or_else(|| Error::MissingHome("HOME or XDG_CONFIG_HOME must be set".to_string()))?;
        Ok(home.join(".config/hyprmcsr"))
    }

    pub fn cache_root(&self) -> Result<PathBuf> {
        if let Some(root) = &self.cache_home {
            return Ok(root.join("hyprmcsr"));
        }
        let home = self
            .home
            .as_ref()
            .ok_or_else(|| Error::MissingHome("HOME or XDG_CACHE_HOME must be set".to_string()))?;
        Ok(home.join(".cache/hyprmcsr"))
    }

    pub fn data_root(&self) -> Result<PathBuf> {
        if let Some(root) = &self.data_home {
            return Ok(root.join("hyprmcsr"));
        }
        let home = self
            .home
            .as_ref()
            .ok_or_else(|| Error::MissingHome("HOME or XDG_DATA_HOME must be set".to_string()))?;
        Ok(home.join(".local/share/hyprmcsr"))
    }

    pub fn home_required(&self) -> Result<&Path> {
        self.home
            .as_deref()
            .ok_or_else(|| Error::MissingHome("HOME is not set".to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub env: Env,
    pub config_root: PathBuf,
    pub profile: String,
    pub profile_file: PathBuf,
    pub repositories_file: PathBuf,
    pub projector_file: PathBuf,
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn discover(profile: Option<&str>, env: Env) -> Result<Self> {
        let profile = profile
            .map(ToOwned::to_owned)
            .or_else(|| env.profile.clone())
            .unwrap_or_else(|| DEFAULT_PROFILE.to_string());
        validate_profile_name(&profile)?;

        let config_root = env.config_root()?;
        fs::create_dir_all(&config_root).map_err(|source| Error::Write {
            path: config_root.clone(),
            source,
        })?;

        let profile_file = config_root.join(format!("{profile}.profile.json"));
        let repositories_file = config_root.join("repositories.json");
        let projector_file = config_root.join("projector.json");
        let state_dir = match state_dir_from_config(&profile_file)? {
            Some(dir) => dir,
            None => default_state_dir(&env, &profile),
        };
        fs::create_dir_all(&state_dir).map_err(|source| Error::Write {
            path: state_dir.clone(),
            source,
        })?;
        let _ = fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o700));

        Ok(Self {
            env,
            config_root,
            profile,
            profile_file,
            repositories_file,
            projector_file,
            state_dir,
        })
    }

    pub fn config_root(env: &Env) -> Result<PathBuf> {
        env.config_root()
    }

    pub fn profile_file_for(&self, name: &str) -> Result<PathBuf> {
        validate_profile_name(name)?;
        Ok(self.config_root.join(format!("{name}.profile.json")))
    }

    pub fn socket_path(&self) -> PathBuf {
        self.state_dir.join("daemon.sock")
    }

    pub fn pid_path(&self) -> PathBuf {
        self.state_dir.join("daemon.pid")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.state_dir.join("daemon.lock")
    }

    pub fn log_dir(&self) -> Result<PathBuf> {
        self.env.cache_root().map(|p| p.join("logs"))
    }

    pub fn download_root(&self, configured: Option<&str>) -> Result<PathBuf> {
        match configured.map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => Ok(expand_tilde(path, &self.env)),
            None => Ok(self.env.data_root()?.join("downloads")),
        }
    }
}

pub fn validate_profile_name(name: &str) -> Result<()> {
    let bytes = name.as_bytes();
    let valid_chars = !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_chars || name == "." || name == ".." {
        return Err(Error::InvalidProfileName(name.to_string()));
    }
    Ok(())
}

pub fn list_profiles(env: &Env) -> Result<Vec<String>> {
    let root = env.config_root()?;
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(Error::Read { path: root, source }),
    };
    let mut profiles = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Error::Read {
            path: root.clone(),
            source,
        })?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".profile.json") else {
            continue;
        };
        if validate_profile_name(stem).is_ok() {
            profiles.push(stem.to_string());
        }
    }
    profiles.sort();
    Ok(profiles)
}

fn state_dir_from_config(profile_file: &Path) -> Result<Option<PathBuf>> {
    let raw = match fs::read_to_string(profile_file) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::Read {
                path: profile_file.to_path_buf(),
                source,
            });
        }
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Ok(None);
    };
    let Some(dir) = value.get("stateDir").and_then(Value::as_str) else {
        return Ok(None);
    };
    let dir = dir.trim();
    if dir.is_empty() {
        return Ok(None);
    }
    Ok(Some(PathBuf::from(dir)))
}

fn default_state_dir(env: &Env, profile: &str) -> PathBuf {
    let base = env
        .runtime_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", env.uid)));
    if base.is_dir() {
        let candidate = base.join("hyprmcsr/profile").join(profile);
        if fs::create_dir_all(&candidate).is_ok() {
            return candidate;
        }
    }
    PathBuf::from(format!("/tmp/hyprmcsr-{}/profile/{}", env.uid, profile))
}

pub fn expand_tilde(path: &str, env: &Env) -> PathBuf {
    if path == "~" {
        return env.home.clone().unwrap_or_else(|| PathBuf::from(path));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = &env.home {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        Env {
            config_home: Some(PathBuf::from("/cfg")),
            home: Some(PathBuf::from("/home/u")),
            runtime_dir: Some(PathBuf::from("/run/user/1000")),
            cache_home: None,
            data_home: None,
            uid: 1000,
            profile: None,
        }
    }

    #[test]
    fn profile_names() {
        assert!(validate_profile_name("default").is_ok());
        assert!(validate_profile_name("ranked.1_2-x").is_ok());
        assert!(validate_profile_name("").is_err());
        assert!(validate_profile_name(".").is_err());
        assert!(validate_profile_name("..").is_err());
        assert!(validate_profile_name("../x").is_err());
        assert!(validate_profile_name("a/b").is_err());
        assert!(validate_profile_name("sp ace").is_err());
    }

    #[test]
    fn tilde_expansion() {
        assert_eq!(expand_tilde("~/x", &env()), PathBuf::from("/home/u/x"));
        assert_eq!(expand_tilde("~", &env()), PathBuf::from("/home/u"));
        assert_eq!(expand_tilde("/abs", &env()), PathBuf::from("/abs"));
    }
}
