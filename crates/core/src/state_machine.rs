use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::state::age_millis;

pub const WALL_SCREEN: &str = "me.contaria.seedqueue.gui.wall.SeedQueueWallScreen";
pub const DEFAULT_WALL_LOCK_MS: u64 = 1000;

const LOADING_SCREENS: &[&str] = &[
    "class_435",
    "class_3928",
    "class_434",
    "ProgressScreen",
    "LevelLoadingScreen",
    "ReceivingLevelScreen",
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum Action {
    ForceMode(String),
    SetBinds(bool),
    CenterCursor,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HermesSnapshot {
    pub world: Option<String>,
    pub screen_class: Option<String>,
    pub is_pause: Option<bool>,
}

impl HermesSnapshot {
    pub fn parse(raw: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(raw)?;
        Ok(Self {
            world: string_at(&value, &["world", "path"]),
            screen_class: string_at(&value, &["screen", "class"]),
            is_pause: value
                .get("screen")
                .and_then(|s| s.get("is_pause"))
                .and_then(Value::as_bool),
        })
    }

    pub fn is_wall(&self) -> bool {
        self.screen_class.as_deref() == Some(WALL_SCREEN)
    }

    pub fn is_loading(&self) -> bool {
        match self.screen_class.as_deref() {
            Some(screen) => LOADING_SCREENS
                .iter()
                .any(|needle| screen == *needle || screen.ends_with(&format!(".{needle}"))),
            None => false,
        }
    }
}

fn string_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    current
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObserverMemory {
    pub last_world: Option<String>,
    pub last_screen: Option<String>,
}

impl ObserverMemory {
    pub fn reset(&mut self) {
        self.last_world = None;
        self.last_screen = None;
    }
}

/// Mirrors `handle_hermes_state` in `scripts/observe_state.sh` in the exact
/// order the reference executes its actions.
pub fn hermes_transition(memory: &mut ObserverMemory, state: &HermesSnapshot) -> Vec<Action> {
    let mut actions = Vec::new();

    if state.world != memory.last_world {
        actions.push(Action::ForceMode("normal".to_string()));
        if state.world.is_some() {
            actions.push(Action::SetBinds(true));
        }
    }
    memory.last_world = state.world.clone();

    if state.is_wall() && memory.last_screen.as_deref() != Some(WALL_SCREEN) {
        actions.push(Action::ForceMode("normal".to_string()));
        actions.push(Action::SetBinds(false));
        actions.push(Action::CenterCursor);
        memory.last_screen = state.screen_class.clone();
    }

    if state.world.is_some() && state.is_loading() {
        actions.push(Action::ForceMode("normal".to_string()));
        actions.push(Action::SetBinds(true));
    }

    if state.world.is_some() && state.screen_class.is_none() {
        actions.push(Action::SetBinds(true));
    }

    if state.screen_class.is_some() && memory.last_screen.is_none() {
        actions.push(Action::CenterCursor);
    }
    memory.last_screen = state.screen_class.clone();

    actions
}

/// Mirrors `handle_legacy_state`; the caller dedupes identical raw states.
pub fn legacy_transition(raw: &str) -> Vec<Action> {
    match raw.trim() {
        "wall" => vec![
            Action::ForceMode("normal".to_string()),
            Action::SetBinds(false),
            Action::CenterCursor,
        ],
        "generating,0" => vec![
            Action::ForceMode("normal".to_string()),
            Action::SetBinds(true),
        ],
        "inworld,paused" | "inworld,gamescreenopen" => vec![Action::CenterCursor],
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateSource {
    Hermes(PathBuf),
    Legacy(PathBuf),
}

impl StateSource {
    pub fn path(&self) -> &Path {
        match self {
            StateSource::Hermes(path) | StateSource::Legacy(path) => path,
        }
    }

    pub fn is_hermes(&self) -> bool {
        matches!(self, StateSource::Hermes(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceDetection {
    Ready(StateSource),
    WaitingForHermes(PathBuf),
    WaitingAny,
}

pub fn hermes_state_path(root: &Path) -> PathBuf {
    root.join("hermes/state.json")
}

pub fn legacy_state_path(root: &Path) -> PathBuf {
    root.join("wpstateout.txt")
}

/// Selects the state source from the mods folder, exactly like the reference:
/// a `hermes-*.jar` (excluding `hermes-core*`) means Hermes is authoritative
/// and we wait for `state.json`, even if the legacy file still exists.
pub fn detect_source(root: &Path) -> SourceDetection {
    let hermes = hermes_state_path(root);
    let legacy = legacy_state_path(root);
    if has_hermes_jar(root) {
        if hermes.is_file() {
            return SourceDetection::Ready(StateSource::Hermes(hermes));
        }
        return SourceDetection::WaitingForHermes(hermes);
    }
    if hermes.is_file() {
        return SourceDetection::Ready(StateSource::Hermes(hermes));
    }
    if legacy.is_file() {
        return SourceDetection::Ready(StateSource::Legacy(legacy));
    }
    SourceDetection::WaitingAny
}

pub fn has_hermes_jar(root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(root.join("mods")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        name.starts_with("hermes-") && name.ends_with(".jar") && !name.starts_with("hermes-core")
    })
}

#[derive(Debug, Clone)]
pub enum LiveRead {
    Hermes {
        parsed: Result<HermesSnapshot, String>,
        modified: Option<SystemTime>,
    },
    Legacy {
        value: String,
        modified: Option<SystemTime>,
    },
    Missing,
    Unreadable,
}

/// Reads the live state exactly the way `binds_guard.sh` does. The Hermes file
/// wins whenever it exists, independent of mod detection.
pub fn read_live(root: Option<&Path>) -> LiveRead {
    let Some(root) = root else {
        return LiveRead::Missing;
    };
    let hermes = hermes_state_path(root);
    if hermes.is_file() {
        return match fs::read_to_string(&hermes) {
            Ok(raw) => LiveRead::Hermes {
                parsed: HermesSnapshot::parse(&raw).map_err(|err| err.to_string()),
                modified: fs::metadata(&hermes).ok().and_then(|m| m.modified().ok()),
            },
            Err(_) => LiveRead::Unreadable,
        };
    }
    let legacy = legacy_state_path(root);
    if legacy.is_file() {
        return match fs::read_to_string(&legacy) {
            Ok(value) => LiveRead::Legacy {
                value,
                modified: fs::metadata(&legacy).ok().and_then(|m| m.modified().ok()),
            },
            Err(_) => LiveRead::Unreadable,
        };
    }
    LiveRead::Missing
}

pub fn wall_lock_from_env() -> Duration {
    let ms = std::env::var("HYPRMCSR_WALL_LOCK_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_WALL_LOCK_MS);
    Duration::from_millis(ms)
}

/// `binds_guard.sh::binds_allowed`. `false` means the keypress must be ignored.
pub fn binds_allowed(
    binds_enabled: bool,
    live: &LiveRead,
    now: SystemTime,
    wall_lock: Duration,
) -> bool {
    if !binds_enabled {
        return false;
    }
    match live {
        LiveRead::Missing => true,
        LiveRead::Unreadable => false,
        LiveRead::Hermes { parsed, modified } => {
            let Ok(state) = parsed else {
                return false;
            };
            if state.is_wall() {
                return !is_fresh(*modified, now, wall_lock);
            }
            true
        }
        LiveRead::Legacy { value, modified } => {
            if value.trim() == "wall" {
                return !is_fresh(*modified, now, wall_lock);
            }
            true
        }
    }
}

/// Also returns why a switch was blocked, for logging and the GUI.
pub fn binds_allowed_reason(
    binds_enabled: bool,
    live: &LiveRead,
    now: SystemTime,
    wall_lock: Duration,
) -> (bool, &'static str) {
    if !binds_enabled {
        return (false, "binds disabled");
    }
    match live {
        LiveRead::Missing => (true, "no live state"),
        LiveRead::Unreadable => (false, "live state unreadable"),
        LiveRead::Hermes { parsed, modified } => {
            let Ok(state) = parsed else {
                return (false, "live state invalid or mid-write");
            };
            if state.is_wall() {
                if is_fresh(*modified, now, wall_lock) {
                    return (false, "wall lock active");
                }
                return (true, "wall lock expired");
            }
            (true, "not on wall")
        }
        LiveRead::Legacy { value, modified } => {
            if value.trim() == "wall" && is_fresh(*modified, now, wall_lock) {
                return (false, "wall lock active");
            }
            (true, "allowed")
        }
    }
}

fn is_fresh(modified: Option<SystemTime>, now: SystemTime, lock: Duration) -> bool {
    let Some(modified) = modified else {
        return false;
    };
    match now.duration_since(modified) {
        Ok(age) => age < lock,
        Err(_) => true,
    }
}

/// Convenience for the observer: age of the state file in milliseconds.
pub fn state_file_age_ms(source: &StateSource, now: SystemTime) -> Option<i64> {
    age_millis(source.path(), now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn hs(world: Option<&str>, screen: Option<&str>) -> HermesSnapshot {
        HermesSnapshot {
            world: world.map(ToOwned::to_owned),
            screen_class: screen.map(ToOwned::to_owned),
            is_pause: None,
        }
    }

    #[test]
    fn parses_hermes_json() {
        let raw = r#"{"world":{"path":"/saves/w"},"screen":{"class":"net.minecraft.class_435","is_pause":false}}"#;
        let state = HermesSnapshot::parse(raw).unwrap();
        assert_eq!(state.world.as_deref(), Some("/saves/w"));
        assert!(state.is_loading());
        let none = HermesSnapshot::parse(r#"{"world":null,"screen":{"class":null}}"#).unwrap();
        assert_eq!(none.world, None);
        assert_eq!(none.screen_class, None);
    }

    #[test]
    fn wall_entry_only() {
        let mut mem = ObserverMemory::default();
        let first = hermes_transition(&mut mem, &hs(None, Some(WALL_SCREEN)));
        assert_eq!(
            first,
            vec![
                Action::ForceMode("normal".into()),
                Action::SetBinds(false),
                Action::CenterCursor
            ]
        );
        let second = hermes_transition(&mut mem, &hs(None, Some(WALL_SCREEN)));
        assert!(second.is_empty());
    }

    #[test]
    fn wall_entry_does_not_undo_deliberate_change() {
        let mut mem = ObserverMemory::default();
        hermes_transition(&mut mem, &hs(None, Some(WALL_SCREEN)));
        let repeated = hermes_transition(&mut mem, &hs(None, Some(WALL_SCREEN)));
        assert!(repeated.is_empty());
    }

    #[test]
    fn world_change_forces_normal_and_binds_on() {
        let mut mem = ObserverMemory::default();
        let actions = hermes_transition(&mut mem, &hs(Some("/saves/a"), None));
        assert_eq!(
            actions,
            vec![
                Action::ForceMode("normal".into()),
                Action::SetBinds(true),
                Action::SetBinds(true)
            ]
        );
        let actions = hermes_transition(&mut mem, &hs(Some("/saves/b"), None));
        assert_eq!(
            actions,
            vec![
                Action::ForceMode("normal".into()),
                Action::SetBinds(true),
                Action::SetBinds(true)
            ]
        );
    }

    #[test]
    fn null_to_world_counts_as_change() {
        let mut mem = ObserverMemory::default();
        hermes_transition(&mut mem, &hs(None, None));
        let actions = hermes_transition(&mut mem, &hs(Some("/saves/a"), None));
        assert!(actions.contains(&Action::ForceMode("normal".into())));
    }

    #[test]
    fn loading_forces_normal_and_binds() {
        let mut mem = ObserverMemory::default();
        let actions = hermes_transition(&mut mem, &hs(Some("/saves/a"), Some("a.b.class_435")));
        assert!(actions.contains(&Action::ForceMode("normal".into())));
        assert!(actions.contains(&Action::SetBinds(true)));
        // level loading class variants
        for screen in [
            "x.ProgressScreen",
            "x.LevelLoadingScreen",
            "x.ReceivingLevelScreen",
            "x.class_3928",
            "x.class_434",
        ] {
            let mut mem = ObserverMemory::default();
            let actions = hermes_transition(&mut mem, &hs(Some("/s"), Some(screen)));
            assert!(actions.contains(&Action::SetBinds(true)), "{screen}");
        }
    }

    #[test]
    fn in_world_no_screen_enables_binds() {
        let mut mem = ObserverMemory::default();
        let actions = hermes_transition(&mut mem, &hs(Some("/saves/a"), None));
        assert!(actions.contains(&Action::SetBinds(true)));
    }

    #[test]
    fn cursor_only_gameplay_to_screen_or_wall() {
        let mut mem = ObserverMemory::default();
        let gameplay = hermes_transition(&mut mem, &hs(Some("/s"), None));
        assert!(!gameplay.contains(&Action::CenterCursor));
        let pause = hermes_transition(&mut mem, &hs(Some("/s"), Some("x.PauseScreen")));
        assert!(pause.contains(&Action::CenterCursor));
        let options = hermes_transition(&mut mem, &hs(Some("/s"), Some("x.OptionsScreen")));
        assert!(!options.contains(&Action::CenterCursor));
        let wall = hermes_transition(&mut mem, &hs(Some("/s"), Some(WALL_SCREEN)));
        assert!(wall.contains(&Action::CenterCursor));
    }

    #[test]
    fn legacy_transitions() {
        assert_eq!(
            legacy_transition("wall\n"),
            vec![
                Action::ForceMode("normal".into()),
                Action::SetBinds(false),
                Action::CenterCursor
            ]
        );
        assert!(legacy_transition("generating,0").contains(&Action::SetBinds(true)));
        assert_eq!(
            legacy_transition("inworld,paused"),
            vec![Action::CenterCursor]
        );
    }

    #[test]
    fn wall_lock_timing() {
        let now = SystemTime::now();
        let lock = Duration::from_millis(1000);

        let fresh = LiveRead::Hermes {
            parsed: Ok(hs(None, Some(WALL_SCREEN))),
            modified: Some(now - Duration::from_millis(100)),
        };
        assert!(!binds_allowed(true, &fresh, now, lock));

        let old = LiveRead::Hermes {
            parsed: Ok(hs(None, Some(WALL_SCREEN))),
            modified: Some(now - Duration::from_millis(1500)),
        };
        assert!(binds_allowed(true, &old, now, lock));

        let disabled = LiveRead::Hermes {
            parsed: Ok(hs(None, Some(WALL_SCREEN))),
            modified: Some(now - Duration::from_millis(1500)),
        };
        assert!(!binds_allowed(false, &disabled, now, lock));

        let invalid = LiveRead::Hermes {
            parsed: Err("partial".to_string()),
            modified: Some(now - Duration::from_millis(5000)),
        };
        assert!(!binds_allowed(true, &invalid, now, lock));

        let legacy_fresh = LiveRead::Legacy {
            value: "wall".to_string(),
            modified: Some(now - Duration::from_millis(10)),
        };
        assert!(!binds_allowed(true, &legacy_fresh, now, lock));
        let legacy_old = LiveRead::Legacy {
            value: "wall".to_string(),
            modified: Some(now - Duration::from_millis(5000)),
        };
        assert!(binds_allowed(true, &legacy_old, now, lock));
    }

    #[test]
    fn missing_and_unreadable_live_state() {
        let now = SystemTime::now();
        let lock = Duration::from_millis(1000);
        assert!(binds_allowed(true, &LiveRead::Missing, now, lock));
        assert!(!binds_allowed(true, &LiveRead::Unreadable, now, lock));
    }

    #[test]
    fn detects_hermes_jar() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("mods")).unwrap();
        fs::write(dir.path().join("mods/hermes-core-1.0.jar"), "").unwrap();
        assert!(!has_hermes_jar(dir.path()));
        fs::write(dir.path().join("mods/hermes-1.0.jar"), "").unwrap();
        assert!(has_hermes_jar(dir.path()));
        fs::create_dir_all(dir.path().join("hermes")).unwrap();
        fs::write(dir.path().join("hermes/state.json"), r#"{"world":null}"#).unwrap();
        assert!(matches!(
            detect_source(dir.path()),
            SourceDetection::Ready(StateSource::Hermes(_))
        ));
    }
}
