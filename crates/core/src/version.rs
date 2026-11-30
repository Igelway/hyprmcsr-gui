use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct VersionInfo {
    pub version: String,
    pub commit: Option<String>,
    pub protocol: u32,
}

pub const PROTOCOL: u32 = 1;

pub fn information() -> VersionInfo {
    let exe = std::env::current_exe().ok();
    let version = exe
        .as_deref()
        .and_then(find_version_file)
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let commit = exe.as_deref().and_then(find_git_commit);
    VersionInfo {
        version,
        commit,
        protocol: PROTOCOL,
    }
}

fn find_version_file(exe: &Path) -> Option<PathBuf> {
    for ancestor in exe.ancestors().take(6) {
        let candidate = ancestor.join("VERSION");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_git_commit(exe: &Path) -> Option<String> {
    for ancestor in exe.ancestors().take(6) {
        if !ancestor.join(".git").exists() {
            continue;
        }
        let output = Command::new("git")
            .arg("-C")
            .arg(ancestor)
            .args(["rev-parse", "HEAD"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if output.status.success() {
            let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !commit.is_empty() {
                return Some(commit);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_non_empty() {
        let info = information();
        assert!(!info.version.is_empty());
        assert_eq!(info.protocol, PROTOCOL);
    }
}
