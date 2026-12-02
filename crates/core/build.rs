use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let repo = manifest
        .as_deref()
        .and_then(|dir| dir.ancestors().find(|dir| dir.join(".git").exists()));

    track_build_inputs(repo);
    let version = repo
        .and_then(git_version)
        .or_else(|| std::env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.0.0".to_string());
    println!("cargo:rustc-env=HYPRMCSR_VERSION={version}");
}

// The embedded version is `git describe --dirty`, so the script must rerun when
// tracked sources or manifests change. Watching the whole `crates` tree covers
// every workspace member without also watching `target`.
fn track_build_inputs(repo: Option<&Path>) {
    println!("cargo:rerun-if-changed=build.rs");
    let Some(repo) = repo else { return };
    for entry in ["crates", "Cargo.toml", "Cargo.lock"] {
        let path = repo.join(entry);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    track_git(repo);
}

fn git_version(repo: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["describe", "--tags", "--dirty", "--match", "v[0-9]*"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?.trim().to_string();
    if value.is_empty() {
        return None;
    }
    Some(value.trim_start_matches('v').to_string())
}

fn track_git(repo: &Path) {
    for entry in [".git", ".git/HEAD", ".git/packed-refs", ".git/refs/tags"] {
        let path = repo.join(entry);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}
