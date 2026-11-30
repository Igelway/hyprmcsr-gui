use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;

use crate::deps::find_command;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize)]
pub struct UpdateResult {
    pub method: String,
    pub version: String,
}

/// Ports `update.sh`. A git checkout is updated to the newest tag. The
/// tarball fallback requires `HYPRMCSR_UPDATE_REPO` to be set explicitly so an
/// installed Rust package can never be overwritten by an unrelated upstream.
pub fn update(repo_dir: Option<PathBuf>) -> Result<UpdateResult> {
    let repo = match repo_dir.or_else(default_repo_dir) {
        Some(repo) => repo,
        None => {
            return Err(Error::Command(
                "cannot locate the hyprmcsr installation; set HYPRMCSR_REPO".to_string(),
            ))
        }
    };
    if repo.join(".git").is_dir() && find_command("git").is_some() {
        return update_git(&repo);
    }
    update_tarball(&repo)
}

fn update_git(repo: &Path) -> Result<UpdateResult> {
    run(repo, &["fetch", "--tags", "origin"])?;
    let tags = run_capture(repo, &["tag", "--sort=-v:refname"])?;
    let latest = tags
        .lines()
        .map(str::trim)
        .find(|tag| !tag.is_empty())
        .ok_or_else(|| Error::Command("no git tag found".to_string()))?;
    run(repo, &["checkout", latest])?;
    Ok(UpdateResult {
        method: "git".to_string(),
        version: latest.to_string(),
    })
}

fn update_tarball(repo: &Path) -> Result<UpdateResult> {
    let Some(repository) = std::env::var("HYPRMCSR_UPDATE_REPO")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Err(Error::Command(
            "not a git checkout; set HYPRMCSR_UPDATE_REPO=owner/repo to enable tarball updates"
                .to_string(),
        ));
    };
    let client = reqwest::blocking::Client::builder()
        .user_agent("hyprmcsr-rust")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|err| Error::Command(format!("cannot create HTTP client: {err}")))?;
    let release: serde_json::Value = client
        .get(format!(
            "https://api.github.com/repos/{repository}/releases/latest"
        ))
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|err| Error::Command(format!("cannot fetch latest release: {err}")))?
        .json()
        .map_err(|err| Error::Command(format!("cannot parse release JSON: {err}")))?;
    let url = release
        .get("tarball_url")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Error::Command("release has no tarball_url".to_string()))?;
    let bytes = client
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.bytes())
        .map_err(|err| Error::Command(format!("cannot download release: {err}")))?;
    let temp = std::env::temp_dir().join(format!("hyprmcsr-update-{}.tar.gz", std::process::id()));
    fs::write(&temp, &bytes).map_err(|source| Error::Write {
        path: temp.clone(),
        source,
    })?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&temp)
        .arg("-C")
        .arg(repo)
        .arg("--strip-components=1")
        .status()
        .map_err(|err| Error::Command(format!("cannot run tar: {err}")))?;
    let _ = fs::remove_file(&temp);
    if !status.success() {
        return Err(Error::Command("tar extraction failed".to_string()));
    }
    Ok(UpdateResult {
        method: "tarball".to_string(),
        version: release
            .get("tag_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
    })
}

fn run(repo: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .map_err(|err| Error::Command(format!("cannot run git: {err}")))?;
    if !status.success() {
        return Err(Error::Command(format!("git {} failed", args.join(" "))));
    }
    Ok(())
}

fn run_capture(repo: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| Error::Command(format!("cannot run git: {err}")))?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn default_repo_dir() -> Option<PathBuf> {
    if let Ok(repo) = std::env::var("HYPRMCSR_REPO") {
        let repo = PathBuf::from(repo);
        if repo.is_dir() {
            return Some(repo);
        }
    }
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors().take(6) {
        if ancestor.join(".git").is_dir() || ancestor.join("VERSION").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}
