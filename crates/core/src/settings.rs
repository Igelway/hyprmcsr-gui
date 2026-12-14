use serde_json::Value;

use crate::binds;
use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::modes;
use crate::observer::Engine;
use crate::protocol::ConfigValue;
use crate::session;

pub fn set(
    engine: &mut Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
    path: &str,
    value: Value,
    name: Option<&str>,
) -> Result<ConfigValue> {
    session::ensure_idle(session_running, "edit the profile")?;
    let paths = engine.paths.clone();
    let value = config::set_value(&paths, name, path, value)?;
    if !is_active(&paths.profile, name) {
        return Ok(ConfigValue {
            value,
            refresh: None,
        });
    }
    if let Ok(profile) = config::load_profile(&paths) {
        engine.set_profile(profile);
    }
    if projector_related(path) {
        modes::refresh_projector(&engine.hypr, &engine.store, engine.profile());
    }
    let refresh = if binds_related(path) {
        Some(binds::refresh(engine, session_running, installed_binds))
    } else {
        None
    };
    Ok(ConfigValue { value, refresh })
}

pub fn replace(
    engine: &mut Engine,
    session_running: bool,
    installed_binds: &mut Vec<String>,
    value: Value,
    name: Option<&str>,
) -> Result<ConfigValue> {
    session::ensure_idle(session_running, "edit the profile")?;
    let profile: Profile = serde_json::from_value(value.clone())
        .map_err(|err| Error::Config(format!("invalid profile: {err}")))?;
    config::validate_profile(&profile)?;
    let paths = engine.paths.clone();
    let file = match name {
        Some(name) => paths.profile_file_for(name)?,
        None => paths.profile_file.clone(),
    };
    let mut bytes = serde_json::to_vec_pretty(&value)
        .map_err(|err| Error::Config(format!("cannot serialize profile: {err}")))?;
    bytes.push(b'\n');
    config::atomic_write(&file, &bytes)?;
    if !is_active(&paths.profile, name) {
        return Ok(ConfigValue {
            value,
            refresh: None,
        });
    }
    engine.set_profile(profile);
    modes::refresh_projector(&engine.hypr, &engine.store, engine.profile());
    let refresh = Some(binds::refresh(engine, session_running, installed_binds));
    Ok(ConfigValue { value, refresh })
}

fn is_active(profile: &str, name: Option<&str>) -> bool {
    name.is_none() || name == Some(profile)
}

fn binds_related(path: &str) -> bool {
    path == "binds"
        || path.starts_with("binds.")
        || path == "modeSwitch"
        || path.starts_with("modeSwitch.")
}

fn projector_related(path: &str) -> bool {
    path == "projector"
        || path.starts_with("projector.")
        || path == "modeSwitch"
        || path.starts_with("modeSwitch.")
}
