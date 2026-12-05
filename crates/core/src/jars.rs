use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use fs2::FileExt;
use serde::Deserialize;
use tracing::{info, warn};

use crate::commands::{ChildEnv, spawn_detached};
use crate::config::{self, Profile, Repositories};
use crate::error::{Error, Result};
use crate::paths::{Paths, expand_tilde};
use crate::protocol::{JarsInfo, JarsRunReport};
use crate::state::StateStore;

const DEFAULT_GITHUB_API: &str = "https://api.github.com";

/// Overridable only so tests can point the release lookup at a local HTTP
/// server; the daemon uses GitHub unless the environment says otherwise.
fn github_api() -> String {
    std::env::var("HYPRMCSR_GITHUB_API")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_API.to_string())
}

const EXAMPLE_REPOSITORIES: &str = r#"{
  "jar": {
    "modcheck": "tildejustin/modcheck",
    "Ninjabrain-Bot": "Ninjabrain1/Ninjabrain-Bot",
    "NinjaLink": "DuncanRuns/NinjaLink",
    "PaceMan-Tracker": "PaceMan-MCSR/PaceMan-Tracker",
    "Map-Check": "cylorun/Map-Check"
  }
}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarTarget {
    pub key: String,
    pub repo: String,
}

#[derive(Debug, Clone)]
pub struct JarRun {
    pub jar: PathBuf,
    pub status: Option<i32>,
}

pub fn ensure_repositories(paths: &Paths) -> Result<Repositories> {
    if paths.repositories_file.is_file() {
        return config::load_repositories(paths);
    }
    // Migration from the legacy config.json used by older Bash releases.
    let legacy = paths.config_root.join("config.json");
    if legacy.is_file() {
        if let Ok(raw) = fs::read_to_string(&legacy) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(repos) = migrate_legacy_config(&value) {
                    config::save_repositories(paths, &repos)?;
                    info!(
                        path = %paths.repositories_file.display(),
                        "migrated legacy config.json to repositories.json"
                    );
                    return Ok(repos);
                }
            }
        }
    }
    let repos: Repositories = serde_json::from_str(EXAMPLE_REPOSITORIES)
        .map_err(|err| Error::Config(format!("invalid embedded repositories template: {err}")))?;
    config::save_repositories(paths, &repos)?;
    info!(path = %paths.repositories_file.display(), "created repositories.json");
    Ok(repos)
}

fn migrate_legacy_config(value: &serde_json::Value) -> Option<Repositories> {
    let jar = value
        .get("download")
        .and_then(|download| download.get("jar"))
        .or_else(|| value.get("jar"))?;
    let mut map = std::collections::BTreeMap::new();
    match jar {
        serde_json::Value::String(repo) => {
            map.insert("default".to_string(), repo.clone());
        }
        serde_json::Value::Array(items) => {
            for item in items {
                let repo = item.as_str()?;
                let key = repo.rsplit('/').next().unwrap_or(repo).to_string();
                map.insert(key, repo.to_string());
            }
        }
        serde_json::Value::Object(entries) => {
            for (key, repo) in entries {
                let repo = repo.as_str()?;
                map.insert(key.clone(), repo.to_string());
            }
        }
        _ => return None,
    }
    if map.is_empty() {
        return None;
    }
    Some(Repositories {
        jar: map,
        extra: Default::default(),
    })
}

pub fn resolve_repository(repos: &Repositories, name: &str) -> Result<JarTarget> {
    let needle = name.to_ascii_lowercase();
    if let Some((key, repo)) = repos
        .jar
        .iter()
        .find(|(key, _)| key.to_ascii_lowercase() == needle)
    {
        return Ok(JarTarget {
            key: key.clone(),
            repo: repo.clone(),
        });
    }
    let matches: Vec<(&String, &String)> = repos
        .jar
        .iter()
        .filter(|(key, _)| key.to_ascii_lowercase().starts_with(&needle))
        .collect();
    match matches.as_slice() {
        [] => Err(Error::Jar(format!(
            "JAR {name:?} not found in repositories.json"
        ))),
        [(key, repo)] => Ok(JarTarget {
            key: (*key).clone(),
            repo: (*repo).clone(),
        }),
        many => Err(Error::Jar(format!(
            "ambiguous JAR prefix {name:?}: {}",
            many.iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

pub fn download_root(paths: &Paths, profile: &Profile) -> Result<PathBuf> {
    paths.download_root(profile.download_root.as_deref())
}

pub fn jars_dir(paths: &Paths, profile: &Profile) -> Result<PathBuf> {
    Ok(download_root(paths, profile)?.join("jar"))
}

pub fn ensure_jar(paths: &Paths, profile: &Profile, name: &str) -> Result<(PathBuf, String)> {
    let repos = ensure_repositories(paths)?;
    let target = resolve_repository(&repos, name)?;
    if !target.repo.contains('/') {
        return Err(Error::Jar(format!(
            "invalid repository format for {:?}: {} (expected owner/repo)",
            target.key, target.repo
        )));
    }
    let dir = jars_dir(paths, profile)?;
    fs::create_dir_all(&dir).map_err(|source| Error::Write {
        path: dir.clone(),
        source,
    })?;
    let lock_path = dir.join(".download.lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|source| Error::Write {
            path: lock_path,
            source,
        })?;
    lock.lock_exclusive()
        .map_err(|err| Error::Jar(format!("cannot lock JAR downloads: {err}")))?;

    let jar = ensure_jar_locked(&dir, &target)?;
    let _ = FileExt::unlock(&lock);
    Ok((jar, target.key))
}

fn ensure_jar_locked(dir: &Path, target: &JarTarget) -> Result<PathBuf> {
    let repo_prefix = target
        .repo
        .rsplit('/')
        .next()
        .unwrap_or(&target.repo)
        .to_string();

    let client = reqwest::blocking::Client::builder()
        .user_agent("hyprmcsr-rust")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|err| Error::Jar(format!("cannot create HTTP client: {err}")))?;

    let api = format!("{}/repos/{}/releases/latest", github_api(), target.repo);
    let release = client.get(&api).send().and_then(|r| r.error_for_status());
    let release: GitHubRelease = match release {
        Ok(response) => match response.json() {
            Ok(json) => json,
            Err(err) => {
                warn!(%err, "cannot parse GitHub release; using local JAR if present");
                return existing_or_error(dir, &repo_prefix);
            }
        },
        Err(err) => {
            warn!(%err, "cannot fetch GitHub release; using local JAR if present");
            return existing_or_error(dir, &repo_prefix);
        }
    };

    let Some(asset) = select_asset(&release.assets) else {
        warn!("no JAR asset in latest release; using local JAR if present");
        return existing_or_error(dir, &repo_prefix);
    };
    let jar_name = asset
        .name
        .clone()
        .or_else(|| {
            asset
                .browser_download_url
                .rsplit('/')
                .next()
                .map(ToOwned::to_owned)
        })
        .ok_or_else(|| Error::Jar("release asset has no name".to_string()))?;
    let existing = find_existing(dir, &jar_name);
    if let Some(existing) = existing {
        info!(jar = %existing.display(), "JAR already up to date");
        return Ok(existing);
    }

    info!(url = %asset.browser_download_url, "downloading JAR");
    let temp = dir.join(format!(".{jar_name}.tmp.{}", std::process::id()));
    let downloaded = client
        .get(&asset.browser_download_url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.bytes());
    let bytes = match downloaded {
        Ok(bytes) if !bytes.is_empty() && verify_zip(&bytes) => bytes,
        Ok(_) => {
            let _ = fs::remove_file(&temp);
            warn!("download failed ZIP verification; using local JAR if present");
            return existing_or_error(dir, &repo_prefix);
        }
        Err(err) => {
            let _ = fs::remove_file(&temp);
            warn!(%err, "download failed; using local JAR if present");
            return existing_or_error(dir, &repo_prefix);
        }
    };
    let mut file = fs::File::create(&temp).map_err(|source| Error::Write {
        path: temp.clone(),
        source,
    })?;
    file.write_all(&bytes).map_err(|source| Error::Write {
        path: temp.clone(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Write {
        path: temp.clone(),
        source,
    })?;
    let final_path = dir.join(&jar_name);
    fs::rename(&temp, &final_path).map_err(|source| Error::Write {
        path: final_path.clone(),
        source,
    })?;

    for old in find_old_versions(dir, &repo_prefix, &jar_name) {
        info!(jar = %old.display(), "removing old JAR version");
        let _ = fs::remove_file(old);
    }
    Ok(final_path)
}

fn existing_or_error(dir: &Path, repo_prefix: &str) -> Result<PathBuf> {
    find_latest_local(dir, repo_prefix).ok_or_else(|| {
        Error::Jar(format!(
            "no local {}*.jar available and the download failed",
            repo_prefix
        ))
    })
}

fn find_existing(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_str()
                .map(|file| file.eq_ignore_ascii_case(name))
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
}

fn find_latest_local(dir: &Path, repo_prefix: &str) -> Option<PathBuf> {
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let prefix = format!("{}-", repo_prefix.to_ascii_lowercase());
            (name.starts_with(&prefix) && name.ends_with(".jar")).then(|| entry.path())
        })
        .collect();
    matches.sort();
    matches.pop()
}

fn find_old_versions(dir: &Path, repo_prefix: &str, keep: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let prefix = format!("{}-", repo_prefix.to_ascii_lowercase());
    entries
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            (lower.starts_with(&prefix)
                && lower.ends_with(".jar")
                && !name.eq_ignore_ascii_case(keep))
            .then(|| entry.path())
        })
        .collect()
}

fn verify_zip(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        return false;
    }
    zip::ZipArchive::new(Cursor::new(bytes))
        .map(|archive| !archive.is_empty())
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    browser_download_url: String,
}

fn select_asset(assets: &[GitHubAsset]) -> Option<&GitHubAsset> {
    let jars: Vec<&GitHubAsset> = assets
        .iter()
        .filter(|asset| {
            asset
                .name
                .as_deref()
                .map(|name| name.to_ascii_lowercase().ends_with(".jar"))
                .unwrap_or(false)
        })
        .collect();
    for needle in ["universal", "1.16.1"] {
        if let Some(asset) = jars.iter().find(|asset| {
            asset
                .name
                .as_deref()
                .map(|name| name.to_ascii_lowercase().contains(needle))
                .unwrap_or(false)
        }) {
            return Some(asset);
        }
    }
    jars.first().copied()
}

pub fn workdir(paths: &Paths) -> PathBuf {
    if let Ok(value) = std::env::var("JAR_WORKDIR") {
        if !value.trim().is_empty() {
            return expand_tilde(&value, &paths.env);
        }
    }
    match paths.env.runtime_dir.clone() {
        Some(base) => base.join(format!("hyprmcsr-jar-{}", paths.env.uid)),
        None => PathBuf::from(format!("/tmp/hyprmcsr-jar-{}", paths.env.uid)),
    }
}

/// A jar started as a child process. The caller can float its window while it
/// runs, then wait for it to exit.
pub struct JarChild {
    pub jar: PathBuf,
    pub child: Child,
}

pub fn run_jar(paths: &Paths, profile: &Profile, name: &str, args: &[String]) -> Result<JarRun> {
    let mut spawned = spawn_jar(paths, profile, name, args)?;
    let status = spawned
        .child
        .wait()
        .map_err(|err| Error::Jar(format!("cannot wait for {}: {err}", spawned.jar.display())))?;
    Ok(JarRun {
        jar: spawned.jar,
        status: status.code(),
    })
}

pub fn spawn_jar(
    paths: &Paths,
    profile: &Profile,
    name: &str,
    args: &[String],
) -> Result<JarChild> {
    let (jar, _key) = ensure_jar(paths, profile, name)?;
    let workdir = workdir(paths);
    fs::create_dir_all(&workdir).map_err(|source| Error::Write {
        path: workdir.clone(),
        source,
    })?;
    let child = Command::new("java")
        .arg("-jar")
        .arg(&jar)
        .args(args)
        .current_dir(&workdir)
        .spawn();
    match child {
        Ok(child) => Ok(JarChild { jar, child }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(Error::Dependency("java (openjdk)".to_string()))
        }
        Err(err) => Err(Error::Jar(format!("cannot run {}: {err}", jar.display()))),
    }
}

pub fn list(paths: &Paths, profile: &Profile) -> Result<JarsInfo> {
    let repos = ensure_repositories(paths)?;
    let dir = jars_dir(paths, profile)?;
    let installed = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(ToOwned::to_owned))
                .filter(|name| name.ends_with(".jar"))
                .collect()
        })
        .unwrap_or_default();
    Ok(JarsInfo {
        repositories: repos.jar,
        installed,
    })
}

pub fn run_detached(
    paths: &Paths,
    profile: &Profile,
    store: &StateStore,
    name: &str,
    args: &[String],
) -> Result<JarsRunReport> {
    let (jar, _key) = ensure_jar(paths, profile, name)?;
    let workdir = workdir(paths);
    fs::create_dir_all(&workdir).map_err(|source| Error::Write {
        path: workdir.clone(),
        source,
    })?;
    let mut child_args = vec!["-jar".to_string(), jar.display().to_string()];
    child_args.extend(args.iter().cloned());
    let env = ChildEnv::from_state(paths, &store.snapshot().unwrap_or_default());
    let spawned = spawn_detached("java", &child_args, &env, Some(&workdir), None, true)?;
    Ok(JarsRunReport {
        pid: spawned.pid,
        jar: jar.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repos() -> Repositories {
        serde_json::from_str(EXAMPLE_REPOSITORIES).unwrap()
    }

    #[test]
    fn exact_and_prefix_lookup() {
        let repos = repos();
        assert_eq!(
            resolve_repository(&repos, "ninjabrain-bot").unwrap().key,
            "Ninjabrain-Bot"
        );
        assert!(resolve_repository(&repos, "ninja").is_err());
        assert_eq!(
            resolve_repository(&repos, "ninjal").unwrap().key,
            "NinjaLink"
        );
        assert_eq!(
            resolve_repository(&repos, "pace").unwrap().key,
            "PaceMan-Tracker"
        );
        assert!(resolve_repository(&repos, "nope").is_err());
    }

    #[test]
    fn migrates_legacy_config_shapes() {
        let array = serde_json::json!({"download":{"jar":["a/One","b/Two"]}});
        let repos = migrate_legacy_config(&array).unwrap();
        assert_eq!(repos.jar["One"], "a/One");
        assert_eq!(repos.jar["Two"], "b/Two");

        let string = serde_json::json!({"jar":"owner/Repo"});
        assert_eq!(
            migrate_legacy_config(&string).unwrap().jar["default"],
            "owner/Repo"
        );

        let object = serde_json::json!({"download":{"jar":{"x":"owner/x"}}});
        assert_eq!(migrate_legacy_config(&object).unwrap().jar["x"], "owner/x");
        assert!(migrate_legacy_config(&serde_json::json!({"other":1})).is_none());
    }

    #[test]
    fn asset_preference() {
        let assets = vec![
            GitHubAsset {
                name: Some("tool-1.16.1.jar".into()),
                browser_download_url: "a".into(),
            },
            GitHubAsset {
                name: Some("tool-universal.jar".into()),
                browser_download_url: "b".into(),
            },
            GitHubAsset {
                name: Some("tool-sources.jar".into()),
                browser_download_url: "c".into(),
            },
        ];
        assert_eq!(select_asset(&assets).unwrap().browser_download_url, "b");
        let assets = vec![GitHubAsset {
            name: Some("tool-1.16.1.jar".into()),
            browser_download_url: "a".into(),
        }];
        assert_eq!(select_asset(&assets).unwrap().browser_download_url, "a");
    }

    #[test]
    fn zip_verification_rejects_html() {
        assert!(!verify_zip(b"<html>error</html>"));
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            writer
                .start_file("a.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hi").unwrap();
            writer.finish().unwrap();
        }
        assert!(verify_zip(buffer.get_ref()));
    }
}
