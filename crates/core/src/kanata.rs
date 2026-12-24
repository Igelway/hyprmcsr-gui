use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::config::{self, Command, Profile};
use crate::deps;
use crate::error::{Error, Result};
use crate::observer::Engine;
use crate::paths::{self, Paths};
use crate::programs;
use crate::session;
use crate::update::sha256;

pub const MANAGED_MARKER: &str = ";; Managed by hyprmcsr (Settings > Input)";
pub const DEFAULT_EXPORT_FILE_NAME: &str = "hyprmcsr-export.kbd";
pub const CONFIG_CHANGED: &str =
    "Kanata config changed on disk since it was loaded; reload before saving";
const PID_NAME: &str = "hyprmcsr-kanata";
const INSTALL_HINT: &str = "Install Kanata from https://github.com/jtroo/kanata (or your distribution's package manager) and make sure `kanata` is on PATH.";
pub const DEFAULT_TOGGLE_KEY: &str = "f8";

/// Common key names shown in the Input tab catalog. Every entry is also part of
/// [`KNOWN_KEY_NAMES`], which is the authoritative validation set for Kanata
/// key tokens in the managed visual editor.
pub const KEY_CATALOG: &[&str] = &[
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "esc",
    "ret", "spc", "tab", "bspc", "del", "ins", "home", "end", "pgup", "pgdn", "up", "down", "left",
    "rght", "caps", "lsft", "rsft", "lctl", "rctl", "lalt", "ralt", "lmet", "rmet", "menu",
    "prtsc", "slck", "pause", "nlck", "-", "=", "[", "]", "\\", ";", "'", "`", ",", ".", "/", "f1",
    "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14", "f15",
    "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24", "kp0", "kp1", "kp2", "kp3",
    "kp4", "kp5", "kp6", "kp7", "kp8", "kp9", "kp.", "kp+", "kp-", "kp*", "kp/", "kprt",
];

/// Built-in Kanata key names accepted by [`validate_key`]. Includes common
/// short names, long/browser-style aliases, punctuation, media/mouse keys and
/// function keys. Local names from `deflocalkeys` are intentionally not listed:
/// they are only valid in raw configs that define them.
const KNOWN_KEY_NAMES: &[&str] = &[
    "'",
    "+",
    ",",
    "-",
    ".",
    "/",
    "0",
    "1",
    "102d",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    ";",
    "<",
    "=",
    "AltLeft",
    "AltRight",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ArrowUp",
    "Backquote",
    "Backslash",
    "Backspace",
    "BracketLeft",
    "BracketRight",
    "BrowserBack",
    "BrowserForward",
    "CapsLock",
    "Comma",
    "ContextMenu",
    "ControlLeft",
    "ControlRight",
    "Delete",
    "Dictation",
    "Digit0",
    "Digit1",
    "Digit2",
    "Digit3",
    "Digit4",
    "Digit5",
    "Digit6",
    "Digit7",
    "Digit8",
    "Digit9",
    "DoNotDisturb",
    "EjectCD",
    "End",
    "Enter",
    "Equal",
    "Escape",
    "F1",
    "F10",
    "F11",
    "F12",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F2",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "Home",
    "Insert",
    "IntlBackslash",
    "IntlRo",
    "KeyA",
    "KeyB",
    "KeyC",
    "KeyD",
    "KeyE",
    "KeyF",
    "KeyG",
    "KeyH",
    "KeyI",
    "KeyJ",
    "KeyK",
    "KeyL",
    "KeyM",
    "KeyN",
    "KeyO",
    "KeyP",
    "KeyQ",
    "KeyR",
    "KeyS",
    "KeyT",
    "KeyU",
    "KeyV",
    "KeyW",
    "KeyX",
    "KeyY",
    "KeyZ",
    "LaunchMail",
    "LaunchPad",
    "MediaPlayPause",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "MetaLeft",
    "MetaRight",
    "Minus",
    "MissionControl",
    "NumLock",
    "Numpad0",
    "Numpad1",
    "Numpad2",
    "Numpad3",
    "Numpad4",
    "Numpad5",
    "Numpad6",
    "Numpad7",
    "Numpad8",
    "Numpad9",
    "NumpadAdd",
    "NumpadComma",
    "NumpadDecimal",
    "NumpadDivide",
    "NumpadEnter",
    "NumpadEqual",
    "NumpadLeftParen",
    "NumpadMultiply",
    "NumpadRightParen",
    "NumpadSubtract",
    "PageDown",
    "PageUp",
    "Pause",
    "Period",
    "PrintScreen",
    "Quote",
    "RightShift",
    "ScrollLock",
    "Semicolon",
    "ShiftLeft",
    "ShiftRight",
    "Slash",
    "Space",
    "SpotLightSearch",
    "Tab",
    "VolumeDown",
    "VolumeMute",
    "VolumeUp",
    "WakeUp",
    "[",
    "\\",
    "]",
    "`",
    "a",
    "alt",
    "altgr",
    "apo",
    "apos",
    "apps",
    "b",
    "bck",
    "bks",
    "bksl",
    "bldn",
    "blup",
    "brdn",
    "brdown",
    "brdwn",
    "break",
    "brk",
    "bru",
    "brup",
    "bspc",
    "c",
    "calc",
    "caps",
    "clr",
    "cmp",
    "cmps",
    "cnv",
    "comm",
    "comp",
    "conv",
    "ctl",
    "d",
    "del",
    "dnd",
    "down",
    "dtn",
    "e",
    "eject",
    "email",
    "end",
    "ent",
    "enter",
    "eql",
    "esc",
    "f",
    "f1",
    "f10",
    "f11",
    "f12",
    "f13",
    "f14",
    "f15",
    "f16",
    "f17",
    "f18",
    "f19",
    "f2",
    "f20",
    "f21",
    "f22",
    "f23",
    "f24",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "fn",
    "fwd",
    "g",
    "grv",
    "h",
    "henk",
    "henkan",
    "hiragana",
    "hmpg",
    "hnk",
    "home",
    "homepage",
    "i",
    "ins",
    "j",
    "k",
    "kana",
    "katakana",
    "katakanahiragana",
    "kp*",
    "kp+",
    "kp,",
    "kp-",
    "kp.",
    "kp/",
    "kp0",
    "kp1",
    "kp2",
    "kp3",
    "kp4",
    "kp5",
    "kp6",
    "kp7",
    "kp8",
    "kp9",
    "kp=",
    "kprt",
    "l",
    "lalt",
    "lbrc",
    "lctl",
    "lctrl",
    "left",
    "leftparen",
    "lft",
    "lmet",
    "lmeta",
    "lpad",
    "lpar",
    "lsft",
    "lsgt",
    "lshft",
    "lshift",
    "m",
    "mail",
    "mbck",
    "mctl",
    "mdia",
    "media",
    "menu",
    "met",
    "mfwd",
    "mhnk",
    "min",
    "mlft",
    "mmid",
    "mousebackward",
    "mouseforward",
    "mouseleft",
    "mousemid",
    "mouseright",
    "mousewheeldown",
    "mousewheelleft",
    "mousewheelright",
    "mousewheelup",
    "mrgt",
    "muhenkan",
    "mute",
    "mwd",
    "mwl",
    "mwr",
    "mwu",
    "n",
    "ncnv",
    "next",
    "nlck",
    "nlk",
    "nonusbslash",
    "nop0",
    "nop1",
    "nop2",
    "nop3",
    "nop4",
    "nop5",
    "nop6",
    "nop7",
    "nop8",
    "nop9",
    "nubs",
    "o",
    "p",
    "pause",
    "pgdn",
    "pgup",
    "player",
    "plyr",
    "power",
    "powr",
    "pp",
    "prev",
    "prnt",
    "prtsc",
    "q",
    "r",
    "ralt",
    "rbrc",
    "rctl",
    "rctrl",
    "ret",
    "return",
    "rght",
    "rightparen",
    "rmet",
    "rmeta",
    "ro",
    "rpar",
    "rsft",
    "rshft",
    "rshift",
    "s",
    "scln",
    "scrlck",
    "sft",
    "shft",
    "slck",
    "sleep",
    "sls",
    "spc",
    "ssrq",
    "sys",
    "t",
    "tab",
    "u",
    "up",
    "v",
    "vold",
    "voldwn",
    "volu",
    "w",
    "wkup",
    "x",
    "y",
    "z",
    "zzz",
    "{",
    "}",
];

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One guided source-to-output remap. Both values are Kanata key names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remap {
    pub source: String,
    pub target: String,
}

/// One guided remap setup: a default layer and a remap layer joined by a
/// toggle key. Remaps only apply while the remap layer is toggled on.
///
/// `raw` carries an imported or advanced config verbatim. When it is set the
/// visual `toggle_key`/`remaps` fields are ignored for rendering, so constructs
/// the visual editor does not model are preserved instead of dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    pub toggle_key: String,
    pub remaps: Vec<Remap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionReport {
    pub input_group: bool,
    pub uinput_device: bool,
    pub uinput_access: bool,
    pub ready: bool,
    pub setup_commands: Vec<String>,
    pub guidance: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedConfig {
    pub setup: Setup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_hash: Option<String>,
}

/// Cheap Kanata state for the running status payload and the compact window.
/// Unlike [`StatusReport`] it does not parse the setup, detect or execute the
/// Kanata binary, or check permissions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KanataState {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub applied: bool,
}

impl KanataState {
    pub fn active(&self) -> bool {
        self.configured && self.enabled && self.applied
    }

    pub fn disabled(&self) -> bool {
        self.configured && !self.enabled
    }

    pub fn not_applied(&self) -> bool {
        self.configured && self.enabled && !self.applied
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub available: bool,
    pub enabled: bool,
    pub config_path: String,
    #[serde(default)]
    pub default_export_path: String,
    pub managed: bool,
    pub applied: bool,
    pub config: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_hash: Option<String>,
    pub setup: Setup,
    pub warnings: Vec<String>,
    pub install_hint: String,
    pub permission_hint: String,
    pub executable: Option<String>,
    pub executable_source: String,
    pub custom_executable: Option<String>,
    pub version: Option<String>,
    pub permissions: PermissionReport,
    pub legacy_config: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub available: bool,
    pub valid: bool,
    pub output: String,
    pub install_hint: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub config_path: String,
    pub on_start: String,
    pub on_destroy: String,
    pub backup_path: Option<String>,
    #[serde(default)]
    pub config_hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisableReport {
    pub removed: bool,
    pub config_removed: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub path: String,
    pub config: String,
    pub setup: Option<Setup>,
    pub raw: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnabledReport {
    pub enabled: bool,
    pub removed: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutableReport {
    pub executable: Option<String>,
    pub source: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalSettings {
    #[serde(default)]
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    executable: Option<String>,
}

/// The single Kanata config shared by every profile. The old per-profile path
/// is still read for migration but is never deleted automatically.
pub fn config_path(paths: &Paths) -> PathBuf {
    paths.config_root.join("kanata").join("hyprmcsr.kbd")
}

/// Default location for "Export a copy": inside the shared Kanata config
/// directory, never the home directory.
pub fn export_default_path(paths: &Paths) -> PathBuf {
    config_path(paths).with_file_name(DEFAULT_EXPORT_FILE_NAME)
}

pub fn legacy_config_path(paths: &Paths) -> PathBuf {
    paths
        .config_root
        .join("kanata")
        .join(format!("{}.kbd", paths.profile))
}

fn relative_config() -> &'static str {
    "$CONFIG_ROOT/kanata/hyprmcsr.kbd"
}

fn settings_path(paths: &Paths) -> PathBuf {
    paths.config_root.join("kanata").join("settings.json")
}

fn read_settings(paths: &Paths) -> Option<GlobalSettings> {
    let text = fs::read_to_string(settings_path(paths)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_settings(paths: &Paths, settings: &GlobalSettings) -> Result<()> {
    let path = settings_path(paths);
    let text = serde_json::to_vec_pretty(settings)
        .map_err(|err| Error::Config(format!("cannot encode Kanata settings: {err}")))?;
    config::atomic_write(&path, &text)
}

fn is_managed_start(command: &str) -> bool {
    command.contains("$CONFIG_ROOT/kanata/")
        && command.contains(".kbd")
        && command.contains(&format!("$STATE_DIR/{PID_NAME}.pid"))
}

fn is_managed_destroy(command: &str) -> bool {
    command.contains(&format!("$STATE_DIR/{PID_NAME}.pid"))
}

fn mentions_kanata(command: &str) -> bool {
    let is_kanata = |token: &str| {
        let token = token.trim_matches(['"', '\'']);
        token.eq_ignore_ascii_case("kanata") || token.ends_with("/kanata")
    };
    command.split([';', '&', '|']).any(|segment| {
        let mut words = segment.split_whitespace();
        let Some(first) = words.next() else {
            return false;
        };
        if is_kanata(first) {
            return true;
        }
        if first != "env" {
            return false;
        }
        words
            .map(|word| word.trim_matches(['"', '\'']))
            .find(|word| !word.contains('='))
            .is_some_and(is_kanata)
    })
}

fn remove_managed_commands(profile: &mut Profile) {
    profile
        .on_start
        .retain(|command| !is_managed_start(command.exec()));
    profile
        .on_destroy
        .retain(|command| !is_managed_destroy(command.exec()));
}

fn ensure_managed_commands(paths: &Paths, profile: &mut Profile) -> Result<programs::ProgramPlan> {
    if let Some(existing) = profile
        .on_start
        .iter()
        .find(|command| !is_managed_start(command.exec()) && mentions_kanata(command.exec()))
    {
        return Err(Error::Config(format!(
            "the profile already starts Kanata in onStart ({}); remove that entry before using the guided setup",
            existing.exec()
        )));
    }
    let executable = detect_executable(paths).0;
    let plan = plan(executable.as_deref())?;
    remove_managed_commands(profile);
    profile
        .on_start
        .push(Command::Simple(plan.on_start.clone()));
    if let Some(command) = &plan.on_destroy {
        profile.on_destroy.push(Command::Simple(command.clone()));
    }
    Ok(plan)
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn resolve_executable(value: &str) -> Option<PathBuf> {
    if value.contains('/') {
        let path = PathBuf::from(value);
        return is_executable(&path).then_some(path);
    }
    deps::find_command(value)
}

fn known_candidates(paths: &Paths) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = &paths.env.home {
        candidates.push(home.join(".cargo/bin/kanata"));
        candidates.push(home.join(".local/bin/kanata"));
    }
    for path in [
        "/usr/bin/kanata",
        "/usr/local/bin/kanata",
        "/opt/kanata/kanata",
        "/usr/lib/kanata/kanata",
    ] {
        candidates.push(PathBuf::from(path));
    }
    candidates
}

fn detect_executable(paths: &Paths) -> (Option<PathBuf>, String) {
    if let Some(custom) = read_settings(paths).and_then(|settings| settings.executable) {
        if let Some(path) = resolve_executable(&custom) {
            return (Some(path), "custom path".to_string());
        }
    }
    if let Some(path) = deps::find_command("kanata") {
        return (Some(path), "PATH".to_string());
    }
    for candidate in known_candidates(paths) {
        if is_executable(&candidate) {
            return (Some(candidate), "known location".to_string());
        }
    }
    (None, "not found".to_string())
}

fn version_of(executable: &Path) -> Option<String> {
    let output = ProcessCommand::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn current_groups() -> Vec<u32> {
    unsafe {
        let count = libc::getgroups(0, std::ptr::null_mut());
        if count <= 0 {
            return Vec::new();
        }
        let mut groups = vec![0 as libc::gid_t; count as usize];
        let written = libc::getgroups(count, groups.as_mut_ptr());
        if written < 0 {
            return Vec::new();
        }
        groups.truncate(written as usize);
        groups
    }
}

fn gid_for(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    unsafe {
        let group = libc::getgrnam(name.as_ptr());
        if group.is_null() {
            None
        } else {
            Some((*group).gr_gid as u32)
        }
    }
}

fn user_in_group(groups: &[u32], name: &str) -> bool {
    gid_for(name).is_some_and(|gid| groups.contains(&gid))
}

fn uinput_access() -> bool {
    let path = CString::new("/dev/uinput").expect("static path has no nul");
    unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

fn permissions() -> PermissionReport {
    let groups = current_groups();
    permission_report(
        user_in_group(&groups, "input"),
        Path::new("/dev/uinput").exists(),
        uinput_access(),
    )
}

fn permission_report(input_group: bool, uinput_device: bool, access: bool) -> PermissionReport {
    let ready = input_group && uinput_device && access;

    let mut guidance = Vec::new();
    if !input_group {
        guidance.push(
            "Your user is not in the input group. Add it, then log out and back in so the new \
             membership applies."
                .to_string(),
        );
    }
    if !uinput_device {
        guidance.push(
            "The /dev/uinput device is missing. Load the uinput kernel module first.".to_string(),
        );
    } else if !access {
        guidance.push(
            "This user cannot read and write /dev/uinput yet. Install the udev rule and reload \
             udev, then replug the keyboard if needed."
                .to_string(),
        );
    }
    guidance.push(
        "Kanata can run as your normal user; sudo is only needed for this one-time setup. Never \
         run the session with sudo."
            .to_string(),
    );
    guidance.push(
        "No uinput group is required: Kanata only needs read/write access to /dev/uinput, for \
         example through the input group or a udev ACL."
            .to_string(),
    );

    PermissionReport {
        input_group,
        uinput_device,
        uinput_access: access,
        ready,
        setup_commands: vec![
            "sudo usermod -aG input \"$USER\"".to_string(),
            "echo 'KERNEL==\"uinput\", SUBSYSTEM==\"misc\", MODE=\"0660\", GROUP=\"input\"' | sudo tee /etc/udev/rules.d/99-uinput.rules"
                .to_string(),
            "sudo modprobe uinput".to_string(),
            "sudo udevadm control --reload-rules && sudo udevadm trigger".to_string(),
        ],
        guidance,
    }
}

pub fn render(setup: &Setup) -> Result<String> {
    validate_setup(setup)?;
    if let Some(raw) = &setup.raw {
        let mut config = String::new();
        if !raw.trim_start().starts_with(MANAGED_MARKER) {
            config.push_str(MANAGED_MARKER);
            config.push('\n');
        }
        config.push_str(raw.trim_end());
        config.push('\n');
        return Ok(config);
    }
    let toggle = setup.toggle_key.trim();
    let mut config = String::new();
    config.push_str(MANAGED_MARKER);
    config.push('\n');
    config.push_str(
        ";; Edit the remap list in hyprmcsr Settings > Input; changes here are overwritten.\n",
    );
    config.push_str(
        ";; The default layer is active at startup; the toggle key switches to the remap layer.\n",
    );
    config.push_str("(defcfg\n  process-unmapped-keys yes\n)\n\n");
    config.push_str("(defsrc\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.source.trim());
        config.push('\n');
    }
    config.push_str("  ");
    config.push_str(toggle);
    config.push_str("\n)\n\n");
    config.push_str("(deflayer default\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.source.trim());
        config.push('\n');
    }
    config.push_str("  @toggle-on\n)\n\n");
    config.push_str("(deflayer remap\n");
    for remap in &setup.remaps {
        config.push_str("  ");
        config.push_str(remap.target.trim());
        config.push('\n');
    }
    config.push_str("  @toggle-off\n)\n\n");
    config.push_str(
        "(defalias\n  toggle-on (layer-switch remap)\n  toggle-off (layer-switch default)\n)\n",
    );
    Ok(config)
}

pub fn key_catalog() -> &'static [&'static str] {
    KEY_CATALOG
}

pub fn validate_setup(setup: &Setup) -> Result<()> {
    if let Some(raw) = &setup.raw {
        if raw.trim().is_empty() {
            return Err(Error::Config(
                "the imported Kanata config is empty".to_string(),
            ));
        }
        return Ok(());
    }
    validate_remaps(&setup.remaps)?;
    validate_toggle_key(&setup.toggle_key, &setup.remaps)
}

/// Validates a toggle key: it must be a known physical Kanata key and differ
/// from every remap trigger.
pub fn validate_toggle_key(toggle_key: &str, remaps: &[Remap]) -> Result<()> {
    let toggle = toggle_key.trim();
    if toggle.is_empty() {
        return Err(Error::Config("choose a toggle key".to_string()));
    }
    if !is_trigger_key_token(toggle) {
        return Err(Error::Config(if is_output_key_token(toggle) {
            format!(
                "invalid Kanata toggle key {toggle:?}; the toggle must be a physical key such as f8, not an output chord"
            )
        } else {
            format!(
                "invalid Kanata toggle key {toggle:?}; use a known key name such as f8, caps, ret or lctl"
            )
        }));
    }
    if remaps
        .iter()
        .any(|remap| remap.source.trim().eq_ignore_ascii_case(toggle))
    {
        return Err(Error::Config(format!(
            "the toggle key {toggle:?} is also used as a remap trigger; choose another key"
        )));
    }
    Ok(())
}

/// Validates a remap trigger against the known key set, the toggle key and
/// the other triggers. `skip` ignores the row currently being edited.
pub fn validate_remap_trigger(
    source: &str,
    toggle_key: &str,
    remaps: &[Remap],
    skip: Option<usize>,
) -> Result<()> {
    let source = source.trim();
    if source.is_empty() {
        return Err(Error::Config(
            "each remap needs a physical (trigger) key".to_string(),
        ));
    }
    validate_trigger_key(source)?;
    let toggle = toggle_key.trim();
    if !toggle.is_empty() && source.eq_ignore_ascii_case(toggle) {
        return Err(Error::Config(format!(
            "the key {source:?} is already the layer toggle key; choose another trigger"
        )));
    }
    if remaps.iter().enumerate().any(|(index, remap)| {
        Some(index) != skip && remap.source.trim().eq_ignore_ascii_case(source)
    }) {
        return Err(Error::Config(format!(
            "the trigger key {source:?} is used more than once"
        )));
    }
    Ok(())
}

/// Validates a physical Kanata key name (no output-chord prefix).
pub fn validate_trigger_key(value: &str) -> Result<()> {
    let normalized = value.trim();
    if is_trigger_key_token(normalized) {
        return Ok(());
    }
    if is_output_key_token(normalized) {
        return Err(Error::Config(format!(
            "invalid Kanata trigger key {normalized:?}; output chords like S-1 cannot be used as a physical trigger"
        )));
    }
    Err(Error::Config(format!(
        "invalid Kanata key name {normalized:?}; use a known key name such as caps, ret, lctl, f3 or S-1"
    )))
}

/// Validates a single Kanata key/action token for inline editor feedback.
/// Output chords such as `S-1` are allowed for remap targets.
pub fn validate_key(value: &str) -> Result<()> {
    let normalized = value.trim();
    if is_output_key_token(normalized) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "invalid Kanata key name {normalized:?}; use a known key name such as caps, ret, lctl, f3 or S-1"
        )))
    }
}

fn validate_remaps(remaps: &[Remap]) -> Result<()> {
    if remaps.is_empty() {
        return Err(Error::Config(
            "add at least one remap action before applying".to_string(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for remap in remaps {
        let source = remap.source.trim();
        let target = remap.target.trim();
        if source.is_empty() {
            return Err(Error::Config(
                "each remap needs a physical (trigger) key".to_string(),
            ));
        }
        if target.is_empty() {
            return Err(Error::Config("each remap needs a key to send".to_string()));
        }
        validate_trigger_key(source)?;
        validate_key(target).map_err(|_| {
            Error::Config(format!(
                "invalid Kanata key name {target:?} in remap {source:?} → {target:?}; use a known key name such as caps, ret, lctl, f3 or S-1"
            ))
        })?;
        if !seen.insert(source.to_ascii_lowercase()) {
            return Err(Error::Config(format!(
                "the trigger key {source:?} is used more than once"
            )));
        }
    }
    Ok(())
}

fn is_trigger_key_token(value: &str) -> bool {
    KNOWN_KEY_NAMES.contains(&value)
}

fn is_output_key_token(value: &str) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    let mut base = value;
    while let Some((prefix, modifier)) = OUTPUT_CHORD_PREFIXES
        .iter()
        .find(|(prefix, _)| base.starts_with(prefix))
    {
        if !seen.insert(*modifier) {
            return false;
        }
        base = &base[prefix.len()..];
    }
    !base.is_empty() && is_trigger_key_token(base)
}

const OUTPUT_CHORD_PREFIXES: &[(&str, &str)] = &[
    ("RC-", "right_ctrl"),
    ("RA-", "right_alt"),
    ("RS-", "right_shift"),
    ("RM-", "right_meta"),
    ("AG-", "right_alt"),
    ("C-", "left_ctrl"),
    ("A-", "left_alt"),
    ("S-", "left_shift"),
    ("M-", "left_meta"),
];

/// Parses the managed default/remap layers generated by [`render`].
pub fn parse_setup(config: &str) -> Option<Setup> {
    let sources = block_tokens(config, "defsrc", 0)?;
    block_tokens(config, "deflayer default", 0)?;
    let remap_tokens = block_tokens(config, "deflayer remap", 0)?;
    let toggle_key = sources.last()?.clone();
    let source_keys = &sources[..sources.len() - 1];
    let target_keys = remap_tokens.get(..remap_tokens.len().checked_sub(1)?)?;
    if source_keys.len() != target_keys.len() {
        return None;
    }
    Some(Setup {
        toggle_key,
        remaps: source_keys
            .iter()
            .cloned()
            .zip(target_keys.iter().cloned())
            .map(|(source, target)| Remap { source, target })
            .collect(),
        raw: None,
    })
}

fn block_tokens(config: &str, header: &str, skip: usize) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut inside = false;
    for line in config.lines() {
        let trimmed = line.trim();
        if !inside {
            let Some(rest) = trimmed.strip_prefix(&format!("({header}")) else {
                continue;
            };
            inside = true;
            if rest.trim() == ")" {
                return Some(tokens);
            }
            for token in rest.split_whitespace().skip(skip) {
                if token == ")" {
                    return Some(tokens);
                }
                tokens.push(token.to_string());
            }
            continue;
        }
        if trimmed == ")" {
            return Some(tokens);
        }
        if trimmed.starts_with(";;") || trimmed.is_empty() {
            continue;
        }
        for token in trimmed.split_whitespace() {
            if token == ")" {
                return Some(tokens);
            }
            tokens.push(token.to_string());
        }
    }
    None
}

fn without_comments(config: &str) -> String {
    config
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(";;"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Importing a config only loads it into the visual editor when rendering the
/// parsed rows reproduces the same file. Anything else (extra aliases, defcfg
/// options, macros) falls back to the raw view so nothing is silently dropped.
fn is_visual_equivalent(config: &str) -> bool {
    let Some(setup) = parse_setup(config) else {
        return false;
    };
    match render(&setup) {
        Ok(rendered) => without_comments(&rendered) == without_comments(config),
        Err(_) => false,
    }
}

/// Parse a managed config into a visual setup only when the visual editor can
/// reproduce it without dropping constructs.
pub fn visual_setup(config: &str) -> Option<Setup> {
    is_visual_equivalent(config)
        .then(|| parse_setup(config))
        .flatten()
}

pub fn check(paths: &Paths, setup: &Setup) -> CheckReport {
    match render(setup) {
        Ok(config) => check_config(paths, &config),
        Err(err) => CheckReport {
            available: detect_executable(paths).0.is_some(),
            valid: false,
            output: err.to_string(),
            install_hint: INSTALL_HINT.to_string(),
        },
    }
}

pub fn check_config(paths: &Paths, config: &str) -> CheckReport {
    let (executable, _) = detect_executable(paths);
    let Some(kanata) = executable else {
        return CheckReport {
            available: false,
            valid: false,
            output: "kanata was not found on PATH, in a known location or at the custom path."
                .to_string(),
            install_hint: INSTALL_HINT.to_string(),
        };
    };
    let temp = temp_config_path();
    if let Err(err) = fs::write(&temp, config) {
        return CheckReport {
            available: true,
            valid: false,
            output: format!("cannot write a temporary config for validation: {err}"),
            install_hint: INSTALL_HINT.to_string(),
        };
    }
    let output = ProcessCommand::new(&kanata)
        .arg("--check")
        .arg("--cfg")
        .arg(&temp)
        .stdin(Stdio::null())
        .output();
    let _ = fs::remove_file(&temp);
    match output {
        Ok(output) => {
            let mut text = String::new();
            text.push_str(&String::from_utf8_lossy(&output.stdout));
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            let text = text.trim().to_string();
            let valid = output.status.success();
            CheckReport {
                available: true,
                valid,
                output: if text.is_empty() {
                    if valid {
                        "Kanata accepts this configuration.".to_string()
                    } else {
                        format!("Kanata rejected the configuration ({})", output.status)
                    }
                } else {
                    text
                },
                install_hint: INSTALL_HINT.to_string(),
            }
        }
        Err(err) => CheckReport {
            available: true,
            valid: false,
            output: format!("cannot run {}: {err}", kanata.display()),
            install_hint: INSTALL_HINT.to_string(),
        },
    }
}

fn temp_config_path() -> PathBuf {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("hyprmcsr-kanata-{}-{seq}.kbd", std::process::id()))
}

struct SharedConfigRead {
    config: Option<String>,
    config_hash: Option<String>,
    managed: bool,
    setup: Setup,
    legacy_config: Option<String>,
    warnings: Vec<String>,
}

fn read_shared_config(paths: &Paths) -> SharedConfigRead {
    let path = config_path(paths);
    let legacy = legacy_config_path(paths);
    let mut warnings = Vec::new();
    let (config, config_hash, managed, setup, legacy_config) = match fs::read_to_string(&path) {
        Ok(text) => {
            let hash = config_hash(&text);
            let managed = text.contains(MANAGED_MARKER);
            if !managed {
                warnings.push(format!(
                    "{} exists but is not managed by hyprmcsr; applying will refuse to overwrite it.",
                    path.display()
                ));
            }
            let setup = if managed {
                visual_setup(&text).unwrap_or_else(|| Setup {
                    raw: Some(text.clone()),
                    ..Setup::default()
                })
            } else {
                Setup::default()
            };
            (Some(text), Some(hash), managed, setup, None)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match fs::read_to_string(&legacy) {
                Ok(text) if text.contains(MANAGED_MARKER) => {
                    warnings.push(format!(
                        "Using the old per-profile config at {}. Applying writes it to the shared \
                         config and keeps the old file.",
                        legacy.display()
                    ));
                    let setup = parse_setup(&text).unwrap_or_default();
                    (
                        Some(text),
                        None,
                        true,
                        setup,
                        Some(legacy.display().to_string()),
                    )
                }
                _ => (None, None, false, Setup::default(), None),
            }
        }
        Err(err) => {
            warnings.push(format!("could not read {}: {err}", path.display()));
            (None, None, false, Setup::default(), None)
        }
    };
    SharedConfigRead {
        config,
        config_hash,
        managed,
        setup,
        legacy_config,
        warnings,
    }
}

pub fn config_hash(content: &str) -> String {
    sha256::hex(content.as_bytes())
}

pub fn load_state(paths: &Paths) -> LoadedConfig {
    let shared = read_shared_config(paths);
    LoadedConfig {
        setup: shared.setup,
        config_hash: shared.config_hash,
    }
}

/// Re-reads the shared managed config from disk and updates the daemon's
/// loaded setup/hash snapshot. Session start uses this so external edits made
/// while the app was open become the new baseline.
pub fn reload(engine: &mut Engine) -> LoadedConfig {
    let loaded = load_state(&engine.paths);
    engine.set_kanata_loaded(loaded.clone());
    loaded
}

/// Lightweight state used by the status poll. Reads only the managed marker,
/// the global enable toggle and the profile's managed command pair.
pub fn state(paths: &Paths, profile: &Profile) -> KanataState {
    let shared_managed = fs::read_to_string(config_path(paths))
        .map(|text| text.contains(MANAGED_MARKER))
        .unwrap_or(false);
    let legacy_managed = !shared_managed
        && fs::read_to_string(legacy_config_path(paths))
            .map(|text| text.contains(MANAGED_MARKER))
            .unwrap_or(false);
    let managed = shared_managed || legacy_managed;
    let applied = profile
        .on_start
        .iter()
        .any(|command| is_managed_start(command.exec()))
        && profile
            .on_destroy
            .iter()
            .any(|command| is_managed_destroy(command.exec()));
    let enabled = read_settings(paths)
        .map(|settings| settings.enabled)
        .unwrap_or(managed || applied);
    KanataState {
        configured: managed || enabled || applied,
        enabled,
        applied,
    }
}

pub fn status(paths: &Paths, profile: &Profile) -> StatusReport {
    let path = config_path(paths);
    let SharedConfigRead {
        config,
        config_hash,
        managed,
        setup,
        legacy_config,
        mut warnings,
    } = read_shared_config(paths);
    let applied = profile
        .on_start
        .iter()
        .any(|command| is_managed_start(command.exec()))
        && profile
            .on_destroy
            .iter()
            .any(|command| is_managed_destroy(command.exec()));
    if applied && !managed {
        warnings.push(
            "Kanata start/stop commands are present but the config file is not managed."
                .to_string(),
        );
    }
    let settings = read_settings(paths);
    let enabled = settings
        .as_ref()
        .map(|settings| settings.enabled)
        .unwrap_or(managed || applied);
    let custom_executable = settings.and_then(|settings| settings.executable);
    let (executable, executable_source) = detect_executable(paths);
    let version = executable.as_deref().and_then(version_of);
    let permission_report = permissions();
    StatusReport {
        available: executable.is_some(),
        enabled,
        config_path: path.display().to_string(),
        default_export_path: export_default_path(paths).display().to_string(),
        managed,
        applied,
        config,
        config_hash,
        setup,
        warnings,
        install_hint: INSTALL_HINT.to_string(),
        permission_hint: permission_report
            .guidance
            .first()
            .cloned()
            .unwrap_or_default(),
        executable: executable.map(|path| path.display().to_string()),
        executable_source,
        custom_executable,
        version,
        permissions: permission_report,
        legacy_config,
    }
}

fn plan(executable: Option<&Path>) -> Result<programs::ProgramPlan> {
    let executable = executable
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "kanata".to_string());
    let command = format!("\"{executable}\" --cfg \"{}\"", relative_config());
    programs::preview(PID_NAME, &command, true)
}

pub fn apply(
    engine: &mut Engine,
    session_running: bool,
    setup: &Setup,
    expected_hash: Option<&str>,
) -> Result<ApplyReport> {
    session::ensure_idle(session_running, "edit the profile")?;
    let config = render(setup)?;
    let new_hash = config_hash(&config);

    let paths = engine.paths.clone();
    let path = config_path(&paths);
    let previous = match fs::read_to_string(&path) {
        Ok(text) if text.contains(MANAGED_MARKER) => Some(text),
        Ok(_) => {
            return Err(Error::Config(format!(
                "refusing to overwrite the unmanaged Kanata config at {}",
                path.display()
            )));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(Error::Read {
                path: path.clone(),
                source: err,
            });
        }
    };
    if let Some(expected) = expected_hash {
        let current = previous.as_deref().map(config_hash).unwrap_or_default();
        if expected != current {
            return Err(Error::Conflict(CONFIG_CHANGED.to_string()));
        }
    }

    let check = check_config(&paths, &config);
    if !check.available {
        return Err(Error::Dependency(format!(
            "{} {}",
            check.output, check.install_hint
        )));
    }
    if !check.valid {
        return Err(Error::Config(check.output));
    }

    let mut profile = engine.profile().clone();
    let plan = ensure_managed_commands(&paths, &mut profile)?;

    let backup_path = previous.as_ref().and_then(|text| {
        let backup = path.with_file_name("hyprmcsr.kbd.bak");
        config::atomic_write(&backup, text.as_bytes())
            .ok()
            .map(|_| backup.display().to_string())
    });
    config::atomic_write(&path, config.as_bytes())?;
    if let Err(err) = config::save_profile(&paths, &profile) {
        restore_config(&path, previous.as_deref());
        return Err(err);
    }
    engine.set_profile(profile);

    let mut settings = read_settings(&paths).unwrap_or_default();
    settings.enabled = true;
    let _ = write_settings(&paths, &settings);

    let loaded = load_state(&paths);
    engine.set_kanata_loaded(loaded);

    Ok(ApplyReport {
        config_path: path.display().to_string(),
        on_start: plan.on_start,
        on_destroy: plan.on_destroy.unwrap_or_default(),
        backup_path,
        config_hash: new_hash,
    })
}

pub fn disable(engine: &mut Engine, session_running: bool) -> Result<DisableReport> {
    session::ensure_idle(session_running, "edit the profile")?;
    let paths = engine.paths.clone();
    let path = config_path(&paths);
    let mut profile = engine.profile().clone();
    let before = profile.on_start.len() + profile.on_destroy.len();
    remove_managed_commands(&mut profile);
    let removed = before != profile.on_start.len() + profile.on_destroy.len();
    if removed {
        config::save_profile(&paths, &profile)?;
        engine.set_profile(profile);
    }

    let config_removed = match fs::read_to_string(&path) {
        Ok(text) if text.contains(MANAGED_MARKER) => {
            fs::remove_file(&path).map_err(|source| Error::Write {
                path: path.clone(),
                source,
            })?;
            true
        }
        Ok(_) => false,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            return Err(Error::Read {
                path: path.clone(),
                source: err,
            });
        }
    };
    let stopped = stop(&paths).unwrap_or(false);
    let mut settings = read_settings(&paths).unwrap_or_default();
    settings.enabled = false;
    let _ = write_settings(&paths, &settings);

    Ok(DisableReport {
        removed,
        config_removed,
        stopped,
    })
}

/// Pauses Kanata without deleting the shared config: removes the managed
/// start/stop pair from the current profile and stops the tracked process.
pub fn set_enabled(
    engine: &mut Engine,
    session_running: bool,
    enabled: bool,
) -> Result<EnabledReport> {
    let paths = engine.paths.clone();
    let mut settings = read_settings(&paths).unwrap_or_default();
    if enabled {
        let path = config_path(&paths);
        match fs::read_to_string(&path) {
            Ok(text) if text.contains(MANAGED_MARKER) => {}
            Ok(_) => {
                return Err(Error::Config(format!(
                    "refusing to use the unmanaged Kanata config at {}",
                    path.display()
                )));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::Config(format!(
                    "no managed Kanata config at {}; apply a setup for this profile first",
                    path.display()
                )));
            }
            Err(err) => {
                return Err(Error::Read {
                    path: path.clone(),
                    source: err,
                });
            }
        }
        let mut profile = engine.profile().clone();
        let _ = ensure_managed_commands(&paths, &mut profile)?;
        config::save_profile(&paths, &profile)?;
        engine.set_profile(profile);
        settings.enabled = true;
        write_settings(&paths, &settings)?;
        return Ok(EnabledReport {
            enabled: true,
            removed: false,
            stopped: false,
        });
    }
    session::ensure_idle(session_running, "change the Kanata setting")?;
    let mut profile = engine.profile().clone();
    let before = profile.on_start.len() + profile.on_destroy.len();
    remove_managed_commands(&mut profile);
    let removed = before != profile.on_start.len() + profile.on_destroy.len();
    if removed {
        config::save_profile(&paths, &profile)?;
        engine.set_profile(profile);
    }
    let stopped = stop(&paths).unwrap_or(false);
    settings.enabled = false;
    write_settings(&paths, &settings)?;
    Ok(EnabledReport {
        enabled: false,
        removed,
        stopped,
    })
}

pub fn set_executable(paths: &Paths, value: &str) -> Result<ExecutableReport> {
    let mut settings = read_settings(paths).unwrap_or_default();
    let trimmed = value.trim();
    settings.executable = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    write_settings(paths, &settings)?;
    let (executable, source) = detect_executable(paths);
    let version = executable.as_deref().and_then(version_of);
    Ok(ExecutableReport {
        executable: executable.map(|path| path.display().to_string()),
        source,
        version,
    })
}

/// Stops the process tracked by the managed PID file, if any. This is the
/// emergency "Stop Kanata now" action; it does not change the profile.
pub fn stop(paths: &Paths) -> Result<bool> {
    let pid_file = paths.state_dir.join(format!("{PID_NAME}.pid"));
    let Ok(text) = fs::read_to_string(&pid_file) else {
        return Ok(false);
    };
    let _ = fs::remove_file(&pid_file);
    let Ok(pid) = text.trim().parse::<i32>() else {
        return Ok(false);
    };
    if pid <= 1 {
        return Ok(false);
    }
    let rc = unsafe { libc::kill(pid, libc::SIGTERM) };
    Ok(rc == 0)
}

pub fn import(paths: &Paths, target: &str) -> Result<ImportReport> {
    let target = target.trim();
    if target.is_empty() {
        return Err(Error::Config(
            "enter the path of the Kanata config to import".to_string(),
        ));
    }
    let path = paths::expand_tilde(target, &paths.env);
    let config = fs::read_to_string(&path).map_err(|source| Error::Read {
        path: path.clone(),
        source,
    })?;
    let setup = visual_setup(&config);
    let visual = setup.is_some();
    let mut warnings = Vec::new();
    if !config.contains(MANAGED_MARKER) {
        warnings.push(
            "This file is not managed by hyprmcsr yet; applying will add the managed marker."
                .to_string(),
        );
    }
    if !visual {
        warnings.push(
            "This config uses constructs the visual editor does not model, so it opens in the \
             raw view and is applied unchanged (apart from the marker)."
                .to_string(),
        );
    }
    Ok(ImportReport {
        path: path.display().to_string(),
        config,
        setup,
        raw: !visual,
        warnings,
    })
}

pub fn export(paths: &Paths, setup: &Setup, target: &str) -> Result<ExportReport> {
    let config = render(setup)?;
    let check = check_config(paths, &config);
    if check.available && !check.valid {
        return Err(Error::Config(check.output));
    }
    let target = target.trim();
    let path = if target.is_empty() {
        export_default_path(paths)
    } else {
        paths::expand_tilde(target, &paths.env)
    };
    if path.exists() {
        return Err(Error::Config(format!(
            "refusing to overwrite the existing file {}",
            path.display()
        )));
    }
    config::atomic_write(&path, config.as_bytes())?;
    Ok(ExportReport {
        path: path.display().to_string(),
    })
}

fn restore_config(path: &Path, previous: Option<&str>) {
    match previous {
        Some(text) => {
            let _ = config::atomic_write(path, text.as_bytes());
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Command;

    fn remaps() -> Vec<Remap> {
        vec![
            Remap {
                source: "caps".to_string(),
                target: "ret".to_string(),
            },
            Remap {
                source: "v".to_string(),
                target: "f3".to_string(),
            },
        ]
    }

    fn setup() -> Setup {
        Setup {
            toggle_key: DEFAULT_TOGGLE_KEY.to_string(),
            remaps: remaps(),
            raw: None,
        }
    }

    #[test]
    fn render_is_managed_and_round_trips() {
        let config = render(&setup()).expect("render");
        assert!(config.starts_with(MANAGED_MARKER));
        assert!(config.contains("process-unmapped-keys yes"));
        assert!(config.contains("(defsrc"));
        assert!(config.contains("(deflayer default"));
        assert!(config.contains("(deflayer remap"));
        assert!(config.contains("(layer-switch remap)"));
        assert_eq!(parse_setup(&config), Some(setup()));

        let punctuation = Setup {
            toggle_key: "f8".to_string(),
            remaps: vec![Remap {
                source: ";".to_string(),
                target: "'".to_string(),
            }],
            raw: None,
        };
        let config = render(&punctuation).expect("render punctuation keys");
        assert_eq!(parse_setup(&config), Some(punctuation));
    }

    #[test]
    fn raw_setup_is_preserved_and_marked() {
        let raw = "(defcfg\n  process-unmapped-keys yes\n)\n(defsrc a)\n(deflayer base a)\n";
        let setup = Setup {
            raw: Some(raw.to_string()),
            ..Setup::default()
        };
        let config = render(&setup).expect("render raw");
        assert!(config.starts_with(MANAGED_MARKER));
        assert!(config.contains("(deflayer base a)"));
    }

    #[test]
    fn validation_rejects_empty_duplicate_and_unsafe_keys() {
        let with = |remaps: Vec<Remap>| Setup {
            toggle_key: "f8".to_string(),
            remaps,
            raw: None,
        };
        assert!(validate_setup(&with(Vec::new())).is_err());
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: String::new(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![
                Remap {
                    source: "caps".to_string(),
                    target: "ret".to_string(),
                },
                Remap {
                    source: "CAPS".to_string(),
                    target: "esc".to_string(),
                },
            ]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: "ret ) (".to_string(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "caps".to_string(),
                target: "S-1".to_string(),
            }]))
            .is_ok()
        );
        assert!(
            validate_setup(&with(vec![Remap {
                source: "f8".to_string(),
                target: "ret".to_string(),
            }]))
            .is_err()
        );
        assert!(
            validate_setup(&Setup {
                toggle_key: String::new(),
                remaps: remaps(),
                raw: None,
            })
            .is_err()
        );
    }

    #[test]
    fn managed_commands_are_removed_without_touching_user_entries() {
        let mut profile = Profile {
            on_start: vec![
                Command::Simple(
                    "kanata --cfg \"$CONFIG_ROOT/kanata/default.kbd\" & echo $! > \"$STATE_DIR/hyprmcsr-kanata.pid\""
                        .to_string(),
                ),
                Command::Simple("obs".to_string()),
            ],
            on_destroy: vec![
                Command::Simple(
                    "kill \"$(cat \"$STATE_DIR/hyprmcsr-kanata.pid\")\" >/dev/null 2>&1 || true"
                        .to_string(),
                ),
                Command::Simple("echo keep".to_string()),
            ],
            ..Profile::default()
        };
        remove_managed_commands(&mut profile);
        assert_eq!(profile.on_start.len(), 1);
        assert_eq!(profile.on_start[0].exec(), "obs");
        assert_eq!(profile.on_destroy.len(), 1);
        assert_eq!(profile.on_destroy[0].exec(), "echo keep");
    }

    #[test]
    fn plan_uses_the_shared_config_and_pid() {
        let dir = tempfile::tempdir().unwrap();
        let env = paths::Env {
            config_home: Some(dir.path().join("cfg")),
            home: Some(dir.path().join("home")),
            runtime_dir: Some(dir.path().join("run")),
            cache_home: None,
            data_home: None,
            uid: 1000,
            profile: Some("ranked".to_string()),
        };
        fs::create_dir_all(dir.path().join("run")).unwrap();
        let _ = Paths::discover(Some("ranked"), env).unwrap();
        let plan = plan(None).expect("plan");
        assert!(plan.on_start.contains("$CONFIG_ROOT/kanata/hyprmcsr.kbd"));
        assert!(plan.on_start.contains("$STATE_DIR/hyprmcsr-kanata.pid"));
        assert!(
            plan.on_destroy
                .as_deref()
                .unwrap()
                .contains("$STATE_DIR/hyprmcsr-kanata.pid")
        );
    }

    fn test_engine(dir: &std::path::Path) -> Engine {
        let env = paths::Env {
            config_home: Some(dir.join("cfg")),
            home: Some(dir.join("home")),
            runtime_dir: Some(dir.join("run")),
            cache_home: Some(dir.join("cache")),
            data_home: Some(dir.join("data")),
            uid: 1000,
            profile: Some("default".to_string()),
        };
        fs::create_dir_all(dir.join("run")).unwrap();
        let paths = Paths::discover(Some("default"), env).unwrap();
        Engine::new(
            paths,
            Profile::default(),
            crate::hyprland::Hyprland::process(),
        )
    }

    #[test]
    fn state_reports_hidden_active_disabled_and_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let paths = engine.paths.clone();

        let hidden = state(&paths, engine.profile());
        assert_eq!(hidden, KanataState::default());
        assert!(!hidden.configured);

        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, render(&setup()).unwrap()).unwrap();
        write_settings(
            &paths,
            &GlobalSettings {
                enabled: false,
                executable: None,
            },
        )
        .unwrap();
        let ready = state(&paths, engine.profile());
        assert!(ready.configured);
        assert!(!ready.enabled);
        assert!(!ready.applied);
        assert!(ready.disabled());

        set_enabled(&mut engine, false, true).unwrap();
        let active = state(&paths, engine.profile());
        assert!(active.configured);
        assert!(active.enabled);
        assert!(active.applied);
        assert!(active.active());

        let other_profile = state(&paths, &Profile::default());
        assert!(other_profile.configured);
        assert!(other_profile.enabled);
        assert!(!other_profile.applied);
        assert!(other_profile.not_applied());

        set_enabled(&mut engine, false, false).unwrap();
        let disabled = state(&paths, engine.profile());
        assert!(disabled.configured);
        assert!(!disabled.enabled);
        assert!(!disabled.applied);
        assert!(disabled.disabled());
        assert!(!disabled.not_applied());
        assert!(!disabled.active());
    }

    #[test]
    fn state_hides_unmanaged_configs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "user config\n").unwrap();

        let report = state(&paths, &Profile::default());
        assert!(!report.configured);
        assert!(!report.enabled);
        assert!(!report.applied);
    }

    #[test]
    fn detect_kanata_commands_without_matching_unrelated_words() {
        assert!(mentions_kanata("kanata --cfg x"));
        assert!(mentions_kanata("/usr/bin/kanata --cfg x"));
        assert!(mentions_kanata("env FOO=1 kanata & echo $!"));
        assert!(!mentions_kanata("notkanata --cfg x"));
        assert!(!mentions_kanata("echo kanata"));
    }

    #[test]
    fn apply_refuses_to_overwrite_an_unmanaged_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "user config\n").unwrap();

        let err =
            apply(&mut engine, false, &setup(), None).expect_err("unmanaged config is refused");
        assert!(err.to_string().contains("unmanaged"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "user config\n");
    }

    fn write_fake_kanata(dir: &std::path::Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("kanata");
        fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn status_exposes_config_hash_and_tracks_external_edits() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = render(&setup()).unwrap();
        fs::write(&path, &original).unwrap();

        let loaded = status(&paths, &Profile::default());
        let baseline = loaded.config_hash.clone().expect("config hash");
        assert_eq!(baseline, config_hash(&original));
        assert_eq!(loaded.setup, setup());

        let edited = format!("{original};; lalt -> f\n");
        fs::write(&path, &edited).unwrap();
        let current = status(&paths, &Profile::default());
        assert_eq!(
            current.config_hash.as_deref(),
            Some(config_hash(&edited).as_str())
        );
        assert_ne!(current.config_hash, Some(baseline));
    }

    #[test]
    fn apply_detects_external_change_without_writing_or_creating_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let fake = write_fake_kanata(dir.path());
        write_settings(
            &engine.paths,
            &GlobalSettings {
                enabled: true,
                executable: Some(fake.display().to_string()),
            },
        )
        .unwrap();
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = render(&setup()).unwrap();
        fs::write(&path, &original).unwrap();
        let baseline = status(&engine.paths, &Profile::default())
            .config_hash
            .expect("baseline hash");
        let edited = format!("{original};; lalt -> f\n");
        fs::write(&path, &edited).unwrap();

        let err = apply(&mut engine, false, &setup(), Some(&baseline))
            .expect_err("external change must conflict");
        assert_eq!(err.kind(), "Conflict");
        assert!(err.to_string().contains("changed on disk"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        let backup = path.with_file_name("hyprmcsr.kbd.bak");
        assert!(!backup.exists(), "a conflict must not create a backup");

        fs::write(&backup, "old backup\n").unwrap();
        let err = apply(&mut engine, false, &setup(), Some(&baseline))
            .expect_err("external change still conflicts");
        assert_eq!(err.kind(), "Conflict");
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        assert_eq!(fs::read_to_string(&backup).unwrap(), "old backup\n");
    }

    #[test]
    fn apply_creates_the_backup_only_after_the_hash_check_passes() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let fake = write_fake_kanata(dir.path());
        write_settings(
            &engine.paths,
            &GlobalSettings {
                enabled: true,
                executable: Some(fake.display().to_string()),
            },
        )
        .unwrap();
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let stored = Setup {
            toggle_key: "f9".to_string(),
            remaps: remaps(),
            raw: None,
        };
        let original = render(&stored).unwrap();
        fs::write(&path, &original).unwrap();
        let baseline = status(&engine.paths, &Profile::default())
            .config_hash
            .expect("baseline hash");

        let report = apply(&mut engine, false, &setup(), Some(&baseline))
            .expect("apply with matching baseline");
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, render(&setup()).unwrap());
        assert_eq!(report.config_hash, config_hash(&written));
        let backup = path.with_file_name("hyprmcsr.kbd.bak");
        assert_eq!(
            report.backup_path.as_deref(),
            Some(backup.to_str().unwrap())
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
        assert_eq!(
            engine
                .kanata_loaded()
                .and_then(|loaded| loaded.config_hash.clone()),
            Some(report.config_hash)
        );
    }

    #[test]
    fn apply_treats_an_empty_baseline_hash_as_no_existing_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let fake = write_fake_kanata(dir.path());
        write_settings(
            &engine.paths,
            &GlobalSettings {
                enabled: true,
                executable: Some(fake.display().to_string()),
            },
        )
        .unwrap();
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, render(&setup()).unwrap()).unwrap();

        let err = apply(&mut engine, false, &setup(), Some(""))
            .expect_err("a file created after loading conflicts with no-file baseline");
        assert_eq!(err.kind(), "Conflict");
        assert!(!path.with_file_name("hyprmcsr.kbd.bak").exists());

        fs::remove_file(&path).unwrap();
        let report = apply(&mut engine, false, &setup(), Some(""))
            .expect("empty baseline matches a missing file");
        assert_eq!(
            report.config_hash,
            config_hash(&fs::read_to_string(&path).unwrap())
        );
    }

    #[test]
    fn apply_without_baseline_hash_keeps_legacy_behavior() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let fake = write_fake_kanata(dir.path());
        write_settings(
            &engine.paths,
            &GlobalSettings {
                enabled: true,
                executable: Some(fake.display().to_string()),
            },
        )
        .unwrap();
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, render(&setup()).unwrap()).unwrap();

        apply(&mut engine, false, &setup(), None).expect("legacy apply without baseline");
    }

    #[test]
    fn reload_updates_the_daemon_loaded_snapshot_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let path = config_path(&engine.paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let first = render(&setup()).unwrap();
        fs::write(&path, &first).unwrap();
        let loaded = reload(&mut engine);
        assert_eq!(
            loaded.config_hash.as_deref(),
            Some(config_hash(&first).as_str())
        );
        assert_eq!(
            engine
                .kanata_loaded()
                .and_then(|loaded| loaded.config_hash.clone()),
            Some(config_hash(&first))
        );

        let stored = Setup {
            toggle_key: "f9".to_string(),
            remaps: remaps(),
            raw: None,
        };
        let second = render(&stored).unwrap();
        fs::write(&path, &second).unwrap();
        assert_eq!(
            engine
                .kanata_loaded()
                .and_then(|loaded| loaded.config_hash.clone()),
            Some(config_hash(&first)),
            "snapshot only changes when reloaded"
        );
        let loaded = reload(&mut engine);
        assert_eq!(
            loaded.config_hash.as_deref(),
            Some(config_hash(&second).as_str())
        );
        assert_eq!(loaded.setup, stored);
    }

    #[test]
    fn reading_the_setup_never_rewrites_an_existing_config() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Deliberately different from `render(&setup())` and with a hand edit;
        // any rewrite with the editor setup would change these bytes.
        let stored = Setup {
            toggle_key: "f9".to_string(),
            remaps: remaps(),
            raw: None,
        };
        let existing = format!("{};; hand edit\n", render(&stored).unwrap());
        fs::write(&path, &existing).unwrap();
        let before = fs::read(&path).unwrap();

        // (a) Opening the Input tab asks for status once; it must only read.
        let loaded = status(&paths, &Profile::default());
        assert!(loaded.managed);
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "tab load rewrote the config"
        );

        // (b) Switching profiles reads the same shared file through another
        // profile; it must not rewrite it either.
        let other = Profile {
            on_start: vec![Command::Simple("obs".to_string())],
            ..Profile::default()
        };
        let switched = status(&paths, &other);
        assert_eq!(switched.setup, loaded.setup);
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "profile switch rewrote the config"
        );

        // (c) Seeding the editor and an update/reload only render and read in
        // memory; only an explicit apply may replace the file.
        let seeded = render(&switched.setup).unwrap();
        assert!(seeded.starts_with(MANAGED_MARKER));
        assert_eq!(status(&paths, &Profile::default()).setup, loaded.setup);
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "seeding/update rewrote the config"
        );
    }

    #[test]
    fn reading_the_setup_does_not_seed_a_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let path = config_path(&paths);

        let report = status(&paths, &Profile::default());

        assert!(!report.managed);
        assert!(report.config.is_none());
        assert!(
            !path.exists(),
            "reading the setup must not seed a config onto disk"
        );
    }

    #[test]
    fn disable_removes_only_managed_entries_and_shared_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let paths = engine.paths.clone();
        let plan = plan(None).unwrap();
        let profile = Profile {
            on_start: vec![
                Command::Simple(plan.on_start),
                Command::Simple("obs".to_string()),
            ],
            on_destroy: vec![
                Command::Simple(plan.on_destroy.unwrap()),
                Command::Simple("echo keep".to_string()),
            ],
            ..Profile::default()
        };
        config::save_profile(&paths, &profile).unwrap();
        engine.set_profile(profile);
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, render(&setup()).unwrap()).unwrap();

        let report = disable(&mut engine, false).unwrap();
        assert!(report.removed);
        assert!(report.config_removed);
        assert!(!path.exists());
        let saved = config::load_profile(&paths).unwrap();
        assert_eq!(saved.on_start.len(), 1);
        assert_eq!(saved.on_start[0].exec(), "obs");
        assert_eq!(saved.on_destroy.len(), 1);
        assert_eq!(saved.on_destroy[0].exec(), "echo keep");

        fs::write(&path, "user config\n").unwrap();
        let report = disable(&mut engine, false).unwrap();
        assert!(!report.removed);
        assert!(!report.config_removed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "user config\n");
    }

    #[test]
    fn enabling_adds_the_managed_pair_without_rewriting_the_shared_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let paths = engine.paths.clone();
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let stored = format!("{};; hand edit\n", render(&setup()).unwrap());
        fs::write(&path, &stored).unwrap();
        let profile = Profile {
            on_start: vec![Command::Simple("obs".to_string())],
            on_destroy: vec![Command::Simple("echo keep".to_string())],
            ..Profile::default()
        };
        engine.set_profile(profile);

        let report = set_enabled(&mut engine, false, true).unwrap();

        assert!(report.enabled);
        let saved = config::load_profile(&paths).unwrap();
        assert!(saved.on_start.iter().any(|c| c.exec() == "obs"));
        assert!(saved.on_start.iter().any(|c| is_managed_start(c.exec())));
        assert!(saved.on_destroy.iter().any(|c| c.exec() == "echo keep"));
        assert!(
            saved
                .on_destroy
                .iter()
                .any(|c| is_managed_destroy(c.exec()))
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), stored);
        assert!(read_settings(&paths).unwrap().enabled);
    }

    #[test]
    fn enabling_requires_an_existing_managed_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = test_engine(dir.path());
        let err = set_enabled(&mut engine, false, true).expect_err("no config yet");
        assert!(err.to_string().contains("no managed Kanata config"));
        assert!(
            !read_settings(&engine.paths)
                .map(|settings| settings.enabled)
                .unwrap_or(false)
        );
    }

    #[test]
    fn migration_reads_the_legacy_config_without_deleting_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let legacy = legacy_config_path(&paths);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, render(&setup()).unwrap()).unwrap();

        let report = status(&paths, &Profile::default());
        assert_eq!(report.setup, setup());
        assert_eq!(
            report.legacy_config.as_deref(),
            Some(legacy.to_str().unwrap())
        );
        assert!(legacy.exists());

        let imported = import(&paths, legacy.to_str().unwrap()).unwrap();
        assert!(!imported.raw);
        assert_eq!(imported.setup, Some(setup()));
    }

    #[test]
    fn import_falls_back_to_raw_for_unknown_constructs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let file = dir.path().join("custom.kbd");
        fs::write(
            &file,
            "(defcfg\n process-unmapped-keys yes\n)\n(defsrc a)\n(deflayer base a)\n(defalias extra (macro a))\n",
        )
        .unwrap();
        let imported = import(&paths, file.to_str().unwrap()).unwrap();
        assert!(imported.raw);
        assert!(imported.setup.is_none());
        assert!(imported.config.contains("(defalias extra"));
    }

    #[test]
    fn export_with_empty_target_uses_config_directory_default() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let report = export(&paths, &setup(), "").expect("default export path");
        let path = config_path(&paths).with_file_name("hyprmcsr-export.kbd");
        assert_eq!(report.path, path.display().to_string());
        assert!(path.starts_with(paths.config_root.join("kanata")));
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with(MANAGED_MARKER)
        );
        assert!(export(&paths, &setup(), "").is_err());
    }

    #[test]
    fn status_exposes_config_directory_export_default_and_raw_setup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_engine(dir.path()).paths;
        let path = config_path(&paths);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let raw = format!(
            "{MANAGED_MARKER}\n(defcfg\n  process-unmapped-keys yes\n)\n(defsrc a)\n(deflayer base a)\n(defalias extra (macro a))\n"
        );
        fs::write(&path, &raw).unwrap();

        let report = status(&paths, &Profile::default());
        assert_eq!(
            report.default_export_path,
            export_default_path(&paths).display().to_string()
        );
        assert!(
            Path::new(&report.default_export_path).starts_with(paths.config_root.join("kanata"))
        );
        assert_eq!(report.setup.raw.as_deref(), Some(raw.as_str()));
    }

    #[test]
    fn validation_accepts_known_kanata_keys_and_output_chords() {
        for token in KNOWN_KEY_NAMES {
            assert!(validate_key(token).is_ok(), "{token} should be accepted");
            assert!(
                validate_trigger_key(token).is_ok(),
                "{token} should be accepted as a trigger"
            );
        }
        for token in [
            "a", "z", "1", "0", "ret", "lctl", "lsft", "rmet", "menu", "f1", "f24", "F13", "kp+",
            "kp,", "Enter", "grv", "<", "+", "{", "}", "mwu", "S-1", "C-S-1", "RA-a", "AG-a",
            "RS-a", "M-a",
        ] {
            assert!(validate_key(token).is_ok(), "{token} should be accepted");
        }
        for chord in ["S-1", "C-S-1", "RA-a", "AG-a", "RS-a", "M-a", "S-;"] {
            assert!(
                validate_trigger_key(chord).is_err(),
                "{chord} must not be accepted as a trigger"
            );
        }
    }

    #[test]
    fn validation_rejects_unknown_kanata_key_names() {
        for token in [
            "bogus",
            "key_z_oben",
            "target_7",
            "ß",
            "ü",
            "C-C-a",
            "S-bogus",
            "S-",
            "CAPS",
            "RET",
            "ret ) (",
            "a b",
            "(macro a)",
            "",
        ] {
            assert!(validate_key(token).is_err(), "{token} should be rejected");
        }
    }

    #[test]
    fn validation_rejects_unknown_setup_keys_and_chord_triggers() {
        let with = |toggle: &str, source: &str, target: &str| Setup {
            toggle_key: toggle.to_string(),
            remaps: vec![Remap {
                source: source.to_string(),
                target: target.to_string(),
            }],
            raw: None,
        };
        assert!(validate_setup(&with("f8", "bogus", "ret")).is_err());
        assert!(validate_setup(&with("f8", "caps", "bogus")).is_err());
        assert!(validate_setup(&with("bogus", "caps", "ret")).is_err());
        assert!(validate_setup(&with("f8", "S-1", "ret")).is_err());
        assert!(validate_setup(&with("S-1", "caps", "ret")).is_err());
        assert!(validate_setup(&with("f8", "key_z_oben", "ret")).is_err());
        assert!(validate_setup(&with("f8", "lctl", "S-1")).is_ok());
        assert!(validate_setup(&with("f8", "caps", "ret")).is_ok());
    }

    #[test]
    fn validation_key_tokens_are_shared_with_the_gui() {
        assert!(validate_key("S-1").is_ok());
        assert!(validate_key("ret").is_ok());
        assert!(validate_key("<").is_ok());
        for token in KEY_CATALOG {
            assert!(validate_key(token).is_ok(), "{token} should be accepted");
        }
        for token in ["ß", "ü", "ö", "ä", "´", "^", "key_z_oben", "target_7"] {
            assert!(validate_key(token).is_err(), "{token} should be rejected");
        }
        assert!(validate_key("ret ) (").is_err());
        assert!(validate_key("a b").is_err());
        assert!(validate_key("(macro a)").is_err());
        assert!(validate_key("").is_err());
    }

    #[test]
    fn permissions_only_require_input_group_device_and_access() {
        let ready = permission_report(true, true, true);
        assert!(ready.ready);
        assert!(
            ready
                .setup_commands
                .iter()
                .all(|command| !command.contains("groupadd")
                    && !command.contains("GROUP=\"uinput\""))
        );

        let no_group = permission_report(false, true, true);
        assert!(!no_group.ready);
        assert!(
            no_group
                .guidance
                .iter()
                .any(|line| line.contains("not in the input group"))
        );

        let no_device = permission_report(true, false, false);
        assert!(!no_device.ready);
        assert!(
            no_device
                .guidance
                .iter()
                .any(|line| line.contains("/dev/uinput device is missing"))
        );

        let no_access = permission_report(true, true, false);
        assert!(!no_access.ready);
        assert!(
            no_access
                .guidance
                .iter()
                .any(|line| line.contains("cannot read and write /dev/uinput"))
        );
    }
}
