use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let version = git_version().unwrap_or_else(|| {
        std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string())
    });
    println!("cargo:rustc-env=HYPRMCSR_VERSION={version}");
}

fn git_version() -> Option<String> {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR")?;
    let repo = Path::new(&manifest)
        .ancestors()
        .find(|dir| dir.join(".git").exists())?;
    track_git(repo);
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
