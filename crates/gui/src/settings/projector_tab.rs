use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iced::widget::{
    Stack, button, canvas, checkbox, column, container, pick_list, row, scrollable, space, text,
    text_input, toggler,
};
use iced::{Alignment, Element, Length, Task};
use serde_json::Value;

use crate::app::{self, Shared};
use crate::projector_editor::{self, ProjectorEditor, WidgetBox};
use crate::settings::{self, Data, Reload, SettingsTab};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_danger, t_muted, t_warn, tip};
use hyprmcsr_core::config::{
    CustomWidget, Profile, ProjectorAnchor, ProjectorConfig, ProjectorLayout, ProjectorSelection,
    WidgetOverride,
};
use hyprmcsr_core::protocol::MonitorInfo;

/// Form value for "this mode shows no projector widgets".
const NO_PROJECTOR: &str = "none";

fn default_widgets() -> Vec<String> {
    hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
        .iter()
        .map(|name| (*name).to_string())
        .collect()
}

/// A built-in, read-only starting point for a mode's projector setup. Presets
/// are a GUI convenience over the existing mode fields; they add no config key.
#[derive(Debug, Clone, Copy)]
struct ProjectorPreset {
    name: &'static str,
    /// `None` means "use the mode default" (the profile's widget list).
    widgets: Option<&'static [&'static str]>,
    layout: ProjectorLayout,
    virtual_output: bool,
}

const PROJECTOR_PRESETS: [ProjectorPreset; 4] = [
    ProjectorPreset {
        name: "Default",
        widgets: None,
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Boat Eye",
        widgets: None,
        layout: ProjectorLayout::Auto,
        virtual_output: true,
    },
    ProjectorPreset {
        name: "Tall",
        widgets: None,
        layout: ProjectorLayout::LeftRight,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Compact",
        widgets: Some(&["eCounter", "pie", "piePercent"]),
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
];

/// Whether a draft's effective selection, layout and virtual-output state still
/// match a built-in preset exactly.
fn preset_matches(
    preset: &ProjectorPreset,
    selection: &str,
    layout: ProjectorLayout,
    virtual_output: bool,
) -> bool {
    let widgets_match = match preset.widgets {
        None => selection_is_default(selection),
        Some(names) => {
            !selection_is_default(selection)
                && !selection_is_off(selection)
                && projector_names(selection)
                    == names
                        .iter()
                        .map(|name| (*name).to_string())
                        .collect::<Vec<_>>()
        }
    };
    widgets_match && layout == preset.layout && virtual_output == preset.virtual_output
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Expands a typed path: `~` becomes the home directory and relative paths
/// become absolute, so the viewer process resolves the same file.
fn expand_path(value: &str) -> PathBuf {
    let raw = value.trim();
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        std::path::absolute(&path).unwrap_or(path)
    }
}

fn has_png_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
}

/// A soft validation hint: the projector ignores a bad path at runtime, so the
/// profile save must not fail on it.
fn background_hint(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let path = expand_path(value);
    if !path.is_file() {
        return Some(format!(
            "No file at {}. The projector will ignore it.",
            path.display()
        ));
    }
    if !has_png_extension(&path) {
        return Some(
            "The background must be a .png file. The projector will ignore it.".to_string(),
        );
    }
    None
}

#[derive(Debug, Clone)]
struct BackgroundEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct BackgroundPicker {
    dir: PathBuf,
    entries: Vec<BackgroundEntry>,
    error: Option<String>,
}

impl BackgroundPicker {
    fn open(current: &str) -> Self {
        let current = current.trim();
        let dir = if current.is_empty() {
            home_dir()
        } else {
            let path = expand_path(current);
            if path.is_dir() {
                path
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(home_dir)
            }
        };
        let mut picker = Self {
            dir,
            entries: Vec::new(),
            error: None,
        };
        picker.reload();
        picker
    }

    fn reload(&mut self) {
        match read_background_entries(&self.dir) {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(err) => {
                self.entries.clear();
                self.error = Some(err);
            }
        }
    }

    fn navigate(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.reload();
    }
}

fn read_background_entries(dir: &Path) -> Result<Vec<BackgroundEntry>, String> {
    let mut entries = Vec::new();
    for entry in
        std::fs::read_dir(dir).map_err(|err| format!("Cannot read {}: {err}", dir.display()))?
    {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let is_dir = path.is_dir();
        if !is_dir && !(path.is_file() && has_png_extension(&path)) {
            continue;
        }
        entries.push(BackgroundEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
        });
    }
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    Ok(entries)
}

fn projector_names(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn selection_is_off(value: &str) -> bool {
    let value = value.trim();
    value.eq_ignore_ascii_case(NO_PROJECTOR) || value.eq_ignore_ascii_case("false")
}

fn selection_is_default(value: &str) -> bool {
    value.trim().is_empty()
}

fn selection_text(selection: Option<&ProjectorSelection>) -> String {
    match selection {
        None => String::new(),
        Some(ProjectorSelection::Off(_)) => NO_PROJECTOR.to_string(),
        Some(ProjectorSelection::Widgets(names)) => names.join(", "),
    }
}

fn selection_from_text(value: &str) -> Option<ProjectorSelection> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if selection_is_off(value) {
        return Some(ProjectorSelection::Off(false));
    }
    Some(ProjectorSelection::Widgets(projector_names(value)))
}

fn selection_summary(value: &str) -> String {
    if selection_is_default(value) {
        "Mode default".to_string()
    } else if selection_is_off(value) {
        "No projector".to_string()
    } else {
        projector_names(value).join(", ")
    }
}

fn sort_widgets(order: &[String], names: &mut [String]) {
    names.sort_by_key(|known| {
        order
            .iter()
            .position(|candidate| candidate == known)
            .unwrap_or(usize::MAX)
    });
}

fn parse_i32_list<const N: usize>(
    value: &str,
    hint: &'static str,
) -> Result<Option<[i32; N]>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != N {
        return Err(hint);
    }
    let mut out = [0i32; N];
    for (slot, part) in out.iter_mut().zip(parts) {
        *slot = part.parse().map_err(|_| hint)?;
    }
    Ok(Some(out))
}

fn parse_u32_pair(value: &str) -> Result<Option<[u32; 2]>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != 2 {
        return Err("Use x,y (two whole numbers).");
    }
    let x = parts[0]
        .parse::<u32>()
        .map_err(|_| "Use x,y (two whole numbers).")?;
    let y = parts[1]
        .parse::<u32>()
        .map_err(|_| "Use x,y (two whole numbers).")?;
    Ok(Some([x, y]))
}

fn parse_u32(value: &str) -> Result<Option<u32>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value
        .parse::<u32>()
        .map(Some)
        .map_err(|_| "Use a whole number.")
}

fn rect_text(rect: Option<[i32; 4]>) -> String {
    rect.map(|[x, y, w, h]| format!("{x}, {y}, {w}, {h}"))
        .unwrap_or_default()
}

fn pair_text(pair: Option<[i32; 2]>) -> String {
    pair.map(|[x, y]| format!("{x}, {y}")).unwrap_or_default()
}

fn zoom_text(pair: Option<[u32; 2]>) -> String {
    pair.map(|[x, y]| format!("{x}, {y}")).unwrap_or_default()
}

fn uint_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorChoice {
    #[default]
    Auto,
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl AnchorChoice {
    const ALL: [AnchorChoice; 6] = [
        AnchorChoice::Auto,
        AnchorChoice::Center,
        AnchorChoice::TopLeft,
        AnchorChoice::TopRight,
        AnchorChoice::BottomLeft,
        AnchorChoice::BottomRight,
    ];

    fn from_anchor(anchor: Option<ProjectorAnchor>) -> Self {
        match anchor {
            None => AnchorChoice::Auto,
            Some(ProjectorAnchor::Center) => AnchorChoice::Center,
            Some(ProjectorAnchor::TopLeft) => AnchorChoice::TopLeft,
            Some(ProjectorAnchor::TopRight) => AnchorChoice::TopRight,
            Some(ProjectorAnchor::BottomLeft) => AnchorChoice::BottomLeft,
            Some(ProjectorAnchor::BottomRight) => AnchorChoice::BottomRight,
        }
    }

    fn anchor(self) -> Option<ProjectorAnchor> {
        match self {
            AnchorChoice::Auto => None,
            AnchorChoice::Center => Some(ProjectorAnchor::Center),
            AnchorChoice::TopLeft => Some(ProjectorAnchor::TopLeft),
            AnchorChoice::TopRight => Some(ProjectorAnchor::TopRight),
            AnchorChoice::BottomLeft => Some(ProjectorAnchor::BottomLeft),
            AnchorChoice::BottomRight => Some(ProjectorAnchor::BottomRight),
        }
    }

    fn label(self) -> &'static str {
        match self {
            AnchorChoice::Auto => "Automatic",
            AnchorChoice::Center => "Center",
            AnchorChoice::TopLeft => "Top left",
            AnchorChoice::TopRight => "Top right",
            AnchorChoice::BottomLeft => "Bottom left",
            AnchorChoice::BottomRight => "Bottom right",
        }
    }
}

impl std::fmt::Display for AnchorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorChoice {
    #[default]
    Auto,
    Include,
    Exclude,
}

impl CursorChoice {
    const ALL: [CursorChoice; 3] = [
        CursorChoice::Auto,
        CursorChoice::Include,
        CursorChoice::Exclude,
    ];

    fn from_option(cursor: Option<bool>) -> Self {
        match cursor {
            None => CursorChoice::Auto,
            Some(true) => CursorChoice::Include,
            Some(false) => CursorChoice::Exclude,
        }
    }

    fn cursor(self) -> Option<bool> {
        match self {
            CursorChoice::Auto => None,
            CursorChoice::Include => Some(true),
            CursorChoice::Exclude => Some(false),
        }
    }

    fn label(self) -> &'static str {
        match self {
            CursorChoice::Auto => "Automatic",
            CursorChoice::Include => "Include pointer",
            CursorChoice::Exclude => "Do not include pointer",
        }
    }
}

impl std::fmt::Display for CursorChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct CustomWidgetForm {
    pub original: Option<String>,
    pub name: String,
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub cursor: CursorChoice,
    pub overlay_width: String,
}

impl Default for CustomWidgetForm {
    fn default() -> Self {
        Self {
            original: None,
            name: String::new(),
            src: String::new(),
            anchor: AnchorChoice::Center,
            offset: String::new(),
            zoom: String::new(),
            cursor: CursorChoice::Auto,
            overlay_width: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct OverrideForm {
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub cursor: CursorChoice,
    pub overlay_width: String,
}

#[derive(Debug, Clone, Default)]
pub struct ModeDraft {
    pub selection: String,
    pub layout: ProjectorLayout,
    /// `None` inherits `modeSwitch.default.virtualOutput`; `Some` is an
    /// explicit deviation that is written to the mode.
    pub virtual_output: Option<bool>,
    /// The built-in preset this draft was based on, if any. In-memory only;
    /// the visible state is derived by comparing against the presets.
    pub base_preset: Option<String>,
    pub dirty: bool,
}

/// The fields a dirty per-mode draft writes back to `modeSwitch.modes.<mode>`.
struct ModeDraftUpdate {
    name: String,
    selection: Option<ProjectorSelection>,
    layout: Option<ProjectorLayout>,
    virtual_output: Option<bool>,
}

pub struct Tab {
    pub enabled: bool,
    pub monitor: String,
    pub fps: String,
    pub background: String,
    pub widgets: Vec<String>,
    pub custom: Vec<CustomWidget>,
    pub overrides: BTreeMap<String, WidgetOverride>,
    pub extra: BTreeMap<String, Value>,
    picker: Option<BackgroundPicker>,
    had_block: bool,
    last_widgets: Vec<String>,
    custom_form: CustomWidgetForm,
    override_widget: String,
    override_form: OverrideForm,
    pub mode: String,
    mode_drafts: BTreeMap<String, ModeDraft>,
    default_virtual_output: bool,
    advanced_open: bool,
    pub mode_open: bool,
    preview_selected: Option<String>,
    preview_snap: bool,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            enabled: false,
            monitor: String::new(),
            fps: String::new(),
            background: String::new(),
            widgets: Vec::new(),
            custom: Vec::new(),
            overrides: BTreeMap::new(),
            extra: BTreeMap::new(),
            picker: None,
            had_block: false,
            last_widgets: Vec::new(),
            custom_form: CustomWidgetForm::default(),
            override_widget: String::new(),
            override_form: OverrideForm::default(),
            mode: String::new(),
            mode_drafts: BTreeMap::new(),
            default_virtual_output: false,
            advanced_open: false,
            mode_open: false,
            preview_selected: None,
            // Snapping is on by default; the preview card can turn it off.
            preview_snap: true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Toggle(bool),
    Monitor(String),
    Fps(String),
    Background(String),
    BackgroundPick,
    PickerDirectory(PathBuf),
    PickerFile(PathBuf),
    PickerUp,
    PickerHome,
    PickerCancel,
    Widget {
        name: String,
        selected: bool,
    },
    CustomNew,
    CustomEdit(String),
    CustomName(String),
    CustomSrc(String),
    CustomAnchor(AnchorChoice),
    CustomOffset(String),
    CustomZoom(String),
    CustomCursor(CursorChoice),
    CustomOverlayWidth(String),
    CustomSave,
    CustomDelete(String),
    OverrideSelect(String),
    OverrideSrc(String),
    OverrideAnchor(AnchorChoice),
    OverrideOffset(String),
    OverrideZoom(String),
    OverrideCursor(CursorChoice),
    OverrideOverlayWidth(String),
    OverrideSave,
    OverrideDelete(String),
    PreviewSelect(String),
    PreviewDrag {
        name: String,
        anchor: ProjectorAnchor,
        offset: [i32; 2],
    },
    PreviewSnap(bool),
    ModeSelected(String),
    ModeToggle,
    ModeDefault,
    ModeNone,
    ModeWidget {
        name: String,
        selected: bool,
    },
    ModeLayout(ProjectorLayout),
    ModeVirtualOutput(bool),
    PresetSelected(String),
    SaveAsCustom,
    AdvancedToggle,
    Save,
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        true
    }
}

impl Tab {
    pub fn reset(&mut self) {
        *self = Tab::default();
    }

    pub fn sync(&mut self, config: &Option<Profile>) {
        let Some(profile) = config else {
            self.reset();
            return;
        };
        let settings = profile.projector_settings();
        self.had_block = profile.projector.is_some();
        self.monitor = settings.monitor().to_string();
        self.fps = settings
            .fps
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.background = settings.background.clone().unwrap_or_default();
        self.picker = None;
        self.widgets = settings.widgets.clone();
        self.custom = settings.custom.clone();
        self.overrides = settings.overrides.clone();
        self.extra = settings.extra.clone();
        self.enabled = !self.widgets.is_empty();
        self.last_widgets = if self.widgets.is_empty() {
            default_widgets()
        } else {
            self.widgets.clone()
        };
        self.custom_form = CustomWidgetForm::default();
        self.override_widget = self
            .available_widgets()
            .first()
            .cloned()
            .unwrap_or_default();
        self.override_form = OverrideForm::default();
        self.load_override_form();
        self.preview_selected = None;

        self.default_virtual_output = profile.mode_switch.default.virtual_output.unwrap_or(false);
        self.advanced_open = false;
        self.mode_drafts.clear();
        for (name, mode) in &profile.mode_switch.modes {
            let mut draft = ModeDraft {
                selection: selection_text(mode.projector.as_ref()),
                layout: mode.projector_layout.unwrap_or_default(),
                virtual_output: mode.virtual_output,
                base_preset: None,
                dirty: false,
            };
            draft.base_preset = self.matching_preset(&draft).map(str::to_string);
            self.mode_drafts.insert(name.clone(), draft);
        }
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
    }

    /// The built-in preset this draft matches exactly, if any.
    fn matching_preset(&self, draft: &ModeDraft) -> Option<&'static str> {
        let virtual_output = draft.virtual_output.unwrap_or(self.default_virtual_output);
        PROJECTOR_PRESETS
            .iter()
            .find(|preset| preset_matches(preset, &draft.selection, draft.layout, virtual_output))
            .map(|preset| preset.name)
    }

    /// A short, visible state for the selected mode's template/custom setup.
    fn mode_preset_state(&self, draft: &ModeDraft) -> String {
        if let Some(name) = self.matching_preset(draft) {
            return format!("Template: {name}");
        }
        match &draft.base_preset {
            Some(name) => format!("Custom (based on {name})"),
            None => "Custom".to_string(),
        }
    }

    /// The effective virtual-output value of a mode draft.
    fn draft_virtual_output(&self, draft: &ModeDraft) -> bool {
        draft.virtual_output.unwrap_or(self.default_virtual_output)
    }

    fn available_widgets(&self) -> Vec<String> {
        let mut names: Vec<String> = hyprmcsr_core::projector::BUILTIN_WIDGETS
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        for custom in &self.custom {
            let name = custom.name.trim();
            if !name.is_empty() && !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        names
    }

    fn load_override_form(&mut self) {
        let over = self
            .overrides
            .get(&self.override_widget)
            .cloned()
            .unwrap_or_default();
        self.override_form = OverrideForm {
            src: rect_text(over.src),
            anchor: AnchorChoice::from_anchor(over.anchor),
            offset: pair_text(over.offset),
            zoom: zoom_text(over.zoom),
            cursor: CursorChoice::from_option(over.cursor),
            overlay_width: uint_text(over.overlay_width),
        };
    }

    fn load_custom_form(&mut self, name: &str) {
        let Some(custom) = self.custom.iter().find(|custom| custom.name == name) else {
            return;
        };
        self.custom_form = CustomWidgetForm {
            original: Some(custom.name.clone()),
            name: custom.name.clone(),
            src: rect_text(Some(custom.src)),
            anchor: AnchorChoice::from_anchor(Some(custom.anchor)),
            offset: pair_text(custom.offset),
            zoom: zoom_text(custom.zoom),
            cursor: CursorChoice::from_option(custom.cursor),
            overlay_width: uint_text(custom.overlay_width),
        };
    }

    fn mode_checked_names(&self, value: &str) -> Vec<String> {
        if selection_is_default(value) {
            self.widgets.clone()
        } else if selection_is_off(value) {
            Vec::new()
        } else {
            projector_names(value)
        }
    }

    fn custom_widget_from_form(&self) -> Result<CustomWidget, &'static str> {
        let name = self.custom_form.name.trim().to_string();
        if name.is_empty() {
            return Err("The custom widget needs a name.");
        }
        if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
            return Err("That name is already a built-in widget.");
        }
        let duplicate = self.custom.iter().any(|custom| {
            custom.name == name
                && self.custom_form.original.as_deref() != Some(custom.name.as_str())
        });
        if duplicate {
            return Err("A custom widget with that name already exists.");
        }
        let src = parse_i32_list::<4>(&self.custom_form.src, "Use x,y,w,h (four whole numbers).")?
            .ok_or("The custom widget needs a source rect.")?;
        if src[2] <= 0 || src[3] <= 0 {
            return Err("The source rect needs a positive size.");
        }
        let anchor = self
            .custom_form
            .anchor
            .anchor()
            .ok_or("The custom widget needs an anchor.")?;
        let offset = parse_i32_list::<2>(&self.custom_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.custom_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let overlay_width = parse_u32(&self.custom_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.");
        }
        let extra = self
            .custom_form
            .original
            .as_ref()
            .and_then(|original| {
                self.custom
                    .iter()
                    .find(|custom| &custom.name == original)
                    .map(|custom| custom.extra.clone())
            })
            .unwrap_or_default();
        Ok(CustomWidget {
            name,
            src,
            anchor,
            offset,
            zoom,
            cursor: self.custom_form.cursor.cursor(),
            overlay_width,
            extra,
        })
    }

    fn replace_custom_widget(&mut self, widget: CustomWidget) {
        let original = self.custom_form.original.clone();
        if let Some(original) = original
            .as_ref()
            .filter(|original| **original != widget.name)
        {
            self.rename_custom_references(original, &widget.name);
        }
        match self.custom.iter().position(|custom| {
            Some(&custom.name) == original.as_ref() || custom.name == widget.name
        }) {
            Some(index) => self.custom[index] = widget,
            None => self.custom.push(widget),
        }
        self.custom_form = CustomWidgetForm::default();
    }

    fn rename_custom_references(&mut self, old: &str, new: &str) {
        for name in &mut self.widgets {
            if name == old {
                *name = new.to_string();
            }
        }
        for name in &mut self.last_widgets {
            if name == old {
                *name = new.to_string();
            }
        }
        if let Some(over) = self.overrides.remove(old) {
            self.overrides.insert(new.to_string(), over);
        }
        if self.override_widget == old {
            self.override_widget = new.to_string();
        }
    }

    fn delete_custom_widget(&mut self, name: &str) {
        self.custom.retain(|custom| custom.name != name);
        self.widgets.retain(|widget| widget != name);
        self.last_widgets.retain(|widget| widget != name);
        self.overrides.remove(name);
        if self.custom_form.original.as_deref() == Some(name) {
            self.custom_form = CustomWidgetForm::default();
        }
        if self.override_widget == name {
            self.override_widget = self
                .available_widgets()
                .first()
                .cloned()
                .unwrap_or_default();
            self.load_override_form();
        }
        self.refresh_enabled();
    }

    fn refresh_enabled(&mut self) {
        self.enabled = !self.widgets.is_empty();
        if self.enabled {
            self.last_widgets = self.widgets.clone();
        }
    }

    /// True while the on/off toggle differs from the loaded profile, so the
    /// disabled view can point at the save button that writes the new state.
    fn toggle_unsaved(&self, data: &Data) -> bool {
        let persisted = data
            .config
            .as_ref()
            .is_some_and(|profile| !profile.projector_settings().widgets.is_empty());
        self.enabled != persisted
    }

    fn save_override(&mut self) -> Result<(), &'static str> {
        let widget = self.override_widget.trim().to_string();
        if widget.is_empty() {
            return Err("Select a widget first.");
        }
        let src =
            parse_i32_list::<4>(&self.override_form.src, "Use x,y,w,h (four whole numbers).")?;
        if let Some([_, _, w, h]) = src {
            if w <= 0 || h <= 0 {
                return Err("The source rect needs a positive size.");
            }
        }
        let offset =
            parse_i32_list::<2>(&self.override_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.override_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let overlay_width = parse_u32(&self.override_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.");
        }
        let mut over = self.overrides.get(&widget).cloned().unwrap_or_default();
        over.src = src;
        over.anchor = self.override_form.anchor.anchor();
        over.offset = offset;
        over.zoom = zoom;
        over.overlay_width = overlay_width;
        over.cursor = self.override_form.cursor.cursor();
        self.overrides.insert(widget, over);
        Ok(())
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::Toggle(enabled) => {
                let was_enabled = !self.widgets.is_empty();
                self.enabled = enabled;
                if enabled {
                    self.widgets = if self.last_widgets.is_empty() {
                        default_widgets()
                    } else {
                        self.last_widgets.clone()
                    };
                } else {
                    self.picker = None;
                    if was_enabled {
                        self.last_widgets = self.widgets.clone();
                        self.widgets.clear();
                    }
                }
                Task::none()
            }
            Message::Monitor(value) => {
                self.monitor = value;
                Task::none()
            }
            Message::Fps(value) => {
                self.fps = value;
                Task::none()
            }
            Message::Background(value) => {
                self.background = value;
                Task::none()
            }
            Message::BackgroundPick => {
                self.picker = Some(BackgroundPicker::open(&self.background));
                Task::none()
            }
            Message::PickerDirectory(path) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(path);
                }
                Task::none()
            }
            Message::PickerFile(path) => {
                self.background = path.display().to_string();
                self.picker = None;
                Task::none()
            }
            Message::PickerUp => {
                if let Some(picker) = self.picker.as_mut() {
                    if let Some(parent) = picker.dir.parent().map(Path::to_path_buf) {
                        picker.navigate(parent);
                    }
                }
                Task::none()
            }
            Message::PickerHome => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(home_dir());
                }
                Task::none()
            }
            Message::PickerCancel => {
                self.picker = None;
                Task::none()
            }
            Message::Widget { name, selected } => {
                if selected {
                    if !self.widgets.contains(&name) {
                        self.widgets.push(name);
                    }
                } else {
                    self.widgets.retain(|known| known != &name);
                }
                let order = self.available_widgets();
                sort_widgets(&order, &mut self.widgets);
                self.refresh_enabled();
                Task::none()
            }
            Message::CustomNew => {
                self.custom_form = CustomWidgetForm::default();
                Task::none()
            }
            Message::CustomEdit(name) => {
                self.load_custom_form(&name);
                Task::none()
            }
            Message::CustomName(value) => {
                self.custom_form.name = value;
                Task::none()
            }
            Message::CustomSrc(value) => {
                self.custom_form.src = value;
                Task::none()
            }
            Message::CustomAnchor(value) => {
                self.custom_form.anchor = value;
                Task::none()
            }
            Message::CustomOffset(value) => {
                self.custom_form.offset = value;
                Task::none()
            }
            Message::CustomZoom(value) => {
                self.custom_form.zoom = value;
                Task::none()
            }
            Message::CustomCursor(value) => {
                self.custom_form.cursor = value;
                Task::none()
            }
            Message::CustomOverlayWidth(value) => {
                self.custom_form.overlay_width = value;
                Task::none()
            }
            Message::CustomSave => match self.custom_widget_from_form() {
                Ok(widget) => {
                    self.replace_custom_widget(widget);
                    Task::none()
                }
                Err(message) => {
                    shared.fail_settings(SettingsTab::Projector, "projector.save", message)
                }
            },
            Message::CustomDelete(name) => {
                self.delete_custom_widget(&name);
                Task::none()
            }
            Message::OverrideSelect(name) => {
                self.override_widget = name;
                self.load_override_form();
                Task::none()
            }
            Message::OverrideSrc(value) => {
                self.override_form.src = value;
                Task::none()
            }
            Message::OverrideAnchor(value) => {
                self.override_form.anchor = value;
                Task::none()
            }
            Message::OverrideOffset(value) => {
                self.override_form.offset = value;
                Task::none()
            }
            Message::OverrideZoom(value) => {
                self.override_form.zoom = value;
                Task::none()
            }
            Message::OverrideCursor(value) => {
                self.override_form.cursor = value;
                Task::none()
            }
            Message::OverrideOverlayWidth(value) => {
                self.override_form.overlay_width = value;
                Task::none()
            }
            Message::OverrideSave => {
                if let Err(message) = self.save_override() {
                    return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
                }
                Task::none()
            }
            Message::OverrideDelete(name) => {
                self.overrides.remove(&name);
                if self.override_widget == name {
                    self.load_override_form();
                }
                Task::none()
            }
            Message::PreviewSelect(name) => {
                self.preview_selected = Some(name);
                Task::none()
            }
            Message::PreviewDrag {
                name,
                anchor,
                offset,
            } => {
                {
                    // Only anchor and offset are touched; any other override
                    // field (src, zoom, overlayWidth, cursor, unknown keys)
                    // stays exactly as it was.
                    let over = self.overrides.entry(name.clone()).or_default();
                    over.anchor = Some(anchor);
                    over.offset = Some(offset);
                }
                if self.override_widget == name {
                    self.load_override_form();
                }
                Task::none()
            }
            Message::PreviewSnap(value) => {
                self.preview_snap = value;
                Task::none()
            }
            Message::ModeSelected(name) => {
                self.mode = name;
                self.mode_open = false;
                Task::none()
            }
            Message::ModeToggle => {
                self.mode_open = !self.mode_open;
                Task::none()
            }
            Message::ModeDefault => {
                self.edit_mode(|draft| draft.selection.clear());
                Task::none()
            }
            Message::ModeNone => {
                self.edit_mode(|draft| draft.selection = NO_PROJECTOR.to_string());
                Task::none()
            }
            Message::ModeWidget { name, selected } => {
                let Some(value) = self
                    .mode_drafts
                    .get(&self.mode)
                    .map(|draft| draft.selection.clone())
                else {
                    return Task::none();
                };
                let mut names = self.mode_checked_names(&value);
                if selected {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                } else {
                    names.retain(|known| known != &name);
                }
                let order = self.available_widgets();
                sort_widgets(&order, &mut names);
                let value = if names.is_empty() {
                    NO_PROJECTOR.to_string()
                } else {
                    names.join(", ")
                };
                self.edit_mode(move |draft| draft.selection = value);
                Task::none()
            }
            Message::ModeLayout(layout) => {
                self.edit_mode(move |draft| draft.layout = layout);
                Task::none()
            }
            Message::ModeVirtualOutput(on) => {
                // Only an explicit deviation from the default is written.
                let value = (on != self.default_virtual_output).then_some(on);
                self.edit_mode(move |draft| draft.virtual_output = value);
                Task::none()
            }
            Message::PresetSelected(name) => {
                let Some(preset) = PROJECTOR_PRESETS.iter().find(|preset| preset.name == name)
                else {
                    return Task::none();
                };
                let selection = match preset.widgets {
                    None => String::new(),
                    Some(names) => names.join(", "),
                };
                let layout = preset.layout;
                let virtual_output = (preset.virtual_output != self.default_virtual_output)
                    .then_some(preset.virtual_output);
                let base_preset = preset.name.to_string();
                self.edit_mode(move |draft| {
                    draft.selection = selection;
                    draft.layout = layout;
                    draft.virtual_output = virtual_output;
                    draft.base_preset = Some(base_preset);
                });
                Task::none()
            }
            Message::SaveAsCustom => {
                let widgets = self.widgets.clone();
                let virtual_output = self
                    .mode_drafts
                    .get(&self.mode)
                    .is_some_and(|draft| self.draft_virtual_output(draft));
                self.edit_mode(move |draft| {
                    // A virtual-output mode default is the profile list; write
                    // it explicitly so the saved mode is no longer a template.
                    if virtual_output && selection_is_default(&draft.selection) {
                        draft.selection = widgets.join(", ");
                    }
                    draft.base_preset = None;
                });
                self.save(data, shared)
            }
            Message::AdvancedToggle => {
                self.advanced_open = !self.advanced_open;
                Task::none()
            }
            Message::Save => self.save(data, shared),
        }
    }

    fn edit_mode(&mut self, edit: impl FnOnce(&mut ModeDraft)) {
        if let Some(draft) = self.mode_drafts.get_mut(&self.mode) {
            edit(draft);
            draft.dirty = true;
        }
    }

    fn save(&mut self, data: &mut Data, shared: &mut Shared) -> Task<app::Message> {
        if data.config.is_none() {
            return shared.fail_settings(
                SettingsTab::Projector,
                "projector.save",
                "Profile is not loaded yet.",
            );
        }
        let fps = match self.fps.trim() {
            "" => None,
            value => match value.parse::<u32>() {
                Ok(0) | Err(_) => {
                    return shared.fail_settings(
                        SettingsTab::Projector,
                        "projector.save",
                        "FPS must be a positive whole number.",
                    );
                }
                Ok(fps) => Some(fps),
            },
        };
        let monitor = self.monitor.trim();
        let background = {
            let raw = self.background.trim();
            if raw.is_empty() {
                None
            } else {
                Some(expand_path(raw).display().to_string())
            }
        };
        if let Some(message) = self.invalid_virtual_output(data) {
            return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
        }
        let config = ProjectorConfig {
            monitor: if monitor.is_empty() || monitor.eq_ignore_ascii_case("game") {
                None
            } else {
                Some(monitor.to_string())
            },
            fps,
            background,
            widgets: self.widgets.clone(),
            overrides: self.overrides.clone(),
            custom: self.custom.clone(),
            extra: self.extra.clone(),
        };
        let mode_updates: Vec<ModeDraftUpdate> = self
            .mode_drafts
            .iter()
            .filter(|(_, draft)| draft.dirty)
            .map(|(name, draft)| ModeDraftUpdate {
                name: name.clone(),
                selection: selection_from_text(&draft.selection),
                layout: Some(draft.layout).filter(|layout| *layout != ProjectorLayout::Auto),
                virtual_output: draft.virtual_output,
            })
            .collect();
        let had_block = self.had_block;

        data.begin_save();
        let profile = data.config.as_mut().expect("profile checked above");
        for update in mode_updates {
            if let Some(mode) = profile.mode_switch.modes.get_mut(&update.name) {
                mode.projector = update.selection;
                mode.projector_layout = update.layout;
                mode.virtual_output = update.virtual_output;
            }
        }
        profile.projector = if config == ProjectorConfig::default() && !had_block {
            None
        } else {
            Some(config)
        };
        data.sync_advanced();
        settings::save_config(
            shared,
            &data.config,
            "Projector settings saved.",
            "projector.save",
            SettingsTab::Projector,
            Reload::Config,
        )
    }

    /// Validate the dirty per-mode virtual-output choices before a save. A
    /// virtual output needs a real pixel size; this mirrors the core's check
    /// with a clear GUI message.
    fn invalid_virtual_output(&self, data: &Data) -> Option<String> {
        let profile = data.config.as_ref()?;
        self.mode_drafts.iter().find_map(|(name, draft)| {
            if !draft.dirty || !self.draft_virtual_output(draft) {
                return None;
            }
            let size = profile
                .mode_switch
                .modes
                .get(name)
                .and_then(|mode| mode.size.as_deref())
                .or(profile.mode_switch.default.size.as_deref())
                .map(str::trim);
            match size {
                Some("fullscreen") => Some(format!(
                    "Mode “{name}” cannot use a virtual output with a fullscreen size."
                )),
                Some(size) if !size.is_empty() => None,
                _ => Some(format!(
                    "Mode “{name}” needs a pixel size before it can use a virtual output."
                )),
            }
        })
    }

    /// The background-file picker as a modal layer, like the Kanata file picker.
    pub fn modal(&self) -> Option<Element<'_, Message>> {
        let picker = self.picker.as_ref()?;
        Some(modal_layer(picker_card(picker), Message::PickerCancel))
    }

    pub fn view(
        &self,
        data: &Data,
        shared: &Shared,
        monitors: &[MonitorInfo],
    ) -> Element<'_, Message> {
        let toggle_unsaved = self.toggle_unsaved(data);
        let status_note = if self.enabled {
            "The projector window starts once per session. These widgets are the mode \
             default; each mode can replace the list below."
        } else {
            "Editor paused and hidden; the saved projector settings are kept. Save writes \
             the off state."
        };
        let mut header = column![
            text("Projector").size(17),
            t_muted("Draw widgets of the game window on a second monitor.").size(12),
            toggler(self.enabled)
                .label("Show the projector during a session")
                .on_toggle(Message::Toggle),
            t_muted(status_note).size(11),
        ]
        .spacing(10);
        if toggle_unsaved {
            header =
                header.push(t_warn("Unsaved on/off change - press Save to apply it.").size(11));
        }
        let master_card = card(header);

        let save_hint = if toggle_unsaved {
            "Unsaved: press Save to apply the new on/off state."
        } else if self.enabled {
            "Custom widgets, overrides and the selected mode are applied by the same save."
        } else {
            "The projector is off in the profile; Save applies any remaining edits."
        };
        let save_row = row![
            tip(
                button(text("Save projector settings"))
                    .on_press(Message::Save)
                    .style(style::primary_button),
                "Save the projector block and the selected mode's widget list to the profile.",
            ),
            t_muted(save_hint).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if !self.enabled {
            return column![master_card, save_row].spacing(14).into();
        }

        let available = self.available_widgets();
        let monitor_options = self.monitor_options(monitors);

        let mut widget_list = column![].spacing(6);
        for name in &available {
            let selected = self.widgets.iter().any(|known| known == name);
            let label = name.clone();
            widget_list = widget_list.push(checkbox(selected).label(label.clone()).on_toggle(
                move |selected| Message::Widget {
                    name: label.clone(),
                    selected,
                },
            ));
        }

        let output_card = card(
            column![
                text("Output & appearance").size(17),
                t_muted(
                    "Monitor, frame cap and background are global for the whole profile. \
                     Only the widgets, virtual output and layout above are per mode.",
                )
                .size(11),
                row![
                    column![
                        t_muted("Monitor"),
                        pick_list(
                            monitor_options,
                            Some(self.monitor.clone()),
                            Message::Monitor,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                    column![
                        t_muted("FPS cap (empty = uncapped)"),
                        text_input("e.g. 144", &self.fps).on_input(Message::Fps),
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                t_muted(
                    "\"game\" follows the Monitors tab's game monitor, then the game's \
                     physical monitor. A monitor name pins one output. Headless outputs are \
                     never used.",
                )
                .size(11),
                column![
                    t_muted("Background image (PNG, optional)"),
                    row![
                        text_input("/path/to/background.png", &self.background)
                            .on_input(Message::Background)
                            .width(Length::Fill),
                        button(text("Choose..."))
                            .on_press(Message::BackgroundPick)
                            .style(style::secondary_button),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    match background_hint(&self.background) {
                        Some(hint) => t_danger(hint).size(11),
                        None => t_muted(
                            "Drawn behind the widgets, aspect-fit with black bars (never \
                             stretched). Only PNG is read; a missing or broken file is \
                             ignored.",
                        )
                        .size(11),
                    },
                ]
                .spacing(4),
            ]
            .spacing(10),
        );

        let mode_card = self.mode_card(data);

        let editor = self.preview_editor(data, monitors);
        let available_width = (shared.settings_width - 96.0).max(360.0);
        let canvas_height = editor.height_for_width(available_width);
        let preview_monitor = self.preview_monitor(data, monitors);
        let preview_card = card(
            column![
                text("Preview").size(17),
                t_muted(
                    "Shows the selected mode's effective widgets. Drag a widget to pin it \
                     with an anchor and an offset. Positions are global (projector.overrides) \
                     and apply to every mode; per-mode overrides are a follow-up. The preview \
                     approximates the real place; the core computes the geometry.",
                )
                .size(12),
                canvas(editor)
                    .width(Length::Fill)
                    .height(Length::Fixed(canvas_height)),
                row![
                    toggler(self.preview_snap)
                        .label("Snap to grid and monitor edges")
                        .on_toggle(Message::PreviewSnap),
                    space::horizontal(),
                    t_muted(format!(
                        "Preview monitor: {}×{}",
                        preview_monitor.0, preview_monitor.1
                    ))
                    .size(11),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        );

        let advanced_toggle = card(
            column![
                button(
                    row![
                        text("Advanced").size(17),
                        space::horizontal(),
                        text(if self.advanced_open { "▴" } else { "▾" }).size(14),
                    ]
                    .align_y(Alignment::Center),
                )
                .on_press(Message::AdvancedToggle)
                .style(style::secondary_button)
                .width(Length::Fill),
                t_muted(
                    "Default widget list for modes without their own selection, plus custom \
                     widgets and global overrides. Usually not needed after the mode is set up.",
                )
                .size(11),
            ]
            .spacing(8),
        );

        let mut page = column![
            master_card,
            mode_card,
            preview_card,
            output_card,
            advanced_toggle,
        ]
        .spacing(14);
        if self.advanced_open {
            page = page.push(card(
                column![
                    text("Default widgets").size(15),
                    t_muted(
                        "projector.widgets. This is the fallback for modes that use the mode \
                         default; a mode with its own list replaces it. Changing this list \
                         does not edit any mode.",
                    )
                    .size(11),
                    widget_list,
                ]
                .spacing(8),
            ));
            page = page.push(self.custom_card());
            page = page.push(self.override_card(available));
        }
        page.push(save_row).into()
    }

    fn monitor_options(&self, monitors: &[MonitorInfo]) -> Vec<String> {
        let mut options = vec!["game".to_string()];
        for monitor in monitors
            .iter()
            .filter(|monitor| !monitor.disabled && !monitor.name.is_empty())
        {
            if !options.contains(&monitor.name) {
                options.push(monitor.name.clone());
            }
        }
        if !options.contains(&self.monitor) {
            options.push(self.monitor.clone());
        }
        options
    }

    /// The projector monitor's physical pixel size, reusing the monitor data
    /// the tab already gets from the settings. `game` resolves through the
    /// profile's game monitor; an unknown or absent monitor falls back to the
    /// first enabled output and then to 1080p.
    fn preview_monitor(&self, data: &Data, monitors: &[MonitorInfo]) -> (u32, u32) {
        let selector = self.monitor.trim();
        let wanted = if selector.is_empty() || selector.eq_ignore_ascii_case("game") {
            data.config
                .as_ref()
                .and_then(|profile| profile.monitors.as_ref())
                .and_then(|monitors| monitors.game_monitor())
                .map(str::to_string)
        } else {
            Some(selector.to_string())
        };
        let monitor = wanted
            .as_deref()
            .and_then(|name| {
                monitors
                    .iter()
                    .find(|monitor| monitor.name == name && !monitor.disabled)
            })
            .or_else(|| {
                monitors.iter().find(|monitor| {
                    !monitor.disabled && monitor.width > 0.0 && monitor.height > 0.0
                })
            });
        match monitor {
            Some(monitor) => (
                monitor.width.round().max(1.0) as u32,
                monitor.height.round().max(1.0) as u32,
            ),
            None => (1920, 1080),
        }
    }

    /// The selected mode's effective widget list for the preview. The mode
    /// default mirrors the profile list; a mode default in a virtual-output
    /// mode also shows the profile's custom widgets, like the core does.
    /// Explicit lists stay exactly as chosen, and "No projector" shows nothing.
    fn preview_names(&self) -> Vec<String> {
        let Some(draft) = self.mode_drafts.get(&self.mode) else {
            return self.widgets.clone();
        };
        if selection_is_off(&draft.selection) {
            return Vec::new();
        }
        let mut names = self.mode_checked_names(&draft.selection);
        if selection_is_default(&draft.selection) {
            for custom in &self.custom {
                let name = custom.name.trim();
                if !name.is_empty() && !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
        names
    }

    /// Approximate target size in projector pixels. Custom widgets are exact
    /// (source rect times zoom); built-ins use the documented 1080p
    /// destinations because the real source rect needs the game window.
    fn preview_widget_size(&self, name: &str) -> (f64, f64) {
        if let Some(custom) = self.custom.iter().find(|custom| custom.name == name) {
            let zoom = self
                .overrides
                .get(name)
                .and_then(|over| over.zoom)
                .or(custom.zoom)
                .unwrap_or([1, 1]);
            let width = custom.src[2].max(1) as f64 * zoom[0].max(1) as f64;
            let height = custom.src[3].max(1) as f64 * zoom[1].max(1) as f64;
            return (width, height);
        }
        approximate_builtin_size(name)
    }

    fn preview_editor(&self, data: &Data, monitors: &[MonitorInfo]) -> ProjectorEditor {
        let monitor = self.preview_monitor(data, monitors);
        let size = (monitor.0 as f64, monitor.1 as f64);
        let mut boxes = Vec::new();
        let mut cascade = 0usize;
        for name in self.preview_names() {
            let widget_size = self.preview_widget_size(&name);
            let target = (widget_size.0.round() as i64, widget_size.1.round() as i64);
            let custom = self.custom.iter().find(|custom| custom.name == name);
            let over = self.overrides.get(&name);
            let anchor = over
                .and_then(|over| over.anchor)
                .or(custom.map(|c| c.anchor));
            let offset = over
                .and_then(|over| over.offset)
                .or(custom.and_then(|c| c.offset));
            let dst = match anchor {
                Some(anchor) => {
                    let placed = projector_editor::anchored_dst(
                        monitor,
                        target,
                        anchor,
                        offset.unwrap_or([0, 0]),
                    );
                    [placed[0] as f64, placed[1] as f64]
                }
                None => {
                    let placed = default_preview_dst(cascade, widget_size, size);
                    cascade += 1;
                    placed
                }
            };
            boxes.push(WidgetBox {
                name,
                dst,
                size: [widget_size.0, widget_size.1],
            });
        }
        ProjectorEditor {
            monitor: size,
            widgets: boxes,
            selected: self.preview_selected.clone(),
            snap: self.preview_snap,
        }
    }

    fn custom_card(&self) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        if self.custom.is_empty() {
            list = list.push(t_muted("No custom widgets yet."));
        }
        for custom in &self.custom {
            list = list.push(
                row![
                    column![
                        text(custom.name.clone()).size(15),
                        t_muted(format!(
                            "src {} · anchor {}",
                            rect_text(Some(custom.src)),
                            AnchorChoice::from_anchor(Some(custom.anchor))
                        ))
                        .size(11),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    edit_button(
                        "Load this custom widget into the form.",
                        Message::CustomEdit(custom.name.clone()),
                    ),
                    delete_button(
                        "Remove this custom widget from the draft.",
                        Message::CustomDelete(custom.name.clone()),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        card(
            column![
                text("Custom widgets").size(17),
                t_muted("Extra widgets with their own source rect and place.").size(12),
                list,
                column![
                    row![
                        column![
                            t_muted("Name"),
                            text_input("e.g. clock", &self.custom_form.name)
                                .on_input(Message::CustomName)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Source rect (x,y,w,h)"),
                            text_input("0, 0, 50, 20", &self.custom_form.src)
                                .on_input(Message::CustomSrc)
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("Anchor"),
                            pick_list(
                                AnchorChoice::ALL,
                                Some(self.custom_form.anchor),
                                Message::CustomAnchor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                        column![
                            t_muted("Offset (x,y, optional)"),
                            text_input("10, 10", &self.custom_form.offset)
                                .on_input(Message::CustomOffset)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Zoom (x,y, optional)"),
                            text_input("4, 4", &self.custom_form.zoom)
                                .on_input(Message::CustomZoom)
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("EyeZoom columns (optional)"),
                            text_input("12", &self.custom_form.overlay_width)
                                .on_input(Message::CustomOverlayWidth)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Pointer"),
                            pick_list(
                                CursorChoice::ALL,
                                Some(self.custom_form.cursor),
                                Message::CustomCursor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        tip(
                            button(text(if self.custom_form.original.is_some() {
                                "Update widget"
                            } else {
                                "Add widget"
                            }))
                            .on_press(Message::CustomSave)
                            .style(style::secondary_button),
                            "Change the draft; the Save projector settings button writes it.",
                        ),
                        button(text("New widget"))
                            .on_press(Message::CustomNew)
                            .style(style::secondary_button),
                    ]
                    .spacing(8),
                ]
                .spacing(8),
            ]
            .spacing(10),
        )
    }

    fn override_card(&self, available: Vec<String>) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        if self.overrides.is_empty() {
            list = list.push(t_muted("No overrides yet."));
        }
        for (name, over) in &self.overrides {
            list = list.push(
                row![
                    column![
                        text(name.clone()).size(15),
                        t_muted(override_summary(over)).size(11),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    edit_button(
                        "Load this override into the form.",
                        Message::OverrideSelect(name.clone()),
                    ),
                    delete_button(
                        "Remove this override from the draft.",
                        Message::OverrideDelete(name.clone()),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        card(
            column![
                text("Widget overrides").size(17),
                t_muted(
                    "Taste overrides for one widget: source rect, anchor, offset, zoom, \
                     EyeZoom columns and the pointer.",
                )
                .size(12),
                list,
                column![
                    column![
                        t_muted("Widget"),
                        pick_list(
                            available,
                            Some(self.override_widget.clone()),
                            Message::OverrideSelect,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                    row![
                        column![
                            t_muted("Source rect (x,y,w,h, optional)"),
                            text_input("14, 38, 23, 7", &self.override_form.src)
                                .on_input(Message::OverrideSrc)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Anchor"),
                            pick_list(
                                AnchorChoice::ALL,
                                Some(self.override_form.anchor),
                                Message::OverrideAnchor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("Offset (x,y, optional)"),
                            text_input("360, 0", &self.override_form.offset)
                                .on_input(Message::OverrideOffset)
                        ]
                        .spacing(4),
                        column![
                            t_muted("Zoom (x,y, optional)"),
                            text_input("1, 2", &self.override_form.zoom)
                                .on_input(Message::OverrideZoom)
                        ]
                        .spacing(4),
                        column![
                            t_muted("EyeZoom columns (optional)"),
                            text_input("12", &self.override_form.overlay_width)
                                .on_input(Message::OverrideOverlayWidth)
                        ]
                        .spacing(4),
                    ]
                    .spacing(10),
                    row![
                        column![
                            t_muted("Pointer"),
                            pick_list(
                                CursorChoice::ALL,
                                Some(self.override_form.cursor),
                                Message::OverrideCursor,
                            )
                            .style(style::dropdown)
                            .menu_style(style::dropdown_menu),
                        ]
                        .spacing(4),
                        tip(
                            button(text("Apply override"))
                                .on_press(Message::OverrideSave)
                                .style(style::secondary_button),
                            "Change the draft; the Save projector settings button writes it.",
                        ),
                        tip(
                            button(text("Remove override"))
                                .on_press(Message::OverrideDelete(self.override_widget.clone(),))
                                .style(style::danger_button),
                            "Remove this widget's override from the draft.",
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
            ]
            .spacing(10),
        )
    }

    fn mode_card(&self, data: &Data) -> Element<'_, Message> {
        if self.mode_drafts.is_empty() {
            return card(
                column![
                    text("Mode").size(17),
                    t_muted("No modes configured yet. Add a mode on the Modes tab first.").size(12),
                ]
                .spacing(10),
            );
        }
        let modes: Vec<String> = self.mode_drafts.keys().cloned().collect();
        let Some(draft) = self.mode_drafts.get(&self.mode) else {
            return card(text("Mode").size(17));
        };
        let checked = self.mode_checked_names(&draft.selection);
        let summary = selection_summary(&draft.selection);
        let toggle = button(
            row![
                text(summary).size(14),
                space::horizontal(),
                text(if self.mode_open { "▴" } else { "▾" }).size(14),
            ]
            .align_y(Alignment::Center),
        )
        .on_press(Message::ModeToggle)
        .style(style::secondary_button)
        .width(Length::Fill);

        let mut list = column![
            checkbox(selection_is_default(&draft.selection))
                .label("Mode default (use the profile widget list)")
                .on_toggle(|_| Message::ModeDefault),
            checkbox(selection_is_off(&draft.selection))
                .label("No projector for this mode")
                .on_toggle(|_| Message::ModeNone),
        ]
        .spacing(6)
        .width(Length::Fill);
        for name in self.available_widgets() {
            let selected = checked.iter().any(|known| known == &name);
            let label = name.clone();
            list = list.push(
                checkbox(selected)
                    .label(label.clone())
                    .on_toggle(move |selected| Message::ModeWidget {
                        name: label.clone(),
                        selected,
                    }),
            );
        }

        let preset_state = self.mode_preset_state(draft);
        let mut preset_row = row![].spacing(8).align_y(Alignment::Center);
        for preset in &PROJECTOR_PRESETS {
            preset_row = preset_row.push(
                button(text(preset.name))
                    .on_press(Message::PresetSelected(preset.name.to_string()))
                    .style(style::secondary_button),
            );
        }
        if self.matching_preset(draft).is_none() {
            preset_row = preset_row.push(
                button(text("Save as custom layout"))
                    .on_press(Message::SaveAsCustom)
                    .style(style::secondary_button),
            );
        }

        let virtual_output = self.draft_virtual_output(draft);
        let effective_size = data
            .config
            .as_ref()
            .and_then(|profile| {
                profile
                    .mode_switch
                    .modes
                    .get(&self.mode)
                    .and_then(|mode| mode.size.as_deref())
                    .or(profile.mode_switch.default.size.as_deref())
            })
            .map(str::trim)
            .unwrap_or("");
        let virtual_note = if !virtual_output {
            "Off: the game stays on its physical monitor."
        } else if effective_size.is_empty() {
            "A virtual output needs a pixel size. Set a size on the Modes tab."
        } else if effective_size == "fullscreen" {
            "A virtual output cannot use a fullscreen size. Set a pixel size on the Modes tab."
        } else {
            "On: the game moves to a headless output exactly the mode size, so the projector \
             can show the whole window (F3 HUD above and below)."
        };
        let inheritance = match draft.virtual_output {
            None => format!(
                "Inherits modeSwitch.default.virtualOutput (currently {}).",
                if self.default_virtual_output {
                    "on"
                } else {
                    "off"
                }
            ),
            Some(_) => "Overrides modeSwitch.default.virtualOutput for this mode.".to_string(),
        };

        let mut fields = column![
            t_muted(
                "The mode is the main object: choose it first, then edit exactly this mode. \
                 Monitor, FPS and background stay global.",
            )
            .size(11),
            row![
                column![
                    t_muted("Mode"),
                    pick_list(modes, Some(self.mode.clone()), Message::ModeSelected)
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                column![t_muted("Widgets"), toggle].spacing(4),
            ]
            .spacing(10),
            t_muted(format!("State: {preset_state}")).size(12),
            preset_row,
            t_muted(
                "Presets are built-in and read-only templates. Changing widgets, layout or \
                 virtual output marks the mode Custom without modifying the template.",
            )
            .size(11),
        ]
        .spacing(8);
        if self.mode_open {
            fields = fields.push(
                container(list)
                    .padding(8)
                    .width(Length::Fill)
                    .style(style::inset),
            );
        }
        if draft.dirty {
            fields = fields.push(t_warn("Unsaved changes for this mode.").size(11));
        }
        fields = fields.push(
            t_muted(
                "Mode default shows all enabled widgets on a virtual output, nothing otherwise. \
                 A list replaces that list for this mode; \"No projector\" hides it.",
            )
            .size(11),
        );
        fields = fields.push(
            checkbox(virtual_output)
                .label("Run on a virtual output")
                .on_toggle(Message::ModeVirtualOutput),
        );
        fields = fields.push(t_muted(inheritance).size(11));
        fields = fields.push(t_muted(virtual_note).size(11));
        fields = fields.push(t_muted("Projector layout"));
        fields = fields.push(
            pick_list(
                ProjectorLayout::ALL,
                Some(draft.layout),
                Message::ModeLayout,
            )
            .width(Length::Fill)
            .style(style::dropdown)
            .menu_style(style::dropdown_menu),
        );
        fields = fields.push(
            t_muted(
                "Where the widgets go. Auto: left and right when the middle is narrower than \
                 the monitor, above and below otherwise. Left and right / Above and below: \
                 force that side. The middle is the game window when it is on the projector \
                 monitor, otherwise the game band (virtual output); without one the whole \
                 monitor is free.",
            )
            .size(11),
        );

        card(
            column![
                text("Mode").size(17),
                t_muted("Widgets, virtual output and layout for the selected mode.").size(12),
                fields,
            ]
            .spacing(10),
        )
    }
}

/// Approximate on-projector size (pixels) of a built-in widget at its default
/// zoom. These match the documented 1080p destinations in `docs/CONFIG.md`.
/// They only shape the preview; the core still computes the real rects from the
/// game window.
fn approximate_builtin_size(name: &str) -> (f64, f64) {
    match name {
        "game" => (384.0, 1080.0),
        "eyeZoom" => (616.0, 810.0),
        "pie" => (319.0, 338.0),
        "piePercent" => (88.0, 248.0),
        "eCounter" => (184.0, 56.0),
        "cCounter" => (376.0, 56.0),
        "coords" => (424.0, 38.0),
        _ => (160.0, 60.0),
    }
}

/// A cascade around the monitor centre for widgets that have no anchor yet.
/// They all start centred and step down-right so every box is reachable; the
/// first drag replaces the cascade with a real anchor and offset.
fn default_preview_dst(index: usize, size: (f64, f64), monitor: (f64, f64)) -> [f64; 2] {
    let step = (24.0 * monitor.1 / 1080.0).max(6.0);
    let base_x = (monitor.0 - size.0) / 2.0;
    let base_y = (monitor.1 - size.1) / 2.0;
    let shift = index as f64 * step;
    let max_x = (monitor.0 - size.0).max(0.0);
    let max_y = (monitor.1 - size.1).max(0.0);
    [
        (base_x + shift).clamp(0.0, max_x),
        (base_y + shift).clamp(0.0, max_y),
    ]
}

fn modal_layer<'a>(content: Element<'a, Message>, close: Message) -> Element<'a, Message> {
    let scrim: Element<'a, Message> = button(text(""))
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(close)
        .style(style::scrim)
        .into();
    let layer: Element<'a, Message> = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    Stack::with_children([scrim, layer])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn picker_card(picker: &BackgroundPicker) -> Element<'_, Message> {
    let mut list = column![].spacing(4);
    for entry in &picker.entries {
        let label = if entry.is_dir {
            format!("{}/", entry.name)
        } else {
            entry.name.clone()
        };
        let message = if entry.is_dir {
            Message::PickerDirectory(entry.path.clone())
        } else {
            Message::PickerFile(entry.path.clone())
        };
        let style_fn = if entry.is_dir {
            style::tab_button
        } else {
            style::secondary_button
        };
        list = list.push(
            button(text(label))
                .width(Length::Fill)
                .padding(6)
                .on_press(message)
                .style(style_fn),
        );
    }
    if picker.entries.is_empty() {
        list = list.push(t_muted("No PNG files or folders"));
    }
    let listing = scrollable(list)
        .height(Length::Fixed(260.0))
        .width(Length::Fill);

    let mut body = column![
        text("Choose a background image (PNG)").size(18),
        row![
            button(text("Up"))
                .on_press(Message::PickerUp)
                .style(style::secondary_button),
            button(text("Home"))
                .on_press(Message::PickerHome)
                .style(style::secondary_button),
            t_muted(picker.dir.display().to_string()).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        container(listing)
            .padding(8)
            .width(Length::Fill)
            .style(style::inset),
        t_muted("Only .png files are listed.").size(11),
    ]
    .spacing(10);
    if let Some(error) = &picker.error {
        body = body.push(t_danger(error.clone()).size(11));
    }
    body = body.push(
        button(text("Cancel"))
            .on_press(Message::PickerCancel)
            .style(style::secondary_button),
    );

    container(body)
        .padding(18)
        .width(Length::Fixed(620.0))
        .style(style::card)
        .into()
}

fn override_summary(over: &WidgetOverride) -> String {
    let mut parts = Vec::new();
    if let Some(src) = over.src {
        parts.push(format!("src {}", rect_text(Some(src))));
    }
    if let Some(anchor) = over.anchor {
        parts.push(format!(
            "anchor {}",
            AnchorChoice::from_anchor(Some(anchor))
        ));
    }
    if let Some(offset) = over.offset {
        parts.push(format!("offset {}", pair_text(Some(offset))));
    }
    if let Some(zoom) = over.zoom {
        parts.push(format!("zoom {}", zoom_text(Some(zoom))));
    }
    if let Some(width) = over.overlay_width {
        parts.push(format!("columns {width}"));
    }
    if let Some(cursor) = over.cursor {
        parts.push(format!(
            "pointer {}",
            if cursor { "included" } else { "excluded" }
        ));
    }
    if parts.is_empty() {
        "no fields set".to_string()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyprmcsr_core::config::{ModeConfig, ModeSwitch};

    fn profile_with_modes(modes: &[(&str, ModeConfig)]) -> Profile {
        Profile {
            mode_switch: ModeSwitch {
                modes: modes
                    .iter()
                    .map(|(name, mode)| (name.to_string(), mode.clone()))
                    .collect(),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        }
    }

    fn data_with(profile: Profile) -> Data {
        Data {
            config: Some(profile),
            ..Data::default()
        }
    }

    fn custom_widget(name: &str) -> CustomWidget {
        CustomWidget {
            name: name.to_string(),
            src: [0, 0, 50, 20],
            anchor: ProjectorAnchor::TopLeft,
            offset: None,
            zoom: None,
            cursor: None,
            overlay_width: None,
            extra: BTreeMap::new(),
        }
    }

    fn save(tab: &mut Tab, data: &mut Data) -> Shared {
        let mut shared = Shared::default();
        let _ = tab.update(Message::Save, data, &mut shared);
        shared
    }

    #[test]
    fn an_absent_block_loads_as_the_enabled_defaults() {
        let profile = profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..ModeConfig::default()
            },
        )]);
        let data = data_with(profile);
        let mut tab = Tab::default();

        tab.sync(&data.config);

        assert!(tab.enabled);
        assert_eq!(tab.monitor, "game");
        assert_eq!(tab.widgets, default_widgets());
        assert_eq!(tab.fps, "");
        assert_eq!(tab.mode, "boat");
        assert!(!tab.had_block);
    }

    #[test]
    fn toggling_off_keeps_the_rest_of_the_projector_block() {
        let projector = ProjectorConfig {
            monitor: Some("DP-2".into()),
            fps: Some(144),
            widgets: vec!["game".into(), "clock".into()],
            overrides: BTreeMap::from([(
                "pie".to_string(),
                WidgetOverride {
                    src: Some([14, 38, 23, 7]),
                    ..WidgetOverride::default()
                },
            )]),
            custom: vec![custom_widget("clock")],
            background: None,
            extra: BTreeMap::new(),
        };
        let mut data = data_with(Profile {
            projector: Some(projector),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(tab.enabled);

        let _ = tab.update(Message::Toggle(false), &mut data, &mut Shared::default());
        assert!(!tab.enabled);
        assert!(tab.widgets.is_empty());

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        let projector = data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .expect("the block stays");
        assert!(projector.widgets.is_empty());
        assert_eq!(projector.monitor.as_deref(), Some("DP-2"));
        assert_eq!(projector.fps, Some(144));
        assert_eq!(projector.custom.len(), 1);
        assert!(projector.overrides.contains_key("pie"));
    }

    #[test]
    fn toggling_back_on_restores_the_remembered_widgets() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                widgets: vec!["game".into(), "coords".into()],
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(Message::Toggle(false), &mut data, &mut shared);
        let _ = tab.update(Message::Toggle(true), &mut data, &mut shared);

        assert!(tab.enabled);
        assert_eq!(tab.widgets, ["game", "coords"]);
    }

    #[test]
    fn the_off_toggle_is_unsaved_until_the_profile_is_saved() {
        let mut data = data_with(Profile::default());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(!tab.toggle_unsaved(&data));

        let _ = tab.update(Message::Toggle(false), &mut data, &mut Shared::default());
        assert!(tab.toggle_unsaved(&data));

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        assert!(!tab.toggle_unsaved(&data));
    }

    #[test]
    fn saving_defaults_without_a_block_leaves_it_absent() {
        let mut data = data_with(Profile::default());
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        assert!(data.config.as_ref().unwrap().projector.is_none());
    }

    #[test]
    fn saving_an_explicit_default_block_keeps_the_block() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig::default()),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().projector,
            Some(ProjectorConfig::default())
        );
    }

    #[test]
    fn an_existing_projector_block_and_mode_selections_round_trip() {
        let mut modes = BTreeMap::new();
        modes.insert(
            "boat".to_string(),
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                projector: Some(ProjectorSelection::Widgets(vec![
                    "game".into(),
                    "eyeZoom".into(),
                ])),
                projector_layout: Some(ProjectorLayout::LeftRight),
                ..ModeConfig::default()
            },
        );
        modes.insert(
            "tall".to_string(),
            ModeConfig {
                size: Some("350x750".into()),
                projector: Some(ProjectorSelection::Off(false)),
                ..ModeConfig::default()
            },
        );
        let profile = Profile {
            projector: Some(ProjectorConfig {
                monitor: Some("DP-2".into()),
                fps: Some(144),
                background: Some("/home/player/pictures/projector.png".into()),
                widgets: vec!["game".into(), "eyeZoom".into()],
                overrides: BTreeMap::from([(
                    "pie".to_string(),
                    WidgetOverride {
                        src: Some([14, 38, 23, 7]),
                        extra: BTreeMap::from([("note".to_string(), serde_json::json!("keep"))]),
                        ..WidgetOverride::default()
                    },
                )]),
                custom: vec![custom_widget("clock")],
                extra: BTreeMap::from([("future".to_string(), serde_json::json!(1))]),
            }),
            mode_switch: ModeSwitch {
                modes,
                ..ModeSwitch::default()
            },
            ..Profile::default()
        };
        let before = serde_json::to_value(&profile).unwrap();
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let after = serde_json::to_value(data.config.as_ref().unwrap()).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn a_mode_selection_is_only_saved_for_the_changed_mode() {
        let mut modes = BTreeMap::new();
        modes.insert(
            "boat".to_string(),
            ModeConfig {
                size: Some("384x16384".into()),
                projector: Some(ProjectorSelection::Widgets(vec!["game".into()])),
                ..ModeConfig::default()
            },
        );
        modes.insert(
            "tall".to_string(),
            ModeConfig {
                size: Some("350x750".into()),
                ..ModeConfig::default()
            },
        );
        let mut data = data_with(Profile {
            mode_switch: ModeSwitch {
                modes,
                ..ModeSwitch::default()
            },
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(Message::ModeSelected("tall".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeNone, &mut data, &mut shared);
        let _ = tab.update(
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let profile = data.config.as_ref().unwrap();
        assert_eq!(
            profile.mode_switch.modes["boat"].projector,
            Some(ProjectorSelection::Widgets(vec!["game".into()]))
        );
        assert_eq!(
            profile.mode_switch.modes["tall"].projector,
            Some(ProjectorSelection::Off(false))
        );
        assert_eq!(
            profile.mode_switch.modes["tall"].projector_layout,
            Some(ProjectorLayout::AboveBelow)
        );
    }

    #[test]
    fn unchecking_every_mode_widget_means_no_projector() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        for name in default_widgets() {
            let _ = tab.update(
                Message::ModeWidget {
                    name,
                    selected: false,
                },
                &mut data,
                &mut shared,
            );
        }
        assert_eq!(tab.mode_drafts["boat"].selection, NO_PROJECTOR);

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].projector,
            Some(ProjectorSelection::Off(false))
        );
    }

    #[test]
    fn deleting_a_custom_widget_removes_its_references() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                widgets: vec!["game".into(), "clock".into()],
                overrides: BTreeMap::from([("clock".to_string(), WidgetOverride::default())]),
                custom: vec![custom_widget("clock")],
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::CustomDelete("clock".into()),
            &mut data,
            &mut shared,
        );

        assert!(tab.custom.is_empty());
        assert_eq!(tab.widgets, ["game"]);
        assert!(tab.overrides.is_empty());
        assert!(!tab.last_widgets.iter().any(|name| name == "clock"));

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let projector = data.config.as_ref().unwrap().projector.as_ref().unwrap();
        assert!(projector.custom.is_empty());
        assert_eq!(projector.widgets, ["game"]);
        assert!(projector.overrides.is_empty());
    }

    #[test]
    fn saving_an_override_keeps_its_unknown_fields() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                overrides: BTreeMap::from([(
                    "pie".to_string(),
                    WidgetOverride {
                        src: Some([14, 38, 23, 7]),
                        extra: BTreeMap::from([("note".to_string(), serde_json::json!("keep"))]),
                        ..WidgetOverride::default()
                    },
                )]),
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::OverrideSelect("pie".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::OverrideSrc("1, 2, 3, 4".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OverrideSave, &mut data, &mut shared);

        assert_eq!(tab.overrides["pie"].src, Some([1, 2, 3, 4]));
        assert_eq!(
            tab.overrides["pie"].extra.get("note"),
            Some(&serde_json::json!("keep"))
        );

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let over = &data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .unwrap()
            .overrides["pie"];
        assert_eq!(over.src, Some([1, 2, 3, 4]));
        assert_eq!(over.extra.get("note"), Some(&serde_json::json!("keep")));
    }

    #[test]
    fn renaming_a_custom_widget_moves_its_references() {
        let mut data = data_with(Profile::default());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        tab.custom_form = CustomWidgetForm {
            name: "clock".into(),
            src: "0, 0, 50, 20".into(),
            ..CustomWidgetForm::default()
        };
        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);
        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(tab.custom.len(), 1);

        let _ = tab.update(
            Message::Widget {
                name: "clock".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::OverrideSelect("clock".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::OverrideSrc("0, 0, 50, 20".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::OverrideSave, &mut data, &mut shared);

        tab.custom_form = CustomWidgetForm {
            original: Some("clock".into()),
            name: "timer".into(),
            src: "0, 0, 50, 20".into(),
            ..CustomWidgetForm::default()
        };
        let _ = tab.update(Message::CustomSave, &mut data, &mut shared);

        assert!(shared.error_text().is_empty(), "{}", shared.error_text());
        assert_eq!(tab.custom[0].name, "timer");
        assert!(tab.widgets.iter().any(|name| name == "timer"));
        assert!(!tab.widgets.iter().any(|name| name == "clock"));
        assert!(tab.overrides.contains_key("timer"));
        assert!(!tab.overrides.contains_key("clock"));
        assert_eq!(tab.override_widget, "timer");
    }

    #[test]
    fn dragging_a_widget_only_changes_anchor_and_offset() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                overrides: BTreeMap::from([(
                    "pie".to_string(),
                    WidgetOverride {
                        src: Some([14, 38, 23, 7]),
                        zoom: Some([1, 2]),
                        cursor: Some(true),
                        overlay_width: Some(12),
                        extra: BTreeMap::from([("note".to_string(), serde_json::json!("keep"))]),
                        ..WidgetOverride::default()
                    },
                )]),
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::PreviewDrag {
                name: "pie".into(),
                anchor: ProjectorAnchor::BottomRight,
                offset: [10, 20],
            },
            &mut data,
            &mut shared,
        );

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let over = &data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .unwrap()
            .overrides["pie"];
        assert_eq!(over.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(over.offset, Some([10, 20]));
        assert_eq!(over.src, Some([14, 38, 23, 7]));
        assert_eq!(over.zoom, Some([1, 2]));
        assert_eq!(over.cursor, Some(true));
        assert_eq!(over.overlay_width, Some(12));
        assert_eq!(over.extra.get("note"), Some(&serde_json::json!("keep")));
    }

    #[test]
    fn dragging_an_unpositioned_widget_creates_a_position_override() {
        let mut data = data_with(Profile::default());
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::PreviewDrag {
                name: "eCounter".into(),
                anchor: ProjectorAnchor::TopRight,
                offset: [0, 24],
            },
            &mut data,
            &mut shared,
        );

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let over = &data
            .config
            .as_ref()
            .unwrap()
            .projector
            .as_ref()
            .unwrap()
            .overrides["eCounter"];
        assert_eq!(over.anchor, Some(ProjectorAnchor::TopRight));
        assert_eq!(over.offset, Some([0, 24]));
        assert_eq!(over.src, None);
        assert_eq!(over.zoom, None);
    }

    #[test]
    fn the_preview_monitor_uses_the_selected_output_resolution() {
        let monitors = vec![MonitorInfo {
            name: "DP-2".into(),
            width: 2560.0,
            height: 1440.0,
            ..MonitorInfo::default()
        }];
        let data = data_with(Profile::default());
        let tab = Tab {
            monitor: "DP-2".into(),
            ..Tab::default()
        };

        assert_eq!(tab.preview_monitor(&data, &monitors), (2560, 1440));
    }

    #[test]
    fn a_custom_widget_is_previewed_at_its_own_source_size() {
        let data = data_with(Profile {
            projector: Some(ProjectorConfig {
                custom: vec![CustomWidget {
                    zoom: Some([2, 3]),
                    ..custom_widget("clock")
                }],
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);

        // custom_widget("clock") uses src [0, 0, 50, 20].
        assert_eq!(tab.preview_widget_size("clock"), (100.0, 60.0));
    }

    #[test]
    fn the_virtual_output_is_edited_per_mode_in_the_projector_tab() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();
        assert_eq!(tab.mode_drafts["boat"].virtual_output, None);

        let _ = tab.update(Message::ModeVirtualOutput(true), &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(true));

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            Some(true)
        );
    }

    #[test]
    fn a_mode_inherits_the_default_virtual_output_without_a_key() {
        let mut data = data_with(Profile {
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
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert_eq!(tab.mode_drafts["boat"].virtual_output, None);
        assert!(tab.draft_virtual_output(&tab.mode_drafts["boat"]));

        // Turning it off is an explicit deviation from the default.
        let _ = tab.update(Message::ModeVirtualOutput(false), &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(false));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            Some(false)
        );

        // Turning it back on matches the default again, so no key is written.
        let _ = tab.update(Message::ModeVirtualOutput(true), &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, None);
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            None
        );
    }

    #[test]
    fn a_virtual_output_needs_a_pixel_size() {
        let mut data = data_with(profile_with_modes(&[(
            "full",
            ModeConfig {
                size: Some("fullscreen".into()),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(Message::ModeVirtualOutput(true), &mut data, &mut shared);
        let shared = save(&mut tab, &mut data);

        assert!(
            shared.error_text().contains("virtual output"),
            "{}",
            shared.error_text()
        );
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["full"].virtual_output,
            None
        );
    }

    #[test]
    fn a_builtin_preset_is_a_read_only_template() {
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        assert_eq!(
            tab.mode_preset_state(&tab.mode_drafts["boat"]),
            "Template: Boat Eye"
        );

        let _ = tab.update(
            Message::ModeWidget {
                name: "coords".into(),
                selected: true,
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.mode_preset_state(&tab.mode_drafts["boat"]),
            "Custom (based on Boat Eye)"
        );

        // The template itself never changes.
        let boat_eye = PROJECTOR_PRESETS
            .iter()
            .find(|preset| preset.name == "Boat Eye")
            .expect("Boat Eye preset");
        assert!(boat_eye.widgets.is_none());
        assert!(boat_eye.virtual_output);
    }

    #[test]
    fn save_as_custom_writes_the_mode_and_keeps_the_template() {
        let defaults = default_widgets();
        let mut data = data_with(profile_with_modes(&[(
            "boat",
            ModeConfig {
                size: Some("384x16384".into()),
                virtual_output: Some(true),
                ..ModeConfig::default()
            },
        )]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(Message::SaveAsCustom, &mut data, &mut shared);

        assert!(shared.busy, "{}", shared.error_text());
        let mode = &data.config.as_ref().unwrap().mode_switch.modes["boat"];
        assert_eq!(
            mode.projector,
            Some(ProjectorSelection::Widgets(defaults.clone()))
        );
        assert_eq!(mode.virtual_output, Some(true));
        // The built-in template is still the same read-only default.
        assert!(
            PROJECTOR_PRESETS
                .iter()
                .find(|preset| preset.name == "Boat Eye")
                .is_some_and(|preset| preset.widgets.is_none())
        );
    }

    #[test]
    fn the_preview_follows_the_selected_mode() {
        let data = data_with(Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([
                    (
                        "boat".to_string(),
                        ModeConfig {
                            size: Some("384x16384".into()),
                            virtual_output: Some(true),
                            ..ModeConfig::default()
                        },
                    ),
                    (
                        "tall".to_string(),
                        ModeConfig {
                            size: Some("350x750".into()),
                            projector: Some(ProjectorSelection::Widgets(vec![
                                "game".into(),
                                "eCounter".into(),
                            ])),
                            ..ModeConfig::default()
                        },
                    ),
                ]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);

        tab.mode = "tall".into();
        assert_eq!(tab.preview_names(), ["game", "eCounter"]);

        tab.mode = "boat".into();
        assert_eq!(tab.preview_names(), default_widgets());
    }

    #[test]
    fn switching_modes_keeps_unsaved_per_mode_edits() {
        let mut data = data_with(Profile {
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([
                    (
                        "boat".to_string(),
                        ModeConfig {
                            size: Some("384x16384".into()),
                            ..ModeConfig::default()
                        },
                    ),
                    (
                        "tall".to_string(),
                        ModeConfig {
                            size: Some("350x750".into()),
                            ..ModeConfig::default()
                        },
                    ),
                ]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(
            Message::ModeLayout(ProjectorLayout::AboveBelow),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::ModeSelected("tall".into()), &mut data, &mut shared);
        let _ = tab.update(Message::ModeVirtualOutput(true), &mut data, &mut shared);

        assert!(tab.mode_drafts["boat"].dirty);
        assert!(tab.mode_drafts["tall"].dirty);
        assert_eq!(tab.mode_drafts["boat"].layout, ProjectorLayout::AboveBelow);
        assert_eq!(tab.mode_drafts["tall"].virtual_output, Some(true));

        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let modes = &data.config.as_ref().unwrap().mode_switch.modes;
        assert_eq!(
            modes["boat"].projector_layout,
            Some(ProjectorLayout::AboveBelow)
        );
        assert_eq!(modes["tall"].virtual_output, Some(true));
    }
}
