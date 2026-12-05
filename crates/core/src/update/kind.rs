use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    GitCheckout {
        repo: PathBuf,
    },
    AppImage {
        path: PathBuf,
    },
    Deb {
        path: PathBuf,
        package: String,
    },
    PackageManager {
        path: PathBuf,
        manager: PackageManager,
        package: Option<String>,
    },
    Unknown {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Rpm,
}

impl PackageManager {
    pub fn label(&self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman",
            PackageManager::Rpm => "rpm",
        }
    }

    pub fn update_command(&self) -> String {
        match self {
            PackageManager::Pacman => "sudo pacman -Syu hyprmcsr".to_string(),
            PackageManager::Rpm => "sudo dnf upgrade hyprmcsr".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallKindReport {
    pub kind: String,
    pub path: String,
    pub package: Option<String>,
}

impl InstallKind {
    pub fn report(&self) -> InstallKindReport {
        let (kind, path, package) = match self {
            InstallKind::GitCheckout { repo } => ("git", repo.clone(), None),
            InstallKind::AppImage { path } => ("appimage", path.clone(), None),
            InstallKind::Deb { path, package } => ("deb", path.clone(), Some(package.clone())),
            InstallKind::PackageManager {
                path,
                manager,
                package,
            } => (
                "package-manager",
                path.clone(),
                package
                    .clone()
                    .or_else(|| Some(manager.label().to_string())),
            ),
            InstallKind::Unknown { path } => ("unknown", path.clone(), None),
        };
        InstallKindReport {
            kind: kind.to_string(),
            path: path.display().to_string(),
            package,
        }
    }
}

pub trait CommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
}

pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

pub fn detect() -> Result<InstallKind> {
    let exe = std::env::current_exe().map_err(Error::Io)?;
    if let Some(repo) = std::env::var_os("HYPRMCSR_REPO")
        .map(PathBuf::from)
        .filter(|repo| repo.is_dir())
    {
        return Ok(InstallKind::GitCheckout { repo });
    }
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    Ok(detect_with(&exe, appimage.as_deref(), &SystemRunner))
}

pub fn detect_with(
    executable: &Path,
    appimage: Option<&Path>,
    runner: &dyn CommandRunner,
) -> InstallKind {
    let path = fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());

    if let Some(appimage) = appimage.filter(|path| path.is_file()) {
        let path = fs::canonicalize(appimage).unwrap_or_else(|_| appimage.to_path_buf());
        return InstallKind::AppImage { path };
    }
    if is_appimage(&path) {
        return InstallKind::AppImage { path };
    }

    if let Some(repo) = git_repo(&path) {
        return InstallKind::GitCheckout { repo };
    }

    let path_text = path.display().to_string();
    if let Some(package) = dpkg_owner(runner, &path_text) {
        return InstallKind::Deb { path, package };
    }
    if let Some((manager, package)) = pacman_owner(runner, &path_text) {
        return InstallKind::PackageManager {
            path,
            manager,
            package,
        };
    }
    if let Some(package) = rpm_owner(runner, &path_text) {
        return InstallKind::PackageManager {
            path,
            manager: PackageManager::Rpm,
            package: Some(package),
        };
    }

    InstallKind::Unknown { path }
}

fn is_appimage(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".appimage"))
}

fn git_repo(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .map(Path::to_path_buf)
}

fn dpkg_owner(runner: &dyn CommandRunner, path: &str) -> Option<String> {
    let output = runner
        .run("dpkg-query", &["-S", path])
        .or_else(|| runner.run("dpkg", &["-S", path]))?;
    let line = output.lines().next()?.trim();
    let package = line.split(':').next()?.trim();
    (!package.is_empty() && !package.contains(' ')).then(|| package.to_string())
}

fn pacman_owner(
    runner: &dyn CommandRunner,
    path: &str,
) -> Option<(PackageManager, Option<String>)> {
    let output = runner.run("pacman", &["-Qo", path])?;
    let line = output.lines().next()?.trim();
    let rest = line.split_once(" is owned by ").map(|(_, rest)| rest)?;
    let package = rest.split_whitespace().next()?.to_string();
    Some((PackageManager::Pacman, Some(package)))
}

fn rpm_owner(runner: &dyn CommandRunner, path: &str) -> Option<String> {
    let output = runner.run("rpm", &["-qf", path])?;
    let line = output.lines().next()?.trim();
    (!line.is_empty() && !line.contains("not owned")).then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct FakeRunner {
        responses: HashMap<(String, Vec<String>), Option<String>>,
    }

    impl FakeRunner {
        fn new() -> Self {
            Self {
                responses: HashMap::new(),
            }
        }

        fn respond(mut self, program: &str, args: &[&str], output: Option<&str>) -> Self {
            self.responses.insert(
                (
                    program.to_string(),
                    args.iter().map(|arg| arg.to_string()).collect(),
                ),
                output.map(str::to_string),
            );
            self
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> Option<String> {
            self.responses
                .get(&(
                    program.to_string(),
                    args.iter().map(|arg| arg.to_string()).collect(),
                ))
                .cloned()
                .flatten()
        }
    }

    #[test]
    fn detects_a_git_checkout_by_its_ancestor() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let exe = repo.join("target/release/hyprmcsr");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"binary").unwrap();

        let kind = detect_with(&exe, None, &FakeRunner::new());
        assert_eq!(kind, InstallKind::GitCheckout { repo });
    }

    #[test]
    fn detects_an_appimage_from_the_environment() {
        let temp = tempfile::tempdir().unwrap();
        let appimage = temp.path().join("hyprmcsr.AppImage");
        fs::write(&appimage, b"binary").unwrap();

        let kind = detect_with(&appimage, Some(&appimage), &FakeRunner::new());
        assert!(matches!(kind, InstallKind::AppImage { .. }));
    }

    #[test]
    fn detects_a_dpkg_owned_install_as_a_deb() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("hyprmcsr");
        fs::write(&exe, b"binary").unwrap();
        let runner = FakeRunner::new().respond(
            "dpkg-query",
            &["-S", &exe.display().to_string()],
            Some("hyprmcsr: /usr/bin/hyprmcsr"),
        );

        let kind = detect_with(&exe, None, &runner);
        assert!(matches!(kind, InstallKind::Deb { package, .. } if package == "hyprmcsr"));
    }

    #[test]
    fn detects_a_pacman_owned_install_as_package_manager() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("hyprmcsr");
        fs::write(&exe, b"binary").unwrap();
        let runner = FakeRunner::new().respond(
            "pacman",
            &["-Qo", &exe.display().to_string()],
            Some("/usr/bin/hyprmcsr is owned by hyprmcsr 1.0.0-1"),
        );

        let kind = detect_with(&exe, None, &runner);
        assert!(matches!(
            kind,
            InstallKind::PackageManager {
                manager: PackageManager::Pacman,
                ..
            }
        ));
    }

    #[test]
    fn falls_back_to_unknown() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("hyprmcsr");
        fs::write(&exe, b"binary").unwrap();

        let kind = detect_with(&exe, None, &FakeRunner::new());
        assert!(matches!(kind, InstallKind::Unknown { .. }));
    }
}
