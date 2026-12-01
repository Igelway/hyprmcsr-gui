use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionInfo {
    pub version: String,
    pub commit: Option<String>,
    pub protocol: u32,
}

pub const PROTOCOL: u32 = 1;

pub fn information() -> VersionInfo {
    let exe = std::env::current_exe().ok();
    let commit = exe.as_deref().and_then(find_git_commit);
    VersionInfo {
        version: env!("HYPRMCSR_VERSION").to_string(),
        commit,
        protocol: PROTOCOL,
    }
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
