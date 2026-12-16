use std::process::Command;
use std::sync::Mutex;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcMode {
    Legacy,
    Lua,
}

pub trait HyprctlRunner: Send + Sync {
    fn run(&self, args: &[String]) -> Result<String>;
}

#[derive(Debug, Clone)]
pub struct ProcessRunner {
    pub binary: String,
    pub env: Vec<(String, String)>,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            binary: "hyprctl".to_string(),
            env: Vec::new(),
        }
    }
}

impl ProcessRunner {
    pub fn new(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
            env: Vec::new(),
        }
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

impl HyprctlRunner for ProcessRunner {
    fn run(&self, args: &[String]) -> Result<String> {
        let output = Command::new(&self.binary)
            .args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .output()
            .map_err(|err| Error::Hyprctl(format!("cannot execute {}: {err}", self.binary)))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(Error::Hyprctl(format!(
                "{} {} failed ({}): {}{}",
                self.binary,
                args.join(" "),
                output.status,
                stderr.trim(),
                stdout.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Client {
    pub address: String,
    pub pid: Option<i64>,
    pub class: Option<String>,
    pub title: Option<String>,
    pub monitor: Option<String>,
    pub floating: bool,
    /// 0 = normal, 1 = maximized, 2 = fullscreen, 3 = both.
    pub fullscreen: i64,
    /// Top-left corner in the global layout (logical pixels).
    pub at: Option<(f64, f64)>,
    /// Size in logical pixels.
    pub size: Option<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub refresh_rate: f64,
    pub disabled: bool,
    pub focused: bool,
    pub available_modes: Vec<String>,
}

impl Monitor {
    pub fn center(&self) -> (f64, f64) {
        let scale = if self.scale == 0.0 { 1.0 } else { self.scale };
        (
            self.x + self.width / scale / 2.0,
            self.y + self.height / scale / 2.0,
        )
    }

    pub fn logical_size(&self) -> (f64, f64) {
        let scale = if self.scale == 0.0 { 1.0 } else { self.scale };
        (self.width / scale, self.height / scale)
    }
}

#[derive(Deserialize)]
struct RawClient {
    address: String,
    #[serde(default)]
    pid: Option<i64>,
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    monitor: Option<Value>,
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    fullscreen: i64,
    #[serde(default)]
    at: Option<[f64; 2]>,
    #[serde(default)]
    size: Option<[f64; 2]>,
}

#[derive(Deserialize)]
struct RawMonitor {
    id: Value,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    width: f64,
    #[serde(default)]
    height: f64,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default, rename = "refreshRate")]
    refresh_rate: f64,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    focused: bool,
    #[serde(default, rename = "availableModes")]
    available_modes: Vec<String>,
}

fn one() -> f64 {
    1.0
}

pub struct Hyprland {
    /// Last successfully detected IPC mode. `None` until a `systeminfo` call
    /// succeeded, so a not-yet-ready IPC never pins the wrong protocol.
    mode: Mutex<Option<IpcMode>>,
    runner: Box<dyn HyprctlRunner>,
}

impl Hyprland {
    pub fn with_runner(mode: IpcMode, runner: Box<dyn HyprctlRunner>) -> Self {
        Self {
            mode: Mutex::new(Some(mode)),
            runner,
        }
    }

    pub fn process() -> Self {
        Self::detecting(Box::new(ProcessRunner::default()))
    }

    /// Detects the IPC mode via `systeminfo`. If that fails, detection is
    /// retried on the next mode-dependent call instead of assuming legacy.
    pub fn detecting(runner: Box<dyn HyprctlRunner>) -> Self {
        let mode = Self::try_detect(runner.as_ref());
        Self {
            mode: Mutex::new(mode),
            runner,
        }
    }

    pub fn detect_with(runner: &dyn HyprctlRunner) -> IpcMode {
        Self::try_detect(runner).unwrap_or(IpcMode::Legacy)
    }

    fn try_detect(runner: &dyn HyprctlRunner) -> Option<IpcMode> {
        runner
            .run(&["systeminfo".to_string()])
            .ok()
            .map(|text| ipc_mode_from_systeminfo(&text))
    }

    fn cached_mode(&self) -> std::sync::MutexGuard<'_, Option<IpcMode>> {
        self.mode.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Current IPC mode. Re-detects while no detection has succeeded yet;
    /// falls back to legacy (without caching it) if IPC is still unavailable.
    pub fn mode(&self) -> IpcMode {
        let mut cached = self.cached_mode();
        if cached.is_none() {
            *cached = Self::try_detect(self.runner.as_ref());
        }
        cached.unwrap_or(IpcMode::Legacy)
    }

    pub fn set_mode(&mut self, mode: IpcMode) {
        *self.cached_mode() = Some(mode);
    }

    /// Re-detects the IPC mode. Keeps the previous mode if detection fails.
    pub fn refresh_mode(&self) -> IpcMode {
        let detected = Self::try_detect(self.runner.as_ref());
        let mut cached = self.cached_mode();
        if detected.is_some() {
            *cached = detected;
        }
        cached.unwrap_or(IpcMode::Legacy)
    }

    pub fn bind(&self, key: &str, command: &str, flags: &str) -> Result<()> {
        self.run_mode_call(|ipc| bind_call(ipc, key, command, flags))
    }

    pub fn unbind(&self, key: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(unbind_call(ipc, key)))
    }

    pub fn set_sensitivity(&self, value: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(sensitivity_call(ipc, value)))
    }

    pub fn focus_window(&self, address: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(focus_call(ipc, address)))
    }

    pub fn resize_window(&self, address: &str, width: u32, height: u32) -> Result<()> {
        self.run_mode_call(|ipc| Ok(resize_call(ipc, address, width, height)))
    }

    /// Resizes and repositions the window. On Lua IPC both apply in one frame
    /// (single eval); legacy IPC issues the two dispatches separately.
    pub fn resize_and_place(
        &self,
        address: &str,
        width: u32,
        height: u32,
        placement: WindowPlacement,
    ) -> Result<()> {
        self.run_mode_calls(|ipc| {
            Ok(resize_and_place_call(
                ipc, address, width, height, placement,
            ))
        })
    }

    pub fn center_window(&self, address: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(center_call(ipc, address)))
    }

    pub fn set_floating(&self, address: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(floating_call(ipc, address)))
    }

    pub fn set_tiled(&self, address: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(tiled_call(ipc, address)))
    }

    pub fn set_window_prop(&self, address: &str, prop: &str, value: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(setprop_call(ipc, address, prop, value)))
    }

    /// Adds a `no_focus` window rule for a class at runtime. Like the binds, it
    /// lives in the running compositor only (a reload removes it).
    pub fn add_no_focus_rule(&self, name: &str, class: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(no_focus_rule_call(ipc, name, class)))
    }

    /// Enables or disables a named `float` window rule for a class at runtime.
    /// Hyprland 0.57+ applies it before the next window maps, so GUI windows do
    /// not flash into the tiling layout first. Older IPC has no safe runtime
    /// removal, so it keeps the existing post-map `set_floating` fallback.
    pub fn set_float_rule(&self, name: &str, class: &str, enabled: bool) -> Result<()> {
        self.run_mode_call(|ipc| Ok(float_rule_call(ipc, name, class, enabled)))
    }

    pub fn set_no_frame_rule(
        &self,
        name: &str,
        class: &str,
        title: &str,
        enabled: bool,
    ) -> Result<()> {
        self.run_mode_call(|ipc| Ok(no_frame_rule_call(ipc, name, class, title, enabled)))
    }

    /// Leaves fullscreen/maximized state (both internal and client).
    pub fn unset_fullscreen(&self, address: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(unset_fullscreen_call(ipc, address)))
    }

    /// Moves a window to the top (`top = false`: bottom) of the stack.
    pub fn alter_zorder(&self, address: &str, bottom: bool) -> Result<()> {
        self.run_mode_call(|ipc| Ok(alter_zorder_call(ipc, address, bottom)))
    }

    pub fn move_cursor(&self, x: f64, y: f64) -> Result<()> {
        self.run_mode_call(|ipc| Ok(move_cursor_call(ipc, x, y)))
    }

    /// Applies a monitor layout entry (`output`, mode, position, scale).
    pub fn apply_monitor(
        &self,
        output: &str,
        mode: &str,
        position: &str,
        scale: f64,
    ) -> Result<()> {
        self.run_mode_call(|ipc| Ok(monitor_call(ipc, output, mode, position, scale)))
    }

    /// Creates a headless output and returns the name Hyprland assigned. The
    /// compositor adds it asynchronously, so this waits for it to appear.
    pub fn create_headless_output(&self) -> Result<String> {
        let before: Vec<String> = self.monitors()?.into_iter().map(|m| m.name).collect();
        self.runner
            .run(&["output".into(), "create".into(), "headless".into()])?;
        for _ in 0..30 {
            if let Some(monitor) = self
                .monitors()?
                .into_iter()
                .find(|monitor| !before.contains(&monitor.name))
            {
                return Ok(monitor.name);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err(Error::Hyprctl(
            "headless output did not appear after 'output create headless'".to_string(),
        ))
    }

    pub fn remove_output(&self, name: &str) -> Result<()> {
        self.runner
            .run(&["output".into(), "remove".into(), name.into()])?;
        Ok(())
    }

    /// Moves a window to a monitor's active workspace. Coordinates alone keep
    /// the window on its old workspace, so removing the old output would
    /// re-home it somewhere unexpected.
    pub fn move_window_to_monitor(&self, address: &str, monitor: &str) -> Result<()> {
        self.run_mode_call(|ipc| Ok(move_window_to_monitor_call(ipc, address, monitor)))
    }

    pub fn get_sensitivity(&self) -> Result<Option<String>> {
        let raw =
            self.runner
                .run(&["getoption".into(), "input:sensitivity".into(), "-j".into()])?;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|err| Error::Hyprctl(format!("cannot parse sensitivity: {err}")))?;
        let float = value.get("float").and_then(Value::as_f64);
        let int = value.get("int").and_then(Value::as_i64);
        Ok(float
            .map(|v| v.to_string())
            .or_else(|| int.map(|v| v.to_string())))
    }

    pub fn clients(&self) -> Result<Vec<Client>> {
        let raw = self.runner.run(&["clients".into(), "-j".into()])?;
        parse_clients(&raw)
    }

    pub fn monitors(&self) -> Result<Vec<Monitor>> {
        let raw = self.runner.run(&["monitors".into(), "-j".into()])?;
        parse_monitors(&raw)
    }

    pub fn window(&self, address: &str) -> Result<Option<Client>> {
        Ok(self
            .clients()?
            .into_iter()
            .find(|client| client.address == address))
    }

    pub fn window_exists(&self, address: &str) -> Result<bool> {
        Ok(self.window(address)?.is_some())
    }

    pub fn monitor_by_id_or_name(&self, id_or_name: &str) -> Result<Option<Monitor>> {
        Ok(monitor_in(&self.monitors()?, id_or_name).cloned())
    }

    pub fn monitor_for_window(&self, address: &str) -> Result<Option<Monitor>> {
        let Some(client) = self.window(address)? else {
            return Ok(None);
        };
        let Some(monitor_id) = client.monitor else {
            return Ok(None);
        };
        self.monitor_by_id_or_name(&monitor_id)
    }

    pub fn cursor_center(&self, monitor_id_or_name: &str) -> Result<Option<(f64, f64)>> {
        Ok(self
            .monitor_by_id_or_name(monitor_id_or_name)?
            .map(|monitor| monitor.center()))
    }

    /// Runs a mode-dependent call. If it fails, the IPC mode is re-detected
    /// (compositor restart, provider switch) and the call is retried once
    /// when the mode changed.
    fn run_mode_call(&self, build: impl Fn(IpcMode) -> Result<Vec<String>>) -> Result<()> {
        self.run_mode_calls(|ipc| Ok(vec![build(ipc)?]))
    }

    /// Like `run_mode_call`, but the builder may return several hyprctl runs
    /// that form one unit: the re-detect retry covers the whole unit.
    fn run_mode_calls(&self, build: impl Fn(IpcMode) -> Result<Vec<Vec<String>>>) -> Result<()> {
        let mode = self.mode();
        let err = match self.run_all(build(mode)?) {
            Ok(_) => return Ok(()),
            Err(err) => err,
        };
        let refreshed = self.refresh_mode();
        if refreshed == mode {
            return Err(err);
        }
        self.run_all(build(refreshed)?)
    }

    fn run_all(&self, calls: Vec<Vec<String>>) -> Result<()> {
        for call in calls {
            self.runner.run(&call)?;
        }
        Ok(())
    }
}

pub fn ipc_mode_from_systeminfo(text: &str) -> IpcMode {
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() == "configProvider" && value.trim() == "lua" {
            return IpcMode::Lua;
        }
    }
    IpcMode::Legacy
}

pub fn lua_key(spec: &str) -> String {
    let Some((mods, key)) = spec.split_once(',') else {
        return spec.trim().to_string();
    };
    let mods = mods.trim();
    let key = key.trim();
    if mods.is_empty() {
        return key.to_string();
    }
    let mods = mods.split_whitespace().collect::<Vec<_>>().join(" + ");
    format!("{mods} + {key}")
}

pub fn lua_string(value: &str) -> String {
    format!("[==[{value}]==]")
}

pub fn bind_call(mode: IpcMode, key: &str, command: &str, flags: &str) -> Result<Vec<String>> {
    match mode {
        IpcMode::Legacy => Ok(vec![
            "-q".into(),
            "keyword".into(),
            format!("bind{flags}"),
            format!("{key},exec,{command}"),
        ]),
        IpcMode::Lua => {
            let lua_flags = match flags {
                "" => "",
                "n" => ", { non_consuming = true }",
                "ni" => ", { non_consuming = true, ignore_mods = true }",
                other => {
                    return Err(Error::Hyprctl(format!(
                        "unsupported bind flags {other:?} for Hyprland Lua IPC"
                    )));
                }
            };
            Ok(vec![
                "-q".into(),
                "eval".into(),
                format!(
                    "hl.bind({}, hl.dsp.exec_cmd({}){})",
                    lua_string(&lua_key(key)),
                    lua_string(command),
                    lua_flags
                ),
            ])
        }
    }
}

pub fn unbind_call(mode: IpcMode, key: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec!["-q".into(), "keyword".into(), "unbind".into(), key.into()],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!("hl.unbind({})", lua_string(&lua_key(key))),
        ],
    }
}

pub fn sensitivity_call(mode: IpcMode, value: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "--".into(),
            "keyword".into(),
            "input:sensitivity".into(),
            value.into(),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!("hl.config({{ input = {{ sensitivity = {value} }} }})"),
        ],
    }
}

pub fn focus_call(mode: IpcMode, address: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "focuswindow".into(),
            format!("address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!("hl.dispatch(hl.dsp.focus({{ window = \"address:{address}\" }}))"),
        ],
    }
}

pub fn resize_call(mode: IpcMode, address: &str, width: u32, height: u32) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "resizewindowpixel".into(),
            format!("exact {width} {height},address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.resize({{ x = {width}, y = {height}, window = \"address:{address}\" }}))"
            ),
        ],
    }
}

pub fn center_call(mode: IpcMode, address: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec!["-q".into(), "dispatch".into(), "centerwindow".into()],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!("hl.dispatch(hl.dsp.window.center({{ window = \"address:{address}\" }}))"),
        ],
    }
}

/// Where a resized window should land. Fullscreen modes anchor at the
/// monitor's top-left corner so layer surfaces like a top bar simply
/// overlay the window; anything else centers like `centerwindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowPlacement {
    Corner { x: i32, y: i32 },
    Centered,
}

pub fn move_window_to_monitor_call(mode: IpcMode, address: &str, monitor: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "movewindow".into(),
            format!("mon:{monitor},address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.move({{ monitor = {}, window = \"address:{address}\" }}))",
                lua_string(monitor)
            ),
        ],
    }
}

pub fn move_window_call(mode: IpcMode, address: &str, x: i32, y: i32) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "movewindowpixel".into(),
            format!("exact {x} {y},address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.move({{ x = {x}, y = {y}, window = \"address:{address}\" }}))"
            ),
        ],
    }
}

/// The hyprctl invocations for a resize + reposition. On Lua IPC both run as
/// a single eval so they apply in the same frame (two dispatches show a
/// visible intermediate position); legacy IPC keeps the two dispatches.
pub fn resize_and_place_call(
    mode: IpcMode,
    address: &str,
    width: u32,
    height: u32,
    placement: WindowPlacement,
) -> Vec<Vec<String>> {
    match placement {
        WindowPlacement::Corner { x, y } => match mode {
            IpcMode::Legacy => vec![
                resize_call(mode, address, width, height),
                move_window_call(mode, address, x, y),
            ],
            IpcMode::Lua => vec![vec![
                "-q".into(),
                "eval".into(),
                format!(
                    "(function() {} {} end)()",
                    lua_body_resize(address, width, height),
                    format!(
                        "hl.dispatch(hl.dsp.window.move({{ x = {x}, y = {y}, window = \"address:{address}\" }}))"
                    )
                ),
            ]],
        },
        WindowPlacement::Centered => match mode {
            IpcMode::Legacy => vec![
                resize_call(mode, address, width, height),
                center_call(mode, address),
            ],
            IpcMode::Lua => vec![vec![
                "-q".into(),
                "eval".into(),
                format!(
                    "(function() {} {} end)()",
                    lua_body_resize(address, width, height),
                    format!(
                        "hl.dispatch(hl.dsp.window.center({{ window = \"address:{address}\" }}))"
                    )
                ),
            ]],
        },
    }
}

fn lua_body_resize(address: &str, width: u32, height: u32) -> String {
    format!(
        "hl.dispatch(hl.dsp.window.resize({{ x = {width}, y = {height}, window = \"address:{address}\" }}))"
    )
}

pub fn floating_call(mode: IpcMode, address: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "setfloating".into(),
            format!("address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.float({{ action = \"on\", window = \"address:{address}\" }}))"
            ),
        ],
    }
}

pub fn tiled_call(mode: IpcMode, address: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "settiled".into(),
            format!("address:{address}"),
        ],
        // `float` accepts toggle/enable(on)/disable(off); "unset" is invalid
        // and would fall back to a toggle on current Hyprland Lua builds.
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.float({{ action = \"off\", window = \"address:{address}\" }}))"
            ),
        ],
    }
}

pub fn setprop_call(mode: IpcMode, address: &str, prop: &str, value: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "setprop".into(),
            format!("address:{address}"),
            prop.into(),
            value.into(),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.set_prop({{ prop = \"{prop}\", value = \"{value}\", window = \"address:{address}\" }}))"
            ),
        ],
    }
}

/// Adds a `no_focus` rule for a window class. Legacy IPC uses `keyword`, the
/// Lua IPC the `hl.window_rule` table. Runtime only: a reload drops it.
pub fn no_focus_rule_call(mode: IpcMode, name: &str, class: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "keyword".into(),
            "windowrule".into(),
            format!("no_focus,class:^({class})$"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.window_rule({{ name = {}, match = {{ class = {} }}, no_focus = true }})",
                lua_string(name),
                lua_string(&format!("^{class}$"))
            ),
        ],
    }
}

/// Enables or disables a named rule that removes Hyprland decorations
/// (border, shadow and rounding) for one window. The compact running window
/// draws its own rounded frame, so the compositor border would otherwise add a
/// second, square outline on setups with `decoration:rounding = 0`. Runtime
/// only: a reload drops it.
pub fn no_frame_rule_call(
    mode: IpcMode,
    name: &str,
    class: &str,
    title: &str,
    enabled: bool,
) -> Vec<String> {
    match mode {
        IpcMode::Legacy => Vec::new(),
        IpcMode::Lua => {
            let body = if enabled {
                format!(
                    "hl.window_rule({{ name = {}, match = {{ class = {}, title = {} }}, decorate = false, enabled = true }})",
                    lua_string(name),
                    lua_string(&format!("^{class}$")),
                    lua_string(&format!("^{title}$"))
                )
            } else {
                format!(
                    "hl.window_rule({{ name = {}, enabled = false }})",
                    lua_string(name)
                )
            };
            vec!["-q".into(), "eval".into(), body]
        }
    }
}

/// Enables or disables a named `float` rule for a window class. On the Lua IPC
/// the named rule can be toggled again without touching the user's config. The
/// legacy IPC has no reliable runtime removal, so it returns no call and leaves
/// the post-map fallback in charge.
pub fn float_rule_call(mode: IpcMode, name: &str, class: &str, enabled: bool) -> Vec<String> {
    match mode {
        IpcMode::Legacy => Vec::new(),
        IpcMode::Lua => {
            let body = if enabled {
                format!(
                    "hl.window_rule({{ name = {}, match = {{ class = {} }}, float = true, enabled = true }})",
                    lua_string(name),
                    lua_string(&format!("^{class}$"))
                )
            } else {
                format!(
                    "hl.window_rule({{ name = {}, enabled = false }})",
                    lua_string(name)
                )
            };
            vec!["-q".into(), "eval".into(), body]
        }
    }
}

/// Leaves fullscreen/maximized state. Legacy uses the explicit
/// `fullscreenstate 0 0`; Lua sets the fullscreen state to `0/0` explicitly so
/// maximized (1) and fullscreen+maximized (3) are cleared as well, not toggled.
pub fn unset_fullscreen_call(mode: IpcMode, address: &str) -> Vec<String> {
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "fullscreenstate".into(),
            format!("0 0,address:{address}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.fullscreen_state({{ internal = 0, client = 0, action = [==[set]==], window = {} }}))",
                lua_string(&format!("address:{address}"))
            ),
        ],
    }
}

pub fn alter_zorder_call(mode: IpcMode, address: &str, bottom: bool) -> Vec<String> {
    let mode_name = if bottom { "bottom" } else { "top" };
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "dispatch".into(),
            "alterzorder".into(),
            format!("{},address:{address}", if bottom { "b" } else { "t" }),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.dispatch(hl.dsp.window.alter_zorder({{ mode = {}, window = {} }}))",
                lua_string(mode_name),
                lua_string(&format!("address:{address}"))
            ),
        ],
    }
}

pub fn move_cursor_call(mode: IpcMode, x: f64, y: f64) -> Vec<String> {
    let x = format_number(x);
    let y = format_number(y);
    match mode {
        IpcMode::Legacy => vec!["-q".into(), "dispatch".into(), "movecursor".into(), x, y],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!("hl.dispatch(hl.dsp.cursor.move({{ x = {x}, y = {y} }}))"),
        ],
    }
}

fn normalize_modes(modes: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for mode in modes {
        let mode = normalize_mode(&mode);
        if !mode.is_empty() && !normalized.contains(&mode) {
            normalized.push(mode);
        }
    }
    normalized
}

fn normalize_mode(mode: &str) -> String {
    let mode = mode.trim().trim_end_matches("Hz").trim();
    let Some((size, rate)) = mode.split_once('@') else {
        return mode.to_string();
    };
    match rate.trim().parse::<f64>() {
        Ok(rate) => format!("{size}@{}", format_number(rate)),
        Err(_) => mode.to_string(),
    }
}

pub fn monitor_call(
    mode: IpcMode,
    output: &str,
    monitor_mode: &str,
    position: &str,
    scale: f64,
) -> Vec<String> {
    let scale = format_number(scale);
    match mode {
        IpcMode::Legacy => vec![
            "-q".into(),
            "keyword".into(),
            "monitor".into(),
            format!("{output},{monitor_mode},{position},{scale}"),
        ],
        IpcMode::Lua => vec![
            "-q".into(),
            "eval".into(),
            format!(
                "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {scale} }})",
                lua_string(output),
                lua_string(monitor_mode),
                lua_string(position)
            ),
        ],
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

/// Finds a monitor by its numeric id or its output name in an already-fetched
/// list. Callers that need several lookups fetch `monitors -j` once.
pub fn monitor_in<'a>(monitors: &'a [Monitor], id_or_name: &str) -> Option<&'a Monitor> {
    monitors
        .iter()
        .find(|monitor| monitor.id == id_or_name || monitor.name == id_or_name)
}

pub fn parse_clients(raw: &str) -> Result<Vec<Client>> {
    let raw: Vec<RawClient> = serde_json::from_str(raw)
        .map_err(|err| Error::Hyprctl(format!("cannot parse hyprctl clients JSON: {err}")))?;
    Ok(raw
        .into_iter()
        .map(|client| Client {
            address: client.address,
            pid: client.pid,
            class: client.class,
            title: client.title,
            monitor: client.monitor.map(|value| match value {
                Value::String(s) => s,
                other => other.to_string(),
            }),
            floating: client.floating,
            fullscreen: client.fullscreen,
            at: client.at.map(|[x, y]| (x, y)),
            size: client.size.map(|[w, h]| (w, h)),
        })
        .collect())
}

pub fn parse_monitors(raw: &str) -> Result<Vec<Monitor>> {
    let raw: Vec<RawMonitor> = serde_json::from_str(raw)
        .map_err(|err| Error::Hyprctl(format!("cannot parse hyprctl monitors JSON: {err}")))?;
    Ok(raw
        .into_iter()
        .map(|monitor| Monitor {
            id: match monitor.id {
                Value::String(s) => s,
                other => other.to_string(),
            },
            name: monitor.name.unwrap_or_default(),
            description: monitor.description.unwrap_or_default(),
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            scale: monitor.scale,
            refresh_rate: monitor.refresh_rate,
            disabled: monitor.disabled,
            focused: monitor.focused,
            available_modes: normalize_modes(monitor.available_modes),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Fake hyprctl: `systeminfo` fails while `ipc_down` is set and otherwise
    /// reports `provider`; legacy `keyword` calls fail on the lua provider.
    #[derive(Clone, Default)]
    struct ScriptedHypr {
        state: Arc<Mutex<ScriptedState>>,
    }

    #[derive(Default)]
    struct ScriptedState {
        ipc_down: bool,
        provider: &'static str,
        calls: Vec<String>,
    }

    impl ScriptedHypr {
        fn new(ipc_down: bool, provider: &'static str) -> Self {
            let fake = Self::default();
            fake.set(ipc_down, provider);
            fake
        }

        fn set(&self, ipc_down: bool, provider: &'static str) {
            let mut state = self.state.lock().unwrap();
            state.ipc_down = ipc_down;
            state.provider = provider;
        }

        fn calls(&self) -> Vec<String> {
            self.state.lock().unwrap().calls.clone()
        }
    }

    impl HyprctlRunner for ScriptedHypr {
        fn run(&self, args: &[String]) -> Result<String> {
            let mut state = self.state.lock().unwrap();
            state.calls.push(args.join(" "));
            if state.ipc_down {
                return Err(Error::Hyprctl("ipc not ready".into()));
            }
            match args.iter().find(|a| *a != "-q").map(String::as_str) {
                Some("systeminfo") => Ok(format!("configProvider: {}\n", state.provider)),
                Some("keyword") if state.provider == "lua" => {
                    Err(Error::Hyprctl("keyword unsupported".into()))
                }
                _ => Ok(String::new()),
            }
        }
    }

    #[test]
    fn failed_startup_detection_is_not_pinned() {
        let fake = ScriptedHypr::new(true, "lua");
        let hypr = Hyprland::detecting(Box::new(fake.clone()));
        assert_eq!(hypr.mode(), IpcMode::Legacy);

        fake.set(false, "lua");
        assert_eq!(hypr.mode(), IpcMode::Lua);
        hypr.bind(",HOME", "hyprmcsr toggle-binds", "").unwrap();
        assert!(fake.calls().iter().any(|c| c.contains("hl.bind(")));
        assert!(!fake.calls().iter().any(|c| c.contains("keyword bind")));
    }

    #[test]
    fn provider_switch_is_redetected_on_failed_call() {
        let fake = ScriptedHypr::new(false, "hyprlang");
        let hypr = Hyprland::detecting(Box::new(fake.clone()));
        assert_eq!(hypr.mode(), IpcMode::Legacy);

        fake.set(false, "lua");
        hypr.unbind(",HOME").unwrap();
        assert_eq!(hypr.mode(), IpcMode::Lua);
        assert!(fake.calls().iter().any(|c| c.contains("hl.unbind(")));
    }

    #[test]
    fn refresh_keeps_mode_when_ipc_is_down() {
        let fake = ScriptedHypr::new(false, "lua");
        let hypr = Hyprland::detecting(Box::new(fake.clone()));
        fake.set(true, "lua");
        assert_eq!(hypr.refresh_mode(), IpcMode::Lua);
        assert!(hypr.unbind(",HOME").is_err());
        assert_eq!(hypr.mode(), IpcMode::Lua);
    }

    #[test]
    fn detects_lua_provider() {
        let text = "Hyprland 0.57.0\nconfigProvider: lua\nother: x\n";
        assert_eq!(ipc_mode_from_systeminfo(text), IpcMode::Lua);
        assert_eq!(
            ipc_mode_from_systeminfo("configProvider: hyprlang"),
            IpcMode::Legacy
        );
        assert_eq!(ipc_mode_from_systeminfo("garbage"), IpcMode::Legacy);
    }

    #[test]
    fn lua_key_conversion() {
        assert_eq!(lua_key(",HOME"), "HOME");
        assert_eq!(lua_key("HOME"), "HOME");
        assert_eq!(lua_key("SUPER SHIFT, Q"), "SUPER + SHIFT + Q");
        assert_eq!(lua_key("  ,  X  "), "X");
    }

    #[test]
    fn legacy_bind_golden() {
        assert_eq!(
            bind_call(IpcMode::Legacy, ",HOME", "hyprmcsr toggle-binds", "").unwrap(),
            vec!["-q", "keyword", "bind", ",HOME,exec,hyprmcsr toggle-binds"]
        );
        assert_eq!(
            bind_call(IpcMode::Legacy, ",H", "cmd", "ni").unwrap(),
            vec!["-q", "keyword", "bindni", ",H,exec,cmd"]
        );
        assert_eq!(
            unbind_call(IpcMode::Legacy, ",HOME"),
            vec!["-q", "keyword", "unbind", ",HOME"]
        );
    }

    #[test]
    fn lua_bind_golden() {
        assert_eq!(
            bind_call(IpcMode::Lua, ",HOME", "hyprmcsr toggle-binds", "").unwrap(),
            vec![
                "-q",
                "eval",
                "hl.bind([==[HOME]==], hl.dsp.exec_cmd([==[hyprmcsr toggle-binds]==]))"
            ]
        );
        // "n": non-consuming, but modifiers still matter (custom binds).
        assert_eq!(
            bind_call(IpcMode::Legacy, ",B", "cmd", "n").unwrap(),
            vec!["-q", "keyword", "bindn", ",B,exec,cmd"]
        );
        assert_eq!(
            bind_call(IpcMode::Lua, ",B", "cmd", "n").unwrap(),
            vec![
                "-q",
                "eval",
                "hl.bind([==[B]==], hl.dsp.exec_cmd([==[cmd]==]), { non_consuming = true })"
            ]
        );
        assert_eq!(
            bind_call(IpcMode::Lua, "SUPER SHIFT, Q", "cmd", "ni").unwrap(),
            vec![
                "-q",
                "eval",
                "hl.bind([==[SUPER + SHIFT + Q]==], hl.dsp.exec_cmd([==[cmd]==]), { non_consuming = true, ignore_mods = true })"
            ]
        );
        assert_eq!(
            unbind_call(IpcMode::Lua, ",HOME"),
            vec!["-q", "eval", "hl.unbind([==[HOME]==])"]
        );
        assert!(bind_call(IpcMode::Lua, ",H", "cmd", "weird").is_err());
    }

    #[test]
    fn float_rule_goldens() {
        assert_eq!(
            float_rule_call(IpcMode::Lua, "hyprmcsr-gui-float", "hyprmcsr", true),
            vec![
                "-q",
                "eval",
                "hl.window_rule({ name = [==[hyprmcsr-gui-float]==], match = { class = [==[^hyprmcsr$]==] }, float = true, enabled = true })"
            ]
        );
        assert_eq!(
            float_rule_call(IpcMode::Lua, "hyprmcsr-gui-float", "hyprmcsr", false),
            vec![
                "-q",
                "eval",
                "hl.window_rule({ name = [==[hyprmcsr-gui-float]==], enabled = false })"
            ]
        );
        assert!(
            float_rule_call(IpcMode::Legacy, "hyprmcsr-gui-float", "hyprmcsr", true).is_empty()
        );
    }

    #[test]
    fn no_frame_rule_goldens() {
        assert_eq!(
            no_frame_rule_call(
                IpcMode::Lua,
                "hyprmcsr-main-no-frame",
                "hyprmcsr",
                "hyprmcsr",
                true
            ),
            vec![
                "-q",
                "eval",
                "hl.window_rule({ name = [==[hyprmcsr-main-no-frame]==], match = { class = [==[^hyprmcsr$]==], title = [==[^hyprmcsr$]==] }, decorate = false, enabled = true })"
            ]
        );
        assert_eq!(
            no_frame_rule_call(
                IpcMode::Lua,
                "hyprmcsr-main-no-frame",
                "hyprmcsr",
                "hyprmcsr",
                false
            ),
            vec![
                "-q",
                "eval",
                "hl.window_rule({ name = [==[hyprmcsr-main-no-frame]==], enabled = false })"
            ]
        );
        assert!(
            no_frame_rule_call(
                IpcMode::Legacy,
                "hyprmcsr-main-no-frame",
                "hyprmcsr",
                "hyprmcsr",
                true
            )
            .is_empty()
        );
    }

    #[test]
    fn dispatch_goldens() {
        assert_eq!(
            sensitivity_call(IpcMode::Legacy, "-0.9375"),
            vec!["-q", "--", "keyword", "input:sensitivity", "-0.9375"]
        );
        assert_eq!(
            sensitivity_call(IpcMode::Lua, "0.0"),
            vec!["-q", "eval", "hl.config({ input = { sensitivity = 0.0 } })"]
        );
        assert_eq!(
            focus_call(IpcMode::Legacy, "0x1"),
            vec!["-q", "dispatch", "focuswindow", "address:0x1"]
        );
        assert_eq!(
            focus_call(IpcMode::Lua, "0x1"),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.focus({ window = \"address:0x1\" }))"
            ]
        );
        assert_eq!(
            resize_call(IpcMode::Legacy, "0x1", 350, 750),
            vec![
                "-q",
                "dispatch",
                "resizewindowpixel",
                "exact 350 750,address:0x1"
            ]
        );
        assert_eq!(
            resize_call(IpcMode::Lua, "0x1", 350, 750),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.resize({ x = 350, y = 750, window = \"address:0x1\" }))"
            ]
        );
        assert_eq!(
            center_call(IpcMode::Legacy, "0x1"),
            vec!["-q", "dispatch", "centerwindow"]
        );
        assert_eq!(
            center_call(IpcMode::Lua, "0x1"),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.center({ window = \"address:0x1\" }))"
            ]
        );
        assert_eq!(
            floating_call(IpcMode::Legacy, "0x1"),
            vec!["-q", "dispatch", "setfloating", "address:0x1"]
        );
        assert_eq!(
            floating_call(IpcMode::Lua, "0x1"),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.float({ action = \"on\", window = \"address:0x1\" }))"
            ]
        );
        assert_eq!(
            tiled_call(IpcMode::Legacy, "0x1"),
            vec!["-q", "dispatch", "settiled", "address:0x1"]
        );
        assert_eq!(
            tiled_call(IpcMode::Lua, "0x1"),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.float({ action = \"off\", window = \"address:0x1\" }))"
            ]
        );
        assert_eq!(
            setprop_call(IpcMode::Legacy, "0x1", "no_anim", "true"),
            vec![
                "-q",
                "dispatch",
                "setprop",
                "address:0x1",
                "no_anim",
                "true"
            ]
        );
        assert_eq!(
            move_cursor_call(IpcMode::Legacy, 960.0, 540.5),
            vec!["-q", "dispatch", "movecursor", "960", "540.5"]
        );
        assert_eq!(
            no_focus_rule_call(IpcMode::Legacy, "viewer", "hyprmcsr-viewer"),
            vec![
                "-q",
                "keyword",
                "windowrule",
                "no_focus,class:^(hyprmcsr-viewer)$"
            ]
        );
        assert_eq!(
            no_focus_rule_call(IpcMode::Lua, "viewer", "hyprmcsr-viewer"),
            vec![
                "-q",
                "eval",
                "hl.window_rule({ name = [==[viewer]==], match = { class = [==[^hyprmcsr-viewer$]==] }, no_focus = true })"
            ]
        );
        assert_eq!(
            unset_fullscreen_call(IpcMode::Legacy, "0x1"),
            vec!["-q", "dispatch", "fullscreenstate", "0 0,address:0x1"]
        );
        assert_eq!(
            unset_fullscreen_call(IpcMode::Lua, "0x1"),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.fullscreen_state({ internal = 0, client = 0, action = [==[set]==], window = [==[address:0x1]==] }))"
            ]
        );
        assert_eq!(
            alter_zorder_call(IpcMode::Lua, "0x1", true),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.alter_zorder({ mode = [==[bottom]==], window = [==[address:0x1]==] }))"
            ]
        );
        assert_eq!(
            alter_zorder_call(IpcMode::Legacy, "0x1", false),
            vec!["-q", "dispatch", "alterzorder", "t,address:0x1"]
        );
    }

    #[test]
    fn move_and_place_calls_golden() {
        assert_eq!(
            move_window_call(IpcMode::Legacy, "0x1", 2560, 0),
            vec![
                "-q",
                "dispatch",
                "movewindowpixel",
                "exact 2560 0,address:0x1"
            ]
        );
        assert_eq!(
            move_window_call(IpcMode::Lua, "0x1", 2560, 0),
            vec![
                "-q",
                "eval",
                "hl.dispatch(hl.dsp.window.move({ x = 2560, y = 0, window = \"address:0x1\" }))"
            ]
        );
        // Fullscreen: resize + corner anchor in a single eval so both apply
        // in one frame.
        assert_eq!(
            resize_and_place_call(
                IpcMode::Lua,
                "0x1",
                1920,
                1080,
                WindowPlacement::Corner { x: 2560, y: 0 }
            ),
            vec![vec![
                "-q",
                "eval",
                "(function() hl.dispatch(hl.dsp.window.resize({ x = 1920, y = 1080, window = \"address:0x1\" })) hl.dispatch(hl.dsp.window.move({ x = 2560, y = 0, window = \"address:0x1\" })) end)()"
            ]]
        );
        assert_eq!(
            resize_and_place_call(IpcMode::Lua, "0x1", 350, 750, WindowPlacement::Centered),
            vec![vec![
                "-q",
                "eval",
                "(function() hl.dispatch(hl.dsp.window.resize({ x = 350, y = 750, window = \"address:0x1\" })) hl.dispatch(hl.dsp.window.center({ window = \"address:0x1\" })) end)()"
            ]]
        );
        // Legacy IPC keeps the two-dispatch behavior (one hyprctl run each).
        assert_eq!(
            resize_and_place_call(
                IpcMode::Legacy,
                "0x1",
                1920,
                1080,
                WindowPlacement::Corner { x: 2560, y: 0 }
            ),
            vec![
                vec![
                    "-q",
                    "dispatch",
                    "resizewindowpixel",
                    "exact 1920 1080,address:0x1"
                ],
                vec![
                    "-q",
                    "dispatch",
                    "movewindowpixel",
                    "exact 2560 0,address:0x1"
                ]
            ]
        );
        assert_eq!(
            resize_and_place_call(IpcMode::Legacy, "0x1", 350, 750, WindowPlacement::Centered),
            vec![
                vec![
                    "-q",
                    "dispatch",
                    "resizewindowpixel",
                    "exact 350 750,address:0x1"
                ],
                vec!["-q", "dispatch", "centerwindow"]
            ]
        );
    }

    #[test]
    fn parses_clients_and_monitors() {
        let clients = parse_clients(
            r#"[{"address":"0x1","pid":42,"class":"Minecraft","title":"Minecraft 1.16.1","monitor":0}]"#,
        )
        .unwrap();
        assert_eq!(clients[0].address, "0x1");
        assert_eq!(clients[0].pid, Some(42));
        assert_eq!(clients[0].monitor.as_deref(), Some("0"));

        let monitors = parse_monitors(
            r#"[{"id":0,"name":"DP-1","description":"Dell Inc. DELL U2720Q (DP-1)","x":0,"y":0,"width":3840,"height":2160,"scale":2.0,"refreshRate":143.9,"disabled":false,"availableModes":["1920x1080@60.00Hz","1920x1080@60.00Hz","2560x1440@144.00Hz"]}]"#,
        )
        .unwrap();
        assert_eq!(monitors[0].center(), (960.0, 540.0));
        assert_eq!(monitors[0].logical_size(), (1920.0, 1080.0));
        assert_eq!(monitors[0].description, "Dell Inc. DELL U2720Q (DP-1)");
        assert_eq!(monitors[0].refresh_rate, 143.9);
        assert!(!monitors[0].disabled);
        assert_eq!(
            monitors[0].available_modes,
            vec!["1920x1080@60".to_string(), "2560x1440@144".to_string()]
        );
    }

    #[test]
    fn missing_or_empty_description_falls_back_cleanly() {
        let monitors =
            parse_monitors(r#"[{"id":0,"name":"DP-1"},{"id":1,"name":"DP-2","description":""}]"#)
                .unwrap();
        assert_eq!(monitors[0].description, "");
        assert_eq!(monitors[1].description, "");
    }

    #[test]
    fn monitor_calls_golden() {
        assert_eq!(
            monitor_call(IpcMode::Legacy, "DP-1", "1920x1080@144", "2560x0", 1.0),
            vec!["-q", "keyword", "monitor", "DP-1,1920x1080@144,2560x0,1"]
        );
        assert_eq!(
            monitor_call(IpcMode::Lua, "DP-1", "1920x1080@144", "2560x0", 1.0),
            vec![
                "-q",
                "eval",
                "hl.monitor({ output = [==[DP-1]==], mode = [==[1920x1080@144]==], position = [==[2560x0]==], scale = 1 })"
            ]
        );
    }
}
