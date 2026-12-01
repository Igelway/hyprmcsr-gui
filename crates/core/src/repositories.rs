use std::collections::BTreeMap;

use crate::config;
use crate::error::{Error, Result};
use crate::jars;
use crate::paths::Paths;
use crate::protocol::RepositoriesReport;

pub fn add(paths: &Paths, name: &str, repository: &str) -> Result<RepositoriesReport> {
    config::validate_repository_name(name)?;
    config::validate_repository_slug(repository)?;
    let mut repos = jars::ensure_repositories(paths)?;
    if key(&repos.jar, name).is_some() {
        return Err(Error::Config(format!("repository {name:?} already exists")));
    }
    repos.jar.insert(name.to_string(), repository.to_string());
    config::save_repositories(paths, &repos)?;
    Ok(RepositoriesReport {
        repositories: repos.jar,
    })
}

pub fn update(
    paths: &Paths,
    original: &str,
    repository: &str,
    new_name: Option<&str>,
) -> Result<RepositoriesReport> {
    let new_name = new_name.unwrap_or(original);
    config::validate_repository_name(new_name)?;
    config::validate_repository_slug(repository)?;
    let mut repos = jars::ensure_repositories(paths)?;
    let Some(existing_key) = key(&repos.jar, original) else {
        return Err(Error::Config(format!(
            "repository {original:?} does not exist"
        )));
    };
    if let Some(other) = key(&repos.jar, new_name) {
        if other != existing_key {
            return Err(Error::Config(format!(
                "repository {new_name:?} already exists"
            )));
        }
    }
    repos.jar.remove(&existing_key);
    repos
        .jar
        .insert(new_name.to_string(), repository.to_string());
    config::save_repositories(paths, &repos)?;
    Ok(RepositoriesReport {
        repositories: repos.jar,
    })
}

pub fn remove(paths: &Paths, name: &str) -> Result<RepositoriesReport> {
    let mut repos = jars::ensure_repositories(paths)?;
    let Some(existing_key) = key(&repos.jar, name) else {
        return Err(Error::Config(format!("repository {name:?} does not exist")));
    };
    repos.jar.remove(&existing_key);
    config::save_repositories(paths, &repos)?;
    Ok(RepositoriesReport {
        repositories: repos.jar,
    })
}

fn key(repositories: &BTreeMap<String, String>, name: &str) -> Option<String> {
    repositories
        .keys()
        .find(|key| key.eq_ignore_ascii_case(name))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Env;

    fn paths() -> (tempfile::TempDir, Paths) {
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
        (dir, Paths::discover(Some("main"), env).unwrap())
    }

    #[test]
    fn adds_updates_and_removes_repositories() {
        let (_dir, paths) = paths();
        let report = add(&paths, "Tool", "owner/tool").unwrap();
        assert_eq!(report.repositories["Tool"], "owner/tool");
        assert!(
            add(&paths, "tool", "other/tool").is_err(),
            "case-insensitive duplicate"
        );

        let report = update(&paths, "tool", "owner/renamed", Some("Tool-2")).unwrap();
        assert_eq!(report.repositories["Tool-2"], "owner/renamed");
        assert!(!report.repositories.contains_key("Tool"));

        let report = remove(&paths, "tool-2").unwrap();
        assert!(!report.repositories.contains_key("Tool-2"));
        assert!(remove(&paths, "Tool-2").is_err());
    }
}
