use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{LauncherBackend, Profile};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    pub name: String,
    pub required: bool,
    pub found: bool,
    pub path: Option<String>,
    pub purpose: String,
    pub install_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyReport {
    pub ok: bool,
    pub required: Vec<Dependency>,
    pub optional: Vec<Dependency>,
}

pub fn check(profile: &Profile) -> DependencyReport {
    // `hyprctl` is the only hard requirement. Launch backends, Java, the audio
    // splitter and git are reported so the GUI can show them, but they never
    // block a session.
    let required = vec![required_dep("hyprctl", "Hyprland IPC", "hyprland")];

    // Only tools hyprmcsr itself invokes. Programs like kanata or OBS are
    // user-configured start commands, not dependencies of this project.
    let mut optional = vec![
        optional_dep(
            "pactl",
            "audio splitter and sink detection",
            "pipewire-pulse or pulseaudio-utils",
        ),
        optional_dep("git", "self-update via git", "git"),
    ];

    match profile.minecraft.launcher() {
        LauncherBackend::Prism => {
            let flatpak = profile
                .minecraft
                .prism_launcher
                .as_ref()
                .map(|l| l.flatpak())
                .unwrap_or(false);
            if flatpak {
                optional.insert(
                    0,
                    optional_dep("flatpak", "Flatpak PrismLauncher", "flatpak"),
                );
            } else {
                optional.insert(
                    0,
                    optional_dep("prismlauncher", "PrismLauncher", "prismlauncher"),
                );
            }
            optional.insert(1, optional_dep("java", "run-jar", "openjdk (Java 21+)"));
        }
        LauncherBackend::Mcsr => {
            // PrismLauncher is not needed for an MCSR profile. Java is reported
            // as optional; whether it is actually used depends on the launcher.
            let (purpose, hint) = if mcsr_uses_java(profile) {
                ("MCSR Launcher (java -jar)", "openjdk (Java 17+)")
            } else {
                ("run-jar", "openjdk (Java 21+)")
            };
            optional.insert(0, optional_dep("java", purpose, hint));
        }
    }

    let ok = required.iter().all(|dep| dep.found);
    DependencyReport {
        ok,
        required,
        optional,
    }
}

fn mcsr_uses_java(profile: &Profile) -> bool {
    let Some(command) = profile
        .minecraft
        .mcsr_launcher
        .as_ref()
        .and_then(|launcher| launcher.launcher())
    else {
        return false;
    };
    if !command.chars().any(char::is_whitespace) {
        return command.ends_with(".jar");
    }
    let program = command.split_whitespace().next().unwrap_or_default();
    std::path::Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        == Some("java")
}

fn required_dep(name: &str, purpose: &str, hint: &str) -> Dependency {
    dependency(name, true, purpose, hint)
}

fn optional_dep(name: &str, purpose: &str, hint: &str) -> Dependency {
    dependency(name, false, purpose, hint)
}

fn dependency(name: &str, required: bool, purpose: &str, install_hint: &str) -> Dependency {
    let path = find_command(name);
    Dependency {
        name: name.to_string(),
        required,
        found: path.is_some(),
        path: path.map(|p| p.display().to_string()),
        purpose: purpose.to_string(),
        install_hint: install_hint.to_string(),
    }
}

pub fn find_command(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            fs::metadata(candidate)
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hyprctl_is_required() {
        let report = check(&Profile::default());
        let required: Vec<&str> = report.required.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(required, ["hyprctl"]);
    }

    #[test]
    fn report_reflects_flatpak_as_optional() {
        let mut profile = Profile::default();
        let report = check(&profile);
        assert!(report.optional.iter().any(|d| d.name == "prismlauncher"));
        assert!(!report.required.iter().any(|d| d.name == "prismlauncher"));
        profile.minecraft.prism_launcher = Some(crate::config::PrismLauncher {
            flatpak: Some(true),
            ..Default::default()
        });
        let report = check(&profile);
        assert!(report.optional.iter().any(|d| d.name == "flatpak"));
        assert!(!report.optional.iter().any(|d| d.name == "prismlauncher"));
        assert!(!report.required.iter().any(|d| d.name == "flatpak"));
    }

    #[test]
    fn mcsr_does_not_require_prism() {
        let mut profile = Profile::default();
        profile.minecraft.launcher = Some("mcsr".to_string());
        profile.minecraft.mcsr_launcher = Some(crate::config::McsrLauncher {
            base_dir: Some("/tmp/mcsr".to_string()),
            launcher: Some("MCSRLauncher.jar".to_string()),
            instance_id: Some("rsg".to_string()),
            ..Default::default()
        });
        let report = check(&profile);
        let required: Vec<&str> = report.required.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(required, ["hyprctl"]);
        assert!(!report.required.iter().any(|d| d.name == "prismlauncher"));
        assert!(!report.required.iter().any(|d| d.name == "flatpak"));
        assert!(!report.required.iter().any(|d| d.name == "java"));
        assert!(report.optional.iter().any(|dep| dep.name == "java"));
    }

    #[test]
    fn mcsr_binary_launcher_keeps_java_optional() {
        let mut profile = Profile::default();
        profile.minecraft.launcher = Some("mcsr".to_string());
        profile.minecraft.mcsr_launcher = Some(crate::config::McsrLauncher {
            base_dir: Some("/tmp/mcsr".to_string()),
            launcher: Some("/usr/bin/mcsr-launcher".to_string()),
            instance_id: Some("rsg".to_string()),
            ..Default::default()
        });
        let report = check(&profile);
        let required: Vec<&str> = report.required.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(required, ["hyprctl"]);
        assert!(!report.required.iter().any(|d| d.name == "prismlauncher"));
        assert!(report.optional.iter().any(|dep| dep.name == "java"));
    }

    #[test]
    fn find_command_uses_path() {
        assert!(find_command("sh").is_some());
        assert!(find_command("definitely-not-a-real-binary-xyz").is_none());
    }

    #[test]
    fn example_programs_are_not_dependencies() {
        let report = check(&Profile::default());
        let optional: Vec<&str> = report
            .optional
            .iter()
            .map(|dep| dep.name.as_str())
            .collect();
        assert_eq!(optional, ["prismlauncher", "java", "pactl", "git"]);
    }
}
