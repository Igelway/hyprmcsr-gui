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
    CustomWidget, ModeConfig, ModeProjector, Profile, ProjectorAnchor, ProjectorConfig,
    ProjectorLayout, ProjectorSelection, ProjectorWidget,
};
use hyprmcsr_core::protocol::MonitorInfo;

fn widget(name: &str) -> ProjectorWidget {
    ProjectorWidget {
        name: name.to_string(),
        ..ProjectorWidget::default()
    }
}

/// A built-in, read-only starting point for a mode's projector setup. Presets
/// are a GUI convenience over the per-mode fields; they add no config key.
#[derive(Debug, Clone, Copy)]
struct ProjectorPreset {
    name: &'static str,
    widgets: &'static [&'static str],
    layout: ProjectorLayout,
    virtual_output: bool,
}

const PROJECTOR_PRESETS: [ProjectorPreset; 4] = [
    ProjectorPreset {
        name: "Default",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Boat Eye",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::Auto,
        virtual_output: true,
    },
    ProjectorPreset {
        name: "Tall",
        widgets: &hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS,
        layout: ProjectorLayout::LeftRight,
        virtual_output: false,
    },
    ProjectorPreset {
        name: "Compact",
        widgets: &["eCounter", "pie", "piePercent"],
        layout: ProjectorLayout::Auto,
        virtual_output: false,
    },
];

fn preset_matches(draft: &ModeDraft, virtual_output: bool) -> Option<&'static str> {
    PROJECTOR_PRESETS
        .iter()
        .find(|preset| {
            let names: Vec<String> = preset.widgets.iter().map(|name| name.to_string()).collect();
            draft
                .widgets
                .iter()
                .map(|widget| widget.name.clone())
                .eq(names)
                && draft.layout == preset.layout
                && virtual_output == preset.virtual_output
        })
        .map(|preset| preset.name)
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

fn sort_widgets(order: &[String], names: &mut [ProjectorWidget]) {
    names.sort_by_key(|known| {
        order
            .iter()
            .position(|candidate| candidate == &known.name)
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
pub struct WidgetDetailForm {
    pub src: String,
    pub anchor: AnchorChoice,
    pub offset: String,
    pub zoom: String,
    pub cursor: CursorChoice,
    pub overlay_width: String,
}

#[derive(Debug, Clone, Default)]
pub struct ModeDraft {
    pub widgets: Vec<ProjectorWidget>,
    pub custom: Vec<CustomWidget>,
    pub background: String,
    pub layout: ProjectorLayout,
    /// `None` inherits `modeSwitch.default.virtualOutput`; `Some` is an
    /// explicit deviation that is written to the mode.
    pub virtual_output: Option<bool>,
    pub base_preset: Option<String>,
    pub dirty: bool,
    pub extra: BTreeMap<String, Value>,
}

impl ModeDraft {
    fn from_mode(profile: &Profile, name: &str, mode: &ModeConfig) -> Self {
        let (widgets, custom, background, extra) = match mode.projector.as_ref() {
            Some(ProjectorSelection::Setup(setup)) => (
                setup.widgets.clone(),
                setup.custom.clone(),
                setup.background.clone().unwrap_or_default(),
                setup.extra.clone(),
            ),
            Some(ProjectorSelection::Off(_)) => {
                (Vec::new(), Vec::new(), String::new(), BTreeMap::new())
            }
            Some(ProjectorSelection::Widgets(_)) | None => match profile.projector_setup(name) {
                Some(setup) => (
                    setup.widgets,
                    setup.custom,
                    setup.background.unwrap_or_default(),
                    setup.extra,
                ),
                None => (Vec::new(), Vec::new(), String::new(), BTreeMap::new()),
            },
        };
        Self {
            widgets,
            custom,
            background,
            layout: mode.projector_layout.unwrap_or_default(),
            virtual_output: mode.virtual_output,
            base_preset: None,
            dirty: false,
            extra,
        }
    }

    fn widget_names(&self) -> Vec<String> {
        self.widgets
            .iter()
            .map(|widget| widget.name.clone())
            .collect()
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
}

pub struct Tab {
    pub enabled: bool,
    pub monitor: String,
    pub fps: String,
    picker: Option<BackgroundPicker>,
    had_block: bool,
    global_extra: BTreeMap<String, Value>,
    custom_form: CustomWidgetForm,
    detail_widget: String,
    detail_form: WidgetDetailForm,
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
            picker: None,
            had_block: false,
            global_extra: BTreeMap::new(),
            custom_form: CustomWidgetForm::default(),
            detail_widget: String::new(),
            detail_form: WidgetDetailForm::default(),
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
    ModeSelected(String),
    ModeToggle,
    ModeWidget {
        name: String,
        selected: bool,
    },
    ModeLayout(ProjectorLayout),
    ModeVirtualOutput(bool),
    PresetSelected(String),
    SaveAsCustom,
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
    DetailSelect(String),
    DetailSrc(String),
    DetailAnchor(AnchorChoice),
    DetailOffset(String),
    DetailZoom(String),
    DetailCursor(CursorChoice),
    DetailOverlayWidth(String),
    DetailSave,
    DetailReset,
    PreviewSelect(String),
    PreviewDrag {
        name: String,
        anchor: ProjectorAnchor,
        offset: [i32; 2],
    },
    PreviewSnap(bool),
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
        self.global_extra = settings.extra.clone();
        self.picker = None;
        self.custom_form = CustomWidgetForm::default();
        self.detail_form = WidgetDetailForm::default();
        self.preview_selected = None;
        self.default_virtual_output = profile.mode_switch.default.virtual_output.unwrap_or(false);
        self.advanced_open = false;
        self.mode_drafts.clear();
        for (name, mode) in &profile.mode_switch.modes {
            let mut draft = ModeDraft::from_mode(profile, name, mode);
            draft.base_preset =
                preset_matches(&draft, self.effective_virtual(&draft)).map(str::to_string);
            self.mode_drafts.insert(name.clone(), draft);
        }
        if !self.mode_drafts.contains_key(&self.mode) {
            self.mode = self.mode_drafts.keys().next().cloned().unwrap_or_default();
        }
        self.enabled = profile.projector_settings().enabled();
        self.select_first_widget();
    }

    fn effective_virtual(&self, draft: &ModeDraft) -> bool {
        draft.virtual_output.unwrap_or(self.default_virtual_output)
    }

    fn active_draft(&self) -> Option<&ModeDraft> {
        self.mode_drafts.get(&self.mode)
    }

    fn active_draft_mut(&mut self) -> Option<&mut ModeDraft> {
        let mode = self.mode.clone();
        self.mode_drafts.get_mut(&mode)
    }

    fn edit_draft(&mut self, edit: impl FnOnce(&mut ModeDraft)) {
        if let Some(draft) = self.active_draft_mut() {
            edit(draft);
            draft.dirty = true;
        }
    }

    fn select_first_widget(&mut self) {
        let first = self
            .active_draft()
            .and_then(|draft| draft.widgets.first())
            .map(|widget| widget.name.clone())
            .unwrap_or_default();
        self.detail_widget = first;
        self.load_detail_form();
    }

    fn load_detail_form(&mut self) {
        let widget = self
            .active_draft()
            .and_then(|draft| draft.widgets.iter().find(|w| w.name == self.detail_widget));
        self.detail_form = match widget {
            Some(widget) => WidgetDetailForm {
                src: rect_text(widget.src),
                anchor: AnchorChoice::from_anchor(widget.anchor),
                offset: pair_text(widget.offset),
                zoom: zoom_text(widget.zoom),
                cursor: CursorChoice::from_option(widget.cursor),
                overlay_width: uint_text(widget.overlay_width),
            },
            None => WidgetDetailForm::default(),
        };
    }

    fn custom_widget_from_form(&self, draft: &ModeDraft) -> Result<CustomWidget, &'static str> {
        let name = self.custom_form.name.trim().to_string();
        if name.is_empty() {
            return Err("The custom widget needs a name.");
        }
        if hyprmcsr_core::projector::BUILTIN_WIDGETS.contains(&name.as_str()) {
            return Err("That name is already a built-in widget.");
        }
        let duplicate = draft.custom.iter().any(|custom| {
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
                draft
                    .custom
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
        self.edit_draft(|draft| {
            if let Some(original) = original
                .as_ref()
                .filter(|original| **original != widget.name)
            {
                for known in &mut draft.widgets {
                    if &known.name == original {
                        known.name = widget.name.clone();
                    }
                }
            }
            match draft.custom.iter().position(|custom| {
                Some(&custom.name) == original.as_ref() || custom.name == widget.name
            }) {
                Some(index) => draft.custom[index] = widget.clone(),
                None => draft.custom.push(widget.clone()),
            }
            if !draft.widgets.iter().any(|known| known.name == widget.name) {
                draft.widgets.push(ProjectorWidget {
                    name: widget.name.clone(),
                    src: Some(widget.src),
                    anchor: Some(widget.anchor),
                    offset: widget.offset,
                    zoom: widget.zoom,
                    overlay_width: widget.overlay_width,
                    cursor: widget.cursor,
                    extra: widget.extra.clone(),
                });
            }
            let order = draft.available_widgets();
            sort_widgets(&order, &mut draft.widgets);
        });
        self.custom_form = CustomWidgetForm::default();
        self.select_first_widget();
    }

    fn delete_custom_widget(&mut self, name: &str) {
        self.edit_draft(|draft| {
            draft.custom.retain(|custom| custom.name != name);
            draft.widgets.retain(|widget| widget.name != name);
        });
        if self.detail_widget == name {
            self.select_first_widget();
        }
        if self.custom_form.original.as_deref() == Some(name) {
            self.custom_form = CustomWidgetForm::default();
        }
    }

    fn save_detail(&mut self) -> Result<(), &'static str> {
        let src = parse_i32_list::<4>(&self.detail_form.src, "Use x,y,w,h (four whole numbers).")?;
        if let Some([_, _, w, h]) = src {
            if w <= 0 || h <= 0 {
                return Err("The source rect needs a positive size.");
            }
        }
        let offset = parse_i32_list::<2>(&self.detail_form.offset, "Use x,y (two whole numbers).")?;
        let zoom = parse_u32_pair(&self.detail_form.zoom)?;
        if let Some([x, y]) = zoom {
            if x == 0 || y == 0 {
                return Err("Zoom must be two integers >= 1.");
            }
        }
        let overlay_width = parse_u32(&self.detail_form.overlay_width)?;
        if overlay_width == Some(0) {
            return Err("EyeZoom columns must be at least 1.");
        }
        let name = self.detail_widget.clone();
        let anchor = self.detail_form.anchor.anchor();
        let cursor = self.detail_form.cursor.cursor();
        self.edit_draft(|draft| {
            if let Some(widget) = draft.widgets.iter_mut().find(|widget| widget.name == name) {
                widget.src = src;
                widget.anchor = anchor;
                widget.offset = offset;
                widget.zoom = zoom;
                widget.overlay_width = overlay_width;
                widget.cursor = cursor;
            }
        });
        Ok(())
    }

    fn toggle_unsaved(&self, data: &Data) -> bool {
        let persisted = data
            .config
            .as_ref()
            .is_some_and(|profile| profile.projector_settings().enabled());
        self.enabled != persisted
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::Toggle(enabled) => {
                self.enabled = enabled;
                if !enabled {
                    self.picker = None;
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
                self.edit_draft(|draft| draft.background = value);
                Task::none()
            }
            Message::BackgroundPick => {
                let current = self
                    .active_draft()
                    .map(|draft| draft.background.clone())
                    .unwrap_or_default();
                self.picker = Some(BackgroundPicker::open(&current));
                Task::none()
            }
            Message::PickerDirectory(path) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(path);
                }
                Task::none()
            }
            Message::PickerFile(path) => {
                let value = path.display().to_string();
                self.edit_draft(|draft| draft.background = value.clone());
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
            Message::ModeSelected(name) => {
                self.mode = name;
                self.mode_open = false;
                self.preview_selected = None;
                self.select_first_widget();
                Task::none()
            }
            Message::ModeToggle => {
                self.mode_open = !self.mode_open;
                Task::none()
            }
            Message::ModeWidget { name, selected } => {
                let order = self
                    .active_draft()
                    .map(ModeDraft::available_widgets)
                    .unwrap_or_default();
                self.edit_draft(|draft| {
                    if selected {
                        if !draft.widgets.iter().any(|known| known.name == name) {
                            draft.widgets.push(widget(&name));
                        }
                    } else {
                        draft.widgets.retain(|known| known.name != name);
                    }
                    sort_widgets(&order, &mut draft.widgets);
                });
                if self.detail_widget.is_empty() || self.detail_widget == name {
                    self.select_first_widget();
                }
                Task::none()
            }
            Message::ModeLayout(layout) => {
                self.edit_draft(|draft| draft.layout = layout);
                Task::none()
            }
            Message::ModeVirtualOutput(on) => {
                let value = (on != self.default_virtual_output).then_some(on);
                self.edit_draft(|draft| draft.virtual_output = value);
                Task::none()
            }
            Message::PresetSelected(name) => {
                let Some(preset) = PROJECTOR_PRESETS.iter().find(|preset| preset.name == name)
                else {
                    return Task::none();
                };
                let default_virtual = self.default_virtual_output;
                self.edit_draft(|draft| {
                    let mut widgets = Vec::new();
                    for name in preset.widgets {
                        if let Some(existing) =
                            draft.widgets.iter().find(|widget| widget.name == *name)
                        {
                            widgets.push(existing.clone());
                        } else {
                            widgets.push(widget(name));
                        }
                    }
                    draft.widgets = widgets;
                    draft.layout = preset.layout;
                    draft.virtual_output =
                        (preset.virtual_output != default_virtual).then_some(preset.virtual_output);
                    draft.base_preset = Some(preset.name.to_string());
                });
                self.select_first_widget();
                Task::none()
            }
            Message::SaveAsCustom => {
                self.edit_draft(|draft| draft.base_preset = None);
                self.save(data, shared)
            }
            Message::CustomNew => {
                self.custom_form = CustomWidgetForm::default();
                Task::none()
            }
            Message::CustomEdit(name) => {
                if let Some(custom) = self
                    .active_draft()
                    .and_then(|draft| draft.custom.iter().find(|custom| custom.name == name))
                {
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
            Message::CustomSave => {
                let Some(draft) = self.active_draft() else {
                    return Task::none();
                };
                match self.custom_widget_from_form(draft) {
                    Ok(widget) => {
                        self.replace_custom_widget(widget);
                        Task::none()
                    }
                    Err(message) => {
                        shared.fail_settings(SettingsTab::Projector, "projector.save", message)
                    }
                }
            }
            Message::CustomDelete(name) => {
                self.delete_custom_widget(&name);
                Task::none()
            }
            Message::DetailSelect(name) => {
                self.detail_widget = name;
                self.load_detail_form();
                Task::none()
            }
            Message::DetailSrc(value) => {
                self.detail_form.src = value;
                Task::none()
            }
            Message::DetailAnchor(value) => {
                self.detail_form.anchor = value;
                Task::none()
            }
            Message::DetailOffset(value) => {
                self.detail_form.offset = value;
                Task::none()
            }
            Message::DetailZoom(value) => {
                self.detail_form.zoom = value;
                Task::none()
            }
            Message::DetailCursor(value) => {
                self.detail_form.cursor = value;
                Task::none()
            }
            Message::DetailOverlayWidth(value) => {
                self.detail_form.overlay_width = value;
                Task::none()
            }
            Message::DetailSave => {
                if let Err(message) = self.save_detail() {
                    return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
                }
                Task::none()
            }
            Message::DetailReset => {
                let name = self.detail_widget.clone();
                self.edit_draft(|draft| {
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        widget.src = None;
                        widget.anchor = None;
                        widget.offset = None;
                        widget.zoom = None;
                        widget.overlay_width = None;
                        widget.cursor = None;
                    }
                });
                self.load_detail_form();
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
                self.edit_draft(|draft| {
                    if let Some(widget) =
                        draft.widgets.iter_mut().find(|widget| widget.name == name)
                    {
                        widget.anchor = Some(anchor);
                        widget.offset = Some(offset);
                    }
                });
                if self.detail_widget == name {
                    self.load_detail_form();
                }
                Task::none()
            }
            Message::PreviewSnap(value) => {
                self.preview_snap = value;
                Task::none()
            }
            Message::AdvancedToggle => {
                self.advanced_open = !self.advanced_open;
                Task::none()
            }
            Message::Save => self.save(data, shared),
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
        if let Some(message) = self.invalid_virtual_output(data) {
            return shared.fail_settings(SettingsTab::Projector, "projector.save", message);
        }
        let monitor = if monitor.is_empty() || monitor.eq_ignore_ascii_case("game") {
            None
        } else {
            Some(monitor.to_string())
        };

        let enabled = self.enabled;
        let config = ProjectorConfig {
            // Only an explicit off is persisted; on removes the key again.
            enabled: (!enabled).then_some(false),
            monitor,
            fps,
            widgets: None,
            background: None,
            overrides: BTreeMap::new(),
            custom: Vec::new(),
            extra: self.global_extra.clone(),
        };
        let had_block = self.had_block;
        let drafts: Vec<(String, ModeDraft)> = self
            .mode_drafts
            .iter()
            .map(|(name, draft)| (name.clone(), draft.clone()))
            .collect();

        data.begin_save();
        let profile = data.config.as_mut().expect("profile checked above");
        profile.migrate_legacy_projector();
        for (name, draft) in drafts {
            let Some(mode) = profile.mode_switch.modes.get_mut(&name) else {
                continue;
            };
            let legacy_selection = matches!(mode.projector, Some(ProjectorSelection::Widgets(_)));
            // A draft synced while the switch was off has no widgets for a bare
            // legacy list; leave that selection untouched instead of wiping it.
            if !draft.dirty && (!legacy_selection || draft.widgets.is_empty()) {
                continue;
            }
            mode.projector = Some(setup_selection(&draft));
            mode.projector_layout =
                Some(draft.layout).filter(|layout| *layout != ProjectorLayout::Auto);
            mode.virtual_output = draft.virtual_output;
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

    /// Validate the per-mode virtual-output choices before a save. A virtual
    /// output needs a real pixel size; this mirrors the core's check with a
    /// clear GUI message.
    fn invalid_virtual_output(&self, data: &Data) -> Option<String> {
        let profile = data.config.as_ref()?;
        self.mode_drafts.iter().find_map(|(name, draft)| {
            if !self.effective_virtual(draft) {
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
            "Every mode owns its widgets, positions, background and custom widgets. Monitor and \
             FPS are global."
        } else {
            "Editor paused and hidden; every mode setup is kept. Save turns the projector off."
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
            "The global monitor/FPS and the selected mode's setup are written by the same save."
        } else {
            "The projector is off in the profile; Save applies any remaining edits."
        };
        let save_row = row![
            tip(
                button(text("Save projector settings"))
                    .on_press(Message::Save)
                    .style(style::primary_button),
                "Save the global monitor/FPS and every changed mode setup to the profile.",
            ),
            t_muted(save_hint).size(11),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if !self.enabled {
            return column![master_card, save_row].spacing(14).into();
        }

        let output_card = self.output_card(monitors);
        let mode_card = self.mode_card(data);
        let preview_card = self.preview_card(data, monitors, shared);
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
                    "Rare per-mode widget details: source rect, zoom, pointer and EyeZoom \
                     columns. Positions are also editable in the preview.",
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
            advanced_toggle
        ]
        .spacing(14);
        if self.advanced_open {
            page = page.push(self.detail_card());
        }
        page.push(save_row).into()
    }

    fn output_card(&self, monitors: &[MonitorInfo]) -> Element<'_, Message> {
        let monitor_options = self.monitor_options(monitors);
        card(
            column![
                text("Output").size(17),
                t_muted("Monitor and frame cap are global for the whole profile.").size(11),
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
            ]
            .spacing(10),
        )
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

    fn preview_names(&self) -> Vec<String> {
        self.active_draft()
            .map(ModeDraft::widget_names)
            .unwrap_or_default()
    }

    fn preview_widget_size(&self, name: &str) -> (f64, f64) {
        let Some(draft) = self.active_draft() else {
            return approximate_builtin_size(name);
        };
        let Some(entry) = draft.widgets.iter().find(|widget| widget.name == name) else {
            return approximate_builtin_size(name);
        };
        if let Some(custom) = draft.custom.iter().find(|custom| custom.name == name) {
            let src = entry.src.unwrap_or(custom.src);
            let zoom = entry.zoom.or(custom.zoom).unwrap_or([1, 1]);
            let width = src[2].max(1) as f64 * zoom[0].max(1) as f64;
            let height = src[3].max(1) as f64 * zoom[1].max(1) as f64;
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
            let entry = self
                .active_draft()
                .and_then(|draft| draft.widgets.iter().find(|widget| widget.name == name));
            let custom = self
                .active_draft()
                .and_then(|draft| draft.custom.iter().find(|custom| custom.name == name));
            let anchor = entry
                .and_then(|entry| entry.anchor)
                .or(custom.map(|c| c.anchor));
            let offset = entry
                .and_then(|entry| entry.offset)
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

    fn preview_card(
        &self,
        data: &Data,
        monitors: &[MonitorInfo],
        shared: &Shared,
    ) -> Element<'_, Message> {
        let editor = self.preview_editor(data, monitors);
        let available_width = (shared.settings_width - 96.0).max(360.0);
        let canvas_height = editor.height_for_width(available_width);
        let preview_monitor = self.preview_monitor(data, monitors);
        card(
            column![
                text("Preview").size(17),
                t_muted(
                    "Shows the selected mode's widgets and their per-mode positions. Drag a \
                     widget to pin it with an anchor and offset. The preview approximates the \
                     real place; the core computes the geometry.",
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
        let Some(draft) = self.active_draft() else {
            return card(text("Mode").size(17));
        };
        let checked = draft.widget_names();
        let summary = match preset_matches(draft, self.effective_virtual(draft)) {
            Some(name) => format!("Template: {name}"),
            None => match &draft.base_preset {
                Some(name) => format!("Custom (based on {name})"),
                None => "Custom".to_string(),
            },
        };
        let toggle = button(
            row![
                text(summary.clone()).size(14),
                space::horizontal(),
                text(if self.mode_open { "▴" } else { "▾" }).size(14),
            ]
            .align_y(Alignment::Center),
        )
        .on_press(Message::ModeToggle)
        .style(style::secondary_button)
        .width(Length::Fill);

        let mut list = column![].spacing(6).width(Length::Fill);
        for name in draft.available_widgets() {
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

        let mut preset_row = row![].spacing(8).align_y(Alignment::Center);
        for preset in &PROJECTOR_PRESETS {
            preset_row = preset_row.push(
                button(text(preset.name))
                    .on_press(Message::PresetSelected(preset.name.to_string()))
                    .style(style::secondary_button),
            );
        }
        if preset_matches(draft, self.effective_virtual(draft)).is_none() {
            preset_row = preset_row.push(
                button(text("Save as custom layout"))
                    .on_press(Message::SaveAsCustom)
                    .style(style::secondary_button),
            );
        }

        let virtual_output = self.effective_virtual(draft);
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
                 Monitor and FPS stay global.",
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
            t_muted(format!("State: {summary}")).size(12),
            preset_row,
            t_muted(
                "Presets are built-in read-only templates. Changing widgets, layout or virtual \
                 output marks the mode Custom without modifying the template.",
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
        fields = fields.push(t_muted("Select exactly the widgets this mode shows.").size(11));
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
                 the monitor, above and below otherwise. The middle is the game window when it \
                 is on the projector monitor, otherwise the game band (virtual output); without \
                 one the whole monitor is free.",
            )
            .size(11),
        );

        card(
            column![
                text("Mode").size(17),
                t_muted("Widgets, background, layout and virtual output for the selected mode.")
                    .size(12),
                fields,
                self.background_field(draft),
                self.custom_card(draft),
            ]
            .spacing(10),
        )
    }

    fn background_field(&self, draft: &ModeDraft) -> Element<'_, Message> {
        column![
            t_muted("Background image (PNG, optional, per mode)"),
            row![
                text_input("/path/to/background.png", &draft.background)
                    .on_input(Message::Background)
                    .width(Length::Fill),
                button(text("Choose..."))
                    .on_press(Message::BackgroundPick)
                    .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            match background_hint(&draft.background) {
                Some(hint) => t_danger(hint).size(11),
                None => t_muted(
                    "Drawn behind the widgets, aspect-fit with black bars (never stretched). \
                     Only PNG is read; a missing or broken file is ignored.",
                )
                .size(11),
            },
        ]
        .spacing(4)
        .into()
    }

    fn custom_card(&self, draft: &ModeDraft) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        if draft.custom.is_empty() {
            list = list.push(t_muted("No custom widgets for this mode yet."));
        }
        for custom in &draft.custom {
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
                        "Remove this custom widget from the mode.",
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
                t_muted("Extra widgets with their own source rect and place, per mode.").size(12),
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
                            "Change the mode; the Save projector settings button writes it.",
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

    fn detail_card(&self) -> Element<'_, Message> {
        let Some(draft) = self.active_draft() else {
            return card(text("Advanced").size(17));
        };
        let available = draft.widget_names();
        if available.is_empty() {
            return card(
                column![
                    text("Advanced").size(17),
                    t_muted("Select a widget for this mode first.").size(12),
                ]
                .spacing(10),
            );
        }
        let selected = if available.contains(&self.detail_widget) {
            self.detail_widget.clone()
        } else {
            available.first().cloned().unwrap_or_default()
        };
        card(
            column![
                text("Advanced").size(17),
                t_muted(
                    "Rare per-widget details for the selected mode. The preview already edits \
                     anchor and offset.",
                )
                .size(12),
                column![
                    t_muted("Widget"),
                    pick_list(available, Some(selected), Message::DetailSelect)
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                ]
                .spacing(4),
                row![
                    column![
                        t_muted("Source rect (x,y,w,h, optional)"),
                        text_input("14, 38, 23, 7", &self.detail_form.src)
                            .on_input(Message::DetailSrc)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Anchor"),
                        pick_list(
                            AnchorChoice::ALL,
                            Some(self.detail_form.anchor),
                            Message::DetailAnchor,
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
                        text_input("360, 0", &self.detail_form.offset)
                            .on_input(Message::DetailOffset)
                    ]
                    .spacing(4),
                    column![
                        t_muted("Zoom (x,y, optional)"),
                        text_input("1, 2", &self.detail_form.zoom).on_input(Message::DetailZoom)
                    ]
                    .spacing(4),
                    column![
                        t_muted("EyeZoom columns (optional)"),
                        text_input("12", &self.detail_form.overlay_width)
                            .on_input(Message::DetailOverlayWidth)
                    ]
                    .spacing(4),
                ]
                .spacing(10),
                row![
                    column![
                        t_muted("Pointer"),
                        pick_list(
                            CursorChoice::ALL,
                            Some(self.detail_form.cursor),
                            Message::DetailCursor,
                        )
                        .style(style::dropdown)
                        .menu_style(style::dropdown_menu),
                    ]
                    .spacing(4),
                    tip(
                        button(text("Apply details"))
                            .on_press(Message::DetailSave)
                            .style(style::secondary_button),
                        "Change the mode; the Save projector settings button writes it.",
                    ),
                    button(text("Reset to automatic"))
                        .on_press(Message::DetailReset)
                        .style(style::danger_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
    }
}

fn setup_selection(draft: &ModeDraft) -> ProjectorSelection {
    let background = {
        let raw = draft.background.trim();
        if raw.is_empty() {
            None
        } else {
            Some(expand_path(raw).display().to_string())
        }
    };
    ProjectorSelection::Setup(ModeProjector {
        widgets: draft.widgets.clone(),
        background,
        custom: draft.custom.clone(),
        extra: draft.extra.clone(),
    })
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

#[cfg(test)]
impl Tab {
    fn mode_card_state(&self, draft: &ModeDraft) -> String {
        match preset_matches(draft, self.effective_virtual(draft)) {
            Some(name) => format!("Template: {name}"),
            None => match &draft.base_preset {
                Some(name) => format!("Custom (based on {name})"),
                None => "Custom".to_string(),
            },
        }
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

    fn setup_mode() -> ModeConfig {
        ModeConfig {
            size: Some("384x16384".into()),
            virtual_output: Some(true),
            projector_layout: Some(ProjectorLayout::LeftRight),
            projector: Some(ProjectorSelection::Setup(ModeProjector {
                widgets: vec![
                    ProjectorWidget {
                        name: "game".into(),
                        anchor: Some(ProjectorAnchor::Center),
                        offset: Some([10, 20]),
                        ..ProjectorWidget::default()
                    },
                    ProjectorWidget {
                        name: "pie".into(),
                        zoom: Some([1, 2]),
                        ..ProjectorWidget::default()
                    },
                ],
                background: Some("/home/player/bg.png".into()),
                custom: vec![custom_widget("clock")],
                extra: BTreeMap::new(),
            })),
            ..ModeConfig::default()
        }
    }

    #[test]
    fn a_per_mode_setup_round_trips_through_sync_and_save() {
        let mode = setup_mode();
        let mut data = data_with(profile_with_modes(&[("boat", mode.clone())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        assert_eq!(tab.mode, "boat");
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
        assert_eq!(tab.mode_drafts["boat"].custom.len(), 1);
        assert_eq!(tab.mode_drafts["boat"].background, "/home/player/bg.png");
        assert_eq!(tab.mode_drafts["boat"].layout, ProjectorLayout::LeftRight);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(true));
        assert!(tab.enabled);

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].projector,
            mode.projector
        );
    }

    #[test]
    fn saving_writes_only_monitor_and_fps_globally() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                monitor: Some("DP-2".into()),
                fps: Some(144),
                widgets: Some(vec!["game".into()]),
                background: Some("/old/bg.png".into()),
                ..ProjectorConfig::default()
            }),
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let shared = save(&mut tab, &mut data);

        assert!(shared.busy, "{}", shared.error_text());
        let value = serde_json::to_value(data.config.as_ref().unwrap()).unwrap();
        let projector = value["projector"].as_object().unwrap();
        assert_eq!(projector["monitor"], serde_json::json!("DP-2"));
        assert_eq!(projector["fps"], serde_json::json!(144));
        for legacy in ["widgets", "background", "overrides", "custom"] {
            assert!(!projector.contains_key(legacy), "{projector:?}");
        }
    }

    #[test]
    fn legacy_global_fields_migrate_into_the_modes_on_save() {
        let mut data = data_with(Profile {
            projector: Some(ProjectorConfig {
                enabled: None,
                monitor: Some("DP-2".into()),
                fps: None,
                background: Some("/home/player/bg.png".into()),
                widgets: Some(vec!["game".into(), "clock".into()]),
                overrides: BTreeMap::new(),
                custom: vec![custom_widget("clock")],
                extra: BTreeMap::new(),
            }),
            mode_switch: ModeSwitch {
                modes: BTreeMap::from([(
                    "boat".to_string(),
                    ModeConfig {
                        size: Some("384x16384".into()),
                        virtual_output: Some(true),
                        ..ModeConfig::default()
                    },
                )]),
                ..ModeSwitch::default()
            },
            ..Profile::default()
        });
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "clock"]);

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        let profile = data.config.as_ref().unwrap();
        assert!(!profile.projector.as_ref().unwrap().has_legacy_projector());
        let setup = profile.projector_setup("boat").unwrap();
        assert_eq!(setup.widget_names(), ["game", "clock"]);
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert_eq!(setup.custom[0].name, "clock");
    }

    #[test]
    fn the_off_toggle_is_unsaved_until_the_profile_is_saved() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(tab.enabled);
        assert!(!tab.toggle_unsaved(&data));

        let _ = tab.update(Message::Toggle(false), &mut data, &mut Shared::default());
        assert!(!tab.enabled);
        assert!(tab.toggle_unsaved(&data));

        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());
        assert!(!tab.toggle_unsaved(&data));
        let profile = data.config.as_ref().unwrap();
        // Only the global flag changes; the complete per-mode setup survives.
        assert_eq!(profile.projector_settings().enabled, Some(false));
        let selection = &profile.mode_switch.modes["boat"].projector;
        let setup = match selection {
            Some(ProjectorSelection::Setup(setup)) => setup,
            other => panic!("expected the untouched setup, got {other:?}"),
        };
        assert_eq!(setup.widget_names(), ["game", "pie"]);
        assert_eq!(setup.background.as_deref(), Some("/home/player/bg.png"));
        assert_eq!(setup.custom[0].name, "clock");
        let value = serde_json::to_value(profile).unwrap();
        assert_eq!(value["projector"]["enabled"], serde_json::json!(false));
    }

    #[test]
    fn turning_back_on_removes_the_enabled_key_and_keeps_the_setup() {
        let mut profile = profile_with_modes(&[("boat", setup_mode())]);
        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);
        assert!(!tab.enabled);

        let _ = tab.update(Message::Toggle(true), &mut data, &mut Shared::default());
        assert!(tab.enabled);
        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());

        let profile = data.config.as_ref().unwrap();
        assert_eq!(profile.projector_settings().enabled, None);
        let value = serde_json::to_value(profile).unwrap();
        assert!(
            !value["projector"]
                .as_object()
                .unwrap()
                .contains_key("enabled"),
            "{value}"
        );
        assert_eq!(
            profile.mode_switch.modes["boat"].projector,
            setup_mode().projector
        );
    }

    #[test]
    fn turning_on_keeps_a_bare_legacy_mode_selection() {
        let mut profile = Profile::default();
        profile.mode_switch.modes.insert(
            "boat".into(),
            ModeConfig {
                size: Some("384x16384".into()),
                projector: Some(ProjectorSelection::Widgets(vec![
                    "game".into(),
                    "pie".into(),
                ])),
                ..ModeConfig::default()
            },
        );
        profile.projector = Some(ProjectorConfig {
            enabled: Some(false),
            ..ProjectorConfig::default()
        });
        let mut data = data_with(profile);
        let mut tab = Tab::default();
        tab.sync(&data.config);

        let _ = tab.update(Message::Toggle(true), &mut data, &mut Shared::default());
        let shared = save(&mut tab, &mut data);
        assert!(shared.busy, "{}", shared.error_text());

        let profile = data.config.as_ref().unwrap();
        assert_eq!(profile.projector_settings().enabled, None);
        assert_eq!(
            profile.mode_switch.modes["boat"].projector,
            Some(ProjectorSelection::Widgets(vec![
                "game".into(),
                "pie".into()
            ]))
        );
    }

    #[test]
    fn toggling_back_on_restores_the_mode_drafts() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
        let mut tab = Tab::default();
        tab.sync(&data.config);
        let mut shared = Shared::default();

        let _ = tab.update(Message::Toggle(false), &mut data, &mut shared);
        let _ = tab.update(Message::Toggle(true), &mut data, &mut shared);

        assert!(tab.enabled);
        assert_eq!(tab.mode_drafts["boat"].widget_names(), ["game", "pie"]);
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
        assert!(tab.effective_virtual(&tab.mode_drafts["boat"]));

        let _ = tab.update(Message::ModeVirtualOutput(false), &mut data, &mut shared);
        assert_eq!(tab.mode_drafts["boat"].virtual_output, Some(false));

        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        assert_eq!(
            data.config.as_ref().unwrap().mode_switch.modes["boat"].virtual_output,
            Some(false)
        );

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

        let _ = tab.update(
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        assert_eq!(
            tab.mode_card_state(&tab.mode_drafts["boat"]),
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
            tab.mode_card_state(&tab.mode_drafts["boat"]),
            "Custom (based on Boat Eye)"
        );
        // The template itself never changes.
        assert!(
            PROJECTOR_PRESETS
                .iter()
                .find(|preset| preset.name == "Boat Eye")
                .is_some_and(|preset| {
                    preset.widgets == hyprmcsr_core::config::DEFAULT_PROJECTOR_WIDGETS
                })
        );
    }

    #[test]
    fn save_as_custom_writes_an_explicit_mode_entry() {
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

        let _ = tab.update(Message::Toggle(true), &mut data, &mut shared);
        let _ = tab.update(
            Message::PresetSelected("Boat Eye".into()),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::SaveAsCustom, &mut data, &mut shared);

        assert!(shared.busy, "{}", shared.error_text());
        let mode = &data.config.as_ref().unwrap().mode_switch.modes["boat"];
        assert!(matches!(mode.projector, Some(ProjectorSelection::Setup(_))));
        assert_eq!(mode.virtual_output, Some(true));
    }

    #[test]
    fn dragging_in_the_preview_updates_the_active_mode() {
        let mut data = data_with(profile_with_modes(&[("boat", setup_mode())]));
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
        let saved = save(&mut tab, &mut data);
        assert!(saved.busy, "{}", saved.error_text());
        let setup = data
            .config
            .as_ref()
            .unwrap()
            .projector_setup("boat")
            .unwrap();
        let pie = setup
            .widgets
            .iter()
            .find(|widget| widget.name == "pie")
            .unwrap();
        assert_eq!(pie.anchor, Some(ProjectorAnchor::BottomRight));
        assert_eq!(pie.offset, Some([10, 20]));
        assert_eq!(pie.zoom, Some([1, 2]));
    }

    #[test]
    fn switching_modes_keeps_unsaved_per_mode_edits() {
        let mut data = data_with(profile_with_modes(&[
            (
                "boat",
                ModeConfig {
                    size: Some("384x16384".into()),
                    ..ModeConfig::default()
                },
            ),
            (
                "tall",
                ModeConfig {
                    size: Some("350x750".into()),
                    ..ModeConfig::default()
                },
            ),
        ]));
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

    #[test]
    fn the_preview_follows_the_selected_mode() {
        let mode = setup_mode();
        let data = data_with(profile_with_modes(&[
            (
                "boat",
                ModeConfig {
                    size: Some("384x16384".into()),
                    virtual_output: Some(true),
                    ..ModeConfig::default()
                },
            ),
            ("tall", mode),
        ]));
        let mut tab = Tab::default();
        tab.sync(&data.config);

        tab.mode = "tall".into();
        assert_eq!(tab.preview_names(), ["game", "pie"]);
        assert_eq!(tab.preview_widget_size("pie"), (319.0, 338.0));

        tab.mode = "boat".into();
        assert!(tab.preview_names().is_empty());
    }
}
