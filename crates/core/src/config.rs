use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::paths::{Paths, validate_profile_name};
pub use crate::projector_flow::{
    FlowLockOutput, FlowLockRect, FlowLocks, FlowSize, FlowToken, FlowTokenKind, ProjectorFlow,
};
use crate::protocol::ValidateReport;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub const WORLD_CLEANUP_DEFAULT_REGEX: &str = "^Random Speedrun ";
pub const WORLD_CLEANUP_DEFAULT_KEEP: u32 = 50;

/// The built-in projector widgets.
pub const PROJECTOR_WIDGETS: [&str; 10] = [
    "game",
    "eyeZoom",
    "pie",
    "piePercent",
    "eCounter",
    "cCounter",
    "coords",
    "chunkCoords",
    "blockCoords",
    "facing",
];

/// The default widget set used by the built-in presets.
pub const DEFAULT_PROJECTOR_WIDGETS: [&str; 5] =
    ["game", "eyeZoom", "pie", "piePercent", "eCounter"];

/// An optional per-profile identity colour shown by the GUI. Only the name is
/// stored; the GUI maps it to dark shades. Kept in core (no iced dependency) so
/// it travels with the profile file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileColor {
    Red,
    Amber,
    Green,
    Blue,
    Purple,
    Teal,
}

impl ProfileColor {
    pub const ALL: [ProfileColor; 6] = [
        ProfileColor::Red,
        ProfileColor::Amber,
        ProfileColor::Green,
        ProfileColor::Blue,
        ProfileColor::Purple,
        ProfileColor::Teal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProfileColor::Red => "Red",
            ProfileColor::Amber => "Amber",
            ProfileColor::Green => "Green",
            ProfileColor::Blue => "Blue",
            ProfileColor::Purple => "Purple",
            ProfileColor::Teal => "Teal",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_destroy_on_exit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_dir: Option<String>,
    /// Optional GUI identity colour (Start-session button). Absent keeps the
    /// default accent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ProfileColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitors: Option<Monitors>,
    /// Projector settings. Optional: an absent block means all defaults
    /// (see [`Profile::projector_settings`]).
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

/// The `virtualOutput` inheritance rule: a mode's own value wins, otherwise the
/// profile default, otherwise off. Shared by the runtime, validation and the
/// GUI preview so the rule lives in one place.
pub fn effective_virtual_output(mode: Option<bool>, default: Option<bool>) -> bool {
    mode.or(default).unwrap_or(false)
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

    /// A mode's projector layout; `auto` when it does not set one.
    pub fn projector_layout(&self, mode: &str) -> ProjectorLayout {
        self.mode_switch
            .modes
            .get(mode)
            .and_then(|config| config.projector_layout)
            .unwrap_or_default()
    }

    /// The global projector block; an absent block is an empty default
    /// (monitor `game`, uncapped FPS). It carries no widget or background
    /// state.
    pub fn projector_settings(&self) -> std::borrow::Cow<'_, ProjectorConfig> {
        match &self.projector {
            Some(settings) => std::borrow::Cow::Borrowed(settings),
            None => std::borrow::Cow::Owned(ProjectorConfig::default()),
        }
    }

    /// The complete projector state for a mode, or `None` when the mode shows
    /// nothing: the global switch is off, the mode is fullscreen, it has no
    /// setup, or it has neither widgets nor a background.
    pub fn projector_setup(&self, mode: &str) -> Option<ModeProjector> {
        // The global switch wins: an explicit off shows nothing and leaves the
        // per-mode state untouched.
        if !self.projector_settings().enabled() {
            return None;
        }
        let config = self.mode_switch.modes.get(mode);
        let size = config
            .and_then(|config| config.size.as_deref())
            .or(self.mode_switch.default.size.as_deref())
            .map(str::trim);
        if size == Some("fullscreen") {
            return None;
        }
        let setup = config.and_then(|config| config.projector.as_ref())?;
        (!setup.widgets.is_empty() || setup.has_background()).then(|| setup.clone())
    }

    /// The widget names a mode shows. Kept as a convenience over
    /// [`Profile::projector_setup`].
    pub fn projector_widgets(&self, mode: &str) -> Vec<String> {
        self.projector_setup(mode)
            .map(|setup| setup.widget_names())
            .unwrap_or_default()
    }

    /// Whether any mode can show at least one widget or a background. Without
    /// a mode that can display something, no projector window is started.
    pub fn wants_projector(&self) -> bool {
        if !self.projector_settings().enabled() {
            return false;
        }
        let mut modes: Vec<String> = self.mode_switch.modes.keys().cloned().collect();
        if !modes.iter().any(|mode| mode == "normal") {
            modes.push("normal".to_string());
        }
        modes
            .into_iter()
            .any(|mode| self.projector_setup(&mode).is_some())
    }

    /// Whether a mode moves the game to the headless output, with or without a
    /// viewer window. The global projector switch gates this: while it is off
    /// no mode uses a virtual output, but the raw per-mode values stay in the
    /// profile so turning the projector back on restores them.
    pub fn virtual_output(&self, mode: &str) -> bool {
        if !self.projector_settings().enabled() {
            return false;
        }
        let mode_value = self
            .mode_switch
            .modes
            .get(mode)
            .and_then(|config| config.virtual_output);
        effective_virtual_output(mode_value, self.mode_switch.default.virtual_output)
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

    /// Profile created by the daemon/GUI wizard: an editable `normal` mode at
    /// `fullscreen` as the fallback, without other preset modes or mode binds.
    /// The user changes or adds modes in the GUI Modes tab or Advanced. The CLI
    /// setup keeps using [`Profile::template`] for reference parity.
    ///
    /// The wrapper is managed by default (like [`Profile::template`]), because
    /// without it the instance may keep a stale wrapper for another profile and
    /// a running Minecraft window cannot be detected. Profiles that explicitly
    /// set `autoReplaceWrapperCommand.enabled = false` stay manual and are left
    /// untouched (see [`crate::prism::wrapper_plan`]).
    pub fn minimal() -> Self {
        let mut modes = BTreeMap::new();
        modes.insert(
            "normal".to_string(),
            ModeConfig {
                size: Some("fullscreen".to_string()),
                ..ModeConfig::default()
            },
        );
        Self {
            mode_switch: ModeSwitch {
                default: ModeConfig {
                    size: Some("fullscreen".to_string()),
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

/// Optional session monitor layout. The GUI configures every connected output
/// individually through `startLayout`/`restoreLayout`; `gameMonitor` is the
/// only named role and marks the output where Minecraft should run.
///
/// All values are optional so existing profiles are untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Output where Minecraft should run. There is deliberately no
    /// primary/secondary pair: with three or more displays those roles stop
    /// making sense, so every other output is addressed by name in the
    /// per-monitor layouts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_monitor: Option<String>,
    /// Visual layout applied when a session starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_layout: Option<MonitorLayout>,
    /// Visual layout restored on session destroy.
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
            game_monitor: None,
            start_layout: None,
            restore_layout: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }

    pub fn game_monitor(&self) -> Option<&str> {
        self.game_monitor
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Fills missing fields with defaults without discarding unknown fields.
    pub fn with_defaults(&self) -> Self {
        Self {
            enabled: Some(self.enabled()),
            game_monitor: self.game_monitor().map(ToOwned::to_owned),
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
    /// The mode's complete projector setup; omitted means the mode shows
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector: Option<ModeProjector>,
    /// Move the game window to the headless output for this mode, so the whole
    /// window (including what a monitor cannot show) is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_output: Option<bool>,
    /// Where the projector puts the widgets relative to the game, default
    /// `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector_layout: Option<ProjectorLayout>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The profile's optional global `projector` block. It holds only the on/off
/// switch (`enabled`), the output (`monitor`) and the frame cap (`fps`); every
/// other projector setting belongs to a mode.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectorConfig {
    /// Explicit on/off switch. `None` (absent) means on, so profiles written
    /// before the flag keep working. Only an explicit `false` is persisted;
    /// turning the projector back on removes the key again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Output to show the projector on: name, index, `game` (the Monitors
    /// tab's game monitor, otherwise the game's physical monitor) or `other`
    /// (the first enabled output that is not the game monitor). Default
    /// `game`. Never a headless output.
    pub monitor: Option<String>,
    /// Frame rate cap, default: uncapped, damage-driven.
    pub fps: Option<u32>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ProjectorConfig {
    /// Whether the projector is enabled. An absent flag means on, so this is
    /// backwards compatible with profiles written before the switch existed.
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// The effective monitor selector; `game` when unset.
    pub fn monitor(&self) -> &str {
        self.monitor.as_deref().map(str::trim).unwrap_or("game")
    }
}

/// One widget shown by a mode, with the position and size that apply to that
/// mode. There is no second, global override layer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectorWidget {
    pub name: String,
    /// Explicit source rect in game-window pixels; replaces the computed rect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<[i32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<ProjectorAnchor>,
    /// Offset in 1080p pixels; scaled by the monitor height when placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[i32; 2]>,
    /// Integer magnification; independent of the monitor height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[u32; 2]>,
    /// Explicit output size in projector pixels. Takes precedence over `zoom`
    /// and allows fractional magnification, so the editor can resize in fine
    /// steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// Labelled EyeZoom columns per side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_width: Option<u32>,
    /// Include the pointer in this widget's capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<bool>,
    /// Selection on the canonical 1920×1080 / GUI-scale-3 reference frame, in
    /// reference pixels. When present, [`reference_mapping`](Self::reference_mapping)
    /// (or the widget's default policy) recomputes `src` for the current mode;
    /// `src` stays the effective cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<[i64; 4]>,
    /// How the reference selection maps into a mode. Absent means the default
    /// policy for the widget name; ignored when `reference` is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_mapping: Option<RegionMapping>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// A mode's complete projector setup: the widgets it shows (each with its own
/// position and size), its background and its custom widget definitions. Every
/// mode owns its full state; no value is inherited from a global widget list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModeProjector {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<ProjectorWidget>,
    /// Optional PNG drawn behind the widgets, aspect-fit with letterbox. A
    /// missing or non-PNG file is ignored by the viewer; the value stays in the
    /// profile so the choice is not lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Extra widgets with an explicit source and place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<CustomWidget>,
    /// Optional token-flow layout (shared guides, zones, locks). Absent keeps
    /// the legacy placement path for old profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<ProjectorFlow>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Keeps the automatic `game` widget in sync with the effective virtual output:
/// a virtual mode always includes the centred game band (adding a default entry
/// at the front when absent), while a non-virtual mode never projects the game.
/// Returns whether the widget list changed.
pub fn normalize_game_widgets(widgets: &mut Vec<ProjectorWidget>, virtual_output: bool) -> bool {
    if virtual_output {
        // An empty or background-only mode stays empty; a virtual mode with
        // widgets always gets the automatic game band.
        if widgets.is_empty() || widgets.iter().any(|widget| widget.name == "game") {
            return false;
        }
        widgets.insert(
            0,
            ProjectorWidget {
                name: "game".to_string(),
                ..ProjectorWidget::default()
            },
        );
        return true;
    }
    let before = widgets.len();
    widgets.retain(|widget| widget.name != "game");
    widgets.len() != before
}

impl ModeProjector {
    /// Derives the effective widget list from the virtual-output rule: virtual
    /// modes always show the centred game band, non-virtual modes never project
    /// the game. Returns whether the setup changed.
    pub fn sync_game_widget(&mut self, virtual_output: bool) -> bool {
        normalize_game_widgets(&mut self.widgets, virtual_output)
    }

    /// Whether the mode uses the manual (anchored) placement path instead of
    /// the token flow. The editor stores this marker in the mode's extra map.
    pub fn manual_mode(&self) -> bool {
        self.extra
            .get("manualMode")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// The selected widget names in draw order.
    pub fn widget_names(&self) -> Vec<String> {
        self.widgets
            .iter()
            .map(|widget| widget.name.clone())
            .collect()
    }

    /// Whether a non-blank background path is configured.
    pub fn has_background(&self) -> bool {
        self.background
            .as_deref()
            .map(str::trim)
            .is_some_and(|path| !path.is_empty())
    }
}

/// A widget anchor on the projector monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectorAnchor {
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// How a reference-frame selection maps into a mode's `src`. This is policy
/// data only; the geometry lives in [`crate::projector::map_reference_region`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RegionMapping {
    /// Per-axis scaling and anchoring; the normal form.
    Axes {
        x: AxisMapping,
        y: AxisMapping,
        /// Add the visible-band offset after mapping (both components).
        band: bool,
    },
    /// Recompute `src = band(geometry)` (the `game` widget).
    Band,
    /// Recompute `src = eye_zoom_rect(mode)` (the `eyeZoom` widget).
    Centred,
}

/// One axis of an [`RegionMapping::Axes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisMapping {
    pub scale: AxisScale,
    pub anchor: AxisAnchor,
}

/// How one axis scales from the reference frame into the mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisScale {
    /// Position and size scale by `mode_scale / reference.gui_scale`.
    GuiScale,
    /// Position and size are framebuffer pixels (factor 1).
    FramebufferPixels,
    /// Position and size are a fraction of the mode extent (`M / R`).
    ModeFraction,
}

/// Where a mapped axis interval is anchored inside the mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisAnchor {
    Start,
    End,
    Center,
}

/// An extra widget with an explicit source rect and place.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomWidget {
    pub name: String,
    /// `[x, y, w, h]` in game-window pixels.
    pub src: [i32; 4],
    pub anchor: ProjectorAnchor,
    /// Offset in 1080p pixels; scaled by the monitor height when placed.
    #[serde(default)]
    pub offset: Option<[i32; 2]>,
    /// Integer magnification; independent of the monitor height.
    #[serde(default)]
    pub zoom: Option<[u32; 2]>,
    #[serde(default)]
    pub cursor: Option<bool>,
    #[serde(default)]
    pub overlay_width: Option<u32>,
    /// Canonical reference selection; see [`ProjectorWidget::reference`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<[i64; 4]>,
    /// Canonical reference mapping; see [`ProjectorWidget::reference_mapping`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_mapping: Option<RegionMapping>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Where a mode's projector widgets go, relative to the middle: the game
/// window on the projector's monitor, else the `game` band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectorLayout {
    /// Left and right when the middle is narrower than the monitor, above and
    /// below otherwise. `standalone` from earlier builds meant the same thing:
    /// without a game on the monitor the middle is the `game` band, or nothing.
    #[default]
    #[serde(alias = "standalone")]
    Auto,
    /// Only left and right of the middle.
    LeftRight,
    /// Only above and below the middle, the full monitor width.
    AboveBelow,
}

impl ProjectorLayout {
    pub const ALL: [ProjectorLayout; 3] = [
        ProjectorLayout::Auto,
        ProjectorLayout::LeftRight,
        ProjectorLayout::AboveBelow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProjectorLayout::Auto => "Auto",
            ProjectorLayout::LeftRight => "Left and right",
            ProjectorLayout::AboveBelow => "Above and below",
        }
    }
}

impl std::fmt::Display for ProjectorLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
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
    // The global projector switch gates virtual outputs, so an off projector
    // cannot move the game off a physical monitor and needs no recording hint.
    if !profile.projector_settings().enabled() {
        return None;
    }
    let default = profile.mode_switch.default.virtual_output;
    let virtual_output = default == Some(true)
        || profile
            .mode_switch
            .modes
            .values()
            .any(|config| effective_virtual_output(config.virtual_output, default));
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

fn validate_projector(profile: &Profile) -> Result<()> {
    if let Some(settings) = &profile.projector {
        validate_projector_config(settings)?;
    }
    for (mode, config) in &profile.mode_switch.modes {
        validate_projector_mode(profile, &format!("modeSwitch.modes.{mode}"), config)?;
    }
    validate_projector_mode(profile, "modeSwitch.default", &profile.mode_switch.default)?;
    Ok(())
}

/// Validates the profile's global `projector` block: the monitor selector may
/// be a symbolic value (`game`, `other`) or an explicit output, but never a
/// headless output, and the frame cap must be positive.
pub fn validate_projector_config(settings: &ProjectorConfig) -> Result<()> {
    let monitor = settings.monitor();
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
    if settings.fps == Some(0) {
        return Err(Error::Config("projector.fps must be positive".to_string()));
    }
    Ok(())
}

fn validate_zoom(zoom: &Option<[u32; 2]>, path: &str) -> Result<()> {
    if let Some([x, y]) = zoom {
        if *x == 0 || *y == 0 {
            return Err(Error::Config(format!("{path} must be two integers >= 1")));
        }
    }
    Ok(())
}

fn validate_output_size(size: &Option<[u32; 2]>, path: &str) -> Result<()> {
    if let Some([w, h]) = size {
        if *w == 0 || *h == 0 {
            return Err(Error::Config(format!("{path} must be two sizes >= 1")));
        }
    }
    Ok(())
}

fn validate_projector_mode(profile: &Profile, path: &str, config: &ModeConfig) -> Result<()> {
    // The effective size: the mode's own, otherwise `modeSwitch.default.size`.
    let size = config
        .size
        .clone()
        .or_else(|| profile.mode_switch.default.size.clone());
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
    let Some(setup) = &config.projector else {
        return Ok(());
    };
    validate_mode_projector(&format!("{path}.projector"), setup)?;
    Ok(())
}

/// Validates one mode's complete projector setup: known, unique widget names
/// and positive source/zoom sizes.
fn validate_mode_projector(path: &str, setup: &ModeProjector) -> Result<()> {
    let mut custom_names: Vec<&str> = Vec::new();
    for (index, custom) in setup.custom.iter().enumerate() {
        let path = format!("{path}.custom[{index}]");
        if custom.name.trim().is_empty() {
            return Err(Error::Config(format!("{path}.name must not be empty")));
        }
        if PROJECTOR_WIDGETS.contains(&custom.name.as_str()) {
            return Err(Error::Config(format!(
                "{path}.name {:?} is a built-in widget",
                custom.name
            )));
        }
        if custom_names.contains(&custom.name.as_str()) {
            return Err(Error::Config(format!(
                "{path}.name {:?} is used twice",
                custom.name
            )));
        }
        custom_names.push(&custom.name);
        if custom.src[2] <= 0 || custom.src[3] <= 0 {
            return Err(Error::Config(format!("{path}.src needs a positive size")));
        }
        if let Some([_, _, w, h]) = custom.reference {
            if w <= 0 || h <= 0 {
                return Err(Error::Config(format!(
                    "{path}.reference needs a positive size"
                )));
            }
        }
        validate_zoom(&custom.zoom, &format!("{path}.zoom"))?;
        if custom.overlay_width == Some(0) {
            return Err(Error::Config(format!(
                "{path}.overlayWidth must be at least 1"
            )));
        }
    }
    let known = |name: &str| PROJECTOR_WIDGETS.contains(&name) || custom_names.contains(&name);
    for (index, widget) in setup.widgets.iter().enumerate() {
        let widget_path = format!("{path}.widgets[{index}]");
        if !known(&widget.name) {
            return Err(Error::Config(format!(
                "{widget_path} names the unknown widget {:?}",
                widget.name
            )));
        }
        if setup.widgets[..index]
            .iter()
            .any(|other| other.name == widget.name)
        {
            return Err(Error::Config(format!(
                "{path}.widgets names {:?} twice",
                widget.name
            )));
        }
        if let Some([_, _, w, h]) = widget.src {
            if w <= 0 || h <= 0 {
                return Err(Error::Config(format!(
                    "{widget_path}.src needs a positive size"
                )));
            }
        }
        if let Some([_, _, w, h]) = widget.reference {
            if w <= 0 || h <= 0 {
                return Err(Error::Config(format!(
                    "{widget_path}.reference needs a positive size"
                )));
            }
        }
        validate_zoom(&widget.zoom, &format!("{widget_path}.zoom"))?;
        validate_output_size(&widget.size, &format!("{widget_path}.size"))?;
        if widget.overlay_width == Some(0) {
            return Err(Error::Config(format!(
                "{widget_path}.overlayWidth must be at least 1"
            )));
        }
    }
    if let Some(flow) = &setup.flow {
        crate::projector_flow::validate_flow(flow)
            .map_err(|err| Error::Config(format!("{path}.flow: {err}")))?;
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

/// Parses the GUI's keep field as an unsigned 32-bit integer. Only plain
/// decimal digits are accepted; empty, signed, non-numeric or out-of-range
/// values are configuration errors.
pub fn parse_world_cleanup_keep(value: &str) -> Result<u32> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Config(format!(
            "invalid worldCleanup.keep {value:?}: expected a non-negative integer"
        )));
    }
    trimmed.parse::<u32>().map_err(|_| {
        Error::Config(format!(
            "invalid worldCleanup.keep {trimmed}: expected a non-negative integer no larger than {}",
            u32::MAX
        ))
    })
}

/// Builds a validated cleanup block from the GUI's form fields. The regex is
/// preserved verbatim, including leading and trailing spaces; only an empty or
/// whitespace-only field falls back to `.*`. `keep` must be a non-negative
/// integer within `0..=u32::MAX` (`0` is allowed).
pub fn world_cleanup_from_form(enabled: bool, regex: &str, keep: &str) -> Result<WorldCleanup> {
    let cleanup = WorldCleanup {
        enabled: Some(enabled),
        regex: Some(if regex.trim().is_empty() {
            ".*".to_string()
        } else {
            regex.to_string()
        }),
        keep: Some(parse_world_cleanup_keep(keep)? as i64),
        extra: BTreeMap::new(),
    };
    validate_world_cleanup(&cleanup)?;
    Ok(cleanup)
}

/// Parses one monitor mode field from the GUI. Modes are `WxH` or `WxH@Hz`
/// with a positive integer width/height and a positive finite refresh rate.
/// Empty input is rejected so a partially cleared field never reaches a draft.
pub fn parse_monitor_mode(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Config(format!(
            "invalid monitor mode {value:?}: expected \"WxH\" or \"WxH@Hz\""
        )));
    }
    validate_monitor_mode_value(trimmed)
        .map_err(|reason| Error::Config(format!("invalid monitor mode {value:?}: {reason}")))?;
    Ok(trimmed.to_string())
}

/// Parses one monitor position axis (X or Y) from the GUI. Hyprland positions
/// are integer pixels, matching `position` validation in the config.
pub fn parse_monitor_coordinate(value: &str) -> Result<i32> {
    parse_monitor_coordinate_value(value).map_err(|reason| {
        Error::Config(format!(
            "invalid monitor position coordinate {value:?}: {reason}"
        ))
    })
}

/// Parses one monitor scale field from the GUI. Only positive finite numbers
/// are accepted; zero, negative, NaN and infinity stay in the field as errors.
pub fn parse_monitor_scale(value: &str) -> Result<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|scale| valid_monitor_scale(*scale))
        .ok_or_else(|| {
            Error::Config(format!(
                "invalid monitor scale {value:?}: expected a positive number"
            ))
        })
}

pub fn validate_monitors(monitors: &Monitors) -> Result<()> {
    if let Some(game_monitor) = monitors.game_monitor() {
        validate_monitor_name("monitors.gameMonitor", game_monitor)?;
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
                if !valid_monitor_scale(scale) {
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
    validate_monitor_mode_value(value)
        .map_err(|reason| Error::Config(format!("invalid {field} {value:?}: {reason}")))
}

fn validate_monitor_mode_value(value: &str) -> std::result::Result<(), &'static str> {
    let (size, rate) = match value.split_once('@') {
        Some((size, rate)) => (size, Some(rate)),
        None => (value, None),
    };
    let Some((width, height)) = size.split_once('x') else {
        return Err("expected \"WxH\" or \"WxH@Hz\"");
    };
    let positive = |text: &str| text.parse::<u32>().ok().filter(|value| *value > 0);
    if positive(width).is_none() || positive(height).is_none() {
        return Err("width and height must be positive integers");
    }
    if let Some(rate) = rate {
        if rate
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
            .is_none()
        {
            return Err("refresh rate must be a positive number");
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
    if parse_monitor_coordinate_value(x).is_err() || parse_monitor_coordinate_value(y).is_err() {
        return Err(Error::Config(format!(
            "invalid {field} {value:?}: X and Y must be integers"
        )));
    }
    Ok(())
}

fn parse_monitor_coordinate_value(value: &str) -> std::result::Result<i32, &'static str> {
    value
        .trim()
        .parse::<i32>()
        .map_err(|_| "expected an integer")
}

fn valid_monitor_scale(scale: f64) -> bool {
    scale.is_finite() && scale > 0.0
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
    if key.chars().any(char::is_control) {
        return Err(Error::Config(format!(
            "bind key {key:?} contains a control character"
        )));
    }
    let commas = key.matches(',').count();
    if commas > 1 {
        return Err(Error::Config(format!(
            "bind key {key:?} contains more than one comma"
        )));
    }
    let (mods, key_part) = match key.split_once(',') {
        Some((mods, key_part)) => (mods, key_part),
        None => ("", key),
    };
    let key_part = key_part.trim();
    if key_part.is_empty() {
        return Err(Error::Config(format!(
            "bind key {key:?} has an empty key part"
        )));
    }
    if key_part.chars().any(char::is_whitespace) {
        return Err(Error::Config(format!(
            "bind key {key:?} has whitespace in the key part"
        )));
    }
    if !is_hyprland_key(key_part) {
        return Err(Error::Config(format!(
            "bind key {key:?} has an unknown key {key_part:?}"
        )));
    }
    for modifier in mods.split_whitespace() {
        if !is_hyprland_modifier(modifier) {
            return Err(Error::Config(format!(
                "bind key {key:?} has an unknown modifier {modifier:?}"
            )));
        }
    }
    Ok(())
}

fn is_hyprland_modifier(token: &str) -> bool {
    matches!(
        token.to_ascii_uppercase().as_str(),
        "SHIFT"
            | "CAPS"
            | "CTRL"
            | "CONTROL"
            | "ALT"
            | "MOD1"
            | "MOD2"
            | "MOD3"
            | "MOD4"
            | "MOD5"
            | "SUPER"
            | "WIN"
            | "LOGO"
            | "META"
    )
}

fn is_hyprland_key(key: &str) -> bool {
    if key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    if let Some(code) = lower.strip_prefix("code:") {
        return !code.is_empty()
            && code.chars().all(|c| c.is_ascii_digit())
            && code.parse::<u32>().is_ok_and(|code| code > 0);
    }
    if let Some(button) = lower.strip_prefix("mouse:") {
        return matches!(
            button,
            "wheel_up" | "wheel_down" | "wheel_left" | "wheel_right"
        ) || (!button.is_empty()
            && button.chars().all(|c| c.is_ascii_digit())
            && button.parse::<u32>().is_ok_and(|button| button > 0));
    }
    if let Some(number) = lower.strip_prefix('f') {
        if !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
            && number
                .parse::<u8>()
                .is_ok_and(|number| (1..=35).contains(&number))
        {
            return true;
        }
    }
    HYPRLAND_KEY_NAMES
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
}

const HYPRLAND_KEY_NAMES: &[&str] = &[
    "Escape",
    "Esc",
    "Tab",
    "ISO_Left_Tab",
    "BackSpace",
    "Return",
    "Enter",
    "Linefeed",
    "Delete",
    "Insert",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
    "Prior",
    "Next",
    "Pause",
    "Print",
    "Sys_Req",
    "Menu",
    "Caps_Lock",
    "Num_Lock",
    "Scroll_Lock",
    "Shift_L",
    "Shift_R",
    "Control_L",
    "Control_R",
    "Alt_L",
    "Alt_R",
    "Meta_L",
    "Meta_R",
    "Super_L",
    "Super_R",
    "Hyper_L",
    "Hyper_R",
    "Mode_switch",
    "ISO_Level3_Shift",
    "Multi_key",
    "Compose",
    "Help",
    "Undo",
    "Redo",
    "Begin",
    "Find",
    "Select",
    "Cancel",
    "Clear",
    "Power",
    "Sleep",
    "WakeUp",
    "Left",
    "Right",
    "Up",
    "Down",
    "KP_0",
    "KP_1",
    "KP_2",
    "KP_3",
    "KP_4",
    "KP_5",
    "KP_6",
    "KP_7",
    "KP_8",
    "KP_9",
    "KP_Enter",
    "KP_Add",
    "KP_Subtract",
    "KP_Multiply",
    "KP_Divide",
    "KP_Decimal",
    "KP_Separator",
    "KP_Tab",
    "KP_Home",
    "KP_End",
    "KP_Page_Up",
    "KP_Page_Down",
    "KP_Insert",
    "KP_Delete",
    "KP_Begin",
    "KP_Equal",
    "KP_Left",
    "KP_Right",
    "KP_Up",
    "KP_Down",
    "KP_Space",
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "apostrophe",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "minus",
    "period",
    "slash",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "grave",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
    "dead_grave",
    "dead_acute",
    "dead_circumflex",
    "dead_tilde",
    "dead_macron",
    "dead_breve",
    "dead_abovedot",
    "dead_diaeresis",
    "dead_abovering",
    "dead_doubleacute",
    "dead_caron",
    "dead_cedilla",
    "dead_ogonek",
    "dead_iota",
    "dead_hook",
    "dead_horn",
    "dead_stroke",
    "dead_belowcomma",
    "mouse_up",
    "mouse_down",
    "mouse_left",
    "mouse_right",
    "XF86AudioMute",
    "XF86AudioMicMute",
    "XF86AudioLowerVolume",
    "XF86AudioRaiseVolume",
    "XF86AudioPlay",
    "XF86AudioPause",
    "XF86AudioStop",
    "XF86AudioNext",
    "XF86AudioPrev",
    "XF86AudioRecord",
    "XF86AudioRewind",
    "XF86AudioForward",
    "XF86AudioRepeat",
    "XF86AudioRandomPlay",
    "XF86AudioMedia",
    "XF86MonBrightnessUp",
    "XF86MonBrightnessDown",
    "XF86KbdBrightnessUp",
    "XF86KbdBrightnessDown",
    "XF86KbdLightOnOff",
    "XF86Display",
    "XF86TouchpadToggle",
    "XF86TouchpadOn",
    "XF86TouchpadOff",
    "XF86Sleep",
    "XF86WakeUp",
    "XF86PowerOff",
    "XF86Eject",
    "XF86Calculator",
    "XF86Mail",
    "XF86WWW",
    "XF86HomePage",
    "XF86Back",
    "XF86Forward",
    "XF86Search",
    "XF86Favorites",
    "XF86Refresh",
    "XF86Stop",
    "XF86Copy",
    "XF86Cut",
    "XF86Paste",
    "XF86Open",
    "XF86Save",
    "XF86Print",
    "XF86Launch0",
    "XF86Launch1",
    "XF86Launch2",
    "XF86Launch3",
    "XF86Launch4",
    "XF86Launch5",
    "XF86Launch6",
    "XF86Launch7",
    "XF86Launch8",
    "XF86Launch9",
    "XF86WLAN",
    "XF86Bluetooth",
    "XF86Camera",
    "XF86Explorer",
    "XF86Go",
    "XF86Info",
    "XF86Shop",
    "XF86Tools",
    "XF86Terminal",
    "XF86Documents",
    "XF86Music",
    "XF86Pictures",
    "XF86Videos",
];

pub fn profile_file_for_name(paths: &Paths, name: &str) -> Result<std::path::PathBuf> {
    validate_profile_name(name)?;
    Ok(paths.config_root.join(format!("{name}.profile.json")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Env;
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
        for valid in [
            ",h",
            "h",
            ",F9",
            "SUPER,Return",
            "SUPER SHIFT, Q",
            ",HOME",
            "HOME",
            "CTRL ALT, Delete",
            "MOD4, Q",
            "SHIFT, Tab",
            ",F24",
            ",space",
            ",KP_Enter",
            ",mouse:272",
            ",mouse_left",
            ",code:10",
            ",XF86AudioMute",
            "  SUPER SHIFT,  Q  ",
        ] {
            assert!(
                validate_bind_spec(valid).is_ok(),
                "{valid:?} should be a valid bind spec"
            );
        }
        for invalid in [
            "",
            "   ",
            "not a hotkey!",
            "bad hotkey",
            ",,",
            ",",
            "SUPER,",
            ",h,",
            "SUPER,,Q",
            "A,\nB",
            "SUPER, Q\n",
            "SUPER\tSHIFT, Q",
            "FOO, Q",
            "SUPER, bad key",
            "SUPER SHIFT, Q R",
            "SUPER, NotAKey",
            "SUPER, F0",
            "SUPER, F36",
            "SUPER, code:",
            "SUPER, code:abc",
            "SUPER, code:0",
            "SUPER, mouse:",
            "SUPER, mouse:foo",
        ] {
            assert!(
                validate_bind_spec(invalid).is_err(),
                "{invalid:?} should be rejected"
            );
        }
    }

    #[test]
    fn profile_validation_checks_toggle_mode_and_custom_binds() {
        let valid: Profile = serde_json::from_str(
            r#"{
              "binds": {
                "toggleBinds": ",F9",
                "modeSwitch": {"tall": "SUPER SHIFT, Q"},
                "custom": {",F1": "echo one"}
              }
            }"#,
        )
        .unwrap();
        validate_profile(&valid).unwrap();

        for raw in [
            r#"{"binds":{"toggleBinds":"bad hotkey"}}"#,
            r#"{"binds":{"modeSwitch":{"tall":"not a hotkey!"}}}"#,
            r#"{"binds":{"modeSwitch":{"tall":",,"}}}"#,
            r#"{"binds":{"custom":{"bad hotkey":"echo one"}}}"#,
            r#"{"binds":{"custom":{",F1\n":"echo one"}}}"#,
            r#"{"binds":{"custom":{",F1":"echo one"},"toggleBinds":"SUPER, Q R"}}"#,
        ] {
            let profile: Profile = serde_json::from_str(raw).unwrap();
            assert!(
                validate_profile(&profile).is_err(),
                "expected invalid profile for {raw}"
            );
            let report = validate_value(&serde_json::to_value(&profile).unwrap());
            assert!(!report.valid, "validate_value should reject {raw}");
        }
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
    fn minimal_profile_has_editable_normal_fullscreen_mode() {
        let profile = Profile::minimal();
        assert_eq!(
            profile
                .mode_switch
                .modes
                .get("normal")
                .and_then(|mode| mode.size.as_deref()),
            Some("fullscreen")
        );
        assert_eq!(
            profile.mode_switch.default.size.as_deref(),
            Some("fullscreen")
        );
        assert_eq!(profile.mode_switch.modes.len(), 1);
        assert_eq!(
            crate::modes::resolved_mode(&profile, "normal")
                .size
                .as_deref(),
            Some("fullscreen"),
            "toggling a mode off must resolve normal to fullscreen"
        );
        assert!(profile.binds.mode_switch.is_empty());
        assert!(profile.binds.toggle_binds.is_none());
        assert_eq!(
            profile
                .minecraft
                .prism_launcher
                .as_ref()
                .and_then(|launcher| launcher.auto_replace_wrapper_command.as_ref())
                .and_then(|wrapper| wrapper.enabled),
            Some(true),
            "new profiles must manage the wrapper so the launched instance is followed"
        );
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn explicit_manual_wrapper_disables_the_wrapper_plan() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            config_home: Some(dir.path().join("cfg")),
            home: Some(dir.path().join("home")),
            ..Env::default()
        };
        let paths = Paths::discover(None, env).unwrap();
        let mut profile = Profile::minimal();
        profile
            .minecraft
            .prism_launcher
            .as_mut()
            .unwrap()
            .auto_replace_wrapper_command
            .as_mut()
            .unwrap()
            .enabled = Some(false);
        profile
            .minecraft
            .prism_launcher
            .as_mut()
            .unwrap()
            .instance_id = Some("1.16.1".into());
        let plan = crate::prism::wrapper_plan(&paths, &profile, "/bin/hyprmcsr").unwrap();
        assert!(
            !plan.enabled,
            "manual wrapper configuration stays untouched"
        );
    }

    #[test]
    fn monitors_config_preserves_unknown_fields_and_defaults() {
        let raw = r#"{
          "monitors": {
            "enabled": true,
            "gameMonitor": "DP-2",
            "futureMonitorField": {"a": 1}
          }
        }"#;
        let value = roundtrip(raw);
        assert_eq!(value["monitors"]["gameMonitor"], "DP-2");
        assert_eq!(value["monitors"]["futureMonitorField"]["a"], 1);
        let profile: Profile = serde_json::from_str(raw).unwrap();
        let monitors = profile.monitors.unwrap().with_defaults();
        assert!(monitors.enabled());
        assert_eq!(monitors.game_monitor(), Some("DP-2"));
    }

    #[test]
    fn monitors_reject_invalid_values() {
        for raw in [
            r#"{"monitors":{"enabled":true,"gameMonitor":"DP 1"}}"#,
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
    fn monitor_editor_field_parsers_reject_invalid_and_partial_values() {
        assert_eq!(
            parse_monitor_mode(" 1920x1080@144 ").unwrap(),
            "1920x1080@144"
        );
        assert_eq!(parse_monitor_mode("2560x1440").unwrap(), "2560x1440");
        for invalid in [
            "",
            "   ",
            "bogus",
            "1920",
            "1920x",
            "0x1080",
            "1920x0@144",
            "1920x1080@",
            "1920x1080@inf",
            "1920x1080@0",
        ] {
            assert!(
                parse_monitor_mode(invalid).is_err(),
                "{invalid:?} must be rejected"
            );
        }

        assert_eq!(parse_monitor_coordinate(" -12 ").unwrap(), -12);
        assert_eq!(parse_monitor_coordinate("2560").unwrap(), 2560);
        for invalid in ["", "abc", "1.5", "2x0", "1e3"] {
            assert!(
                parse_monitor_coordinate(invalid).is_err(),
                "{invalid:?} must be rejected"
            );
        }

        assert_eq!(parse_monitor_scale(" 1.25 ").unwrap(), 1.25);
        for invalid in ["", "abc", "0", "-1", "inf", "NaN"] {
            assert!(
                parse_monitor_scale(invalid).is_err(),
                "{invalid:?} must be rejected"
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

        let zero: Profile = serde_json::from_str(
            r#"{"worldCleanup":{"enabled":true,"regex":"^Random Speedrun ","keep":0}}"#,
        )
        .unwrap();
        validate_profile(&zero).unwrap();
        assert_eq!(
            zero.world_cleanup.as_ref().unwrap().regex(),
            "^Random Speedrun "
        );
        assert_eq!(zero.world_cleanup.as_ref().unwrap().keep(), 0);
    }

    #[test]
    fn world_cleanup_form_preserves_regex_and_accepts_zero_keep() {
        let cleanup = world_cleanup_from_form(true, "^Random Speedrun ", "50").unwrap();
        assert_eq!(cleanup.regex(), "^Random Speedrun ");
        assert_eq!(cleanup.keep(), 50);
        validate_world_cleanup(&cleanup).unwrap();

        let leading = world_cleanup_from_form(true, " ^Run  ", "0").unwrap();
        assert_eq!(leading.regex(), " ^Run  ");
        assert_eq!(leading.keep(), 0);
        validate_world_cleanup(&leading).unwrap();

        let blank = world_cleanup_from_form(false, "   ", "50").unwrap();
        assert_eq!(blank.regex(), ".*");
    }

    #[test]
    fn world_cleanup_form_rejects_invalid_keep_and_regex() {
        for invalid in ["abc", "-1", "4294967296", "", "   ", "1.5", "+1"] {
            assert!(
                world_cleanup_from_form(true, "^Random Speedrun ", invalid).is_err(),
                "keep {invalid:?} should be rejected"
            );
        }
        assert!(world_cleanup_from_form(true, "[", "50").is_err());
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
        let mut profile: Profile = serde_json::from_str(
            r#"{"modeSwitch": {"modes": {
                "boat-eye": {"size": "384x16384", "virtualOutput": true}
            }}}"#,
        )
        .unwrap();
        profile.projector = Some(ProjectorConfig::default());
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: DEFAULT_PROJECTOR_WIDGETS
                .iter()
                .map(|name| widget(name))
                .collect(),
            ..ModeProjector::default()
        });
        profile
    }

    #[test]
    fn projector_settings_round_trip_and_keep_unknown_fields() {
        let raw = r#"{
          "monitor": "DP-2",
          "fps": 144,
          "enabled": false,
          "future": 1
        }"#;
        let settings: ProjectorConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(settings.monitor(), "DP-2");
        assert_eq!(settings.fps, Some(144));
        assert!(!settings.enabled());
        assert_eq!(settings.extra.get("future"), Some(&serde_json::json!(1)));
        let text = serde_json::to_string(&settings).unwrap();
        let back: ProjectorConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back, settings);
        validate_projector_config(&settings).unwrap();
    }

    #[test]
    fn the_projector_block_lives_in_the_profile_and_is_optional() {
        let mut profile = Profile::default();
        let text = serde_json::to_string(&profile).unwrap();
        assert!(!text.contains("\"projector\":{"), "{text}");
        // Without a block there is no global projector state at all.
        assert_eq!(profile.projector_settings().monitor(), "game");

        profile.projector = Some(ProjectorConfig {
            monitor: Some("DP-2".into()),
            ..Default::default()
        });
        let text = serde_json::to_string(&profile).unwrap();
        let back: Profile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.projector, profile.projector);
    }

    #[test]
    fn the_projector_monitor_defaults_to_game() {
        let mut profile = projector_profile();
        assert_eq!(profile.projector.as_ref().unwrap().monitor(), "game");
        profile.projector.as_mut().unwrap().monitor = Some("DP-2".into());
        assert_eq!(profile.projector.unwrap().monitor(), "DP-2");
    }

    #[test]
    fn a_mode_shows_only_its_own_setup() {
        let mut profile = projector_profile();
        assert_eq!(
            profile.projector_widgets("boat-eye"),
            DEFAULT_PROJECTOR_WIDGETS.map(String::from)
        );
        assert!(profile.projector_widgets("normal").is_empty());
        assert!(profile.wants_projector());

        // Another virtual mode without a setup shows nothing: there is no
        // inheritance from another mode.
        profile.mode_switch.modes.insert(
            "tall".into(),
            ModeConfig {
                size: Some("350x750".into()),
                virtual_output: Some(true),
                ..Default::default()
            },
        );
        assert!(profile.projector_widgets("tall").is_empty());
    }

    #[test]
    fn a_mode_setup_can_be_replaced_or_cleared() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![widget("game"), widget("eyeZoom")],
            ..ModeProjector::default()
        });
        assert_eq!(profile.projector_widgets("boat-eye"), ["game", "eyeZoom"]);

        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = None;
        assert!(profile.projector_widgets("boat-eye").is_empty());
        assert!(!profile.wants_projector());
    }

    #[test]
    fn a_background_only_mode_counts_as_a_projector_setup() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "tall".into(),
            ModeConfig {
                size: Some("350x750".into()),
                projector: Some(ModeProjector {
                    background: Some("/home/player/bg.png".into()),
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        );
        assert!(profile.wants_projector());
        let setup = profile.projector_setup("tall").expect("background setup");
        assert!(setup.widgets.is_empty());
        assert!(setup.has_background());
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert!(profile.projector_widgets("tall").is_empty());

        // A blank background with no widgets still shows nothing.
        profile
            .mode_switch
            .modes
            .get_mut("tall")
            .unwrap()
            .projector
            .as_mut()
            .unwrap()
            .background = Some("   ".into());
        assert!(!profile.wants_projector());
        assert!(profile.projector_setup("tall").is_none());
    }

    #[test]
    fn the_enabled_flag_is_absent_when_on_and_false_when_off() {
        let on: ProjectorConfig = serde_json::from_str("{}").unwrap();
        assert!(on.enabled());
        let text = serde_json::to_string(&on).unwrap();
        assert!(!text.contains("enabled"), "{text}");

        let off: ProjectorConfig = serde_json::from_str(r#"{"enabled": false}"#).unwrap();
        assert!(!off.enabled());
        let text = serde_json::to_string(&off).unwrap();
        assert!(text.contains("\"enabled\":false"), "{text}");
        let back: ProjectorConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back, off);
    }

    #[test]
    fn an_explicit_off_hides_the_projector_and_keeps_the_mode_setup() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "boat-eye".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(mode_setup()),
                ..ModeConfig::default()
            },
        );
        assert!(profile.wants_projector());

        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        assert!(!profile.wants_projector());
        assert!(profile.projector_setup("boat-eye").is_none());
        assert!(profile.projector_widgets("boat-eye").is_empty());

        // The global switch never rewrites the per-mode setup.
        let value = serde_json::to_value(&profile).unwrap();
        assert_eq!(
            value["modeSwitch"]["modes"]["boat-eye"]["projector"]["widgets"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn a_fullscreen_mode_shows_nothing() {
        let mut profile = projector_profile();
        profile.mode_switch.modes.insert(
            "fs".into(),
            ModeConfig {
                size: Some("fullscreen".into()),
                projector: Some(ModeProjector {
                    widgets: vec![widget("game")],
                    ..ModeProjector::default()
                }),
                ..Default::default()
            },
        );
        assert!(profile.projector_widgets("fs").is_empty());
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
    fn symbolic_projector_monitors_are_valid() {
        for monitor in ["game", "other", "DP-2"] {
            let mut profile = projector_profile();
            profile.projector.as_mut().unwrap().monitor = Some(monitor.into());
            validate_profile(&profile).unwrap_or_else(|err| {
                panic!("{monitor:?} should be a valid projector.monitor: {err}")
            });
        }
    }

    #[test]
    fn unknown_widget_names_are_errors() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![widget("missing")],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(
            err.contains("modeSwitch.modes.boat-eye.projector.widgets[0]"),
            "{err}"
        );
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn widget_zooms_sources_and_custom_names_are_validated() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                zoom: Some([0, 2]),
                ..widget("pie")
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("zoom"), "{err}");

        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                src: Some([0, 0, 0, 7]),
                ..widget("eCounter")
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("src needs a positive size"), "{err}");

        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: Vec::new(),
            custom: vec![CustomWidget {
                name: "game".into(),
                src: [0, 0, 10, 10],
                anchor: ProjectorAnchor::TopLeft,
                offset: None,
                zoom: None,
                cursor: None,
                overlay_width: None,
                reference: None,
                reference_mapping: None,
                extra: BTreeMap::new(),
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("built-in widget"), "{err}");
    }

    #[test]
    fn overlay_width_is_validated_and_round_trips() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                overlay_width: Some(6),
                ..widget("eyeZoom")
            }],
            ..ModeProjector::default()
        });
        validate_profile(&profile).unwrap();
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""overlayWidth":6"#), "{text}");

        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                overlay_width: Some(0),
                ..widget("eyeZoom")
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("overlayWidth"), "{err}");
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

        // A disabled projector gates the virtual output, so no hint either.
        let mut profile = virtual_mode();
        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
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
    fn the_projector_layout_round_trips_and_defaults_to_auto() {
        let raw = r#"{"modeSwitch": {"modes": {
            "tall": {"size": "350x750", "projectorLayout": "leftRight"},
            "wide": {"size": "1920x420", "projectorLayout": "aboveBelow"},
            "boat-eye": {"size": "384x16384", "virtualOutput": true, "projectorLayout": "standalone"}
        }}}"#;
        let profile: Profile = serde_json::from_str(raw).unwrap();
        assert_eq!(profile.projector_layout("tall"), ProjectorLayout::LeftRight);
        assert_eq!(
            profile.projector_layout("wide"),
            ProjectorLayout::AboveBelow
        );
        // `standalone` was the fourth value; it is what `auto` resolves to
        // when no game is on the monitor, so old profiles still load.
        assert_eq!(profile.projector_layout("boat-eye"), ProjectorLayout::Auto);
        assert_eq!(profile.projector_layout("normal"), ProjectorLayout::Auto);
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""projectorLayout":"aboveBelow""#), "{text}");
        assert!(!text.contains("standalone"), "{text}");
        assert!(
            serde_json::from_str::<Profile>(
                r#"{"modeSwitch": {"modes": {"x": {"projectorLayout": "diagonal"}}}}"#
            )
            .is_err()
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
    fn a_legacy_virtual_refresh_is_preserved_but_has_no_effect() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .extra
            .insert("virtualRefresh".into(), serde_json::json!(144.0));
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains(r#""virtualRefresh":144"#), "{text}");
        let back: Profile = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back.mode_switch.modes["boat-eye"].extra["virtualRefresh"],
            serde_json::json!(144.0)
        );
        validate_profile(&back).unwrap();
    }

    fn widget(name: &str) -> ProjectorWidget {
        ProjectorWidget {
            name: name.to_string(),
            ..ProjectorWidget::default()
        }
    }

    fn mode_setup() -> ModeProjector {
        ModeProjector {
            widgets: vec![
                ProjectorWidget {
                    name: "game".into(),
                    anchor: Some(ProjectorAnchor::Center),
                    offset: Some([10, 20]),
                    ..ProjectorWidget::default()
                },
                ProjectorWidget {
                    name: "pie".into(),
                    src: Some([54, 15984, 319, 169]),
                    zoom: Some([1, 2]),
                    ..ProjectorWidget::default()
                },
            ],
            background: Some("/home/player/bg.png".into()),
            custom: vec![CustomWidget {
                name: "clock".into(),
                src: [0, 0, 50, 20],
                anchor: ProjectorAnchor::TopLeft,
                offset: Some([10, 10]),
                zoom: Some([4, 4]),
                cursor: None,
                overlay_width: None,
                reference: None,
                reference_mapping: None,
                extra: BTreeMap::from([("note".into(), serde_json::json!("keep"))]),
            }],
            extra: BTreeMap::from([("future".into(), serde_json::json!(1))]),
            flow: None,
        }
    }

    #[test]
    fn a_per_mode_projector_setup_round_trips_every_field() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "boat-eye".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector_layout: Some(ProjectorLayout::LeftRight),
                projector: Some(mode_setup()),
                ..ModeConfig::default()
            },
        );
        validate_profile(&profile).unwrap();

        let text = serde_json::to_string(&profile).unwrap();
        let back: Profile = serde_json::from_str(&text).unwrap();
        let setup = back.projector_setup("boat-eye").unwrap();
        assert_eq!(setup.widget_names(), ["game", "pie"]);
        assert_eq!(setup.widgets[0].anchor, Some(ProjectorAnchor::Center));
        assert_eq!(setup.widgets[0].offset, Some([10, 20]));
        assert_eq!(setup.widgets[1].src, Some([54, 15984, 319, 169]));
        assert_eq!(setup.widgets[1].zoom, Some([1, 2]));
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert_eq!(setup.custom.len(), 1);
        assert_eq!(setup.custom[0].src, [0, 0, 50, 20]);
        assert_eq!(setup.extra["future"], serde_json::json!(1));
        assert_eq!(
            back.projector_layout("boat-eye"),
            ProjectorLayout::LeftRight
        );
        assert!(back.virtual_output("boat-eye"));
    }

    #[test]
    fn the_global_projector_block_keeps_only_monitor_fps_and_enabled() {
        let profile = Profile {
            projector: Some(ProjectorConfig {
                enabled: Some(false),
                monitor: Some("DP-2".into()),
                fps: Some(144),
                extra: BTreeMap::from([("future".into(), serde_json::json!(1))]),
            }),
            ..Profile::default()
        };

        let value = serde_json::to_value(&profile).unwrap();
        let projector = value["projector"].as_object().unwrap();
        assert_eq!(projector["monitor"], serde_json::json!("DP-2"));
        assert_eq!(projector["fps"], serde_json::json!(144));
        assert_eq!(projector["enabled"], serde_json::json!(false));
        assert_eq!(projector["future"], serde_json::json!(1));
        for legacy in ["widgets", "background", "overrides", "custom"] {
            assert!(!projector.contains_key(legacy), "{projector:?}");
        }
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn a_per_mode_setup_is_validated() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "boat".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                projector: Some(ModeProjector {
                    widgets: vec![widget("missing")],
                    ..ModeProjector::default()
                }),
                ..ModeConfig::default()
            },
        );
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(
            err.contains("modeSwitch.modes.boat.projector.widgets[0]"),
            "{err}"
        );
        assert!(err.contains("missing"), "{err}");

        profile.mode_switch.modes.get_mut("boat").unwrap().projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                zoom: Some([0, 2]),
                ..widget("pie")
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("zoom"), "{err}");

        profile.mode_switch.modes.get_mut("boat").unwrap().projector = Some(ModeProjector {
            widgets: vec![widget("pie"), widget("pie")],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("twice"), "{err}");
    }

    #[test]
    fn reference_region_builtins_parse_and_validate() {
        let raw = r#"{"modeSwitch": {"modes": {
            "normal": {
                "size": "1920x1080",
                "projector": {
                    "widgets": [
                        {"name": "coords", "reference": [72, 273, 566, 26],
                         "referenceMapping": {"kind": "axes",
                           "x": {"scale": "guiScale", "anchor": "start"},
                           "y": {"scale": "guiScale", "anchor": "start"},
                           "band": false}},
                        {"name": "chunkCoords", "reference": [106, 327, 256, 28],
                         "referenceMapping": {"kind": "axes",
                           "x": {"scale": "guiScale", "anchor": "start"},
                           "y": {"scale": "guiScale", "anchor": "start"},
                           "band": false}},
                        {"name": "blockCoords", "reference": [96, 300, 289, 27],
                         "referenceMapping": {"kind": "axes",
                           "x": {"scale": "guiScale", "anchor": "start"},
                           "y": {"scale": "guiScale", "anchor": "start"},
                           "band": false}},
                        {"name": "facing", "reference": [111, 354, 684, 26],
                         "referenceMapping": {"kind": "axes",
                           "x": {"scale": "guiScale", "anchor": "start"},
                           "y": {"scale": "guiScale", "anchor": "start"},
                           "band": false}}
                    ]
                }
            }
        }}}"#;
        let profile: Profile = serde_json::from_str(raw).unwrap();
        validate_profile(&profile).unwrap();
        let setup = profile.projector_setup("normal").unwrap();
        assert_eq!(
            setup.widget_names(),
            ["coords", "chunkCoords", "blockCoords", "facing"]
        );
        for widget in &setup.widgets {
            assert_eq!(
                widget.reference_mapping,
                Some(RegionMapping::Axes {
                    x: AxisMapping {
                        scale: AxisScale::GuiScale,
                        anchor: AxisAnchor::Start,
                    },
                    y: AxisMapping {
                        scale: AxisScale::GuiScale,
                        anchor: AxisAnchor::Start,
                    },
                    band: false,
                })
            );
        }
    }

    #[test]
    fn the_virtual_output_inheritance_rule_covers_every_combination() {
        assert!(!effective_virtual_output(None, None));
        assert!(!effective_virtual_output(None, Some(false)));
        assert!(effective_virtual_output(None, Some(true)));
        assert!(!effective_virtual_output(Some(false), None));
        assert!(!effective_virtual_output(Some(false), Some(false)));
        assert!(!effective_virtual_output(Some(false), Some(true)));
        assert!(effective_virtual_output(Some(true), None));
        assert!(effective_virtual_output(Some(true), Some(false)));
        assert!(effective_virtual_output(Some(true), Some(true)));
    }

    #[test]
    fn the_default_virtual_output_is_the_only_default_inheritance() {
        let mut profile = Profile::default();
        profile.mode_switch.default.virtual_output = Some(true);
        profile.mode_switch.modes.insert(
            "boat".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                ..ModeConfig::default()
            },
        );
        assert!(profile.virtual_output("boat"));
        // A mode without a setup shows nothing; the default virtual output does
        // not invent widgets.
        assert!(profile.projector_setup("boat").is_none());
    }

    #[test]
    fn the_global_projector_switch_gates_a_mode_virtual_output() {
        let mut profile = Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([(
                    "boat-eye".to_string(),
                    ModeConfig {
                        size: Some("384x16384".into()),
                        virtual_output: Some(true),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        // An absent projector block means on.
        assert!(profile.virtual_output("boat-eye"));

        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        assert!(!profile.virtual_output("boat-eye"));
        // The raw per-mode value is untouched; re-enabling restores the mode.
        assert_eq!(
            profile.mode_switch.modes["boat-eye"].virtual_output,
            Some(true)
        );

        profile.projector = Some(ProjectorConfig::default());
        assert!(profile.virtual_output("boat-eye"));
    }

    #[test]
    fn the_global_projector_switch_gates_the_default_virtual_output() {
        let mut profile = Profile {
            mode_switch: ModeSwitch {
                default: ModeConfig {
                    virtual_output: Some(true),
                    ..ModeConfig::default()
                },
                modes: BTreeMap::from([(
                    "boat".to_string(),
                    ModeConfig {
                        size: Some("384x16384".into()),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        assert!(profile.virtual_output("boat"));

        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        assert!(!profile.virtual_output("boat"));
        // The default value survives the switch.
        assert_eq!(profile.mode_switch.default.virtual_output, Some(true));
    }

    #[test]
    fn the_profile_color_is_optional_and_omitted_when_absent() {
        let absent = serde_json::to_value(Profile::default()).unwrap();
        assert!(absent.get("color").is_none(), "no colour key when unset");

        let profile = Profile {
            color: Some(ProfileColor::Teal),
            ..Profile::default()
        };
        let value = serde_json::to_value(&profile).unwrap();
        assert_eq!(value["color"], serde_json::json!("teal"));
        let back: Profile = serde_json::from_value(value).unwrap();
        assert_eq!(back.color, Some(ProfileColor::Teal));
    }
    fn reference_mapping() -> RegionMapping {
        RegionMapping::Axes {
            x: AxisMapping {
                scale: AxisScale::GuiScale,
                anchor: AxisAnchor::End,
            },
            y: AxisMapping {
                scale: AxisScale::ModeFraction,
                anchor: AxisAnchor::Center,
            },
            band: true,
        }
    }

    #[test]
    fn a_projector_widget_round_trips_reference_and_every_mapping() {
        let mappings = [
            reference_mapping(),
            RegionMapping::Band,
            RegionMapping::Centred,
        ];
        for mapping in mappings {
            let widget = ProjectorWidget {
                name: "pie".into(),
                reference: Some([1590, 680, 319, 169]),
                reference_mapping: Some(mapping),
                ..ProjectorWidget::default()
            };
            let text = serde_json::to_string(&widget).unwrap();
            assert!(text.contains(r#""reference":[1590,680,319,169]"#), "{text}");
            let back: ProjectorWidget = serde_json::from_str(&text).unwrap();
            assert_eq!(back.reference, widget.reference);
            assert_eq!(back.reference_mapping, Some(mapping));
        }
        // The tagged enum shape is camelCase.
        let text = serde_json::to_string(&ProjectorWidget {
            name: "pie".into(),
            reference_mapping: Some(reference_mapping()),
            ..ProjectorWidget::default()
        })
        .unwrap();
        assert!(text.contains(r#""kind":"axes""#), "{text}");
        assert!(text.contains(r#""scale":"guiScale""#), "{text}");
        assert!(text.contains(r#""anchor":"end""#), "{text}");
    }

    #[test]
    fn old_widgets_without_reference_load_unchanged() {
        let raw = r#"{"name": "pie", "src": [54, 15984, 319, 169]}"#;
        let widget: ProjectorWidget = serde_json::from_str(raw).unwrap();
        assert_eq!(widget.reference, None);
        assert_eq!(widget.reference_mapping, None);
        // Absent fields are not serialized back.
        let text = serde_json::to_string(&widget).unwrap();
        assert!(!text.contains("reference"), "{text}");
    }

    #[test]
    fn a_mapping_without_a_reference_is_ignored_not_an_error() {
        let raw = r#"{
          "widgets": [{
            "name": "pie",
            "src": [54, 15984, 319, 169],
            "referenceMapping": {"kind": "centred"}
          }]
        }"#;
        let setup: ModeProjector = serde_json::from_str(raw).unwrap();
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(setup);
        validate_profile(&profile).unwrap();
    }

    #[test]
    fn a_reference_must_have_a_positive_size() {
        let mut profile = projector_profile();
        profile
            .mode_switch
            .modes
            .get_mut("boat-eye")
            .unwrap()
            .projector = Some(ModeProjector {
            widgets: vec![ProjectorWidget {
                reference: Some([0, 0, 0, 10]),
                ..widget("pie")
            }],
            ..ModeProjector::default()
        });
        let err = validate_profile(&profile).unwrap_err().to_string();
        assert!(err.contains("reference needs a positive size"), "{err}");
    }

    #[test]
    fn reference_round_trips_on_custom_widgets_and_keeps_unknown_fields() {
        let custom = CustomWidget {
            name: "clock".into(),
            src: [0, 0, 50, 20],
            anchor: ProjectorAnchor::TopLeft,
            offset: None,
            zoom: None,
            cursor: None,
            overlay_width: None,
            reference: Some([100, 300, 80, 40]),
            reference_mapping: Some(RegionMapping::Centred),
            extra: BTreeMap::from([("future".into(), serde_json::json!(7))]),
        };
        let text = serde_json::to_string(&custom).unwrap();
        let back: CustomWidget = serde_json::from_str(&text).unwrap();
        assert_eq!(back.reference, custom.reference);
        assert_eq!(back.reference_mapping, custom.reference_mapping);
        assert_eq!(back.extra["future"], serde_json::json!(7));
    }
}
