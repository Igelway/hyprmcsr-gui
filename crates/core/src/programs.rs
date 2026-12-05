use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::config::Command;
use crate::error::{Error, Result};
use crate::hyprland::Hyprland;

/// Generated commands for one session program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramPlan {
    pub name: String,
    pub on_start: String,
    pub on_destroy: Option<String>,
}

/// Turns a user-supplied program name or command into a safe PID file stem.
pub fn slug(value: &str) -> String {
    let slug = value
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "program".to_string()
    } else {
        slug.to_string()
    }
}

/// Builds the Kanata-style `... & echo $! > "$STATE_DIR/<name>.pid"` start
/// command and the matching `onDestroy` kill command.
pub fn preview(name: &str, command: &str, remember_pid: bool) -> Result<ProgramPlan> {
    let command = command.trim();
    if command.is_empty() {
        return Err(Error::Invalid(
            "program command must not be empty".to_string(),
        ));
    }
    let fallback = command.split_whitespace().next().unwrap_or("program");
    let source = if name.trim().is_empty() {
        fallback
    } else {
        name.trim()
    };
    let name = slug(source);
    if !remember_pid {
        return Ok(ProgramPlan {
            name,
            on_start: command.to_string(),
            on_destroy: None,
        });
    }
    Ok(ProgramPlan {
        name: name.clone(),
        on_start: format!("{command} & echo $! > \"$STATE_DIR/{name}.pid\""),
        on_destroy: Some(format!(
            "kill \"$(cat \"$STATE_DIR/{name}.pid\")\" >/dev/null 2>&1 || true"
        )),
    })
}

/// Returns the PID file stem of a generated onStart command, if any.
pub fn pid_slug_from_command(command: &str) -> Option<String> {
    let start = command.find("$STATE_DIR/")? + "$STATE_DIR/".len();
    let rest = &command[start..];
    let end = rest.find(".pid")?;
    let slug = &rest[..end];
    let valid = !slug.is_empty()
        && slug
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));
    valid.then(|| slug.to_string())
}

/// Removes one onStart entry and its generated onDestroy kill command.
/// Returns the PID stem when the removed entry had one.
///
/// Only kill commands that reference the generated `$STATE_DIR/<pid>.pid` path
/// are removed. Matching a bare `<pid>.pid` would also delete unrelated user
/// commands that happen to share the same stem.
pub fn remove(
    on_start: &mut Vec<Command>,
    on_destroy: &mut Vec<Command>,
    index: usize,
) -> Option<String> {
    if index >= on_start.len() {
        return None;
    }
    let removed = on_start.remove(index);
    let pid = pid_slug_from_command(removed.exec());
    if let Some(pid) = &pid {
        let needle = format!("$STATE_DIR/{pid}.pid");
        on_destroy.retain(|command| !command.exec().contains(&needle));
    }
    pid
}

/// Floats the window owned by `pid`, polling while the toolkit maps it. The
/// window often appears a moment after the process starts. Best effort: when no
/// window is found or IPC fails, the window is left as it is.
pub fn float_window_for_pid(hypr: &Hyprland, pid: u32, attempts: u32) -> bool {
    for attempt in 0..attempts {
        match hypr.clients() {
            Ok(clients) => {
                if let Some(client) = clients
                    .into_iter()
                    .find(|client| client.pid == Some(i64::from(pid)))
                {
                    if let Err(err) = hypr.set_floating(&client.address) {
                        warn!(%err, "could not float helper window");
                        return false;
                    }
                    return true;
                }
            }
            Err(err) => {
                warn!(%err, "could not list windows while floating a helper");
                return false;
            }
        }
        if attempt + 1 < attempts {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_path_safe() {
        assert_eq!(slug("kanata"), "kanata");
        assert_eq!(slug("OBS / Studio"), "OBS---Studio");
        assert_eq!(slug("  "), "program");
        assert_eq!(slug("---"), "program");
        assert_eq!(slug("my.program_1"), "my.program_1");
    }

    #[test]
    fn preview_generates_kanata_pattern() {
        let plan = preview("kanata", "kanata --cfg ~/.config/kanata/kanata.kbd", true).unwrap();
        assert_eq!(plan.name, "kanata");
        assert_eq!(
            plan.on_start,
            "kanata --cfg ~/.config/kanata/kanata.kbd & echo $! > \"$STATE_DIR/kanata.pid\""
        );
        assert_eq!(
            plan.on_destroy.as_deref(),
            Some("kill \"$(cat \"$STATE_DIR/kanata.pid\")\" >/dev/null 2>&1 || true")
        );
    }

    #[test]
    fn preview_without_pid_only_starts() {
        let plan = preview("", "obs --startreplaybuffer", false).unwrap();
        assert_eq!(plan.name, "obs");
        assert_eq!(plan.on_start, "obs --startreplaybuffer");
        assert!(plan.on_destroy.is_none());
        assert!(preview("x", "  ", true).is_err());
    }

    #[test]
    fn extracts_pid_slug_and_removes_matching_destroy() {
        let plan = preview("kanata", "kanata", true).unwrap();
        let mut on_start = vec![Command::Simple(plan.on_start)];
        let mut on_destroy = vec![
            Command::Simple(plan.on_destroy.unwrap()),
            Command::Simple("echo other".to_string()),
        ];
        assert_eq!(
            pid_slug_from_command(on_start[0].exec()).as_deref(),
            Some("kanata")
        );
        assert_eq!(
            remove(&mut on_start, &mut on_destroy, 0).as_deref(),
            Some("kanata")
        );
        assert!(on_start.is_empty());
        assert_eq!(on_destroy.len(), 1);
        assert_eq!(on_destroy[0].exec(), "echo other");
        assert!(remove(&mut on_start, &mut on_destroy, 5).is_none());
    }

    struct FakeHypr;

    impl crate::hyprland::HyprctlRunner for FakeHypr {
        fn run(&self, args: &[String]) -> crate::error::Result<String> {
            if args.iter().any(|arg| arg == "clients") {
                Ok(r#"[{"address":"0xabc","pid":42}]"#.to_string())
            } else {
                Ok(String::new())
            }
        }
    }

    #[test]
    fn floats_the_window_owned_by_the_helper_pid() {
        let hypr = crate::hyprland::Hyprland::with_runner(
            crate::hyprland::IpcMode::Lua,
            Box::new(FakeHypr),
        );
        assert!(float_window_for_pid(&hypr, 42, 1));
        assert!(!float_window_for_pid(&hypr, 7, 1));
    }
}
