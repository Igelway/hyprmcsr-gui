use std::fs;

use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::paths::{self, Paths};
use crate::protocol::{
    DefaultProfile, DeletedProfile, ProfileDetail, ProfileEntry, ProfilePath, Profiles,
};
use crate::session;

pub fn read_default(paths: &Paths) -> Option<String> {
    fs::read_to_string(paths.config_root.join(".default-profile"))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn list(paths: &Paths) -> Result<Profiles> {
    let names = paths::list_profiles(&paths.env)?;
    let default = read_default(paths);
    let profiles = names
        .into_iter()
        .map(|name| {
            let file = paths.config_root.join(format!("{name}.profile.json"));
            let loaded = config::load_profile_file(&file);
            let valid = loaded.is_ok();
            let color = loaded.ok().and_then(|profile| profile.color);
            ProfileEntry {
                is_current: name == paths.profile,
                is_default: default.as_deref() == Some(name.as_str()),
                name,
                path: file.display().to_string(),
                valid,
                color,
            }
        })
        .collect();
    Ok(Profiles { profiles, default })
}

pub fn get(paths: &Paths, name: &str) -> Result<ProfileDetail> {
    let file = paths.profile_file_for(name)?;
    let profile = config::load_profile_file(&file)?;
    let warnings = config::validate_profile(&profile)?;
    Ok(ProfileDetail {
        name: name.to_string(),
        path: file.display().to_string(),
        config: profile,
        warnings,
    })
}

pub fn create(
    paths: &Paths,
    session_running: bool,
    name: &str,
    base: Option<&str>,
) -> Result<ProfilePath> {
    session::ensure_idle(session_running, "create a profile")?;
    paths::validate_profile_name(name)?;
    let target = paths.profile_file_for(name)?;
    if target.exists() {
        return Err(Error::Config(format!("profile {name:?} already exists")));
    }
    let profile = match base {
        Some(base) => {
            let base_file = paths.profile_file_for(base)?;
            config::load_profile_file(&base_file)?
        }
        None => Profile::minimal(),
    };
    let mut named = paths.clone();
    named.profile = name.to_string();
    named.profile_file = target.clone();
    config::save_profile(&named, &profile)?;
    Ok(ProfilePath {
        name: name.to_string(),
        path: target.display().to_string(),
    })
}

pub fn duplicate(
    paths: &Paths,
    session_running: bool,
    from: &str,
    to: &str,
) -> Result<ProfilePath> {
    session::ensure_idle(session_running, "duplicate a profile")?;
    paths::validate_profile_name(to)?;
    let source = paths.profile_file_for(from)?;
    let target = paths.profile_file_for(to)?;
    if target.exists() {
        return Err(Error::Config(format!("profile {to:?} already exists")));
    }
    let raw = config::load_raw(&source)?;
    let parsed: Profile = serde_json::from_value(raw.clone())
        .map_err(|err| Error::Config(format!("invalid profile: {err}")))?;
    config::validate_profile(&parsed)?;
    let mut bytes = serde_json::to_vec_pretty(&raw)
        .map_err(|err| Error::Config(format!("cannot serialize profile: {err}")))?;
    bytes.push(b'\n');
    config::atomic_write(&target, &bytes)?;
    Ok(ProfilePath {
        name: to.to_string(),
        path: target.display().to_string(),
    })
}

pub fn delete(paths: &Paths, session_running: bool, name: &str) -> Result<DeletedProfile> {
    session::ensure_idle(session_running, "delete a profile")?;
    if name == paths.profile {
        return Err(Error::Config(
            "cannot delete the active profile".to_string(),
        ));
    }
    let file = paths.profile_file_for(name)?;
    fs::remove_file(&file).map_err(|source| Error::Write { path: file, source })?;
    Ok(DeletedProfile { deleted: true })
}

pub fn set_default(paths: &Paths, session_running: bool, name: &str) -> Result<DefaultProfile> {
    session::ensure_idle(session_running, "change the default profile")?;
    paths::validate_profile_name(name)?;
    let file = paths.config_root.join(".default-profile");
    config::atomic_write(&file, format!("{name}\n").as_bytes())?;
    Ok(DefaultProfile {
        default: name.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Env;

    fn fixture() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let env = Env {
            config_home: Some(root.join("cfg")),
            home: Some(root.join("home")),
            runtime_dir: Some(root.join("run")),
            cache_home: Some(root.join("cache")),
            data_home: Some(root.join("data")),
            uid: 1000,
            profile: Some("main".into()),
        };
        let paths = Paths::discover(Some("main"), env).unwrap();
        config::save_profile(&paths, &Profile::template()).unwrap();
        (dir, paths)
    }

    #[test]
    fn creates_lists_duplicates_and_deletes_profiles() {
        let (_dir, paths) = fixture();

        let created = create(&paths, false, "ranked", Some("main")).unwrap();
        assert_eq!(created.name, "ranked");
        assert!(paths.profile_file_for("ranked").unwrap().is_file());

        duplicate(&paths, false, "ranked", "copy").unwrap();
        let listed = list(&paths).unwrap();
        let names: Vec<_> = listed
            .profiles
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["copy", "main", "ranked"]);
        assert!(
            listed
                .profiles
                .iter()
                .any(|entry| entry.is_current && entry.name == "main")
        );

        let detail = get(&paths, "copy").unwrap();
        assert_eq!(detail.name, "copy");
        assert!(detail.warnings.is_empty());

        set_default(&paths, false, "ranked").unwrap();
        assert_eq!(read_default(&paths).as_deref(), Some("ranked"));

        delete(&paths, false, "copy").unwrap();
        assert!(!paths.profile_file_for("copy").unwrap().exists());
    }

    #[test]
    fn rejects_existing_and_active_profiles() {
        let (_dir, paths) = fixture();
        assert!(create(&paths, false, "main", None).is_err());
        assert!(delete(&paths, false, "main").is_err());
        assert!(create(&paths, true, "other", None).is_err());
    }
}
