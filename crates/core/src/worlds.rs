use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;

use crate::config::Profile;
use crate::error::{Error, Result};
use crate::paths::Paths;
use crate::state::{self, StateStore};

#[derive(Debug, Clone)]
pub struct WorldEntry {
    pub name: String,
    pub modified: SystemTime,
}

pub fn list_worlds(saves_dir: &Path, pattern: &str) -> Result<Vec<WorldEntry>> {
    let regex = Regex::new(pattern)
        .map_err(|err| Error::WorldCleanup(format!("invalid regex {pattern:?}: {err}")))?;
    let entries = fs::read_dir(saves_dir).map_err(|source| Error::Read {
        path: saves_dir.to_path_buf(),
        source,
    })?;
    let mut worlds: Vec<WorldEntry> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Error::Read {
            path: saves_dir.to_path_buf(),
            source,
        })?;
        let file_type = entry.file_type().map_err(|source| Error::Read {
            path: entry.path(),
            source,
        })?;
        if !file_type.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if !regex.is_match(&name) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(UNIX_EPOCH);
        worlds.push(WorldEntry { name, modified });
    }
    worlds.sort_by(|a, b| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(worlds)
}

/// Deletes the oldest matching worlds, keeping the `keep` newest. Mirrors
/// `delete_old_worlds.sh` (oldest first, newest kept).
pub fn delete_old_worlds(minecraft_root: &Path, pattern: &str, keep: usize) -> Result<Vec<String>> {
    let saves = minecraft_root.join("saves");
    if !saves.is_dir() {
        return Err(Error::WorldCleanup(format!(
            "saves directory not found: {}",
            saves.display()
        )));
    }
    let worlds = list_worlds(&saves, pattern)?;
    if worlds.len() <= keep {
        return Ok(Vec::new());
    }
    let delete_count = worlds.len() - keep;
    let mut deleted = Vec::with_capacity(delete_count);
    for world in worlds.into_iter().take(delete_count) {
        let path = saves.join(&world.name);
        fs::remove_dir_all(&path).map_err(|source| {
            Error::WorldCleanup(format!("cannot delete {}: {source}", path.display()))
        })?;
        deleted.push(world.name);
    }
    Ok(deleted)
}

/// Resolves the Minecraft root the same way the daemon does: an explicit
/// override wins, then the state file, then the first resolved instance.
pub fn resolve_root(
    paths: &Paths,
    profile: &Profile,
    store: &StateStore,
    minecraft_root: Option<&str>,
) -> Result<PathBuf> {
    if let Some(root) = minecraft_root {
        return Ok(PathBuf::from(root));
    }
    if let Some(root) = store
        .read(state::MINECRAFT_ROOT)?
        .filter(|value| !value.is_empty())
    {
        return Ok(PathBuf::from(root));
    }
    let ids = crate::prism::resolve_instance_ids(paths, profile)?;
    let ctx = crate::prism::PrismContext::resolve(profile, &paths.env);
    ids.first().map(|id| ctx.minecraft_root(id)).ok_or_else(|| {
        Error::WorldCleanup("minecraft_root is not set; start a session first".to_string())
    })
}

pub fn delete(
    paths: &Paths,
    profile: &Profile,
    store: &StateStore,
    pattern: &str,
    keep: usize,
    minecraft_root: Option<&str>,
) -> Result<Vec<String>> {
    let root = resolve_root(paths, profile, store, minecraft_root)?;
    delete_old_worlds(&root, pattern, keep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn touch(dir: &Path, name: &str, age_secs: u64) {
        let path = dir.join(name);
        fs::create_dir_all(&path).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age_secs);
        let file = fs::File::open(&path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn keeps_newest_and_only_matching() {
        let dir = tempfile::tempdir().unwrap();
        let saves = dir.path().join("saves");
        fs::create_dir_all(&saves).unwrap();
        touch(&saves, "Random Speedrun 1", 300);
        touch(&saves, "Random Speedrun 2", 200);
        touch(&saves, "Random Speedrun 3", 100);
        touch(&saves, "Other", 50);
        let deleted = delete_old_worlds(dir.path(), "^Random Speedrun ", 2).unwrap();
        assert_eq!(deleted, vec!["Random Speedrun 1"]);
        assert!(saves.join("Random Speedrun 2").is_dir());
        assert!(saves.join("Random Speedrun 3").is_dir());
        assert!(saves.join("Other").is_dir());
    }

    #[test]
    fn nothing_to_delete() {
        let dir = tempfile::tempdir().unwrap();
        let saves = dir.path().join("saves");
        fs::create_dir_all(&saves).unwrap();
        touch(&saves, "w1", 10);
        assert!(delete_old_worlds(dir.path(), "w", 5).unwrap().is_empty());
    }

    #[test]
    fn invalid_regex_is_typed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("saves")).unwrap();
        assert!(delete_old_worlds(dir.path(), "[", 1).is_err());
    }
}
