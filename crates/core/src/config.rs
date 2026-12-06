use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::paths::{Paths, validate_profile_name};
use crate::protocol::ValidateReport;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub const WORLD_CLEANUP_DEFAULT_REGEX: &str = "^Random Speedrun ";
pub const WORLD_CLEANUP_DEFAULT_KEEP: u32 = 50;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_destroy_on_exit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitors: Option<Monitors>,
    /// The projector window and its layouts, selected per mode with
    /// `modeSwitch.modes.<mode>.projector`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector: Option<ProjectorConfig>,
    /// Structured automatic world cleanup. When absent, a managed legacy
    /// `$HYPRMCSR delete-old-worlds "<regex>" <keep>` onDestroy command is used
    /// as a read-only fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_cleanup: Option<WorldCleanup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_start: Vec<Command>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_destroy: Vec<Command>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_toggle_binds: Vec<Command>,
    #[serde(default)]
    pub binds: Binds,
    #[serde(default)]
    pub mode_switch: ModeSwitch,
    #[serde(default)]
    pub minecraft: Minecraft,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Profile {
    pub fn auto_destroy_on_exit(&self) -> bool {
        self.auto_destroy_on_exit.unwrap_or(true)
    }

    /// The cleanup that applies on session stop. A present `worldCleanup`
    /// object wins even when it disables cleanup; only an absent object falls
    /// back to a managed legacy onDestroy command.
    pub fn effective_world_cleanup(&self) -> Option<WorldCleanup> {
        self.world_cleanup
            .clone()
            .or_else(|| self.legacy_world_cleanup().map(|(_, cleanup)| cleanup))
    }

    /// Finds the first managed legacy world-cleanup command and its index.
    pub fn legacy_world_cleanup(&self) -> Option<(usize, WorldCleanup)> {
        self.on_destroy
            .iter()
            .enumerate()
            .find_map(|(index, command)| {
                parse_legacy_world_cleanup(command.exec()).map(|cleanup| (index, cleanup))
            })
    }

    /// Removes managed legacy world-cleanup commands, preserving every other
    /// onDestroy command and its order.
    pub fn remove_legacy_world_cleanup(&mut self) {
        self.on_destroy
            .retain(|command| parse_legacy_world_cleanup(command.exec()).is_none());
    }

    pub fn observe_state_enabled(&self) -> bool {
        self.minecraft
            .observe_state
            .as_ref()
            .and_then(|o| o.enabled)
            .or_else(|| self.minecraft.observe_log.as_ref().and_then(|o| o.enabled))
            .unwrap_or(true)
    }

    /// The projector layout a mode selects and its name (for warnings),
    /// falling back to `modeSwitch.default.projector` (like `viewer`).
    pub fn projector_layout(&self, mode: &str) -> Option<(&str, &[ProjectorPane])> {
        let name = self
            .mode_switch
            .modes
            .get(mode)
            .and_then(|config| config.projector.as_deref())
            .or(self.mode_switch.default.projector.as_deref())?;
        let layout = self.projector.as_ref()?.layouts.get(name)?;
        Some((name, layout.as_slice()))
    }

    /// Whether any mode (or the default) names a layout. A `projector` block
    /// alone starts no window.
    pub fn wants_projector(&self) -> bool {
        self.projector.is_some()
            && (self.mode_switch.default.projector.is_some()
                || self
                    .mode_switch
                    .modes
                    .values()
                    .any(|config| config.projector.is_some()))
    }

    /// Whether a mode moves the game to the headless output, with or without a
    /// viewer window.
    pub fn virtual_output(&self, mode: &str) -> bool {
        self.mode_switch
            .modes
            .get(mode)
            .and_then(|config| config.virtual_output)
            .or(self.mode_switch.default.virtual_output)
            .unwrap_or(false)
    }

    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if let Some(value) = self
            .minecraft
            .launcher
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !value.eq_ignore_ascii_case("prism") && !value.eq_ignore_ascii_case("mcsr") {
                warnings.push(format!(
                    "minecraft.launcher {value:?} is unknown; using PrismLauncher"
                ));
            }
        }
        if self.minecraft.observe_log.is_some() {
            warnings
                .push("minecraft.observeLog is deprecated; use minecraft.observeState".to_string());
        }
        if self.minecraft.prism_prefix.is_some() {
            warnings.push(
                "minecraft.prismPrefix is deprecated; use minecraft.prismLauncher.prismPrefix"
                    .to_string(),
            );
        }
        if self.minecraft.prism_wrapper_command.is_some() {
            warnings.push(
                "minecraft.prismWrapperCommand is deprecated; use minecraft.prismLauncher"
                    .to_string(),
            );
        }
        warnings
    }

    /// Profile created by the daemon/GUI wizard: no built-in mode sizes or
    /// preset mode binds. The user adds modes and sizes explicitly in Advanced.
    /// The CLI setup keeps using [`Profile::template`] for reference parity.
    pub fn minimal() -> Self {
        Self {
            minecraft: Minecraft {
                window_class_regex: Some("Minecraft".to_string()),
                window_title_regex: Some("Minecraft".to_string()),
                observe_state: Some(ObserveState {
                    enabled: Some(true),
                    extra: BTreeMap::new(),
                }),
                prism_launcher: Some(PrismLauncher {
                    auto_replace_wrapper_command: Some(AutoReplaceWrapper {
                        enabled: Some(false),
                        inner_command: None,
                        extra: BTreeMap::new(),
                    }),
                    ..PrismLauncher::default()
                }),
                ..Minecraft::default()
            },
            auto_destroy_on_exit: Some(true),
            ..Profile::default()
        }
    }

    pub fn template() -> Self {
        let mut modes = BTreeMap::new();
        modes.insert("normal".to_string(), ModeConfig::default());
        modes.insert(
            "tall".to_string(),
            ModeConfig {
                size: Some("350x750".to_string()),
                ..ModeConfig::default()
            },
        );
        modes.insert(
            "boat-eye".to_string(),
            ModeConfig {
                size: Some("384x16384".to_string()),
                sensitivity: Some(Sensitivity::Text("-0.9375".to_string())),
                ..ModeConfig::default()
            },
        );
        modes.insert(
            "wide".to_string(),
            ModeConfig {
                size: Some("1920x420".to_string()),
                ..ModeConfig::default()
            },
        );

        let mut mode_keys = BTreeMap::new();
        mode_keys.insert("tall".to_string(), ",H".to_string());
        mode_keys.insert("boat-eye".to_string(), ",J".to_string());
        mode_keys.insert("wide".to_string(), ",Z".to_string());

        Self {
            on_start: Vec::new(),
            on_destroy: Vec::new(),
            on_toggle_binds: Vec::new(),
            binds: Binds {
                toggle_binds: Some(",HOME".to_string()),
                mode_switch: mode_keys,
                custom: BTreeMap::new(),
                extra: BTreeMap::new(),
            },
            mode_switch: ModeSwitch {
                default: ModeConfig {
                    size: Some("fullscreen".to_string()),
                    sensitivity: Some(Sensitivity::Text("0.0".to_string())),
                    ..ModeConfig::default()
                },
                modes,
                extra: BTreeMap::new(),
            },
            minecraft: Minecraft {
                window_class_regex: Some("Minecraft".to_string()),
                window_title_regex: Some("Minecraft".to_string()),
                observe_state: Some(ObserveState {
                    enabled: Some(true),
                    extra: BTreeMap::new(),
                }),
                prism_launcher: Some(PrismLauncher {
                    auto_replace_wrapper_command: Some(AutoReplaceWrapper {
                        enabled: Some(true),
                        inner_command: None,
                        extra: BTreeMap::new(),
                    }),
                    auto_launch: Some(true),
                    ..PrismLauncher::default()
                }),
                ..Minecraft::default()
            },
            auto_destroy_on_exit: Some(true),
            ..Profile::default()
        }
    }
}

/// Optional session monitor layout. Mirrors the user-facing behavior of the
/// `mcsr-monitors.sh` helper: switch the primary monitor to a lower mode for
/// the session and align the secondary monitor, then restore both on destroy.
///
/// All values are optional so existing profiles are untouched. Missing values
/// fall back to [`Monitors::defaults`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_start_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_restore_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_secondary: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_secondary: Option<bool>,
    /// Explicit visual layout for session start. When present (and non-empty),
    /// it overrides the primary/secondary mode/position fields for that state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_layout: Option<MonitorLayout>,
    /// Explicit visual layout restored on session destroy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_layout: Option<MonitorLayout>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MonitorLayout {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outputs: BTreeMap<String, MonitorOutput>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl MonitorLayout {
    pub fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MonitorOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Monitors {
    pub fn defaults() -> Self {
        Self {
            enabled: Some(false),
            primary: Some("DP-1".to_string()),
            primary_start_mode: Some("1920x1080@144".to_string()),
            primary_restore_mode: Some("2560x1440@144".to_string()),
            primary_position: Some("2560x0".to_string()),
            scale: Some(1.0),
            secondary: Some("HDMI-A-1".to_string()),
            align_secondary: Some(true),
            restore_secondary: Some(true),
            start_layout: None,
            restore_layout: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }

    pub fn primary(&self) -> &str {
        self.primary
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("DP-1")
    }

    pub fn primary_start_mode(&self) -> &str {
        self.primary_start_mode
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("1920x1080@144")
    }

    pub fn primary_restore_mode(&self) -> &str {
        self.primary_restore_mode
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("2560x1440@144")
    }

    pub fn primary_position(&self) -> &str {
        self.primary_position
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("2560x0")
    }

    pub fn scale(&self) -> f64 {
        self.scale.unwrap_or(1.0)
    }

    pub fn secondary(&self) -> &str {
        self.secondary
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("HDMI-A-1")
    }

    pub fn align_secondary(&self) -> bool {
        self.align_secondary.unwrap_or(true)
    }

    pub fn restore_secondary(&self) -> bool {
        self.restore_secondary.unwrap_or(true)
    }

    /// Fills missing fields with defaults without discarding unknown fields.
    pub fn with_defaults(&self) -> Self {
        Self {
            enabled: Some(self.enabled()),
            primary: Some(self.primary().to_string()),
            primary_start_mode: Some(self.primary_start_mode().to_string()),
            primary_restore_mode: Some(self.primary_restore_mode().to_string()),
            primary_position: Some(self.primary_position().to_string()),
            scale: Some(self.scale()),
            secondary: Some(self.secondary().to_string()),
            align_secondary: Some(self.align_secondary()),
            restore_secondary: Some(self.restore_secondary()),
            start_layout: self.start_layout.clone(),
            restore_layout: self.restore_layout.clone(),
            extra: self.extra.clone(),
        }
    }
}

/// Optional automatic world cleanup. All fields are optional so older profiles
/// and partial objects keep working; missing values use the documented
/// defaults. Unknown fields are preserved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorldCleanup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// Kept as a signed value so an invalid negative keep reaches validation
    /// as a typed configuration error instead of a deserialization failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<i64>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl WorldCleanup {
    pub fn defaults() -> Self {
        Self {
            enabled: Some(false),
            regex: Some(WORLD_CLEANUP_DEFAULT_REGEX.to_string()),
            keep: Some(WORLD_CLEANUP_DEFAULT_KEEP as i64),
            extra: BTreeMap::new(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }

    pub fn regex(&self) -> &str {
        self.regex
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or(WORLD_CLEANUP_DEFAULT_REGEX)
    }

    pub fn keep(&self) -> u32 {
        match self.keep {
            Some(value) if (0..=u32::MAX as i64).contains(&value) => value as u32,
            Some(_) => 0,
            None => WORLD_CLEANUP_DEFAULT_KEEP,
        }
    }

    /// Fills missing fields with defaults without discarding unknown fields.
    pub fn with_defaults(&self) -> Self {
        Self {
            enabled: Some(self.enabled()),
            regex: Some(self.regex().to_string()),
            keep: Some(self.keep() as i64),
            extra: self.extra.clone(),
        }
    }
}

/// Parses the legacy managed onDestroy command used by older GUI versions:
/// `$HYPRMCSR delete-old-worlds "<regex>" <keep>`. Only commands that mention
/// hyprmcsr are considered managed.
pub fn parse_legacy_world_cleanup(command: &str) -> Option<WorldCleanup> {
    if !command.contains("$HYPRMCSR") && !command.to_lowercase().contains("hyprmcsr") {
        return None;
    }
    let pattern = regex::Regex::new(
        r#"(?i)delete-old-worlds\s+(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))\s+(\d+)"#,
    )
    .ok()?;
    let captures = pattern.captures(command)?;
    let regex = captures
        .get(1)
        .or_else(|| captures.get(2))
        .or_else(|| captures.get(3))?
        .as_str()
        .to_string();
    let keep = captures.get(4)?.as_str().parse::<u32>().ok()?;
    Some(WorldCleanup {
        enabled: Some(true),
        regex: Some(regex),
        keep: Some(keep as i64),
        extra: BTreeMap::new(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Binds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_binds: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mode_switch: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, BindCommands>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BindCommands {
    One(String),
    Many(Vec<String>),
    Other(Value),
}

impl BindCommands {
    pub fn commands(&self) -> Vec<&str> {
        match self {
            BindCommands::One(cmd) => vec![cmd.as_str()],
            BindCommands::Many(cmds) => cmds.iter().map(String::as_str).collect(),
            BindCommands::Other(_) => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModeSwitch {
    #[serde(default)]
    pub default: ModeConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, ModeConfig>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<Sensitivity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_enter: Vec<Command>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_exit: Vec<Command>,
    /// Optional projector layout (`projector.layouts.<name>`) shown while this
    /// mode is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector: Option<String>,
    /// Move the game window to the headless output for this mode, so the whole
    /// window (including what a monitor cannot show) is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_output: Option<bool>,
    /// Refresh rate of the headless output, e.g. `144`. Default: the refresh
    /// rate of the monitor the game was on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_refresh: Option<f64>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The projector: one fullscreen viewer window at the bottom of the stack that
/// draws panes of the game window (magnified or 1:1). Started once per session;
/// a mode switch only selects a layout, it never re-maps the window.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectorConfig {
    /// Output to show the projector on: name, index, `primary` (the game's
    /// physical monitor, the Monitors tab's primary output when connected) or
    /// `secondary`. Default `primary`. Never a headless output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// Frame rate cap, default: uncapped, damage-driven.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    /// Layouts a mode can select with `modeSwitch.modes.<mode>.projector`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, Vec<ProjectorPane>>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ProjectorConfig {
    /// The effective monitor selector; `primary` when unset.
    pub fn monitor(&self) -> &str {
        self.monitor.as_deref().map(str::trim).unwrap_or("primary")
    }
}

/// One pane of a projector layout.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectorPane {
    /// Only used in warnings and the control file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `[x, y, w, h]` in game window pixels, or `"band"`: the part of the
    /// window a monitor of the projector's height would show, vertically
    /// centred.
    pub src: ProjectorSrc,
    /// `[x, y]` in projector window pixels, or `"center"`.
    pub dst: ProjectorDst,
    /// Positive integers; the pane is drawn `src * scale` pixels big. Not
    /// combinable with `size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[u32; 2]>,
    /// Target size in projector pixels, for non-integer magnification (e.g.
    /// the EyeZoom panel). Not combinable with `scale` or `"eyezoom"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// Include the compositor's pointer in this pane's capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<bool>,
    /// Unset/`none`, `ruler` (the fixed generated ruler), `eyezoom` (the
    /// per-pane Toolscreen ruler) or a PNG path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<String>,
    /// Labelled columns per side of the `eyezoom` overlay, default 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_width: Option<u32>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ProjectorPane {
    pub fn scale(&self) -> [u32; 2] {
        self.scale.unwrap_or([1, 1])
    }

    pub fn cursor(&self) -> bool {
        self.cursor.unwrap_or(false)
    }
}

/// A pane source: game window pixels, the `"band"` keyword or a rect centred
/// in the game window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ProjectorSrc {
    /// Only `"band"` is accepted; validated by [`validate_profile`].
    Band(String),
    Rect([i32; 4]),
    /// `{"center": [w, h]}`: a `w x h` rect centred in the game window, like
    /// Toolscreen's clone strip.
    Center {
        #[serde(rename = "center")]
        center: [i32; 2],
    },
}

impl ProjectorSrc {
    pub fn is_band(&self) -> bool {
        matches!(self, ProjectorSrc::Band(value) if value.trim() == "band")
    }
}

/// A pane destination: projector window pixels or a keyword (`"center"`,
/// `"eyezoom"`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ProjectorDst {
    /// Only `"center"` and `"eyezoom"` are accepted; validated by
    /// [`validate_profile`].
    Keyword(String),
    Point([i32; 2]),
}

impl ProjectorDst {
    pub fn is_center(&self) -> bool {
        matches!(self, ProjectorDst::Keyword(value) if value.trim() == "center")
    }

    pub fn is_eyezoom(&self) -> bool {
        matches!(self, ProjectorDst::Keyword(value) if value.trim() == "eyezoom")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Sensitivity {
    Text(String),
    Number(serde_json::Number),
}

impl Sensitivity {
    pub fn as_hypr_value(&self) -> String {
        match self {
            Sensitivity::Text(value) => value.clone(),
            Sensitivity::Number(value) => value.to_string(),
        }
    }

    pub fn parse_numeric(&self) -> Option<f64> {
        self.as_hypr_value().trim().parse::<f64>().ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Minecraft {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_start: Vec<Command>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_class_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observe_state: Option<ObserveState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observe_log: Option<ObserveState>,
    /// Launcher backend: `"prism"` (default) or `"mcsr"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism_launcher: Option<PrismLauncher>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcsr_launcher: Option<McsrLauncher>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism_wrapper_command: Option<DeprecatedWrapperCommand>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherBackend {
    Prism,
    Mcsr,
}

impl LauncherBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            LauncherBackend::Prism => "prism",
            LauncherBackend::Mcsr => "mcsr",
        }
    }
}

impl Minecraft {
    /// Unknown or missing `launcher` values fall back to PrismLauncher so
    /// existing profiles keep working.
    pub fn launcher(&self) -> LauncherBackend {
        match self.launcher.as_deref().map(str::trim) {
            Some(value) if value.eq_ignore_ascii_case("mcsr") => LauncherBackend::Mcsr,
            _ => LauncherBackend::Prism,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct McsrLauncher {
    /// Folder that contains `launcher/`; the launcher is started with this as
    /// its working directory because MCSR resolves its base directory from CWD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_dir: Option<String>,
    /// Path to `MCSRLauncher.jar`, or a command such as `java -jar …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_launch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_wrapper: Option<bool>,
    /// Optional command placed after `instance-wrapper` in the wrapper string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper_inner_command: Option<String>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl McsrLauncher {
    pub fn base_dir(&self) -> Option<&str> {
        self.base_dir
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub fn launcher(&self) -> Option<&str> {
        self.launcher
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub fn instance_id(&self) -> Option<&str> {
        self.instance_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub fn auto_launch(&self) -> bool {
        self.auto_launch.unwrap_or(false)
    }

    pub fn manage_wrapper(&self) -> bool {
        self.manage_wrapper.unwrap_or(false)
    }

    pub fn wrapper_inner_command(&self) -> Option<&str> {
        self.wrapper_inner_command
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ObserveState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PrismLauncher {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flatpak: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_launch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_replace_wrapper_command: Option<AutoReplaceWrapper>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl PrismLauncher {
    pub fn flatpak(&self) -> bool {
        self.flatpak.unwrap_or(false)
    }

    pub fn auto_launch(&self) -> bool {
        self.auto_launch.unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoReplaceWrapper {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_command: Option<String>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeprecatedWrapperCommand {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_replace: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism_minecraft_instance_ids: Option<Vec<String>>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Command {
    Simple(String),
    Conditional(ConditionalCommand),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalCommand {
    #[serde(default, rename = "if", skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    pub exec: String,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Command {
    pub fn exec(&self) -> &str {
        match self {
            Command::Simple(cmd) => cmd,
            Command::Conditional(cmd) => &cmd.exec,
        }
    }

    pub fn condition(&self) -> Option<&str> {
        match self {
            Command::Simple(_) => None,
            Command::Conditional(cmd) => cmd.condition.as_deref().filter(|c| !c.trim().is_empty()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Repositories {
    #[serde(default)]
    pub jar: BTreeMap<String, String>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

pub fn load_profile(paths: &Paths) -> Result<Profile> {
    let path = &paths.profile_file;
    let raw = fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.clone(),
        source,
    })?;
    let profile: Profile = serde_json::from_str(&raw).map_err(|source| Error::Json {
        path: path.clone(),
        source,
    })?;
    validate_profile(&profile)?;
    Ok(profile)
}

pub fn load_profile_file(path: &Path) -> Result<Profile> {
    let raw = fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let profile: Profile = serde_json::from_str(&raw).map_err(|source| Error::Json {
        path: path.to_path_buf(),
        source,
    })?;
    validate_profile(&profile)?;
    Ok(profile)
}

pub fn save_profile(paths: &Paths, profile: &Profile) -> Result<()> {
    validate_profile(profile)?;
    let mut bytes = serde_json::to_vec_pretty(profile)
        .map_err(|source| Error::Config(format!("cannot serialize profile: {source}")))?;
    bytes.push(b'\n');
    atomic_write(&paths.profile_file, &bytes)
}

pub fn profile_exists(paths: &Paths) -> bool {
    paths.profile_file.is_file()
}

pub fn load_repositories(paths: &Paths) -> Result<Repositories> {
    let raw = fs::read_to_string(&paths.repositories_file).map_err(|source| Error::Read {
        path: paths.repositories_file.clone(),
        source,
    })?;
    serde_json::from_str(&raw).map_err(|source| Error::Json {
        path: paths.repositories_file.clone(),
        source,
    })
}

pub fn save_repositories(paths: &Paths, repos: &Repositories) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(repos)
        .map_err(|source| Error::Config(format!("cannot serialize repositories: {source}")))?;
    bytes.push(b'\n');
    atomic_write(&paths.repositories_file, &bytes)
}

pub fn validate_repository_name(name: &str) -> Result<()> {
    if name.trim() != name || name.is_empty() {
        return Err(Error::Config(
            "repository name must be non-empty and have no surrounding whitespace".to_string(),
        ));
    }
    let valid = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(Error::Config(format!(
            "invalid repository name {name:?}: use letters, digits, '.', '_' and '-'"
        )));
    }
    Ok(())
}

pub fn validate_repository_slug(slug: &str) -> Result<()> {
    if slug.trim() != slug {
        return Err(Error::Config(
            "repository must not have surrounding whitespace".to_string(),
        ));
    }
    let Some((owner, repo)) = slug.split_once('/') else {
        return Err(Error::Config(format!(
            "invalid repository {slug:?}: expected owner/repo"
        )));
    };
    let valid_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    if !valid_part(owner) || !valid_part(repo) || repo.contains('/') {
        return Err(Error::Config(format!(
            "invalid repository {slug:?}: expected owner/repo using letters, digits, '.', '_' and '-'"
        )));
    }
    Ok(())
}

pub fn load_raw(path: &Path) -> Result<Value> {
    let raw = fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&raw).map_err(|source| Error::Json {
        path: path.to_path_buf(),
        source,
    })
}

pub fn get_value(paths: &Paths, name: Option<&str>, dotted: Option<&str>) -> Result<Value> {
    let path = match name {
        Some(name) => paths.profile_file_for(name)?,
        None => paths.profile_file.clone(),
    };
    let root = load_raw(&path)?;
    let Some(dotted) = dotted.filter(|p| !p.is_empty()) else {
        return Ok(root);
    };
    let mut current = &root;
    for segment in dotted.split('.') {
        current = navigate(current, segment).ok_or_else(|| {
            Error::Config(format!(
                "path {dotted:?} does not exist in {}",
                path.display()
            ))
        })?;
    }
    Ok(current.clone())
}

pub fn set_value(paths: &Paths, name: Option<&str>, dotted: &str, value: Value) -> Result<Value> {
    let path = match name {
        Some(name) => paths.profile_file_for(name)?,
        None => paths.profile_file.clone(),
    };
    let mut root = load_raw(&path)?;
    let segments: Vec<&str> = dotted.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Err(Error::Config("empty config path".to_string()));
    }
    let mut current = &mut root;
    for segment in &segments[..segments.len() - 1] {
        current = navigate_mut(current, segment).ok_or_else(|| {
            Error::Config(format!(
                "path {dotted:?} does not exist in {}",
                path.display()
            ))
        })?;
    }
    let last = segments[segments.len() - 1];
    match current {
        Value::Object(map) => {
            map.insert(last.to_string(), value.clone());
        }
        other => {
            return Err(Error::Config(format!(
                "cannot set {last:?} on {}",
                kind(other)
            )));
        }
    }
    let parsed: Profile = serde_json::from_value(root.clone()).map_err(|source| {
        Error::Config(format!("edit would make the profile invalid: {source}"))
    })?;
    validate_profile(&parsed)?;
    let mut bytes = serde_json::to_vec_pretty(&root)
        .map_err(|source| Error::Config(format!("cannot serialize profile: {source}")))?;
    bytes.push(b'\n');
    atomic_write(&path, &bytes)?;
    Ok(value)
}

fn navigate<'a>(value: &'a Value, segment: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

fn navigate_mut<'a>(value: &'a mut Value, segment: &str) -> Option<&'a mut Value> {
    match value {
        Value::Object(map) => map.get_mut(segment),
        Value::Array(items) => segment
            .parse::<usize>()
            .ok()
            .and_then(move |i| items.get_mut(i)),
        _ => None,
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| Error::Write {
        path: path.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent"),
    })?;
    fs::create_dir_all(parent).map_err(|source| Error::Write {
        path: parent.to_path_buf(),
        source,
    })?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.tmp.{}.{}", std::process::id(), seq));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(source) = result {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Write {
            path: path.to_path_buf(),
            source,
        });
    }
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn validate_file(paths: &Paths, name: Option<&str>) -> ValidateReport {
    let file = match name {
        Some(name) => match paths.profile_file_for(name) {
            Ok(file) => file,
            Err(err) => return invalid(err.to_string()),
        },
        None => paths.profile_file.clone(),
    };
    match load_profile_file(&file) {
        Ok(profile) => match validate_profile(&profile) {
            Ok(warnings) => ValidateReport {
                valid: true,
                warnings,
                errors: Vec::new(),
            },
            Err(err) => invalid(err.to_string()),
        },
        Err(err) => invalid(err.to_string()),
    }
}

pub fn validate_value(value: &Value) -> ValidateReport {
    match serde_json::from_value::<Profile>(value.clone()) {
        Ok(profile) => match validate_profile(&profile) {
            Ok(warnings) => ValidateReport {
                valid: true,
                warnings,
                errors: Vec::new(),
            },
            Err(err) => invalid(err.to_string()),
        },
        Err(err) => invalid(format!("invalid profile: {err}")),
    }
}

fn invalid(message: String) -> ValidateReport {
    ValidateReport {
        valid: false,
        warnings: Vec::new(),
        errors: vec![message],
    }
}

pub fn validate_profile(profile: &Profile) -> Result<Vec<String>> {
    let mut warnings = profile.warnings();

    if let Some(monitors) = &profile.monitors {
        validate_monitors(monitors)?;
    }

    if let Some(cleanup) = &profile.world_cleanup {
        validate_world_cleanup(cleanup)?;
    }

    if let Some(pattern) = profile.minecraft.window_class_regex.as_deref() {
        regex::Regex::new(pattern)
            .map_err(|err| Error::Config(format!("invalid windowClassRegex: {err}")))?;
    }
    if let Some(pattern) = profile.minecraft.window_title_regex.as_deref() {
        regex::Regex::new(pattern)
            .map_err(|err| Error::Config(format!("invalid windowTitleRegex: {err}")))?;
    }

    if profile.minecraft.launcher() == LauncherBackend::Mcsr {
        validate_mcsr_launcher(profile.minecraft.mcsr_launcher.as_ref())?;
    }

    if let Some(key) = profile.binds.toggle_binds.as_deref() {
        validate_bind_spec(key)?;
    }
    for (mode, key) in &profile.binds.mode_switch {
        if mode.trim().is_empty() {
            return Err(Error::Config(
                "empty mode name in binds.modeSwitch".to_string(),
            ));
        }
        validate_bind_spec(key)?;
    }
    for (key, commands) in &profile.binds.custom {
        validate_bind_spec(key)?;
        if let BindCommands::Other(value) = commands {
            warnings.push(format!(
                "binds.custom[{key:?}] is neither a string nor a string array; it will be ignored ({})",
                kind(value)
            ));
        }
    }

    if let Some(size) = profile.mode_switch.default.size.as_deref() {
        validate_size(size)?;
    }
    if let Some(sensitivity) = &profile.mode_switch.default.sensitivity {
        validate_sensitivity(sensitivity)?;
    }
    for (name, mode) in &profile.mode_switch.modes {
        if name.trim().is_empty() {
            return Err(Error::Config(
                "empty mode name in modeSwitch.modes".to_string(),
            ));
        }
        if let Some(size) = mode.size.as_deref() {
            validate_size(size)?;
        }
        if let Some(sensitivity) = &mode.sensitivity {
            validate_sensitivity(sensitivity)?;
        }
        for cmd in mode.on_enter.iter().chain(mode.on_exit.iter()) {
            validate_command(cmd)?;
        }
    }
    for cmd in profile
        .on_start
        .iter()
        .chain(profile.on_destroy.iter())
        .chain(profile.on_toggle_binds.iter())
        .chain(profile.minecraft.on_start.iter())
        .chain(profile.mode_switch.default.on_enter.iter())
        .chain(profile.mode_switch.default.on_exit.iter())
    {
        validate_command(cmd)?;
    }

    validate_projector(profile)?;

    if let Some(warning) = virtual_output_warning(profile) {
        warnings.push(warning);
    }

    Ok(warnings)
}

/// With a virtual output the game is not on a physical monitor during that mode,
/// so an OBS monitor capture records the projector instead of the game. hyprmcsr
/// cannot see what OBS records; it only warns (Rules v8 §A.2 needs the run
/// itself).
fn virtual_output_warning(profile: &Profile) -> Option<String> {
    let virtual_output = profile.mode_switch.default.virtual_output == Some(true)
        || profile
            .mode_switch
            .modes
            .values()
            .any(|config| config.virtual_output == Some(true));
    if !virtual_output {
        return None;
    }
    const HINT: &str = "virtual output: record with obs-vkcapture (obs-gamecapture) or an OBS window \
                        capture; a monitor capture does not contain the game while it is on the \
                        virtual output";
    match crate::prism::managed_wrapper_inner(profile) {
        Some(Some(command)) if command.contains("obs-gamecapture") => None,
        Some(_) => Some(format!(
            "the launcher wrapper does not start obs-gamecapture; {HINT}"
        )),
        None => Some(format!(
            "hyprmcsr does not manage the launcher wrapper and cannot check it; {HINT}"
        )),
    }
}

fn is_headless_output(name: &str) -> bool {
    name.trim().to_ascii_uppercase().starts_with("HEADLESS-")
}

/// The pixel size of a mode size, if it has one (`fullscreen` has none).
fn pixel_size(size: Option<&str>) -> Option<(i64, i64)> {
    let (w, h) = size?.trim().split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn validate_projector(profile: &Profile) -> Result<()> {
    if let Some(projector) = &profile.projector {
        let monitor = projector.monitor();
        if monitor.is_empty() {
            return Err(Error::Config(
                "projector.monitor must not be empty".to_string(),
            ));
        }
        if is_headless_output(monitor) {
            return Err(Error::Config(format!(
                "projector.monitor must not be a headless output (got {monitor:?}); nobody looks at it"
            )));
        }
        if projector.fps == Some(0) {
            return Err(Error::Config("projector.fps must be positive".to_string()));
        }
        for (name, layout) in &projector.layouts {
            if name.trim().is_empty() {
                return Err(Error::Config(
                    "empty layout name in projector.layouts".to_string(),
                ));
            }
            for (index, pane) in layout.iter().enumerate() {
                let path = format!("projector.layouts.{name}[{index}]");
                if let ProjectorSrc::Band(value) = &pane.src {
                    if !pane.src.is_band() {
                        return Err(Error::Config(format!(
                            "{path}.src must be [x, y, w, h], \"band\" or {{\"center\": [w, h]}}, \
                             got {value:?}"
                        )));
                    }
                }
                if let ProjectorDst::Keyword(value) = &pane.dst {
                    if !pane.dst.is_center() && !pane.dst.is_eyezoom() {
                        return Err(Error::Config(format!(
                            "{path}.dst must be [x, y], \"center\" or \"eyezoom\", got {value:?}"
                        )));
                    }
                }
                if let ProjectorSrc::Rect([_, _, w, h]) = &pane.src {
                    if *w <= 0 || *h <= 0 {
                        return Err(Error::Config(format!("{path}.src needs a positive size")));
                    }
                }
                if let ProjectorSrc::Center { center: [w, h] } = &pane.src {
                    if *w <= 0 || *h <= 0 {
                        return Err(Error::Config(format!(
                            "{path}.src.center needs a positive size"
                        )));
                    }
                }
                if let Some([x, y]) = pane.scale {
                    if x == 0 || y == 0 {
                        return Err(Error::Config(format!(
                            "{path}.scale must be two integers >= 1"
                        )));
                    }
                }
                if let Some([w, h]) = pane.size {
                    if w == 0 || h == 0 {
                        return Err(Error::Config(format!(
                            "{path}.size must be two integers >= 1"
                        )));
                    }
                }
                if pane.scale.is_some() && pane.size.is_some() {
                    return Err(Error::Config(format!(
                        "{path} must give scale or size, not both"
                    )));
                }
                if pane.dst.is_eyezoom() && (pane.scale.is_some() || pane.size.is_some()) {
                    return Err(Error::Config(format!(
                        "{path}.dst \"eyezoom\" sets the size itself; drop scale/size"
                    )));
                }
                if pane
                    .overlay
                    .as_deref()
                    .is_some_and(|overlay| overlay.trim().is_empty())
                {
                    return Err(Error::Config(format!("{path}.overlay must not be empty")));
                }
                if pane.overlay_width == Some(0) {
                    return Err(Error::Config(format!(
                        "{path}.overlayWidth must be at least 1"
                    )));
                }
            }
        }
    }

    for (mode, config) in &profile.mode_switch.modes {
        validate_projector_mode(profile, &format!("modeSwitch.modes.{mode}"), config)?;
    }
    validate_projector_mode(profile, "modeSwitch.default", &profile.mode_switch.default)?;
    Ok(())
}

fn validate_projector_mode(profile: &Profile, path: &str, config: &ModeConfig) -> Result<()> {
    // The effective size: the mode's own, otherwise `modeSwitch.default.size`.
    let size = config
        .size
        .clone()
        .or_else(|| profile.mode_switch.default.size.clone());
    if let Some(rate) = config.virtual_refresh {
        if !(rate.is_finite() && rate > 1.0) {
            return Err(Error::Config(format!(
                "{path}.virtualRefresh must be a number > 1"
            )));
        }
    }
    if config.virtual_output == Some(true) {
        match size.as_deref().map(str::trim) {
            Some("fullscreen") => {
                return Err(Error::Config(format!(
                    "{path}.virtualOutput needs a real pixel size, not \"fullscreen\""
                )));
            }
            None | Some("") => {
                return Err(Error::Config(format!("{path}.virtualOutput needs a size")));
            }
            Some(_) => {}
        }
    }
    let Some(name) = config.projector.as_deref() else {
        return Ok(());
    };
    let name = name.trim();
    let Some(layout) = profile
        .projector
        .as_ref()
        .and_then(|projector| projector.layouts.get(name))
    else {
        return Err(Error::Config(format!(
            "{path}.projector names the unknown layout {name:?}"
        )));
    };
    // A layout may be shared by modes of different sizes; `src` has to fit the
    // window of each mode that selects it.
    if let Some((w, h)) = pixel_size(size.as_deref()) {
        for (index, pane) in layout.iter().enumerate() {
            if let ProjectorSrc::Rect([x, y, pane_w, pane_h]) = &pane.src {
                if *x < 0
                    || *y < 0
                    || *x as i64 + *pane_w as i64 > w
                    || *y as i64 + *pane_h as i64 > h
                {
                    return Err(Error::Config(format!(
                        "projector.layouts.{name}[{index}].src ({x}, {y}, {pane_w}, {pane_h}) \
                         lies outside the {w}x{h} window of {path}"
                    )));
                }
            }
            if let ProjectorSrc::Center {
                center: [pane_w, pane_h],
            } = &pane.src
            {
                if *pane_w as i64 > w || *pane_h as i64 > h {
                    return Err(Error::Config(format!(
                        "projector.layouts.{name}[{index}].src.center ({pane_w}, {pane_h}) \
                         does not fit the {w}x{h} window of {path}"
                    )));
                }
            }
        }
    }
    Ok(())
}

fn validate_mcsr_launcher(launcher: Option<&McsrLauncher>) -> Result<()> {
    let Some(launcher) = launcher else {
        return Err(Error::Config(
            "minecraft.launcher is \"mcsr\" but minecraft.mcsrLauncher is missing".to_string(),
        ));
    };
    if launcher.base_dir().is_none() {
        return Err(Error::Config(
            "minecraft.mcsrLauncher.baseDir is required when using the MCSR Launcher".to_string(),
        ));
    }
    if launcher.launcher().is_none() {
        return Err(Error::Config(
            "minecraft.mcsrLauncher.launcher is required when using the MCSR Launcher".to_string(),
        ));
    }
    if (launcher.auto_launch() || launcher.manage_wrapper()) && launcher.instance_id().is_none() {
        return Err(Error::Config(
            "minecraft.mcsrLauncher.instanceId is required when autoLaunch or manageWrapper is enabled"
                .to_string(),
        ));
    }
    Ok(())
}

fn validate_command(cmd: &Command) -> Result<()> {
    if cmd.exec().trim().is_empty() {
        return Err(Error::Config("command has an empty exec field".to_string()));
    }
    Ok(())
}

pub fn validate_world_cleanup(cleanup: &WorldCleanup) -> Result<()> {
    regex::Regex::new(cleanup.regex())
        .map_err(|err| Error::Config(format!("invalid worldCleanup.regex: {err}")))?;
    if let Some(keep) = cleanup.keep {
        if !(0..=u32::MAX as i64).contains(&keep) {
            return Err(Error::Config(format!(
                "invalid worldCleanup.keep {keep}: expected a non-negative integer"
            )));
        }
    }
    Ok(())
}

pub fn validate_monitors(monitors: &Monitors) -> Result<()> {
    validate_monitor_name("monitors.primary", monitors.primary())?;
    validate_monitor_name("monitors.secondary", monitors.secondary())?;
    validate_monitor_mode("monitors.primaryStartMode", monitors.primary_start_mode())?;
    validate_monitor_mode(
        "monitors.primaryRestoreMode",
        monitors.primary_restore_mode(),
    )?;
    validate_monitor_position("monitors.primaryPosition", monitors.primary_position())?;
    let scale = monitors.scale();
    if !scale.is_finite() || scale <= 0.0 {
        return Err(Error::Config(format!(
            "invalid monitors.scale {scale:?}: expected a positive number"
        )));
    }
    if monitors.enabled() && monitors.primary() == monitors.secondary() {
        return Err(Error::Config(
            "monitors.primary and monitors.secondary must be different outputs".to_string(),
        ));
    }
    for (state, layout) in [
        ("startLayout", monitors.start_layout.as_ref()),
        ("restoreLayout", monitors.restore_layout.as_ref()),
    ] {
        let Some(layout) = layout else { continue };
        for (name, output) in &layout.outputs {
            let field = format!("monitors.{state}.outputs.{name}");
            validate_monitor_name(&field, name)?;
            if let Some(mode) = output
                .mode
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                validate_monitor_mode(&format!("{field}.mode"), mode)?;
            }
            if let Some(position) = output
                .position
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                validate_monitor_position(&format!("{field}.position"), position)?;
            }
            if let Some(scale) = output.scale {
                if !scale.is_finite() || scale <= 0.0 {
                    return Err(Error::Config(format!(
                        "invalid {field}.scale {scale:?}: expected a positive number"
                    )));
                }
            }
        }
    }
    Ok(())
}

fn validate_monitor_name(field: &str, value: &str) -> Result<()> {
    let valid = !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: expected a Hyprland output name like DP-1"
        )));
    }
    Ok(())
}

fn validate_monitor_mode(field: &str, value: &str) -> Result<()> {
    let (size, rate) = match value.split_once('@') {
        Some((size, rate)) => (size, Some(rate)),
        None => (value, None),
    };
    let Some((width, height)) = size.split_once('x') else {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: expected \"WxH\" or \"WxH@Hz\""
        )));
    };
    let positive = |text: &str| text.parse::<u32>().ok().filter(|value| *value > 0);
    if positive(width).is_none() || positive(height).is_none() {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: width and height must be positive integers"
        )));
    }
    if let Some(rate) = rate {
        if rate
            .parse::<f64>()
            .ok()
            .filter(|value| *value > 0.0)
            .is_none()
        {
            return Err(Error::Config(format!(
                "invalid {field} {value:?}: refresh rate must be a positive number"
            )));
        }
    }
    Ok(())
}

fn validate_monitor_position(field: &str, value: &str) -> Result<()> {
    let Some((x, y)) = value.split_once('x') else {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: expected \"XxY\""
        )));
    };
    if x.parse::<i32>().is_err() || y.parse::<i32>().is_err() {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: X and Y must be integers"
        )));
    }
    Ok(())
}

pub fn validate_size(size: &str) -> Result<()> {
    if size == "fullscreen" {
        return Ok(());
    }
    let Some((w, h)) = size.split_once('x') else {
        return Err(Error::Config(format!(
            "invalid size {size:?}: expected \"WxH\" or \"fullscreen\""
        )));
    };
    let width = w.parse::<u32>().ok();
    let height = h.parse::<u32>().ok();
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Ok(()),
        _ => Err(Error::Config(format!(
            "invalid size {size:?}: width and height must be positive integers"
        ))),
    }
}

fn validate_sensitivity(value: &Sensitivity) -> Result<()> {
    // The reference treats an empty string as "do not change sensitivity".
    if matches!(value, Sensitivity::Text(text) if text.trim().is_empty()) {
        return Ok(());
    }
    if value.parse_numeric().is_none() {
        return Err(Error::Config(format!(
            "invalid sensitivity {:?}: expected a number",
            value.as_hypr_value()
        )));
    }
    Ok(())
}

pub fn validate_bind_spec(key: &str) -> Result<()> {
    if key.trim().is_empty() {
        return Err(Error::Config("empty bind key".to_string()));
    }
    if key.contains('\n') || key.contains('\r') {
        return Err(Error::Config(format!(
            "bind key {key:?} contains a newline"
        )));
    }
    let commas = key.matches(',').count();
    if commas > 1 {
        return Err(Error::Config(format!(
            "bind key {key:?} contains more than one comma"
        )));
    }
    if commas == 1 {
        let (_, key_part) = key.rsplit_once(',').unwrap_or((key, ""));
        if key_part.trim().is_empty() {
            return Err(Error::Config(format!(
                "bind key {key:?} has an empty key part"
            )));
        }
    }
    Ok(())
}

pub fn profile_file_for_name(paths: &Paths, name: &str) -> Result<std::path::PathBuf> {
    validate_profile_name(name)?;
    Ok(paths.config_root.join(format!("{name}.profile.json")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn roundtrip(raw: &str) -> Value {
        let profile: Profile = serde_json::from_str(raw).unwrap();
        validate_profile(&profile).unwrap();
        serde_json::to_value(profile).unwrap()
    }

    #[test]
    fn preserves_unknown_fields_at_all_levels() {
        let raw = r#"{
          "downloadRoot": "/tmp/dl",
          "futureTop": {"a": 1},
          "binds": {"toggleBinds": ",HOME", "futureBinds": true, "custom": {",F1": ["a","b"]}},
          "modeSwitch": {
            "default": {"size": "fullscreen", "futureDefault": 1},
            "modes": {"tall": {"size": "350x750", "futureMode": "x"}},
            "futureModes": 1
          },
          "minecraft": {
            "windowClassRegex": "Minecraft",
            "futureMc": 2,
            "prismLauncher": {"instanceId": "1.16.1", "futurePrism": true}
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["futureTop"]["a"], 1);
        assert_eq!(value["binds"]["futureBinds"], true);
        assert_eq!(value["modeSwitch"]["futureModes"], 1);
        assert_eq!(value["modeSwitch"]["default"]["futureDefault"], 1);
        assert_eq!(value["modeSwitch"]["modes"]["tall"]["futureMode"], "x");
        assert_eq!(value["minecraft"]["futureMc"], 2);
        assert_eq!(value["minecraft"]["prismLauncher"]["futurePrism"], true);
    }

    #[test]
    fn deprecated_fields_roundtrip() {
        let raw = r#"{
          "minecraft": {
            "observeLog": {"enabled": false},
            "prismPrefix": "~/Prism",
            "prismWrapperCommand": {
              "autoReplace": true,
              "innerCommand": "obs-gamecapture",
              "prismMinecraftInstanceIds": ["a", "b"]
            }
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["minecraft"]["observeLog"]["enabled"], false);
        assert_eq!(value["minecraft"]["prismPrefix"], "~/Prism");
        assert_eq!(
            value["minecraft"]["prismWrapperCommand"]["autoReplace"],
            true
        );
        assert_eq!(
            value["minecraft"]["prismWrapperCommand"]["prismMinecraftInstanceIds"][1],
            "b"
        );
    }

    #[test]
    fn sensitivity_keeps_json_type() {
        let raw =
            r#"{"modeSwitch":{"modes":{"a":{"sensitivity":"0.0"},"b":{"sensitivity":-0.9375}}}}"#;
        let value = roundtrip(raw);
        assert!(value["modeSwitch"]["modes"]["a"]["sensitivity"].is_string());
        assert!(value["modeSwitch"]["modes"]["b"]["sensitivity"].is_number());
    }

    #[test]
    fn command_forms() {
        let raw = r#"{"onStart":["plain",{"if":"true","exec":"run","extra":1}]}"#;
        let value = roundtrip(raw);
        assert_eq!(value["onStart"][0], "plain");
        assert_eq!(value["onStart"][1]["exec"], "run");
        assert_eq!(value["onStart"][1]["extra"], 1);
    }

    #[test]
    fn rejects_bad_sizes_and_sensitivity() {
        let bad_size: Profile =
            serde_json::from_str(r#"{"modeSwitch":{"default":{"size":"full"}}}"#).unwrap();
        assert!(validate_profile(&bad_size).is_err());
        let bad_sens: Profile =
            serde_json::from_str(r#"{"modeSwitch":{"default":{"sensitivity":"fast"}}}"#).unwrap();
        assert!(validate_profile(&bad_sens).is_err());
        let bad_regex: Profile =
            serde_json::from_str(r#"{"minecraft":{"windowClassRegex":"["}}"#).unwrap();
        assert!(validate_profile(&bad_regex).is_err());
    }

    #[test]
    fn repository_validation() {
        assert!(validate_repository_name("Ninjabrain-Bot").is_ok());
        assert!(validate_repository_name("my.jar_1").is_ok());
        assert!(validate_repository_name("").is_err());
        assert!(validate_repository_name(" has-space").is_err());
        assert!(validate_repository_name("bad/name").is_err());

        assert!(validate_repository_slug("Ninjabrain1/Ninjabrain-Bot").is_ok());
        assert!(validate_repository_slug("owner/repo.git").is_ok());
        assert!(validate_repository_slug("owner").is_err());
        assert!(validate_repository_slug("owner/repo/extra").is_err());
        assert!(validate_repository_slug("owner /repo").is_err());
        assert!(validate_repository_slug("/repo").is_err());
    }

    #[test]
    fn bind_validation() {
        assert!(validate_bind_spec(",HOME").is_ok());
        assert!(validate_bind_spec("SUPER SHIFT, Q").is_ok());
        assert!(validate_bind_spec("HOME").is_ok());
        assert!(validate_bind_spec("").is_err());
        assert!(validate_bind_spec(",,").is_err());
        assert!(validate_bind_spec("A,\nB").is_err());
    }

    #[test]
    fn atomic_write_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        atomic_write(&path, b"one").unwrap();
        atomic_write(&path, b"two").unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "two");
    }

    #[test]
    fn minimal_profile_has_no_mode_presets_or_sizes() {
        let profile = Profile::minimal();
        assert!(profile.mode_switch.modes.is_empty());
        assert!(profile.mode_switch.default.size.is_none());
        assert!(profile.binds.mode_switch.is_empty());
        assert!(profile.binds.toggle_binds.is_none());
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn monitors_config_preserves_unknown_fields_and_defaults() {
        let raw = r#"{
          "monitors": {
            "enabled": true,
            "primary": "DP-2",
            "primaryStartMode": "1920x1080@144",
            "primaryRestoreMode": "2560x1440@144",
            "primaryPosition": "0x0",
            "secondary": "HDMI-A-1",
            "futureMonitorField": {"a": 1}
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["monitors"]["primary"], "DP-2");
        assert_eq!(value["monitors"]["futureMonitorField"]["a"], 1);
        let profile: Profile = serde_json::from_str(raw).unwrap();
        let monitors = profile.monitors.unwrap().with_defaults();
        assert!(monitors.enabled());
        assert_eq!(monitors.secondary(), "HDMI-A-1");
        assert_eq!(monitors.primary_position(), "0x0");
        assert_eq!(monitors.scale(), 1.0);
    }

    #[test]
    fn monitors_reject_invalid_values() {
        for raw in [
            r#"{"monitors":{"enabled":true,"primary":"DP-1","primaryStartMode":"full"}}"#,
            r#"{"monitors":{"enabled":true,"primary":"DP-1","primaryPosition":"0,0"}}"#,
            r#"{"monitors":{"enabled":true,"primary":"DP-1","secondary":"DP-1"}}"#,
            r#"{"monitors":{"enabled":true,"primary":"DP 1"}}"#,
            r#"{"monitors":{"enabled":true,"primary":"DP-1","scale":0}}"#,
            r#"{"monitors":{"enabled":true,"startLayout":{"outputs":{"DP-1":{"mode":"full"}}}}}"#,
            r#"{"monitors":{"enabled":true,"startLayout":{"outputs":{"DP-1":{"position":"bad"}}}}}"#,
            r#"{"monitors":{"enabled":true,"startLayout":{"outputs":{"DP 1":{"mode":"1920x1080"}}}}}"#,
        ] {
            let profile: Profile = serde_json::from_str(raw).unwrap();
            assert!(
                validate_profile(&profile).is_err(),
                "expected error for {raw}"
            );
        }
    }

    #[test]
    fn monitors_absent_is_untouched() {
        let value = roundtrip(r#"{"onStart":["echo hi"]}"#);
        assert!(value.get("monitors").is_none());
    }

    #[test]
    fn launcher_defaults_to_prism_and_roundtrips_mcsr() {
        let profile: Profile = serde_json::from_str("{}").unwrap();
        assert_eq!(profile.minecraft.launcher(), LauncherBackend::Prism);

        let raw = r#"{
          "minecraft": {
            "launcher": "mcsr",
            "mcsrLauncher": {
              "baseDir": "~/mcsr",
              "launcher": "MCSRLauncher.jar",
              "instanceId": "rsg",
              "autoLaunch": true,
              "manageWrapper": true,
              "futureMcsr": {"a": 1}
            }
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["minecraft"]["launcher"], "mcsr");
        assert_eq!(value["minecraft"]["mcsrLauncher"]["baseDir"], "~/mcsr");
        assert_eq!(value["minecraft"]["mcsrLauncher"]["instanceId"], "rsg");
        assert_eq!(value["minecraft"]["mcsrLauncher"]["futureMcsr"]["a"], 1);

        let profile: Profile = serde_json::from_str(raw).unwrap();
        assert_eq!(profile.minecraft.launcher(), LauncherBackend::Mcsr);
        let mcsr = profile.minecraft.mcsr_launcher.as_ref().unwrap();
        assert!(mcsr.auto_launch());
        assert!(mcsr.manage_wrapper());
    }

    #[test]
    fn mcsr_launcher_validation() {
        let missing = r#"{"minecraft":{"launcher":"mcsr"}}"#;
        let profile: Profile = serde_json::from_str(missing).unwrap();
        assert!(validate_profile(&profile).is_err());

        let missing_base =
            r#"{"minecraft":{"launcher":"mcsr","mcsrLauncher":{"launcher":"MCSRLauncher.jar"}}}"#;
        let profile: Profile = serde_json::from_str(missing_base).unwrap();
        assert!(validate_profile(&profile).is_err());

        let missing_jar =
            r#"{"minecraft":{"launcher":"mcsr","mcsrLauncher":{"baseDir":"~/mcsr"}}}"#;
        let profile: Profile = serde_json::from_str(missing_jar).unwrap();
        assert!(validate_profile(&profile).is_err());

        let missing_instance = r#"{"minecraft":{"launcher":"mcsr","mcsrLauncher":{"baseDir":"~/mcsr","launcher":"MCSRLauncher.jar","autoLaunch":true}}}"#;
        let profile: Profile = serde_json::from_str(missing_instance).unwrap();
        assert!(validate_profile(&profile).is_err());

        let missing_wrapper_instance = r#"{"minecraft":{"launcher":"mcsr","mcsrLauncher":{"baseDir":"~/mcsr","launcher":"MCSRLauncher.jar","manageWrapper":true}}}"#;
        let profile: Profile = serde_json::from_str(missing_wrapper_instance).unwrap();
        assert!(validate_profile(&profile).is_err());

        let valid = r#"{"minecraft":{"launcher":"mcsr","mcsrLauncher":{"baseDir":"~/mcsr","launcher":"MCSRLauncher.jar","autoLaunch":true,"instanceId":"rsg"}}}"#;
        let profile: Profile = serde_json::from_str(valid).unwrap();
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn world_cleanup_roundtrip_preserves_unknown_fields_and_defaults() {
        let raw = r#"{
          "worldCleanup": {
            "enabled": true,
            "regex": "^Run ",
            "keep": 12,
            "futureCleanup": {"a": 1}
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["worldCleanup"]["enabled"], true);
        assert_eq!(value["worldCleanup"]["regex"], "^Run ");
        assert_eq!(value["worldCleanup"]["keep"], 12);
        assert_eq!(value["worldCleanup"]["futureCleanup"]["a"], 1);

        let profile: Profile = serde_json::from_str(r#"{"worldCleanup":{}}"#).unwrap();
        let cleanup = profile.world_cleanup.as_ref().unwrap();
        assert!(!cleanup.enabled());
        assert_eq!(cleanup.regex(), WORLD_CLEANUP_DEFAULT_REGEX);
        assert_eq!(cleanup.keep(), WORLD_CLEANUP_DEFAULT_KEEP);
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn world_cleanup_rejects_invalid_regex_and_keep() {
        let bad_regex: Profile =
            serde_json::from_str(r#"{"worldCleanup":{"enabled":true,"regex":"["}}"#).unwrap();
        assert!(validate_profile(&bad_regex).is_err());

        let bad_keep: Profile =
            serde_json::from_str(r#"{"worldCleanup":{"enabled":true,"keep":-1}}"#).unwrap();
        assert!(validate_profile(&bad_keep).is_err());

        let too_large: Profile =
            serde_json::from_str(r#"{"worldCleanup":{"enabled":true,"keep":4294967296}}"#).unwrap();
        assert!(validate_profile(&too_large).is_err());
    }

    #[test]
    fn legacy_world_cleanup_is_a_read_only_fallback() {
        let raw = r#"{
          "onDestroy": [
            "echo keep",
            "$HYPRMCSR delete-old-worlds \"^Old \" 7",
            "$HYPRMCSR delete-old-worlds \"^New \" 2"
          ]
        }"#;
        let mut profile: Profile = serde_json::from_str(raw).unwrap();
        let (index, cleanup) = profile.legacy_world_cleanup().unwrap();
        assert_eq!(index, 1);
        assert!(cleanup.enabled());
        assert_eq!(cleanup.regex(), "^Old ");
        assert_eq!(cleanup.keep(), 7);

        let effective = profile.effective_world_cleanup().unwrap();
        assert_eq!(effective.regex(), "^Old ");

        profile.remove_legacy_world_cleanup();
        assert_eq!(profile.on_destroy.len(), 1);
        assert_eq!(profile.on_destroy[0].exec(), "echo keep");
    }

    #[test]
    fn structured_world_cleanup_wins_over_legacy() {
        let raw = r#"{
          "worldCleanup": {"enabled": false, "regex": "^Structured ", "keep": 3},
          "onDestroy": ["$HYPRMCSR delete-old-worlds \"^Legacy \" 9"]
        }"#;
        let profile: Profile = serde_json::from_str(raw).unwrap();
        let cleanup = profile.effective_world_cleanup().unwrap();
        assert!(!cleanup.enabled());
        assert_eq!(cleanup.regex(), "^Structured ");
        assert_eq!(cleanup.keep(), 3);
    }

    fn _assert_serde() {
        let _: BTreeMap<String, Value> = BTreeMap::new();
    }

    fn projector_profile() -> Profile {
        serde_json::from_str(
            r#"{
              "projector": {
                "layouts": {
                  "boat-eye": [
                    {"name": "game", "src": "band", "dst": "center", "cursor": true},
                    {"name": "eye", "src": [162, 7922, 60, 540], "dst": [48, 0], "scale": [12, 2], "overlay": "eyezoom"}
                  ]
                }
              },
              "modeSwitch": {
                "modes": {
                  "boat-eye": {"size": "384x16384", "virtualOutput": true, "projector": "boat-eye"}
                }
              }
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn projector_round_trips_and_keeps_unknown_fields() {
        let mut profile = projector_profile();
        profile
            .projector
            .as_mut()
            .unwrap()
            .extra
            .insert("future".into(), serde_json::json!(1));
        let text = serde_json::to_string(&profile).unwrap();
        let back: Profile = serde_json::from_str(&text).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), text);
        assert!(text.contains(r#""virtualOutput":true"#), "{text}");
        assert!(text.contains(r#""cursor":true"#), "{text}");
        assert_eq!(
            back.projector_layout("boat-eye")
                .map(|(_, layout)| layout.len()),
            Some(2)
        );
        assert!(back.wants_projector());
        assert!(back.virtual_output("boat-eye"));
        assert!(!back.virtual_output("normal"));
    }

    #[test]
    fn the_projector_monitor_defaults_to_primary() {
        let mut profile = projector_profile();
        assert_eq!(profile.projector.as_ref().unwrap().monitor(), "primary");
        profile.projector.as_mut().unwrap().monitor = Some("DP-2".into());
        assert_eq!(profile.projector.unwrap().monitor(), "DP-2");
    }

    #[test]
    fn a_mode_must_name_an_existing_layout() {
        let profile = projector_profile();
        validate_profile(&profile).unwrap();

        let mut broken = profile.clone();
        broken
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some("missing".into());
        let err = validate_profile(&broken).unwrap_err().to_string();
        assert!(err.contains("modeSwitch.modes.boat-eye.projector"), "{err}");
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn virtual_output_needs_a_pixel_size() {
        let mut profile = projector_profile();
        profile.mode_switch.modes.get_mut("boat-eye").unwrap().size = Some("fullscreen".into());
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("virtualOutput"), "{err}");
        assert!(err.contains("fullscreen"), "{err}");
    }

    #[test]
    fn a_headless_projector_monitor_is_an_error() {
        let mut profile = projector_profile();
        profile.projector.as_mut().unwrap().monitor = Some("HEADLESS-1".into());
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("projector.monitor"), "{err}");
        assert!(err.contains("headless"), "{err}");
    }

    #[test]
    fn pane_sources_must_fit_the_mode_window() {
        let mut profile = projector_profile();
        profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap()[1]
            .src = ProjectorSrc::Rect([162, 16200, 60, 540]);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("projector.layouts.boat-eye[1].src"), "{err}");
        assert!(err.contains("modeSwitch.modes.boat-eye"), "{err}");
    }

    #[test]
    fn pane_keywords_and_scales_are_validated() {
        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[0].src = ProjectorSrc::Band("bands".into());
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("src must be"), "{err}");

        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].dst = ProjectorDst::Keyword("middle".into());
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("dst must be"), "{err}");

        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].scale = Some([0, 2]);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("scale must be"), "{err}");
    }

    #[test]
    fn a_center_source_and_eyezoom_destination_validate() {
        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].src = ProjectorSrc::Center { center: [30, 1300] };
        layout[1].scale = None;
        layout[1].dst = ProjectorDst::Keyword("eyezoom".into());
        layout[1].overlay = Some("eyezoom".into());
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn scale_and_size_are_exclusive() {
        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].size = Some([10, 10]);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("scale or size, not both"), "{err}");

        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].scale = None;
        layout[1].size = Some([0, 10]);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("size must be"), "{err}");
    }

    #[test]
    fn overlay_width_is_validated_and_round_trips() {
        let mut profile = projector_profile();
        profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap()[1]
            .overlay_width = Some(6);
        validate_profile(&profile).unwrap();
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""overlayWidth":6"#), "{text}");

        profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap()[1]
            .overlay_width = Some(0);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("overlayWidth"), "{err}");
    }

    #[test]
    fn eyezoom_does_not_take_its_own_scale() {
        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].dst = ProjectorDst::Keyword("eyezoom".into());
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("eyezoom"), "{err}");
        assert!(err.contains("drop scale/size"), "{err}");
    }

    #[test]
    fn a_centred_source_must_fit_the_window() {
        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].src = ProjectorSrc::Center { center: [30, 0] };
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("src.center"), "{err}");
        assert!(err.contains("positive"), "{err}");

        let mut profile = projector_profile();
        let layout = profile
            .projector
            .as_mut()
            .unwrap()
            .layouts
            .get_mut("boat-eye")
            .unwrap();
        layout[1].src = ProjectorSrc::Center {
            center: [400, 1300],
        };
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("does not fit"), "{err}");
    }

    #[test]
    fn virtual_output_warns_about_the_recording_path() {
        fn virtual_mode() -> Profile {
            let mut profile = Profile::default();
            profile.mode_switch.modes.insert(
                "boat".into(),
                ModeConfig {
                    size: Some("384x16384".into()),
                    virtual_output: Some(true),
                    ..Default::default()
                },
            );
            profile
        }

        // No virtual output: no warning.
        let profile = Profile::default();
        assert!(
            !validate_profile(&profile)
                .unwrap()
                .iter()
                .any(|warning| warning.contains("obs-gamecapture"))
        );

        // No managed wrapper: hyprmcsr cannot know what the launcher starts.
        let warnings = validate_profile(&virtual_mode()).unwrap();
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("cannot check") && w.contains("obs-gamecapture")),
            "{warnings:?}"
        );

        // Managed wrapper without vkcapture: say so.
        let mut profile = virtual_mode();
        profile.minecraft.prism_launcher = Some(PrismLauncher {
            auto_replace_wrapper_command: Some(AutoReplaceWrapper {
                enabled: Some(true),
                inner_command: Some("gamemoderun".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        let warnings = validate_profile(&profile).unwrap();
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("does not start obs-gamecapture")),
            "{warnings:?}"
        );

        // The new wrapper field with obs-gamecapture is silent.
        profile
            .minecraft
            .prism_launcher
            .as_mut()
            .unwrap()
            .auto_replace_wrapper_command
            .as_mut()
            .unwrap()
            .inner_command = Some("obs-gamecapture".into());
        assert!(
            !validate_profile(&profile)
                .unwrap()
                .iter()
                .any(|w| w.contains("obs-gamecapture"))
        );

        // ... and so is the deprecated one.
        let mut profile = virtual_mode();
        profile.minecraft.prism_wrapper_command = Some(DeprecatedWrapperCommand {
            auto_replace: Some(true),
            inner_command: Some("obs-gamecapture".into()),
            ..Default::default()
        });
        assert!(
            !validate_profile(&profile)
                .unwrap()
                .iter()
                .any(|w| w.contains("obs-gamecapture"))
        );

        // MCSR: only `manageWrapper` makes the wrapper known to hyprmcsr.
        let mut profile = virtual_mode();
        profile.minecraft.launcher = Some("mcsr".into());
        profile.minecraft.mcsr_launcher = Some(McsrLauncher {
            base_dir: Some("/tmp/mcsr".into()),
            launcher: Some("MCSRLauncher.jar".into()),
            instance_id: Some("1.16.1".into()),
            manage_wrapper: Some(true),
            wrapper_inner_command: Some("obs-gamecapture".into()),
            ..Default::default()
        });
        assert!(
            !validate_profile(&profile)
                .unwrap()
                .iter()
                .any(|w| w.contains("obs-gamecapture"))
        );
        profile
            .minecraft
            .mcsr_launcher
            .as_mut()
            .unwrap()
            .manage_wrapper = Some(false);
        assert!(
            validate_profile(&profile)
                .unwrap()
                .iter()
                .any(|w| w.contains("cannot check"))
        );
    }

    #[test]
    fn the_default_projector_layout_is_the_fallback() {
        let mut profile = projector_profile();
        profile.mode_switch.default.projector = Some("boat-eye".into());
        assert_eq!(
            profile
                .projector_layout("normal")
                .map(|(_, layout)| layout.len()),
            Some(2)
        );
        // The mode's own layout wins.
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = None;
        assert_eq!(
            profile
                .projector_layout("boat-eye")
                .map(|(_, layout)| layout.len()),
            Some(2)
        );
    }

    #[test]
    fn an_old_viewer_block_is_just_an_unknown_key() {
        let raw = r#"{
          "modeSwitch": {"modes": {"boat": {"size": "384x16384", "viewer": {"zoom": [32, 2]}}}}
        }"#;
        let profile: Profile = serde_json::from_str(raw).unwrap();
        let mode = profile.mode_switch.modes.get("boat").unwrap();
        assert!(mode.extra.contains_key("viewer"));
        assert!(mode.projector.is_none());
        assert!(mode.virtual_output.is_none());
        validate_profile(&profile).unwrap();
        // It survives a save, untouched and with no special handling.
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""viewer":{"zoom":[32,2]}"#), "{text}");
    }

    #[test]
    fn virtual_refresh_round_trips_on_the_mode() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .virtual_refresh = Some(144.0);
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""virtualRefresh":144"#), "{text}");
        let back: Profile = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back.mode_switch.modes["boat-eye"].virtual_refresh,
            Some(144.0)
        );
        validate_profile(&back).unwrap();

        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .virtual_refresh = Some(0.5);
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(
            err.contains("modeSwitch.modes.boat-eye.virtualRefresh"),
            "{err}"
        );
    }
}
