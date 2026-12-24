use std::fs;
use std::io;
use std::path::Path;

use crate::config::{self, Profile};
use crate::error::{Error, Result};
use crate::paths::{self, Paths};
use crate::protocol::{
    DefaultProfile, DeletedProfile, ProfileDetail, ProfileEntry, ProfilePath, Profiles,
};
use crate::session;

/// Marks that fresh-install profile initialization has run. The marker stays
/// after the user deletes every profile, so a deleted default profile is not
/// recreated on the next GUI start.
const FRESH_INSTALL_MARKER: &str = ".profiles-initialized";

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
        None => Profile::template(),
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
    let file = paths.profile_file_for(name)?;
    fs::remove_file(&file).map_err(|source| Error::Write { path: file, source })?;
    Ok(DeletedProfile { deleted: true })
}

/// Creates the default profile once on a truly fresh install. Existing
/// profiles or other config artifacts are never touched; they only mark the
/// install as initialized. Returns whether the default profile was created.
pub fn bootstrap_fresh_install(paths: &Paths) -> Result<bool> {
    let marker = paths.config_root.join(FRESH_INSTALL_MARKER);
    if marker.exists() {
        return Ok(false);
    }
    if !paths::list_profiles(&paths.env)?.is_empty() || has_config_artifacts(&paths.config_root)? {
        config::atomic_write(&marker, b"initialized\n")?;
        return Ok(false);
    }
    create(paths, false, paths::DEFAULT_PROFILE, None)?;
    set_default(paths, false, paths::DEFAULT_PROFILE)?;
    config::atomic_write(&marker, b"initialized\n")?;
    Ok(true)
}

fn has_config_artifacts(root: &Path) -> Result<bool> {
    match fs::read_dir(root) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::Read {
            path: root.to_path_buf(),
            source,
        }),
    }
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

    fn fresh_fixture() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let env = Env {
            config_home: Some(root.join("cfg")),
            home: Some(root.join("home")),
            runtime_dir: Some(root.join("run")),
            cache_home: Some(root.join("cache")),
            data_home: Some(root.join("data")),
            uid: 1000,
            profile: None,
        };
        let paths = Paths::discover(None, env).unwrap();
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
        assert!(
            detail
                .warnings
                .iter()
                .all(|warning| warning.contains("virtual output")),
            "unexpected warnings: {:?}",
            detail.warnings
        );

        set_default(&paths, false, "ranked").unwrap();
        assert_eq!(read_default(&paths).as_deref(), Some("ranked"));

        delete(&paths, false, "copy").unwrap();
        assert!(!paths.profile_file_for("copy").unwrap().exists());
    }

    #[test]
    fn rejects_existing_profiles_and_creation_while_running() {
        let (_dir, paths) = fixture();
        assert!(create(&paths, false, "main", None).is_err());
        assert!(create(&paths, true, "other", None).is_err());
        assert!(delete(&paths, true, "main").is_err());

        delete(&paths, false, "main").unwrap();
        assert!(!paths.profile_file_for("main").unwrap().exists());
    }

    #[test]
    fn create_without_base_uses_the_default_template() {
        let (_dir, paths) = fixture();
        create(&paths, false, "ranked", None).unwrap();
        let detail = get(&paths, "ranked").unwrap();
        let value = serde_json::to_value(&detail.config).unwrap();
        assert_eq!(
            value["binds"]["modeSwitch"],
            serde_json::json!({
                "tall": ",XF86Launch7",
                "boat-eye": ",XF86Launch8",
                "wide": ",XF86Launch9"
            })
        );
        assert_eq!(value["binds"]["toggleBinds"], ",F9");
        assert_eq!(value["modeSwitch"]["default"]["sensitivity"], "-0.895");
        assert_eq!(value["modeSwitch"]["modes"]["tall"]["size"], "350x1080");
    }

    #[test]
    fn fresh_install_bootstraps_default_profile_once() {
        let (_dir, paths) = fresh_fixture();
        assert!(list(&paths).unwrap().profiles.is_empty());

        assert!(bootstrap_fresh_install(&paths).unwrap());
        let listed = list(&paths).unwrap();
        assert_eq!(listed.profiles.len(), 1);
        assert_eq!(listed.profiles[0].name, "default");
        assert!(listed.profiles[0].is_current);
        assert!(listed.profiles[0].is_default);
        assert!(listed.profiles[0].valid);
        assert_eq!(listed.default.as_deref(), Some("default"));
        let detail = get(&paths, "default").unwrap();
        let value = serde_json::to_value(&detail.config).unwrap();
        assert_eq!(value["modeSwitch"]["default"]["size"], "fullscreen");
        assert_eq!(value["modeSwitch"]["default"]["sensitivity"], "-0.895");
        assert_eq!(
            value["binds"]["modeSwitch"],
            serde_json::json!({
                "tall": ",XF86Launch7",
                "boat-eye": ",XF86Launch8",
                "wide": ",XF86Launch9"
            })
        );
        assert_eq!(value["binds"]["toggleBinds"], ",F9");

        // Editing saves and reloads through the normal profile file.
        let mut edited = detail.config.clone();
        edited.binds.toggle_binds = Some(",F8".to_string());
        config::save_profile(&paths, &edited).unwrap();
        assert_eq!(
            get(&paths, "default")
                .unwrap()
                .config
                .binds
                .toggle_binds
                .as_deref(),
            Some(",F8")
        );

        assert!(!bootstrap_fresh_install(&paths).unwrap());
        delete(&paths, false, "default").unwrap();
        assert!(list(&paths).unwrap().profiles.is_empty());
        assert!(!paths.profile_file_for("default").unwrap().exists());

        // A restart after the user deleted all profiles must not recreate it.
        assert!(!bootstrap_fresh_install(&paths).unwrap());
        assert!(list(&paths).unwrap().profiles.is_empty());
        assert!(!paths.profile_file_for("default").unwrap().exists());
    }

    #[test]
    fn bootstrap_marks_existing_profiles_without_creating_default() {
        let (_dir, paths) = fixture();
        assert!(!bootstrap_fresh_install(&paths).unwrap());
        assert!(!paths.profile_file_for("default").unwrap().exists());
        assert!(paths.config_root.join(FRESH_INSTALL_MARKER).exists());
        let listed = list(&paths).unwrap();
        assert_eq!(listed.profiles.len(), 1);
        assert_eq!(listed.profiles[0].name, "main");
    }
}
