use std::path::{Path, PathBuf};

use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::keyboard::{self, key};
use iced::widget::{
    Stack, button, column, container, opaque, row, rule, scrollable, space, text, text_editor,
    text_input, toggler,
};
use iced::{Alignment, Element, Fill, Font, Length, Task};

use crate::app::{self, Shared};
use crate::client::CallError;
use crate::settings::{ConfirmAction, Data};
use crate::style;
use crate::ui::{card, delete_button, edit_button, t_danger, t_muted, t_ok, t_warn, tip};
use hyprmcsr_core::kanata::{self, DEFAULT_TOGGLE_KEY, Remap, Setup};
use hyprmcsr_core::protocol::{
    KanataApplyReport, KanataCheckReport, KanataDisableReport, KanataEnabledReport,
    KanataExecutableReport, KanataExportReport, KanataImportReport, KanataStatusReport, Request,
};

#[derive(Debug, Clone)]
pub struct RemapRow {
    pub label: String,
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LegendLayout {
    #[default]
    Qwerty,
    Qwertz,
    Azerty,
}

impl LegendLayout {
    fn label(self) -> &'static str {
        match self {
            LegendLayout::Qwerty => "QWERTY",
            LegendLayout::Qwertz => "QWERTZ",
            LegendLayout::Azerty => "AZERTY",
        }
    }
}

/// The three secondary tools that used to be separate collapsible cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BottomTab {
    #[default]
    Import,
    Export,
    Advanced,
}

impl BottomTab {
    fn label(self) -> &'static str {
        match self {
            BottomTab::Import => "Import",
            BottomTab::Export => "Export",
            BottomTab::Advanced => "Advanced",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickerMode {
    Import,
    Export,
}

#[derive(Debug, Clone)]
struct PickerEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct Picker {
    mode: PickerMode,
    dir: PathBuf,
    entries: Vec<PickerEntry>,
    filename: String,
    error: Option<String>,
}

impl Picker {
    fn open(mode: PickerMode, current: &str, home: &Path) -> Self {
        let raw = current.trim();
        let expanded = if raw == "~" {
            home.to_path_buf()
        } else if let Some(rest) = raw.strip_prefix("~/") {
            home.join(rest)
        } else if raw.is_empty() {
            home.to_path_buf()
        } else {
            PathBuf::from(raw)
        };
        let (dir, filename) = if expanded.is_dir() {
            (
                expanded,
                if mode == PickerMode::Export {
                    kanata::DEFAULT_EXPORT_FILE_NAME.to_string()
                } else {
                    String::new()
                },
            )
        } else {
            let dir = expanded
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.to_path_buf());
            let filename = expanded
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| kanata::DEFAULT_EXPORT_FILE_NAME.to_string());
            (dir, filename)
        };
        let mut picker = Self {
            mode,
            dir,
            entries: Vec::new(),
            filename,
            error: None,
        };
        picker.reload();
        picker
    }

    fn reload(&mut self) {
        match read_entries(&self.dir, self.mode) {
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

fn read_entries(dir: &Path, mode: PickerMode) -> Result<Vec<PickerEntry>, String> {
    let mut entries = Vec::new();
    for entry in
        std::fs::read_dir(dir).map_err(|err| format!("Cannot read {}: {err}", dir.display()))?
    {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let is_dir = path.is_dir();
        if !is_dir && (mode == PickerMode::Export || !path.is_file()) {
            continue;
        }
        entries.push(PickerEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
        });
    }
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    Ok(entries)
}

#[derive(Debug, Clone)]
pub struct Editor {
    index: Option<usize>,
    source: String,
    target: String,
    advanced: bool,
    capturing: bool,
    message: Option<String>,
}

pub struct Tab {
    pub status: Option<KanataStatusReport>,
    pub toggle_key: String,
    pub remaps: Vec<RemapRow>,
    pub check: Option<KanataCheckReport>,
    pub export_path: String,
    pub export_status: Option<String>,
    pub message: Option<String>,
    pub confirm_disable: bool,
    pub editor: Option<Editor>,
    pub picker: Option<Picker>,
    pub legend: LegendLayout,
    pub raw_mode: bool,
    pub raw: text_editor::Content,
    raw_feedback: Option<String>,
    raw_feedback_error: bool,
    pub import_path: String,
    pub import_status: Option<String>,
    pub import_error: bool,
    pub custom_executable: String,
    pub show_setup: bool,
    pub show_numpad: bool,
    pub show_preview: bool,
    pub bottom_tab: BottomTab,
    pub dirty: bool,
    pub pending_import: Option<String>,
    pub load_status: Option<String>,
    baseline: Option<Setup>,
    pub baseline_hash: Option<String>,
    pub config_conflict: Option<String>,
    reload_pending: bool,
    previous_setup: Option<Setup>,
    reloading_for_profile: bool,
    initialized: bool,
    editor_source_focused: bool,
    editor_target_focused: bool,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            status: None,
            toggle_key: DEFAULT_TOGGLE_KEY.to_string(),
            remaps: starter_rows(),
            check: None,
            export_path: String::new(),
            export_status: None,
            message: None,
            confirm_disable: false,
            editor: None,
            picker: None,
            legend: LegendLayout::Qwerty,
            raw_mode: false,
            raw: text_editor::Content::new(),
            raw_feedback: None,
            raw_feedback_error: false,
            import_path: String::new(),
            import_status: None,
            import_error: false,
            custom_executable: String::new(),
            show_setup: false,
            show_numpad: false,
            show_preview: false,
            bottom_tab: BottomTab::default(),
            dirty: false,
            pending_import: None,
            load_status: None,
            baseline: None,
            baseline_hash: None,
            config_conflict: None,
            reload_pending: false,
            previous_setup: None,
            reloading_for_profile: false,
            initialized: false,
            editor_source_focused: false,
            editor_target_focused: false,
        }
    }
}

const CLEAR_PROMPT: &str =
    "Clear all remaps from the draft? The saved config stays unchanged until you apply.";
pub(crate) const REFRESH_PROMPT: &str =
    "Discard unsaved Kanata changes and reload the saved config?";

fn starter_rows() -> Vec<RemapRow> {
    rows(&[
        ("f1", "ret"),
        ("f2", "ret"),
        ("f4", "ret"),
        ("f10", "f4"),
        ("r", "5"),
        ("t", "f16"),
        ("caps", "7"),
        ("a", "f15"),
        ("h", "f18"),
        ("j", "f17"),
        ("v", "f3"),
        ("lmet", "0"),
        ("menu", "ret"),
        ("left", "f19"),
        ("down", "f14"),
        ("rght", "f23"),
    ])
}

fn rows(entries: &[(&str, &str)]) -> Vec<RemapRow> {
    entries
        .iter()
        .map(|(source, target)| RemapRow {
            label: human_label(source),
            source: source.to_string(),
            target: target.to_string(),
        })
        .collect()
}

#[derive(Debug, Clone)]
pub enum Message {
    SetEnabled(bool),
    ToggleKey(String),
    ClearRemaps,
    ConfirmClearRemaps,
    ConfirmRefresh,
    ReloadFromDisk,
    OpenNewRemap,
    EditRemap(usize),
    RemoveRemap(usize),
    KeyClicked(String),
    EditorSource(String),
    EditorTarget(String),
    EditorSourceFocused(bool),
    EditorTargetFocused(bool),
    KeyEvent(keyboard::Event),
    RecordKey,
    StopCapture,
    ToggleAdvancedEditor,
    SaveEditor,
    CancelEditor,
    Legend(LegendLayout),
    ToggleNumpad(bool),
    ShowSetup(bool),
    ShowPreview(bool),
    SelectBottomTab(BottomTab),
    SetRawMode(bool),
    UseVisualEditor,
    RawAction(text_editor::Action),
    ImportPath(String),
    Import,
    ConfirmImport,
    CancelImport,
    OpenImportPicker,
    OpenExportPicker,
    PickerDirectory(PathBuf),
    PickerFile(PathBuf),
    PickerUp,
    PickerHome,
    PickerFilename(String),
    PickerConfirm,
    PickerCancel,
    CustomExecutable(String),
    SaveExecutable,
    Recheck,
    Validate,
    Apply,
    RequestDisable,
    CancelDisable,
    ConfirmDisable,
    StopNow,
    ExportPath(String),
    Export,
    Copy(String),
    StatusLoaded {
        profile: String,
        result: Box<Result<KanataStatusReport, CallError>>,
    },
    CheckLoaded(Result<KanataCheckReport, CallError>),
    Applied(Result<KanataApplyReport, CallError>),
    Disabled(Result<KanataDisableReport, CallError>),
    Paused(Result<KanataEnabledReport, CallError>),
    Stopped(Result<bool, CallError>),
    Exported(Result<KanataExportReport, CallError>),
    Imported(Result<KanataImportReport, CallError>),
    ExecutableSaved(Result<KanataExecutableReport, CallError>),
}

impl Message {
    pub fn requires_unlocked(&self) -> bool {
        matches!(
            self,
            Message::SetEnabled(_)
                | Message::ToggleKey(_)
                | Message::ClearRemaps
                | Message::ConfirmClearRemaps
                | Message::OpenNewRemap
                | Message::RemoveRemap(_)
                | Message::SaveEditor
                | Message::Import
                | Message::SaveExecutable
                | Message::Validate
                | Message::Apply
                | Message::ConfirmDisable
                | Message::Export
        )
    }
}

pub fn load_task(profile: &str) -> Task<app::Message> {
    let requested = profile.to_string();
    app::rpc_task(
        Some(requested.clone()),
        Request::KanataStatus {},
        move |result| {
            settings_message(Message::StatusLoaded {
                profile: requested.clone(),
                result: Box::new(result),
            })
        },
    )
}

fn settings_message(message: Message) -> app::Message {
    app::Message::Settings(super::Message::InputTab(message))
}

impl Tab {
    pub fn has_unsaved_changes(&self) -> bool {
        self.dirty
    }

    /// A header Refresh arrived. With unsaved changes the user confirms before
    /// the draft is discarded; otherwise the next status load reloads the
    /// baseline from the shared file.
    pub fn request_refresh(&mut self, data: &mut Data) {
        if self.dirty {
            data.confirm = Some((REFRESH_PROMPT.to_string(), ConfirmAction::InputRefresh));
            return;
        }
        self.reload_pending = true;
    }

    /// Drop the editor draft. The shared Kanata config is re-read from the
    /// daemon on the next status load.
    pub fn discard(&mut self) {
        self.close_editor();
        self.picker = None;
        self.pending_import = None;
        self.message = None;
        self.import_status = None;
        self.import_error = false;
        self.check = None;
        self.raw_feedback = None;
        self.raw_feedback_error = false;
        self.baseline = None;
        self.baseline_hash = None;
        self.config_conflict = None;
        self.reload_pending = false;
        self.initialized = false;
        self.dirty = false;
    }

    /// The profile changed. The Kanata config itself is shared by every profile,
    /// so unsaved editor changes are kept instead of being dropped silently.
    /// Without unsaved changes the tab is reloaded from the shared file and the
    /// next status load reports whether that file was unchanged.
    pub fn profile_switch(&mut self) {
        if self.dirty {
            self.check = None;
            self.message = None;
            self.confirm_disable = false;
            self.close_editor();
            self.picker = None;
            self.pending_import = None;
            self.import_error = false;
            self.import_status = Some(
                "Unsaved edits kept; the Kanata config is shared across profiles. Apply to write \
                 them."
                    .to_string(),
            );
            self.load_status = None;
            self.reloading_for_profile = false;
            return;
        }
        let previous = (!self.raw_mode).then(|| self.visual_setup());
        let previous_hash = self.baseline_hash.clone();
        *self = Self::default();
        self.previous_setup = previous;
        self.baseline_hash = previous_hash;
        self.reloading_for_profile = true;
    }

    /// Session start re-read the shared config from disk. A clean editor adopts
    /// the new baseline on the next status load; a dirty draft is kept and any
    /// disk change surfaces as a conflict banner instead of being overwritten.
    pub fn refresh_from_disk_after_session(&mut self) {
        self.reload_pending = !self.dirty;
    }

    fn expected_config_hash(&self) -> String {
        self.baseline_hash.clone().unwrap_or_default()
    }

    fn start_import(&mut self, path: String, shared: &mut Shared) -> Task<app::Message> {
        self.message = None;
        self.import_status = None;
        self.import_error = false;
        self.pending_import = None;
        shared.busy = true;
        app::rpc_task(
            Some(shared.profile.clone()),
            Request::KanataImport { path },
            |result| settings_message(Message::Imported(result)),
        )
    }

    fn visual_setup(&self) -> Setup {
        Setup {
            toggle_key: self.toggle_key.trim().to_string(),
            remaps: self
                .remaps
                .iter()
                .map(|row| Remap {
                    source: row.source.trim().to_string(),
                    target: row.target.trim().to_string(),
                })
                .collect(),
            raw: None,
        }
    }

    fn setup(&self) -> Setup {
        if self.raw_mode {
            Setup {
                raw: Some(self.raw.text()),
                ..Setup::default()
            }
        } else {
            self.visual_setup()
        }
    }

    fn edited(&mut self) {
        self.check = None;
        self.export_status = None;
        self.message = None;
        self.confirm_disable = false;
        self.raw_feedback = None;
        self.raw_feedback_error = false;
        self.dirty = match &self.baseline {
            Some(baseline) => self.setup() != *baseline,
            None => true,
        };
        self.load_status = None;
    }

    fn default_export_path(&self) -> Option<String> {
        let status = self.status.as_ref()?;
        if !status.default_export_path.trim().is_empty() {
            return Some(status.default_export_path.clone());
        }
        let parent = Path::new(&status.config_path).parent()?;
        Some(
            parent
                .join(kanata::DEFAULT_EXPORT_FILE_NAME)
                .display()
                .to_string(),
        )
    }

    fn apply_baseline(
        &mut self,
        setup: &Setup,
        config_hash: Option<String>,
        preserve_view_mode: bool,
    ) {
        self.baseline_hash = config_hash;
        self.config_conflict = None;
        if let Some(raw) = &setup.raw {
            self.raw = text_editor::Content::with_text(raw);
            self.raw_mode = true;
            self.bottom_tab = BottomTab::Advanced;
            if let Some(visual) = kanata::parse_setup(raw) {
                self.toggle_key = visual.toggle_key;
                self.remaps = visual
                    .remaps
                    .iter()
                    .map(|remap| RemapRow {
                        label: human_label(&remap.source),
                        source: remap.source.clone(),
                        target: remap.target.clone(),
                    })
                    .collect();
            }
            self.baseline = Some(self.setup());
        } else {
            self.toggle_key = if setup.toggle_key.trim().is_empty() {
                DEFAULT_TOGGLE_KEY.to_string()
            } else {
                setup.toggle_key.clone()
            };
            self.remaps = if setup.remaps.is_empty() {
                starter_rows()
            } else {
                setup
                    .remaps
                    .iter()
                    .map(|remap| RemapRow {
                        label: human_label(&remap.source),
                        source: remap.source.clone(),
                        target: remap.target.clone(),
                    })
                    .collect()
            };
            if preserve_view_mode && self.raw_mode {
                self.raw = text_editor::Content::with_text(
                    &kanata::render(&self.visual_setup()).unwrap_or_default(),
                );
            } else {
                self.raw_mode = false;
                self.raw = text_editor::Content::new();
            }
            self.baseline = Some(self.visual_setup());
        }
        self.check = None;
        self.message = None;
        self.confirm_disable = false;
        self.raw_feedback = None;
        self.raw_feedback_error = false;
        self.dirty = false;
    }

    /// Plain-text snapshot for bug reports. Every field the screen shows as a
    /// technical/status value is included so users can paste one block.
    fn diagnostics(&self) -> String {
        let mut out = String::from("hyprmcsr Kanata diagnostics\n");
        if let Some(status) = &self.status {
            out.push_str(&format!("enabled: {}\n", status.enabled));
            out.push_str(&format!("applied: {}\n", status.applied));
            out.push_str(&format!("available: {}\n", status.available));
            out.push_str(&format!("configPath: {}\n", status.config_path));
            out.push_str(&format!("managed: {}\n", status.managed));
            out.push_str(&format!(
                "configHash: {}\n",
                status.config_hash.as_deref().unwrap_or("none")
            ));
            out.push_str(&format!(
                "baselineHash: {}\n",
                self.baseline_hash.as_deref().unwrap_or("none")
            ));
            out.push_str(&format!(
                "executable: {}\n",
                status.executable.as_deref().unwrap_or("not found")
            ));
            out.push_str(&format!("executableSource: {}\n", status.executable_source));
            out.push_str(&format!(
                "version: {}\n",
                status.version.as_deref().unwrap_or("unknown")
            ));
            out.push_str(&format!(
                "customExecutable: {}\n",
                status.custom_executable.as_deref().unwrap_or("")
            ));
            out.push_str(&format!(
                "permissions: inputGroup={} uinputDevice={} uinputAccess={}\n",
                status.permissions.input_group,
                status.permissions.uinput_device,
                status.permissions.uinput_access,
            ));
            for guidance in &status.permissions.guidance {
                out.push_str(&format!("permission: {guidance}\n"));
            }
            for warning in &status.warnings {
                out.push_str(&format!("warning: {warning}\n"));
            }
        } else {
            out.push_str("status: not loaded\n");
        }
        out.push_str(&format!("toggleKey: {}\n", self.toggle_key));
        out.push_str("remaps:\n");
        for row in &self.remaps {
            out.push_str(&format!("  {} -> {}\n", row.source, row.target));
        }
        out.push_str(&format!("rawMode: {}\n", self.raw_mode));
        if self.raw_mode {
            out.push_str("rawConfig:\n");
            out.push_str(&self.raw.text());
            out.push('\n');
        }
        if let Some(check) = &self.check {
            out.push_str(&format!("checkValid: {}\n", check.valid));
            out.push_str("checkOutput:\n");
            out.push_str(&check.output);
            out.push('\n');
        }
        if let Some(message) = &self.message {
            out.push_str(&format!("message: {message}\n"));
        }
        out
    }

    fn open_picker(&mut self, mode: PickerMode) {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let current = match mode {
            PickerMode::Import => self.import_path.clone(),
            PickerMode::Export => {
                if self.export_path.trim().is_empty() {
                    self.default_export_path().unwrap_or_default()
                } else {
                    self.export_path.clone()
                }
            }
        };
        self.picker = Some(Picker::open(mode, &current, &home));
    }

    fn open_editor(&mut self, index: Option<usize>, source: String) {
        self.editor_source_focused = false;
        self.editor_target_focused = false;
        self.editor = Some(Editor {
            index,
            source,
            target: index
                .and_then(|index| self.remaps.get(index))
                .map(|row| row.target.clone())
                .unwrap_or_default(),
            advanced: false,
            capturing: false,
            message: None,
        });
    }

    fn close_editor(&mut self) {
        self.editor = None;
        self.editor_source_focused = false;
        self.editor_target_focused = false;
    }

    fn editor_errors(&self, editor: &Editor) -> (Option<String>, Option<String>) {
        let source = editor.source.trim();
        let target = editor.target.trim();
        let source_error = if source.is_empty() {
            Some("Press a key or choose one on the keyboard.".to_string())
        } else if let Err(err) = kanata::validate_remap_trigger(
            source,
            &self.toggle_key,
            &self.visual_setup().remaps,
            editor.index,
        ) {
            Some(err.to_string())
        } else {
            None
        };
        let target_error = if target.is_empty() {
            Some("Choose or type the key Kanata should send.".to_string())
        } else if let Err(err) = kanata::validate_key(target) {
            Some(err.to_string())
        } else {
            None
        };
        (source_error, target_error)
    }

    fn toggle_error(&self) -> Option<String> {
        kanata::validate_toggle_key(&self.toggle_key, &self.visual_setup().remaps)
            .err()
            .map(|err| err.to_string())
    }

    fn save_editor(&mut self) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let (source_error, target_error) = self.editor_errors(&editor);
        if let Some(error) = source_error.or(target_error) {
            if let Some(current) = self.editor.as_mut() {
                current.message = Some(error);
            }
            return;
        }
        let source = editor.source.trim().to_string();
        let target = editor.target.trim().to_string();
        match editor.index {
            Some(index) if index < self.remaps.len() => {
                self.remaps[index].source = source.clone();
                self.remaps[index].target = target;
                self.remaps[index].label = human_label(&source);
            }
            _ => self.remaps.push(RemapRow {
                label: human_label(&source),
                source,
                target,
            }),
        }
        self.close_editor();
        self.edited();
    }

    pub fn update(
        &mut self,
        message: Message,
        data: &mut Data,
        shared: &mut Shared,
    ) -> Task<app::Message> {
        match message {
            Message::SetEnabled(enabled) => {
                if enabled {
                    if self.status.as_ref().is_some_and(|status| status.managed) {
                        shared.busy = true;
                        return app::rpc_task(
                            Some(shared.profile.clone()),
                            Request::KanataSetEnabled { enabled: true },
                            |result| settings_message(Message::Paused(result)),
                        );
                    }
                    let setup = self.setup();
                    if let Err(err) = kanata::validate_setup(&setup) {
                        self.check = None;
                        self.message = Some(err.to_string());
                        shared.notify(
                            crate::notice::Level::Error,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.enable",
                            "Could not enable Kanata.",
                            Some(err.to_string()),
                        );
                        return Task::none();
                    }
                    self.message = None;
                    self.config_conflict = None;
                    shared.busy = true;
                    let config_hash = Some(self.expected_config_hash());
                    return app::rpc_task(
                        Some(shared.profile.clone()),
                        Request::KanataApply { setup, config_hash },
                        |result| settings_message(Message::Applied(result)),
                    );
                }
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataSetEnabled { enabled: false },
                    |result| settings_message(Message::Paused(result)),
                )
            }
            Message::ToggleKey(value) => {
                self.toggle_key = value;
                self.edited();
                Task::none()
            }
            Message::ClearRemaps => {
                if self.remaps.is_empty() {
                    return Task::none();
                }
                data.confirm = Some((CLEAR_PROMPT.to_string(), ConfirmAction::InputClearRemaps));
                Task::none()
            }
            Message::ConfirmClearRemaps => {
                data.confirm = None;
                self.remaps.clear();
                self.edited();
                Task::none()
            }
            Message::ConfirmRefresh => {
                data.confirm = None;
                self.discard();
                self.load_status =
                    Some("Draft discarded; reloading the saved Kanata config.".to_string());
                load_task(&shared.profile)
            }
            Message::ReloadFromDisk => {
                if self.dirty {
                    data.confirm = Some((REFRESH_PROMPT.to_string(), ConfirmAction::InputRefresh));
                    return Task::none();
                }
                self.reload_pending = true;
                load_task(&shared.profile)
            }
            Message::OpenNewRemap => {
                self.open_editor(None, String::new());
                Task::none()
            }
            Message::EditRemap(index) => {
                if let Some(row) = self.remaps.get(index) {
                    let source = row.source.clone();
                    self.open_editor(Some(index), source);
                }
                Task::none()
            }
            Message::RemoveRemap(index) => {
                if index < self.remaps.len() {
                    self.remaps.remove(index);
                    self.edited();
                }
                Task::none()
            }
            Message::KeyClicked(code) => {
                if code.is_empty() {
                    return Task::none();
                }
                if let Some(index) = self
                    .remaps
                    .iter()
                    .position(|row| row.source.eq_ignore_ascii_case(&code))
                {
                    self.open_editor(Some(index), code);
                } else {
                    self.open_editor(None, code);
                }
                Task::none()
            }
            Message::EditorSource(value) => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.source = value;
                    editor.capturing = false;
                    editor.message = None;
                }
                Task::none()
            }
            Message::EditorTarget(value) => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.target = value;
                    editor.capturing = false;
                    editor.message = None;
                }
                Task::none()
            }
            Message::EditorSourceFocused(focused) => {
                if self.editor.is_some() {
                    self.editor_source_focused = focused;
                    if focused {
                        if let Some(editor) = self.editor.as_mut() {
                            editor.capturing = false;
                        }
                    }
                }
                Task::none()
            }
            Message::EditorTargetFocused(focused) => {
                if self.editor.is_some() {
                    self.editor_target_focused = focused;
                    if focused {
                        if let Some(editor) = self.editor.as_mut() {
                            editor.capturing = false;
                        }
                    }
                }
                Task::none()
            }
            Message::KeyEvent(event) => {
                let keyboard::Event::KeyPressed {
                    key,
                    physical_key,
                    repeat,
                    ..
                } = event
                else {
                    return Task::none();
                };
                if repeat {
                    return Task::none();
                }
                let escape = matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape));
                let Some(editor) = self.editor.as_ref() else {
                    if escape && self.picker.is_some() {
                        self.picker = None;
                    }
                    return Task::none();
                };
                if escape {
                    if editor.capturing {
                        if let Some(editor) = self.editor.as_mut() {
                            editor.capturing = false;
                        }
                    } else {
                        self.close_editor();
                    }
                    return Task::none();
                }
                if !editor.capturing {
                    return Task::none();
                }
                let Some(code) = captured_key(&key, physical_key) else {
                    if let Some(editor) = self.editor.as_mut() {
                        editor.capturing = false;
                        editor.message = Some(
                            "That key is not supported by the Kanata catalog. Turn on Manual key names to type a known Kanata key name."
                                .to_string(),
                        );
                    }
                    return Task::none();
                };
                if let Some(editor) = self.editor.as_mut() {
                    editor.source = code.to_string();
                    editor.capturing = false;
                    editor.message = None;
                }
                Task::none()
            }
            Message::RecordKey => {
                if let Some(editor) = self.editor.as_mut() {
                    if !editor.advanced {
                        editor.capturing = true;
                        editor.message = None;
                        self.editor_source_focused = false;
                        self.editor_target_focused = false;
                    }
                }
                Task::none()
            }
            Message::StopCapture => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.capturing = false;
                }
                Task::none()
            }
            Message::ToggleAdvancedEditor => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.advanced = !editor.advanced;
                    editor.capturing = false;
                    editor.message = None;
                }
                self.editor_source_focused = false;
                self.editor_target_focused = false;
                Task::none()
            }
            Message::SaveEditor => {
                self.save_editor();
                Task::none()
            }
            Message::CancelEditor => {
                self.close_editor();
                Task::none()
            }
            Message::Legend(layout) => {
                self.legend = layout;
                Task::none()
            }
            Message::ToggleNumpad(show) => {
                self.show_numpad = show;
                Task::none()
            }
            Message::ShowSetup(value) => {
                self.show_setup = value;
                Task::none()
            }
            Message::ShowPreview(value) => {
                self.show_preview = value;
                Task::none()
            }
            Message::SelectBottomTab(tab) => {
                self.bottom_tab = tab;
                Task::none()
            }
            Message::SetRawMode(enabled) => {
                if enabled {
                    match kanata::render(&self.visual_setup()) {
                        Ok(preview) => {
                            self.raw = text_editor::Content::with_text(&preview);
                            self.raw_feedback = Some(
                                "Raw mode is on: the text applies verbatim apart from the managed marker and the visual remap list is ignored."
                                    .to_string(),
                            );
                            self.raw_feedback_error = false;
                        }
                        Err(err) => {
                            self.raw = text_editor::Content::new();
                            self.raw_feedback = Some(format!(
                                "Raw mode is on, but the visual list cannot be rendered ({err}); the raw editor starts empty."
                            ));
                            self.raw_feedback_error = true;
                        }
                    }
                    self.raw_mode = true;
                    self.bottom_tab = BottomTab::Advanced;
                } else {
                    self.use_visual();
                }
                Task::none()
            }
            Message::UseVisualEditor => {
                self.use_visual();
                Task::none()
            }
            Message::RawAction(action) => {
                self.raw.perform(action);
                self.edited();
                Task::none()
            }
            Message::ImportPath(value) => {
                self.import_path = value;
                self.import_status = None;
                self.import_error = false;
                Task::none()
            }
            Message::Import => {
                let path = self.import_path.trim().to_string();
                if path.is_empty() {
                    self.message = None;
                    self.import_error = true;
                    self.import_status = Some(
                        "Enter or choose the path of the Kanata config to import first."
                            .to_string(),
                    );
                    return Task::none();
                }
                if self.dirty {
                    self.pending_import = Some(path);
                    self.import_status = None;
                    self.import_error = false;
                    return Task::none();
                }
                self.start_import(path, shared)
            }
            Message::ConfirmImport => {
                let Some(path) = self.pending_import.take() else {
                    return Task::none();
                };
                self.start_import(path, shared)
            }
            Message::CancelImport => {
                self.pending_import = None;
                self.import_status = None;
                Task::none()
            }
            Message::OpenImportPicker => {
                self.open_picker(PickerMode::Import);
                Task::none()
            }
            Message::OpenExportPicker => {
                self.open_picker(PickerMode::Export);
                Task::none()
            }
            Message::PickerDirectory(path) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.navigate(path);
                }
                Task::none()
            }
            Message::PickerFile(path) => {
                if self.picker.as_ref().map(|picker| picker.mode) == Some(PickerMode::Import) {
                    self.import_path = path.display().to_string();
                    self.import_status = Some(format!("Selected {}", path.display()));
                    self.import_error = false;
                    self.picker = None;
                }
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
                    let home = std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("/"));
                    picker.navigate(home);
                }
                Task::none()
            }
            Message::PickerFilename(value) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.filename = value;
                    picker.error = None;
                }
                Task::none()
            }
            Message::PickerConfirm => {
                let Some((dir, name)) = self
                    .picker
                    .as_ref()
                    .map(|picker| (picker.dir.clone(), picker.filename.trim().to_string()))
                else {
                    return Task::none();
                };
                if name.is_empty() {
                    if let Some(picker) = self.picker.as_mut() {
                        picker.error = Some("Enter a file name for the export.".to_string());
                    }
                    return Task::none();
                }
                self.export_path = dir.join(name).display().to_string();
                self.export_status = Some(format!("Target: {}", self.export_path));
                self.picker = None;
                Task::none()
            }
            Message::PickerCancel => {
                self.picker = None;
                Task::none()
            }
            Message::CustomExecutable(value) => {
                self.custom_executable = value;
                Task::none()
            }
            Message::SaveExecutable => {
                let path = self.custom_executable.clone();
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataSetExecutable { path },
                    |result| settings_message(Message::ExecutableSaved(result)),
                )
            }
            Message::Recheck => load_task(&shared.profile),
            Message::Validate => {
                let setup = self.setup();
                if let Err(err) = kanata::validate_setup(&setup) {
                    self.check = None;
                    self.message = Some(err.to_string());
                    return Task::none();
                }
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataValidate { setup },
                    |result| settings_message(Message::CheckLoaded(result)),
                )
            }
            Message::Apply => {
                if !self.status.as_ref().is_some_and(|status| status.enabled) {
                    self.message = Some("Turn on \"Use Kanata\" before applying.".to_string());
                    return Task::none();
                }
                let setup = self.setup();
                if let Err(err) = kanata::validate_setup(&setup) {
                    self.check = None;
                    self.message = Some(err.to_string());
                    return Task::none();
                }
                self.message = None;
                self.config_conflict = None;
                shared.busy = true;
                let config_hash = Some(self.expected_config_hash());
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataApply { setup, config_hash },
                    |result| settings_message(Message::Applied(result)),
                )
            }
            Message::RequestDisable => {
                self.confirm_disable = true;
                self.message = None;
                Task::none()
            }
            Message::CancelDisable => {
                self.confirm_disable = false;
                Task::none()
            }
            Message::ConfirmDisable => {
                self.confirm_disable = false;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataDisable {},
                    |result| settings_message(Message::Disabled(result)),
                )
            }
            Message::StopNow => {
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataStop {},
                    |result| settings_message(Message::Stopped(result)),
                )
            }
            Message::ExportPath(value) => {
                self.export_path = value;
                self.export_status = None;
                Task::none()
            }
            Message::Export => {
                let setup = self.setup();
                let path = if self.export_path.trim().is_empty() {
                    let Some(default) = self.default_export_path() else {
                        self.message = Some(
                            "Enter an export path; no config-directory default is available yet."
                                .to_string(),
                        );
                        return Task::none();
                    };
                    self.export_path = default.clone();
                    default
                } else {
                    self.export_path.trim().to_string()
                };
                self.message = None;
                shared.busy = true;
                app::rpc_task(
                    Some(shared.profile.clone()),
                    Request::KanataExport {
                        path: path.clone(),
                        setup,
                    },
                    |result| settings_message(Message::Exported(result)),
                )
            }
            Message::Copy(text) => Task::done(app::Message::CopyToClipboard(text)),
            Message::StatusLoaded { profile, result } => {
                if profile != shared.profile {
                    return Task::none();
                }
                match *result {
                    Ok(status) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.status");
                        let was_initialized = self.initialized;
                        let baseline_setup = status.setup.clone();
                        let status_hash = status.config_hash.clone();
                        if self.reload_pending && !self.dirty {
                            self.reload_pending = false;
                            self.apply_baseline(
                                &baseline_setup,
                                status_hash.clone(),
                                was_initialized,
                            );
                            self.initialized = true;
                            self.load_status =
                                Some("Reloaded the saved Kanata config.".to_string());
                        } else if self.reload_pending && self.dirty {
                            self.reload_pending = false;
                            data.confirm =
                                Some((REFRESH_PROMPT.to_string(), ConfirmAction::InputRefresh));
                            if self.initialized && self.baseline_hash != status_hash {
                                self.config_conflict = Some(kanata::CONFIG_CHANGED.to_string());
                            }
                        } else if !was_initialized {
                            self.apply_baseline(&baseline_setup, status_hash.clone(), false);
                            self.custom_executable =
                                status.custom_executable.clone().unwrap_or_default();
                            self.initialized = true;
                            if self.reloading_for_profile {
                                self.reloading_for_profile = false;
                                let unchanged = self.previous_setup.as_ref() == Some(&status.setup);
                                self.previous_setup = None;
                                self.load_status = Some(if unchanged {
                                    "Shared config unchanged; the editor was reloaded from the same \
                                     shared file."
                                        .to_string()
                                } else {
                                    "Editor reloaded from the shared config.".to_string()
                                });
                            } else if self
                                .load_status
                                .as_deref()
                                .is_some_and(|status| status.starts_with("Draft discarded"))
                            {
                                self.load_status = Some(
                                    "Draft discarded; reloaded the saved Kanata config."
                                        .to_string(),
                                );
                            }
                        } else if self.baseline_hash != status_hash {
                            self.config_conflict = Some(kanata::CONFIG_CHANGED.to_string());
                        } else if self.config_conflict.is_some() {
                            self.config_conflict = None;
                        }
                        self.status = Some(status);
                        if self.export_path.trim().is_empty() {
                            if let Some(default) = self.default_export_path() {
                                self.export_path = default;
                            }
                        }
                        Task::none()
                    }
                    Err(err) => shared.fail_with(
                        crate::notice::Origin::Settings,
                        crate::notice::Place::Toast,
                        "input.status",
                        "Could not read the Kanata setup.",
                        Some(err.details()),
                    ),
                }
            }
            Message::CheckLoaded(result) => {
                shared.busy = false;
                match result {
                    Ok(check) => {
                        self.check = Some(check);
                        self.message = None;
                    }
                    Err(err) => {
                        self.check = None;
                        self.message = Some(err.summary());
                        return shared.fail_with(
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.validate",
                            "Could not validate the Kanata config.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::Applied(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.apply");
                        let detail = match &report.backup_path {
                            Some(backup) => format!(
                                "Kanata setup applied: {}. Previous config backed up to {backup}.",
                                report.config_path
                            ),
                            None => format!("Kanata setup applied: {}", report.config_path),
                        };
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.apply",
                            detail,
                            None,
                        );
                        self.message = None;
                        self.check = None;
                        self.dirty = false;
                        self.baseline = Some(self.setup());
                        self.baseline_hash =
                            (!report.config_hash.is_empty()).then_some(report.config_hash.clone());
                        self.config_conflict = None;
                        self.raw_feedback = None;
                        self.raw_feedback_error = false;
                        self.pending_import = None;
                        self.load_status = None;
                        Task::batch([
                            crate::settings::config_task(&shared.profile),
                            load_task(&shared.profile),
                        ])
                    }
                    Err(err) => {
                        if err.kind.as_deref() == Some("Conflict")
                            || err.message.contains(kanata::CONFIG_CHANGED)
                        {
                            self.config_conflict = Some(err.summary());
                            self.message = None;
                            shared.fail_with(
                                crate::notice::Origin::Settings,
                                crate::notice::Place::Toast,
                                "input.apply",
                                "Kanata config changed on disk.",
                                Some(err.details()),
                            )
                        } else {
                            self.config_conflict = None;
                            self.message = Some(err.summary());
                            shared.fail_with(
                                crate::notice::Origin::Settings,
                                crate::notice::Place::Toast,
                                "input.apply",
                                "Could not apply the Kanata setup.",
                                Some(err.details()),
                            )
                        }
                    }
                }
            }
            Message::Disabled(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.disable");
                        let detail = match (report.removed, report.config_removed) {
                            (true, true) => {
                                "Removed the start/stop commands and the shared config."
                            }
                            (true, false) => "Removed the start/stop commands.",
                            (false, true) => "Removed the shared config.",
                            (false, false) => "Nothing was managed by hyprmcsr.",
                        };
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.disable",
                            detail,
                            None,
                        );
                        self.message = None;
                        self.check = None;
                        self.initialized = false;
                        self.raw_mode = false;
                        self.baseline = None;
                        self.baseline_hash = None;
                        self.config_conflict = None;
                        self.raw_feedback = None;
                        self.raw_feedback_error = false;
                        self.dirty = false;
                        Task::batch([
                            crate::settings::config_task(&shared.profile),
                            load_task(&shared.profile),
                        ])
                    }
                    Err(err) => {
                        self.message = Some(err.summary());
                        shared.fail_with(
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.disable",
                            "Could not remove the Kanata setup.",
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::Paused(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.enabled");
                        let detail = if report.enabled {
                            "Kanata is enabled for this profile.".to_string()
                        } else {
                            "Kanata paused; the shared config was kept. Turn it on again to re-enable."
                                .to_string()
                        };
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.enabled",
                            detail,
                            None,
                        );
                        Task::batch([
                            crate::settings::config_task(&shared.profile),
                            load_task(&shared.profile),
                        ])
                    }
                    Err(err) => {
                        self.message = Some(err.summary());
                        shared.fail_with(
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.enabled",
                            "Could not change the Kanata setting.",
                            Some(err.details()),
                        )
                    }
                }
            }
            Message::Stopped(result) => {
                shared.busy = false;
                match result {
                    Ok(stopped) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.stop");
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.stop",
                            if stopped {
                                "Stopped the Kanata process tracked by hyprmcsr."
                            } else {
                                "No running Kanata process was tracked."
                            },
                            None,
                        );
                        load_task(&shared.profile)
                    }
                    Err(err) => shared.fail_with(
                        crate::notice::Origin::Settings,
                        crate::notice::Place::Toast,
                        "input.stop",
                        "Could not stop Kanata.",
                        Some(err.details()),
                    ),
                }
            }
            Message::Exported(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.export");
                        self.export_path = report.path.clone();
                        self.export_status = Some(format!("Saved a copy to {}", report.path));
                        self.message = None;
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.export",
                            format!("Kanata config exported to {}", report.path),
                            None,
                        );
                    }
                    Err(err) => {
                        self.export_status = None;
                        self.message = Some(err.summary());
                        return shared.fail_with(
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.export",
                            "Could not export the Kanata config.",
                            Some(err.details()),
                        );
                    }
                }
                Task::none()
            }
            Message::Imported(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.import");
                        let warnings = report.warnings.join(" ");
                        self.import_status = Some(format!(
                            "Imported from {}{} — loaded into the editor only; nothing is written \
                             until Apply.",
                            report.path,
                            if warnings.is_empty() {
                                String::new()
                            } else {
                                format!(" — {warnings}")
                            }
                        ));
                        match report.setup {
                            Some(setup) => {
                                self.toggle_key = setup.toggle_key;
                                self.remaps = setup
                                    .remaps
                                    .iter()
                                    .map(|remap| RemapRow {
                                        label: human_label(&remap.source),
                                        source: remap.source.clone(),
                                        target: remap.target.clone(),
                                    })
                                    .collect();
                                self.raw_mode = false;
                            }
                            None => {
                                self.raw = text_editor::Content::with_text(&report.config);
                                self.raw_mode = true;
                                self.bottom_tab = BottomTab::Advanced;
                            }
                        }
                        self.dirty = true;
                        self.check = None;
                        self.pending_import = None;
                        self.import_error = false;
                        self.message = None;
                        self.raw_feedback = None;
                        self.raw_feedback_error = false;
                        self.load_status = None;
                    }
                    Err(err) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.import");
                        self.import_error = true;
                        self.import_status = Some(format!("Could not import: {}", err.summary()));
                        self.message = None;
                    }
                }
                Task::none()
            }
            Message::ExecutableSaved(result) => {
                shared.busy = false;
                match result {
                    Ok(report) => {
                        shared.resolve(crate::notice::Origin::Settings, "input.executable");
                        self.custom_executable = match &report.source[..] {
                            "custom path" => self.custom_executable.trim().to_string(),
                            _ => self.custom_executable.clone(),
                        };
                        shared.notify(
                            crate::notice::Level::Success,
                            crate::notice::Origin::Settings,
                            crate::notice::Place::Toast,
                            "input.executable",
                            format!(
                                "Kanata executable: {} ({})",
                                report.executable.as_deref().unwrap_or("not found"),
                                report.source
                            ),
                            None,
                        );
                        load_task(&shared.profile)
                    }
                    Err(err) => shared.fail_with(
                        crate::notice::Origin::Settings,
                        crate::notice::Place::Toast,
                        "input.executable",
                        "Could not save the Kanata executable path.",
                        Some(err.details()),
                    ),
                }
            }
        }
    }

    fn use_visual(&mut self) {
        let Some(setup) = kanata::parse_setup(&self.raw.text()) else {
            let message = "This raw config cannot be mapped back to the visual editor; it stays in the raw view."
                .to_string();
            self.message = Some(message.clone());
            self.raw_feedback = Some(message);
            self.raw_feedback_error = true;
            return;
        };
        self.toggle_key = setup.toggle_key;
        self.remaps = setup
            .remaps
            .iter()
            .map(|remap| RemapRow {
                label: human_label(&remap.source),
                source: remap.source.clone(),
                target: remap.target.clone(),
            })
            .collect();
        self.raw_mode = false;
        self.check = None;
        self.export_status = None;
        self.message = None;
        self.confirm_disable = false;
        self.load_status = None;
        let dirty = match &self.baseline {
            Some(baseline) => self.visual_setup() != *baseline,
            None => true,
        };
        self.dirty = dirty;
        self.raw_feedback = Some(
            "Switched to the visual editor. Unsupported raw constructs would be dropped; switch back to raw if you need them."
                .to_string(),
        );
        self.raw_feedback_error = false;
    }

    /// The binding editor or file picker as a modal layer. It sits over the
    /// whole Settings window so editing is visibly the active task. Backdrop
    /// and blank-card clicks are blocked without dismissing; only the explicit
    /// Cancel action or Escape closes it.
    pub fn modal(&self) -> Option<Element<'_, Message>> {
        if let Some(editor) = self.editor.as_ref() {
            let card = container(self.editor_view(editor))
                .padding(18)
                .width(Length::Fixed(600.0))
                .style(style::card);
            return Some(modal_layer(opaque(card)));
        }
        if let Some(picker) = self.picker.as_ref() {
            return Some(modal_layer(opaque(picker_card(picker))));
        }
        None
    }

    pub fn view(&self, _data: &Data, shared: &Shared) -> Element<'_, Message> {
        let status = self.status.as_ref();
        let available = status.map(|status| status.available).unwrap_or(false);
        let enabled = status.map(|status| status.enabled).unwrap_or(false);
        let applied = status.map(|status| status.applied).unwrap_or(false);
        let active = enabled && applied;
        let executable_source = status
            .map(|status| status.executable_source.clone())
            .unwrap_or_default();
        let version = status
            .and_then(|status| status.version.clone())
            .unwrap_or_else(|| "unknown version".to_string());
        let permissions = status.map(|status| &status.permissions);
        let permissions_ready = permissions
            .map(|permissions| permissions.ready)
            .unwrap_or(false);
        let warnings = status
            .map(|status| status.warnings.clone())
            .unwrap_or_default();
        let legacy = status.and_then(|status| status.legacy_config.clone());

        let master_card = card(
            column![
                row![
                    text("Kanata").size(17),
                    space::horizontal(),
                    toggler(active)
                        .label("Use Kanata")
                        .on_toggle(Message::SetEnabled),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                t_muted(if active {
                    "Simple two-layer config for common remaps. For macros or custom layers, use Kanata outside this tab."
                } else if enabled {
                    "Kanata is enabled globally but not active for this profile yet. Turn it on to apply it here."
                } else {
                    "Editor paused and hidden; the saved config is kept."
                })
                .size(12),
            ]
            .spacing(6),
        );

        if !active {
            return column![master_card].into();
        }

        let has_problems = !available || !permissions_ready || !warnings.is_empty();
        let mut content = column![master_card].spacing(14);

        if has_problems {
            let mut problem = column![t_warn("Kanata needs attention.").size(13)].spacing(6);
            if !available {
                problem = problem.push(
                    t_muted("Kanata was not found. Install it or set a custom path.").size(11),
                );
            }
            if let Some(permissions) = permissions {
                if !permissions.ready {
                    problem = problem.push(
                        row![
                            permission_chip("input group", permissions.input_group),
                            permission_chip("/dev/uinput", permissions.uinput_device),
                            permission_chip("access", permissions.uinput_access),
                        ]
                        .spacing(8),
                    );
                    if self.show_setup {
                        for line in &permissions.guidance {
                            problem = problem.push(t_muted(line.clone()).size(11));
                        }
                        for command in &permissions.setup_commands {
                            problem = problem.push(
                                container(
                                    text(command.clone())
                                        .font(Font::MONOSPACE)
                                        .size(11)
                                        .width(Fill),
                                )
                                .padding(8)
                                .width(Fill)
                                .style(style::inset),
                            );
                        }
                    }
                }
            }
            for warning in &warnings {
                problem = problem.push(t_warn(warning.clone()).size(11));
            }
            if !available && self.show_setup {
                if let Some(status) = status {
                    problem = problem.push(t_muted(status.install_hint.clone()).size(11));
                }
                problem = problem.push(
                    row![
                        text_input("Custom kanata executable path", &self.custom_executable)
                            .on_input(Message::CustomExecutable)
                            .width(Fill),
                        button(text("Save path"))
                            .on_press(Message::SaveExecutable)
                            .style(style::secondary_button),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            if let Some(legacy) = &legacy {
                problem = problem
                    .push(t_muted(format!("Old per-profile config kept: {legacy}")).size(11));
            }
            let mut controls = row![].spacing(8).align_y(Alignment::Center);
            if !available || !permissions_ready {
                controls = controls.push(
                    button(text(if self.show_setup {
                        "Hide setup"
                    } else {
                        "Show setup"
                    }))
                    .on_press(Message::ShowSetup(!self.show_setup))
                    .style(style::secondary_button),
                );
            }
            controls = controls
                .push(space::horizontal())
                .push(
                    button(text("Re-check"))
                        .on_press(Message::Recheck)
                        .style(style::secondary_button),
                )
                .push(
                    button(text("Copy diagnostics"))
                        .on_press(Message::Copy(self.diagnostics()))
                        .style(style::secondary_button),
                );
            problem = problem.push(controls);
            content = content.push(
                container(problem)
                    .padding(12)
                    .width(Fill)
                    .style(style::banner_lock),
            );
        } else {
            let mut ready = format!("Kanata ready · {version}");
            if !executable_source.is_empty() {
                ready.push_str(&format!(" · via {executable_source}"));
            }
            content = content.push(
                row![
                    t_muted(ready).size(11),
                    space::horizontal(),
                    button(text("Re-check"))
                        .on_press(Message::Recheck)
                        .style(style::secondary_button),
                    button(text("Copy diagnostics"))
                        .on_press(Message::Copy(self.diagnostics()))
                        .style(style::secondary_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        if let Some(load) = &self.load_status {
            content = content.push(t_muted(load.clone()).size(11));
        }

        content = content
            .push(card(self.board_view(shared)))
            .push(card(self.list_view()))
            .push(self.apply_card(applied))
            .push(self.more_card())
            .push(
                t_muted(format!(
                    "Editing {}. Legend changes only on-screen labels, never stored Kanata names.",
                    shared.profile
                ))
                .size(11),
            );
        content.into()
    }

    fn apply_card(&self, applied: bool) -> Element<'_, Message> {
        let mut content = column![text("Apply").size(17)].spacing(8);
        let mut state = row![].spacing(8);
        state = state.push(
            t_muted(if applied {
                "Applied for this profile."
            } else {
                "Not applied yet."
            })
            .size(11),
        );
        if self.raw_mode {
            state = state.push(t_warn("Raw mode").size(11));
        }
        if self.dirty {
            state = state.push(t_warn("Unsaved changes").size(11));
        }
        content = content.push(state);
        content = content.push(
            container(
                column![
                    row![
                        t_muted("Shared (all profiles): ").size(11),
                        text("$CONFIG_ROOT/kanata/hyprmcsr.kbd")
                            .font(Font::MONOSPACE)
                            .size(11),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                    t_muted("Per profile: hyprmcsr's managed onStart/onDestroy pair only.").size(11),
                    t_muted(
                        "Apply backs up the previous managed file to hyprmcsr.kbd.bak, then writes \
                         the shared config.",
                    )
                    .size(11),
                    t_muted(
                        "Advanced: other layer formats, macros, deflocalkeys and tap-hold belong in \
                         Advanced / raw config or manual profile integration, not this visual editor.",
                    )
                    .size(11),
                ]
                .spacing(3),
            )
            .padding(10)
            .width(Fill)
            .style(style::inset),
        );

        if let Some(check) = &self.check {
            if check.valid {
                content = content.push(t_muted("Config valid.").size(11));
            } else {
                content = content.push(
                    container(
                        column![
                            text(check.output.clone())
                                .font(Font::MONOSPACE)
                                .size(11)
                                .width(Fill),
                            row![
                                button(text("Copy output"))
                                    .on_press(Message::Copy(check.output.clone()))
                                    .style(style::secondary_button)
                            ]
                            .spacing(6),
                        ]
                        .spacing(6),
                    )
                    .padding(10)
                    .width(Fill)
                    .style(style::banner_error),
                );
            }
        }
        if let Some(conflict) = &self.config_conflict {
            content = content.push(
                container(
                    column![
                        t_danger(conflict.clone()).size(12),
                        t_muted(
                            "The managed file was changed outside hyprmcsr. Reload the on-disk \
                             version before applying; your draft is kept until you confirm."
                        )
                        .size(11),
                        row![
                            button(text("Reload from disk"))
                                .on_press(Message::ReloadFromDisk)
                                .style(style::primary_button),
                            space::horizontal(),
                            button(text("Copy error"))
                                .on_press(Message::Copy(conflict.clone()))
                                .style(style::secondary_button),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Fill)
                .style(style::banner_error),
            );
        }
        if let Some(message) = &self.message {
            content = content.push(
                row![
                    t_danger(message.clone()).size(12),
                    space::horizontal(),
                    button(text("Copy error"))
                        .on_press(Message::Copy(message.clone()))
                        .style(style::secondary_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }

        content = content.push(
            row![
                tip(
                    button(text("Validate config"))
                        .on_press(Message::Validate)
                        .style(style::secondary_button),
                    "Check the generated Kanata config with kanata --check.",
                ),
                tip(
                    button(text(if applied {
                        "Apply changes"
                    } else {
                        "Apply for this profile"
                    }))
                    .on_press(Message::Apply)
                    .style(style::primary_button),
                    "Write the shared config and add the managed start/stop commands.",
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

        let preview = kanata::render(&self.setup());
        let mut preview_header = row![
            button(text(if self.show_preview {
                "Hide generated config"
            } else {
                "Show generated config"
            }))
            .on_press(Message::ShowPreview(!self.show_preview))
            .style(style::secondary_button)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if self.show_preview {
            if let Ok(config) = &preview {
                preview_header = preview_header.push(space::horizontal()).push(
                    button(text("Copy preview"))
                        .on_press(Message::Copy(config.clone()))
                        .style(style::secondary_button),
                );
            }
        }
        content = content.push(preview_header);
        if self.show_preview {
            match preview {
                Ok(config) => {
                    content = content.push(
                        container(
                            scrollable(text(config).font(Font::MONOSPACE).size(11).width(Fill))
                                .height(Length::Fixed(180.0)),
                        )
                        .padding(10)
                        .width(Fill)
                        .style(style::inset),
                    );
                }
                Err(err) => {
                    content = content.push(t_danger(err.to_string()).size(12));
                }
            }
        }

        if applied {
            content = content.push(
                container(
                    row![
                        tip(
                            button(text("Stop Kanata now"))
                                .on_press(Message::StopNow)
                                .style(style::danger_button),
                            "Stop the tracked Kanata process without removing its config.",
                        ),
                        t_muted("Ends the running Kanata process immediately.").size(11),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding(10)
                .width(Fill)
                .style(style::inset),
            );
        }

        let mut danger = column![].spacing(8);
        if self.confirm_disable {
            danger = danger.push(
                t_warn(
                    "Remove the shared config and its start/stop commands? The old per-profile \
                     file is kept. This cannot be undone.",
                )
                .size(11),
            );
            danger = danger.push(
                row![
                    button(text("Confirm removal"))
                        .on_press(Message::ConfirmDisable)
                        .style(style::danger_button),
                    button(text("Cancel"))
                        .on_press(Message::CancelDisable)
                        .style(style::secondary_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        } else {
            danger = danger.push(
                row![
                    tip(
                        button(text("Remove permanently"))
                            .on_press(Message::RequestDisable)
                            .style(style::danger_button),
                        "Delete the shared config and its managed start/stop commands.",
                    ),
                    t_muted("Deletes the shared config and stop commands.").size(11),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        content = content.push(
            container(danger)
                .padding(10)
                .width(Fill)
                .style(style::inset),
        );

        card(content)
    }

    fn more_card(&self) -> Element<'_, Message> {
        let mut tabs = row![].spacing(6);
        for tab in [BottomTab::Import, BottomTab::Export, BottomTab::Advanced] {
            let style_fn = if self.bottom_tab == tab {
                style::tab_active
            } else {
                style::tab_button
            };
            tabs = tabs.push(
                button(text(tab.label()))
                    .padding(8)
                    .on_press(Message::SelectBottomTab(tab))
                    .style(style_fn),
            );
        }
        let body = match self.bottom_tab {
            BottomTab::Import => self.import_view(),
            BottomTab::Export => self.export_view(),
            BottomTab::Advanced => self.advanced_view(),
        };
        card(column![tabs, rule::horizontal(1), body].spacing(10))
    }

    fn import_view(&self) -> Element<'_, Message> {
        let mut content = column![].spacing(8);
        if let Some(path) = &self.pending_import {
            content = content.push(
                container(
                    column![
                        t_warn("Importing replaces your unsaved editor changes. Continue?")
                            .size(11),
                        t_muted(format!("From: {path}")).size(11),
                        row![
                            button(text("Replace editor"))
                                .on_press(Message::ConfirmImport)
                                .style(style::danger_button),
                            button(text("Cancel"))
                                .on_press(Message::CancelImport)
                                .style(style::secondary_button),
                        ]
                        .spacing(8),
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Fill)
                .style(style::banner_lock),
            );
        }
        if let Some(status) = &self.import_status {
            let label: Element<'_, Message> = if self.import_error {
                t_danger(status.clone()).size(11).into()
            } else {
                t_muted(status.clone()).size(11).into()
            };
            content = content.push(
                row![
                    label,
                    space::horizontal(),
                    button(text("Copy"))
                        .on_press(Message::Copy(status.clone()))
                        .style(style::tab_button),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        content = content.push(
            row![
                text_input("~/path/to/kanata.kbd", &self.import_path)
                    .on_input(Message::ImportPath)
                    .width(Fill),
                button(text("Browse…"))
                    .on_press(Message::OpenImportPicker)
                    .style(style::secondary_button),
                button(text("Import"))
                    .on_press(Message::Import)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        );
        content = content
            .push(t_muted("Loaded into the editor only; nothing is written until Apply.").size(11));
        content.into()
    }

    fn export_view(&self) -> Element<'_, Message> {
        let mut content = column![].spacing(8);
        let default_path = self
            .default_export_path()
            .unwrap_or_else(|| format!("$CONFIG_ROOT/kanata/{}", kanata::DEFAULT_EXPORT_FILE_NAME));
        content = content.push(
            row![
                text_input(default_path.as_str(), &self.export_path)
                    .on_input(Message::ExportPath)
                    .width(Fill),
                button(text("Browse…"))
                    .on_press(Message::OpenExportPicker)
                    .style(style::secondary_button),
                button(text("Export a copy"))
                    .on_press(Message::Export)
                    .style(style::secondary_button),
            ]
            .spacing(8),
        );
        content = content.push(
            t_muted(format!(
                "Default path: {default_path} (inside the config directory). Refuses to overwrite an existing file."
            ))
            .size(11),
        );
        if let Some(status) = &self.export_status {
            content = content.push(t_ok(status.clone()).size(11));
        }
        content.into()
    }

    fn advanced_view(&self) -> Element<'_, Message> {
        let mut content = column![].spacing(8);
        content = content.push(
            t_muted(
                "Other layer formats, macros, deflocalkeys and tap-hold belong here or in the \
                     manual profile integration, not the simple visual editor.",
            )
            .size(11),
        );
        let mode_label: Element<'_, Message> = if self.raw_mode {
            t_warn("Raw mode is active.").size(11).into()
        } else {
            t_muted("Visual editor is active.").size(11).into()
        };
        content = content.push(
            row![
                mode_label,
                space::horizontal(),
                button(text(if self.raw_mode {
                    "Switch to visual editor"
                } else {
                    "Edit raw config"
                }))
                .on_press(if self.raw_mode {
                    Message::UseVisualEditor
                } else {
                    Message::SetRawMode(true)
                })
                .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        content = content.push(
            t_muted(if self.raw_mode {
                "Raw mode applies the text unchanged apart from the managed marker; the visual keyboard and remap list are ignored."
            } else {
                "Raw mode accepts any Kanata config, including macros and layers."
            })
            .size(11),
        );
        if self.raw_mode {
            content = content.push(
                text_editor(&self.raw)
                    .on_action(Message::RawAction)
                    .height(Length::Fixed(220.0))
                    .padding(10),
            );
        }
        if let Some(feedback) = &self.raw_feedback {
            if self.raw_feedback_error {
                content = content.push(t_danger(feedback.clone()).size(11));
            } else {
                content = content.push(t_ok(feedback.clone()).size(11));
            }
        }
        content = content.push(
            t_muted(
                "The default layer is active at startup; the toggle key switches to the \
                     remap layer.",
            )
            .size(11),
        );
        content = content.push(
            row![
                text_input("Custom kanata executable path", &self.custom_executable)
                    .on_input(Message::CustomExecutable)
                    .width(Fill),
                tip(
                    button(text("Save path"))
                        .on_press(Message::SaveExecutable)
                        .style(style::secondary_button),
                    "Remember the custom Kanata executable path.",
                ),
            ]
            .spacing(8),
        );
        content.into()
    }

    fn board_view(&self, shared: &Shared) -> Element<'_, Message> {
        let header = row![
            text("Keyboard").size(17),
            space::horizontal(),
            toggler(self.show_numpad)
                .label("Numpad")
                .on_toggle(Message::ToggleNumpad),
            t_muted("Legend").size(11),
            layout_button(self.legend, LegendLayout::Qwerty, Message::Legend),
            layout_button(self.legend, LegendLayout::Qwertz, Message::Legend),
            layout_button(self.legend, LegendLayout::Azerty, Message::Legend),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let mut content = column![
            header,
            t_muted("Click a key to edit. The layout changes labels only.").size(11),
        ]
        .spacing(8);

        let available = (shared.settings_width - 96.0).max(360.0);
        let gap = if self.show_numpad { 14.0 } else { 0.0 };
        let mut total_units = KEYBOARD_ROWS
            .iter()
            .map(|row| row_units(row))
            .fold(0.0_f32, f32::max);
        if self.show_numpad {
            total_units += NUMPAD_ROWS
                .iter()
                .map(|row| row_units(row))
                .fold(0.0_f32, f32::max);
        }
        let key_width = ((available - gap) / total_units).clamp(22.0, 38.0);

        let main = self.keyboard_grid(KEYBOARD_ROWS, key_width);
        let board: Element<'_, Message> = if self.show_numpad {
            row![
                main,
                container(text("")).width(Length::Fixed(gap)),
                self.keyboard_grid(NUMPAD_ROWS, key_width),
            ]
            .align_y(Alignment::Start)
            .into()
        } else {
            main
        };
        content = content.push(container(board).padding(10).width(Fill).style(style::inset));

        let unbound = self
            .remaps
            .iter()
            .filter(|row| {
                !main_keyboard_contains(&row.source)
                    && !(self.show_numpad && numpad_contains(&row.source))
            })
            .collect::<Vec<_>>();
        content = content.push(t_muted("Other bound keys").size(12));
        if unbound.is_empty() {
            content = content.push(
                t_muted("None. Keys that are not drawn above can be bound with Add remap.")
                    .size(11),
            );
        } else {
            let mut extra = row![].spacing(6);
            for row in unbound {
                extra = extra.push(
                    button(text(format!("{} ({})", row.label, row.source)))
                        .on_press(Message::KeyClicked(row.source.clone()))
                        .style(style::secondary_button),
                );
            }
            content = content.push(extra);
        }
        content.into()
    }

    fn keyboard_grid(
        &self,
        rows: &'static [&'static [(&'static str, f32)]],
        key_width: f32,
    ) -> Element<'_, Message> {
        let mut keyboard = column![].spacing(6);
        for line in rows.iter().copied() {
            let mut keys = row![].spacing(0);
            for (code, units) in line {
                keys = keys.push(self.key_slot(code, *units, key_width));
            }
            keyboard = keyboard.push(keys);
        }
        keyboard.into()
    }

    fn key_slot(&self, code: &str, units: f32, key_width: f32) -> Element<'_, Message> {
        let width = units * key_width;
        let height = (key_width * 1.12).clamp(32.0, 40.0);
        if code.is_empty() {
            return container(text(""))
                .width(Length::Fixed(width))
                .height(Length::Fixed(height))
                .into();
        }
        let bound = self
            .remaps
            .iter()
            .any(|row| row.source.eq_ignore_ascii_case(code));
        let selected = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.source.eq_ignore_ascii_case(code));
        let style_fn = if selected {
            style::primary_button
        } else if bound {
            style::key_bound
        } else {
            style::secondary_button
        };
        let short_size = if key_width < 30.0 { 8.0 } else { 10.0 };
        let code_size = if key_width < 30.0 { 7.0 } else { 8.0 };
        container(
            button(
                container(
                    column![
                        text(legend_short(code, self.legend)).size(short_size),
                        t_muted(code.to_string()).size(code_size),
                    ]
                    .width(Fill)
                    .align_x(Alignment::Center),
                )
                .width(Fill)
                .height(Fill)
                .align_y(Alignment::Center),
            )
            .width(Fill)
            .height(Fill)
            .padding(0)
            .on_press(Message::KeyClicked(code.to_string()))
            .style(style_fn),
        )
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .padding(2)
        .into()
    }

    fn list_view(&self) -> Element<'_, Message> {
        let mut toggle = column![
            t_muted("Toggle key (always present)"),
            text_input("e.g. f8", &self.toggle_key).on_input(Message::ToggleKey),
        ]
        .spacing(4)
        .width(Length::Fixed(220.0));
        if let Some(error) = self.toggle_error() {
            toggle = toggle.push(t_danger(error).size(11));
        }
        let mut list = column![
            text("Remaps").size(17),
            t_muted("The toggle key switches to the remap layer; remaps apply while it is on.")
                .size(11),
            row![
                toggle,
                t_muted("Must differ from every trigger key.").size(11),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        ]
        .spacing(10);

        for (index, row) in self.remaps.iter().enumerate() {
            list = list.push(
                row![
                    column![
                        text(format!("{} → {}", row.label, human_label(&row.target))).size(14),
                        t_muted(format!(
                            "{} ({}) sends {} ({})",
                            row.label,
                            row.source,
                            human_label(&row.target),
                            row.target
                        ))
                        .size(11),
                    ]
                    .spacing(2)
                    .width(Fill),
                    edit_button(
                        "Load this remap into the editor.",
                        Message::EditRemap(index)
                    ),
                    delete_button("Remove this remap.", Message::RemoveRemap(index)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if self.remaps.is_empty() {
            list = list.push(t_muted("No remaps yet. Click a key or add one."));
        }
        list = list.push(
            row![
                button(text("Add remap"))
                    .on_press(Message::OpenNewRemap)
                    .style(style::secondary_button),
                button(text("Clear list"))
                    .on_press(Message::ClearRemaps)
                    .style(style::danger_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        list.into()
    }

    fn editor_view(&self, editor: &Editor) -> Element<'_, Message> {
        let (source_error, target_error) = self.editor_errors(editor);
        let source: Element<'_, Message> = if editor.source.trim().is_empty() {
            t_muted("No trigger recorded yet").size(14).into()
        } else {
            text(format!(
                "{} ({})",
                human_label(&editor.source),
                editor.source
            ))
            .size(16)
            .into()
        };

        let trigger_controls: Element<'_, Message> = if editor.advanced {
            column![
                FocusWatch::new(
                    text_input("e.g. caps, lsft, kp5, lctl", &editor.source)
                        .on_input(Message::EditorSource),
                    Message::EditorSourceFocused,
                ),
                t_muted("Built-in Kanata key name. Names from deflocalkeys belong in Advanced / raw config.")
                    .size(11),
            ]
            .spacing(6)
            .into()
        } else if editor.capturing {
            column![
                container(
                    column![
                        t_warn("Waiting for a key…").size(12),
                        t_muted(
                            "Press the physical key to use as the trigger. Escape cancels recording and keeps this editor open."
                        )
                        .size(11),
                    ]
                    .spacing(4),
                )
                .padding(10)
                .width(Fill)
                .style(style::banner_lock),
                button(text("Cancel recording"))
                    .on_press(Message::StopCapture)
                    .style(style::secondary_button),
            ]
            .spacing(6)
            .into()
        } else {
            column![
                button(text("Record key"))
                    .on_press(Message::RecordKey)
                    .style(style::secondary_button),
                t_muted(
                    "Click Record key, then press the physical key. Escape closes the editor when recording is not active."
                )
                .size(11),
            ]
            .spacing(6)
            .into()
        };

        let mut trigger_section = column![
            text("Trigger (physical key)").size(13),
            source,
            trigger_controls,
            t_muted("The stored Kanata name stays the same in every legend layout.").size(11),
        ]
        .spacing(6)
        .width(Fill);
        if let Some(error) = source_error {
            if !editor.source.trim().is_empty() {
                trigger_section =
                    trigger_section.push(t_danger(format!("Trigger: {error}")).size(11));
            }
        }

        let suggestions = suggestion_grid(&target_suggestions(&editor.target));
        let mut send_section = column![
            text("Send (target)").size(13),
            FocusWatch::new(
                text_input("e.g. Enter, ret, S-1, kp+", &editor.target)
                    .on_input(Message::EditorTarget),
                Message::EditorTargetFocused,
            ),
            t_muted(
                "Type to filter or enter a known Kanata key name; output chords such as S-1 or kp+ are allowed."
            )
            .size(11),
            suggestions,
        ]
        .spacing(6)
        .width(Fill);
        if let Some(error) = target_error {
            if !editor.target.trim().is_empty() {
                send_section = send_section.push(t_danger(format!("Target: {error}")).size(11));
            }
        }

        let mut content = column![
            text(if editor.index.is_some() {
                "Edit binding"
            } else {
                "New binding"
            })
            .size(17),
            t_muted(
                "Stage this remap in the draft. Nothing changes until you press Apply changes."
            )
            .size(11),
            row![
                container(trigger_section)
                    .padding(12)
                    .width(Fill)
                    .style(style::inset),
                container(send_section)
                    .padding(12)
                    .width(Fill)
                    .style(style::inset),
            ]
            .spacing(10)
            .align_y(Alignment::Start),
        ]
        .spacing(10);

        if let Some(message) = &editor.message {
            content = content.push(
                container(t_danger(message.clone()).size(12))
                    .padding(10)
                    .width(Fill)
                    .style(style::banner_error),
            );
        }

        let manual_hint = if editor.advanced {
            "Manual key names is on: type the trigger in the Trigger field and the target as a Kanata key name or output chord. Key presses no longer set the trigger."
        } else if editor.capturing {
            "Recording is active: press the next key to set the trigger. Escape cancels recording only; Cancel leaves the editor."
        } else {
            "Manual key names is off: use Record key to set the trigger. Typing in other fields never changes it."
        };
        let manual_row = row![
            button(text(if editor.advanced {
                "Manual key names: on"
            } else {
                "Manual key names: off"
            }))
            .on_press(Message::ToggleAdvancedEditor)
            .style(style::secondary_button),
            t_muted(manual_hint).size(11),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        content = content.push(
            container(manual_row)
                .padding(10)
                .width(Fill)
                .style(style::inset),
        );
        content = content.push(
            row![
                space::horizontal(),
                button(text("Save binding"))
                    .on_press(Message::SaveEditor)
                    .style(style::primary_button),
                button(text("Cancel"))
                    .on_press(Message::CancelEditor)
                    .style(style::secondary_button),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        content.into()
    }
}

fn permission_chip(label: &str, ok: bool) -> Element<'static, Message> {
    let value = if ok { "OK" } else { "missing" };
    if ok {
        t_ok(format!("{label}: {value} ")).size(11).into()
    } else {
        t_warn(format!("{label}: {value} ")).size(11).into()
    }
}

fn layout_button(
    current: LegendLayout,
    layout: LegendLayout,
    on_press: impl Fn(LegendLayout) -> Message + 'static,
) -> Element<'static, Message> {
    let style_fn = if current == layout {
        style::tab_active
    } else {
        style::secondary_button
    };
    button(text(layout.label()).size(11))
        .on_press(on_press(layout))
        .style(style_fn)
        .into()
}

fn human_label(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    if let Some(letter) = lower.strip_prefix("f").and_then(|n| n.parse::<u8>().ok()) {
        if (1..=24).contains(&letter) && lower.len() <= 3 {
            return format!("F{letter}");
        }
    }
    if lower.len() == 1 && lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        return lower.to_ascii_uppercase();
    }
    if let Some(digit) = lower.strip_prefix("kp") {
        if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) {
            return format!("Num {digit}");
        }
    }
    let label = match lower.as_str() {
        "esc" => "Escape",
        "ret" => "Enter",
        "spc" => "Space",
        "tab" => "Tab",
        "bspc" => "Backspace",
        "del" => "Delete",
        "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pgup" => "Page Up",
        "pgdn" => "Page Down",
        "up" => "Up arrow",
        "down" => "Down arrow",
        "left" => "Left arrow",
        "rght" => "Right arrow",
        "caps" => "Caps Lock",
        "lsft" => "Left Shift",
        "rsft" => "Right Shift",
        "lctl" => "Left Ctrl",
        "rctl" => "Right Ctrl",
        "lalt" => "Left Alt",
        "ralt" => "Right Alt",
        "lmet" => "Left Meta",
        "rmet" => "Right Meta",
        "menu" => "Menu",
        "prtsc" => "Print Screen",
        "slck" => "Scroll Lock",
        "pause" => "Pause",
        "nlck" => "Num Lock",
        "kp." => "Num .",
        "kp+" => "Num +",
        "kp-" => "Num -",
        "kp*" => "Num *",
        "kp/" => "Num /",
        "kprt" => "Num Enter",
        "-" => "Minus",
        "=" => "Equals",
        "[" => "Left bracket",
        "]" => "Right bracket",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" => "Apostrophe",
        "`" => "Grave",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        _ => return code.to_string(),
    };
    label.to_string()
}

fn legend_short(code: &str, layout: LegendLayout) -> String {
    let mut value = code.to_ascii_lowercase();
    if value.len() == 1 {
        match (layout, value.as_str()) {
            (LegendLayout::Qwertz, "y") => value = "z".to_string(),
            (LegendLayout::Qwertz, "z") => value = "y".to_string(),
            (LegendLayout::Azerty, "a") => value = "q".to_string(),
            (LegendLayout::Azerty, "q") => value = "a".to_string(),
            (LegendLayout::Azerty, "w") => value = "z".to_string(),
            (LegendLayout::Azerty, "z") => value = "w".to_string(),
            (LegendLayout::Azerty, "m") => value = ";".to_string(),
            _ => {}
        }
        return value.to_ascii_uppercase();
    }
    if let Some(digit) = value.strip_prefix("kp") {
        if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) {
            return digit.to_string();
        }
    }
    match (layout, value.as_str()) {
        (LegendLayout::Qwertz, "-") => "ß".to_string(),
        (LegendLayout::Qwertz, "=") => "´".to_string(),
        (LegendLayout::Azerty, "-") => ") ".to_string(),
        _ => match value.as_str() {
            "ret" => "Enter".to_string(),
            "spc" => "Space".to_string(),
            "bspc" => "Bksp".to_string(),
            "caps" => "Caps".to_string(),
            "lsft" | "rsft" => "Shift".to_string(),
            "lctl" | "rctl" => "Ctrl".to_string(),
            "lalt" | "ralt" => "Alt".to_string(),
            "lmet" | "rmet" => "Meta".to_string(),
            "nlck" => "Num".to_string(),
            "kp." => ".".to_string(),
            "kp+" => "+".to_string(),
            "kp-" => "-".to_string(),
            "kp*" => "*".to_string(),
            "kp/" => "/".to_string(),
            "kprt" => "Enter".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            "left" => "←".to_string(),
            "rght" => "→".to_string(),
            other => other.to_ascii_uppercase(),
        },
    }
}

fn catalog() -> &'static [&'static str] {
    kanata::key_catalog()
}

fn target_suggestions(search: &str) -> Vec<&'static str> {
    const COMMON: &[&str] = &[
        "ret", "spc", "esc", "f3", "f4", "f14", "f15", "f16", "f17", "f18", "f19", "f23",
    ];
    let needle = search.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return COMMON.to_vec();
    }
    let mut matches = Vec::new();
    for code in catalog() {
        let label = human_label(code).to_ascii_lowercase();
        if code.to_ascii_lowercase().contains(&needle) || label.contains(&needle) {
            matches.push(*code);
        }
        if matches.len() >= 12 {
            break;
        }
    }
    if matches.is_empty() {
        return COMMON.to_vec();
    }
    matches
}

/// Fixed-width suggestion slots. The column count and slot width never depend
/// on the number of suggestions or the window width, so the buttons do not
/// jump around while the target filter changes.
fn suggestion_grid(codes: &[&'static str]) -> Element<'static, Message> {
    const COLUMNS: usize = 2;
    const SLOT_WIDTH: f32 = 118.0;
    let mut grid = column![].spacing(6);
    for chunk in codes.chunks(COLUMNS) {
        let mut line = row![].spacing(6);
        for code in chunk {
            line = line.push(
                container(
                    button(text(format!("{} ({code})", human_label(code))).size(11))
                        .width(Fill)
                        .padding(4)
                        .on_press(Message::EditorTarget((*code).to_string()))
                        .style(style::secondary_button),
                )
                .width(Length::Fixed(SLOT_WIDTH)),
            );
        }
        for _ in chunk.len()..COLUMNS {
            line = line.push(container(text("")).width(Length::Fixed(SLOT_WIDTH)));
        }
        grid = grid.push(line);
    }
    grid.into()
}

/// A generic ANSI-style keyboard without a numpad. Empty codes are visual
/// spacers used to align the navigation and arrow clusters; the unit widths
/// keep the rows the same total width.
const KEYBOARD_ROWS: &[&[(&str, f32)]] = &[
    &[
        ("esc", 1.0),
        ("f1", 1.0),
        ("f2", 1.0),
        ("f3", 1.0),
        ("f4", 1.0),
        ("f5", 1.0),
        ("f6", 1.0),
        ("f7", 1.0),
        ("f8", 1.0),
        ("f9", 1.0),
        ("f10", 1.0),
        ("f11", 1.0),
        ("f12", 1.0),
        ("", 2.1),
        ("prtsc", 1.0),
        ("slck", 1.0),
        ("pause", 1.0),
    ],
    &[
        ("`", 1.0),
        ("1", 1.0),
        ("2", 1.0),
        ("3", 1.0),
        ("4", 1.0),
        ("5", 1.0),
        ("6", 1.0),
        ("7", 1.0),
        ("8", 1.0),
        ("9", 1.0),
        ("0", 1.0),
        ("-", 1.0),
        ("=", 1.0),
        ("bspc", 1.6),
        ("", 0.5),
        ("ins", 1.0),
        ("home", 1.0),
        ("pgup", 1.0),
    ],
    &[
        ("tab", 1.4),
        ("q", 1.0),
        ("w", 1.0),
        ("e", 1.0),
        ("r", 1.0),
        ("t", 1.0),
        ("y", 1.0),
        ("u", 1.0),
        ("i", 1.0),
        ("o", 1.0),
        ("p", 1.0),
        ("[", 1.0),
        ("]", 1.0),
        ("\\", 1.2),
        ("", 0.5),
        ("del", 1.0),
        ("end", 1.0),
        ("pgdn", 1.0),
    ],
    &[
        ("caps", 1.6),
        ("a", 1.0),
        ("s", 1.0),
        ("d", 1.0),
        ("f", 1.0),
        ("g", 1.0),
        ("h", 1.0),
        ("j", 1.0),
        ("k", 1.0),
        ("l", 1.0),
        (";", 1.0),
        ("'", 1.0),
        ("ret", 2.0),
    ],
    &[
        ("lsft", 2.3),
        ("z", 1.0),
        ("x", 1.0),
        ("c", 1.0),
        ("v", 1.0),
        ("b", 1.0),
        ("n", 1.0),
        ("m", 1.0),
        (",", 1.0),
        (".", 1.0),
        ("/", 1.0),
        ("rsft", 2.3),
        ("", 0.5),
        ("", 1.0),
        ("up", 1.0),
    ],
    &[
        ("lctl", 1.3),
        ("lmet", 1.3),
        ("lalt", 1.3),
        ("spc", 5.5),
        ("ralt", 1.3),
        ("rmet", 1.3),
        ("menu", 1.3),
        ("rctl", 1.3),
        ("", 0.5),
        ("left", 1.0),
        ("down", 1.0),
        ("rght", 1.0),
    ],
];

const NUMPAD_ROWS: &[&[(&str, f32)]] = &[
    &[("nlck", 1.0), ("kp/", 1.0), ("kp*", 1.0), ("kp-", 1.0)],
    &[("kp7", 1.0), ("kp8", 1.0), ("kp9", 1.0), ("kp+", 1.0)],
    &[("kp4", 1.0), ("kp5", 1.0), ("kp6", 1.0), ("", 1.0)],
    &[("kp1", 1.0), ("kp2", 1.0), ("kp3", 1.0), ("kprt", 1.0)],
    &[("kp0", 2.0), ("kp.", 1.0), ("", 1.0)],
];

fn row_units(row: &[(&str, f32)]) -> f32 {
    row.iter().map(|(_, units)| *units).sum()
}

fn main_keyboard_contains(code: &str) -> bool {
    KEYBOARD_ROWS
        .iter()
        .any(|line| line.iter().any(|(key, _)| key.eq_ignore_ascii_case(code)))
}

fn numpad_contains(code: &str) -> bool {
    NUMPAD_ROWS
        .iter()
        .any(|line| line.iter().any(|(key, _)| key.eq_ignore_ascii_case(code)))
}

fn captured_key(key: &keyboard::Key, physical: key::Physical) -> Option<&'static str> {
    if let key::Physical::Code(code) = physical {
        if let Some(value) = code_to_kanata(code) {
            return Some(value);
        }
    }
    if let keyboard::Key::Named(named) = key {
        return named_to_kanata(*named);
    }
    if let keyboard::Key::Character(text) = key {
        let value = text.to_ascii_lowercase();
        if value.len() == 1 {
            let ch = value.chars().next()?;
            if ch.is_ascii_alphanumeric() {
                return Some(match ch {
                    'a' => "a",
                    'b' => "b",
                    'c' => "c",
                    'd' => "d",
                    'e' => "e",
                    'f' => "f",
                    'g' => "g",
                    'h' => "h",
                    'i' => "i",
                    'j' => "j",
                    'k' => "k",
                    'l' => "l",
                    'm' => "m",
                    'n' => "n",
                    'o' => "o",
                    'p' => "p",
                    'q' => "q",
                    'r' => "r",
                    's' => "s",
                    't' => "t",
                    'u' => "u",
                    'v' => "v",
                    'w' => "w",
                    'x' => "x",
                    'y' => "y",
                    'z' => "z",
                    '0' => "0",
                    '1' => "1",
                    '2' => "2",
                    '3' => "3",
                    '4' => "4",
                    '5' => "5",
                    '6' => "6",
                    '7' => "7",
                    '8' => "8",
                    '9' => "9",
                    _ => return None,
                });
            }
        }
    }
    None
}

fn named_to_kanata(named: keyboard::key::Named) -> Option<&'static str> {
    use keyboard::key::Named;
    Some(match named {
        Named::Enter => "ret",
        Named::Space => "spc",
        Named::Tab => "tab",
        Named::Backspace => "bspc",
        Named::Delete => "del",
        Named::Insert => "ins",
        Named::Home => "home",
        Named::End => "end",
        Named::PageUp => "pgup",
        Named::PageDown => "pgdn",
        Named::ArrowUp => "up",
        Named::ArrowDown => "down",
        Named::ArrowLeft => "left",
        Named::ArrowRight => "rght",
        Named::CapsLock => "caps",
        Named::Shift => "lsft",
        Named::Control => "lctl",
        Named::Alt => "lalt",
        Named::Super | Named::Meta => "lmet",
        Named::Escape => "esc",
        Named::PrintScreen => "prtsc",
        Named::ScrollLock => "slck",
        Named::Pause => "pause",
        Named::NumLock => "nlck",
        _ => return None,
    })
}

fn code_to_kanata(code: key::Code) -> Option<&'static str> {
    use key::Code;
    Some(match code {
        Code::KeyA => "a",
        Code::KeyB => "b",
        Code::KeyC => "c",
        Code::KeyD => "d",
        Code::KeyE => "e",
        Code::KeyF => "f",
        Code::KeyG => "g",
        Code::KeyH => "h",
        Code::KeyI => "i",
        Code::KeyJ => "j",
        Code::KeyK => "k",
        Code::KeyL => "l",
        Code::KeyM => "m",
        Code::KeyN => "n",
        Code::KeyO => "o",
        Code::KeyP => "p",
        Code::KeyQ => "q",
        Code::KeyR => "r",
        Code::KeyS => "s",
        Code::KeyT => "t",
        Code::KeyU => "u",
        Code::KeyV => "v",
        Code::KeyW => "w",
        Code::KeyX => "x",
        Code::KeyY => "y",
        Code::KeyZ => "z",
        Code::Digit0 => "0",
        Code::Digit1 => "1",
        Code::Digit2 => "2",
        Code::Digit3 => "3",
        Code::Digit4 => "4",
        Code::Digit5 => "5",
        Code::Digit6 => "6",
        Code::Digit7 => "7",
        Code::Digit8 => "8",
        Code::Digit9 => "9",
        Code::F1 => "f1",
        Code::F2 => "f2",
        Code::F3 => "f3",
        Code::F4 => "f4",
        Code::F5 => "f5",
        Code::F6 => "f6",
        Code::F7 => "f7",
        Code::F8 => "f8",
        Code::F9 => "f9",
        Code::F10 => "f10",
        Code::F11 => "f11",
        Code::F12 => "f12",
        Code::F13 => "f13",
        Code::F14 => "f14",
        Code::F15 => "f15",
        Code::F16 => "f16",
        Code::F17 => "f17",
        Code::F18 => "f18",
        Code::F19 => "f19",
        Code::F20 => "f20",
        Code::F21 => "f21",
        Code::F22 => "f22",
        Code::F23 => "f23",
        Code::F24 => "f24",
        Code::Escape => "esc",
        Code::Enter => "ret",
        Code::Space => "spc",
        Code::Tab => "tab",
        Code::Backspace => "bspc",
        Code::Delete => "del",
        Code::Insert => "ins",
        Code::Home => "home",
        Code::End => "end",
        Code::PageUp => "pgup",
        Code::PageDown => "pgdn",
        Code::ArrowUp => "up",
        Code::ArrowDown => "down",
        Code::ArrowLeft => "left",
        Code::ArrowRight => "rght",
        Code::CapsLock => "caps",
        Code::ShiftLeft => "lsft",
        Code::ShiftRight => "rsft",
        Code::ControlLeft => "lctl",
        Code::ControlRight => "rctl",
        Code::AltLeft => "lalt",
        Code::AltRight => "ralt",
        Code::SuperLeft => "lmet",
        Code::SuperRight => "rmet",
        Code::ContextMenu => "menu",
        Code::Backquote => "`",
        Code::Minus => "-",
        Code::Equal => "=",
        Code::BracketLeft => "[",
        Code::BracketRight => "]",
        Code::Backslash => "\\",
        Code::Semicolon => ";",
        Code::Quote => "'",
        Code::Comma => ",",
        Code::Period => ".",
        Code::Slash => "/",
        Code::NumLock => "nlck",
        Code::Numpad0 => "kp0",
        Code::Numpad1 => "kp1",
        Code::Numpad2 => "kp2",
        Code::Numpad3 => "kp3",
        Code::Numpad4 => "kp4",
        Code::Numpad5 => "kp5",
        Code::Numpad6 => "kp6",
        Code::Numpad7 => "kp7",
        Code::Numpad8 => "kp8",
        Code::Numpad9 => "kp9",
        Code::NumpadAdd => "kp+",
        Code::NumpadSubtract => "kp-",
        Code::NumpadMultiply => "kp*",
        Code::NumpadDivide => "kp/",
        Code::NumpadDecimal => "kp.",
        Code::NumpadEnter => "kprt",
        _ => return None,
    })
}

#[derive(Default)]
struct FocusWatchState {
    focused: bool,
}

struct FocusWatch<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    on_focus: Box<dyn Fn(bool) -> Message + 'a>,
}

impl<'a, Message, Theme, Renderer> FocusWatch<'a, Message, Theme, Renderer> {
    fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        on_focus: impl Fn(bool) -> Message + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            on_focus: Box::new(on_focus),
        }
    }
}

struct FocusProbe<'a> {
    focused: &'a mut Option<bool>,
}

impl Operation for FocusProbe<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        _bounds: iced::Rectangle,
        state: &mut dyn Focusable,
    ) {
        *self.focused = Some(state.is_focused());
    }
}

impl<Message, Theme, Renderer> iced::advanced::Widget<Message, Theme, Renderer>
    for FocusWatch<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FocusWatchState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(FocusWatchState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::advanced::mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let mut focused = None;
        let mut probe = FocusProbe {
            focused: &mut focused,
        };
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut probe);
        let Some(focused) = focused else {
            return;
        };
        let state: &mut FocusWatchState = tree.state.downcast_mut();
        if state.focused != focused {
            state.focused = focused;
            shell.publish((self.on_focus)(focused));
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::advanced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &Renderer,
    ) -> iced::advanced::mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        renderer_style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::advanced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            renderer_style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<FocusWatch<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: 'a + iced::advanced::renderer::Renderer,
{
    fn from(watch: FocusWatch<'a, Message, Theme, Renderer>) -> Self {
        Element::new(watch)
    }
}

fn modal_layer<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    let scrim: Element<'a, Message> = opaque(
        container(text(""))
            .width(Fill)
            .height(Fill)
            .style(style::scrim_layer),
    );
    let layer: Element<'a, Message> = container(content)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    Stack::with_children([scrim, layer])
        .width(Fill)
        .height(Fill)
        .into()
}

fn picker_card(picker: &Picker) -> Element<'_, Message> {
    let title = match picker.mode {
        PickerMode::Import => "Choose a Kanata config",
        PickerMode::Export => "Choose an export location",
    };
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
                .width(Fill)
                .padding(6)
                .on_press(message)
                .style(style_fn),
        );
    }
    if picker.entries.is_empty() {
        list = list.push(t_muted("No entries"));
    }
    let listing = scrollable(list).height(Length::Fixed(260.0)).width(Fill);

    let mut body = column![
        text(title).size(18),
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
            .width(Fill)
            .style(style::inset),
    ]
    .spacing(10);

    if picker.mode == PickerMode::Export {
        body = body.push(
            row![
                t_muted("File name").size(11),
                text_input(kanata::DEFAULT_EXPORT_FILE_NAME, &picker.filename)
                    .on_input(Message::PickerFilename)
                    .width(Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    if let Some(error) = &picker.error {
        body = body.push(t_danger(error.clone()).size(11));
    }
    let mut actions = row![].spacing(8).align_y(Alignment::Center);
    if picker.mode == PickerMode::Export {
        actions = actions.push(
            button(text("Use this path"))
                .on_press(Message::PickerConfirm)
                .style(style::primary_button),
        );
    }
    actions = actions.push(
        button(text("Cancel"))
            .on_press(Message::PickerCancel)
            .style(style::secondary_button),
    );
    body = body.push(actions);

    container(body)
        .padding(18)
        .width(Length::Fixed(620.0))
        .style(style::card)
        .into()
}

#[cfg(test)]
mod tests {
    use super::{Editor, LegendLayout, Message, Tab};
    use crate::app::{self, App, Shared};
    use crate::notice::Place;
    use crate::settings::{Data, SettingsTab};
    use hyprmcsr_core::kanata::Setup;
    use hyprmcsr_core::protocol::{KanataApplyReport, KanataExportReport, KanataStatusReport};
    use iced::widget::text_editor;

    fn status_with(setup: Setup) -> KanataStatusReport {
        KanataStatusReport {
            available: true,
            enabled: true,
            setup,
            ..KanataStatusReport::default()
        }
    }

    fn key_pressed(
        key: iced::keyboard::Key,
        physical_key: iced::keyboard::key::Physical,
        modifiers: iced::keyboard::Modifiers,
    ) -> iced::keyboard::Event {
        iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key,
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
    }

    fn open_input_editor(app: &mut App) {
        let _ = app.update(app::Message::OpenSettings);
        app.settings.tab = SettingsTab::Input;
        let _ = app.update(app::Message::Settings(crate::settings::Message::InputTab(
            Message::OpenNewRemap,
        )));
    }

    #[test]
    fn typing_shift_and_s_in_manual_target_leaves_trigger_unchanged() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: String::new(),
                advanced: true,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Shift),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::ShiftLeft),
                iced::keyboard::Modifiers::SHIFT,
            )),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Character("S".into()),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyS),
                iced::keyboard::Modifiers::SHIFT,
            )),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::EditorTarget("S-1".to_string()),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "lctl");
        assert_eq!(editor.target, "S-1");
        assert!(editor.message.is_none());
    }

    #[test]
    fn ctrl_and_backspace_in_manual_trigger_field_do_not_capture_ltl() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "f3".to_string(),
                target: "ret".to_string(),
                advanced: true,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Control),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::ControlLeft),
                iced::keyboard::Modifiers::CTRL,
            )),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Backspace),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Backspace),
                iced::keyboard::Modifiers::CTRL,
            )),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "f3");
        assert!(editor.message.is_none());
        let _ = tab.update(
            Message::EditorSource("f".to_string()),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.as_ref().unwrap().source, "f");
    }

    #[test]
    fn key_routing_does_not_capture_while_typing_in_manual_editor() {
        let mut app = App::default();
        open_input_editor(&mut app);
        let id = app.settings_id.expect("settings window id");
        let _ = app.update(app::Message::Settings(crate::settings::Message::InputTab(
            Message::ToggleAdvancedEditor,
        )));
        {
            let editor = app
                .settings
                .input_tab
                .editor
                .as_mut()
                .expect("editor stays open");
            editor.source = "lctl".to_string();
            editor.target = String::new();
        }
        let _ = app.update(app::Message::KeyRouting {
            window: id,
            event: key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Shift),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::ShiftLeft),
                iced::keyboard::Modifiers::SHIFT,
            ),
            listened: true,
        });
        let editor = app
            .settings
            .input_tab
            .editor
            .as_ref()
            .expect("editor stays open");
        assert_eq!(editor.source, "lctl");
    }

    #[test]
    fn focused_target_in_manual_off_does_not_capture_trigger_keys() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: String::new(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::EditorTargetFocused(true), &mut data, &mut shared);
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Shift),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::ShiftLeft),
                iced::keyboard::Modifiers::SHIFT,
            )),
            &mut data,
            &mut shared,
        );
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.as_ref().unwrap().source, "lctl");

        let _ = tab.update(Message::EditorTargetFocused(false), &mut data, &mut shared);
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.as_ref().unwrap().source, "lctl");

        let _ = tab.update(Message::RecordKey, &mut data, &mut shared);
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.as_ref().unwrap().source, "f13");
    }

    #[test]
    fn key_press_without_explicit_recording_does_not_change_trigger() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "lctl");
        assert!(editor.message.is_none());
    }

    #[test]
    fn key_routing_captures_f13_only_after_record_key() {
        let mut app = App::default();
        open_input_editor(&mut app);
        let id = app.settings_id.expect("settings window id");
        let f13 = || app::Message::KeyRouting {
            window: id,
            event: key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            ),
            listened: true,
        };
        let _ = app.update(f13());
        let editor = app
            .settings
            .input_tab
            .editor
            .as_ref()
            .expect("editor stays open");
        assert!(editor.source.is_empty());
        assert!(!editor.capturing);

        let _ = app.update(app::Message::Settings(crate::settings::Message::InputTab(
            Message::RecordKey,
        )));
        assert!(app.settings.input_tab.editor.as_ref().unwrap().capturing);
        let _ = app.update(f13());
        let editor = app
            .settings
            .input_tab
            .editor
            .as_ref()
            .expect("editor stays open");
        assert_eq!(editor.source, "f13");
        assert!(!editor.capturing);
        assert!(editor.message.is_none());
    }

    #[test]
    fn record_key_captures_one_key_then_stops() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::RecordKey, &mut data, &mut shared);
        assert!(tab.editor.as_ref().unwrap().capturing);

        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "f13");
        assert!(!editor.capturing);

        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::F14),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F14),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.editor.as_ref().unwrap().source, "f13");
    }

    #[test]
    fn escape_while_recording_only_cancels_recording() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::RecordKey, &mut data, &mut shared);
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert!(!editor.capturing);
        assert_eq!(editor.source, "lctl");

        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert!(tab.editor.is_none());
    }

    #[test]
    fn typing_keys_or_target_text_never_changes_the_trigger_without_recording() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: String::new(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::EditorTargetFocused(true), &mut data, &mut shared);
        for key in [
            iced::keyboard::Key::Named(iced::keyboard::key::Named::Shift),
            iced::keyboard::Key::Character("S".into()),
            iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
        ] {
            let _ = tab.update(
                Message::KeyEvent(key_pressed(
                    key,
                    iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyS),
                    iced::keyboard::Modifiers::SHIFT,
                )),
                &mut data,
                &mut shared,
            );
        }
        let _ = tab.update(
            Message::EditorTarget("S-1".to_string()),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "lctl");
        assert_eq!(editor.target, "S-1");
        assert!(!editor.capturing);
    }

    #[test]
    fn record_key_is_ignored_while_manual_key_names_is_on() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "lctl".to_string(),
                target: "ret".to_string(),
                advanced: true,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::RecordKey, &mut data, &mut shared);
        assert!(!tab.editor.as_ref().unwrap().capturing);
    }

    #[test]
    fn cancel_save_and_escape_close_or_commit_the_editor() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "a".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let before = tab.remaps.len();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::CancelEditor, &mut data, &mut shared);
        assert!(tab.editor.is_none());
        assert_eq!(tab.remaps.len(), before);

        let _ = tab.update(Message::OpenNewRemap, &mut data, &mut shared);
        tab.editor.as_mut().unwrap().source = "b".to_string();
        tab.editor.as_mut().unwrap().target = "esc".to_string();
        let _ = tab.update(Message::SaveEditor, &mut data, &mut shared);
        assert!(tab.editor.is_none());
        assert_eq!(tab.remaps.len(), before + 1);
        assert_eq!(tab.remaps.last().unwrap().source, "b");

        let _ = tab.update(Message::OpenNewRemap, &mut data, &mut shared);
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert!(tab.editor.is_none());
    }

    #[test]
    fn escape_closes_the_picker_modal() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.open_picker(super::PickerMode::Import);
        assert!(tab.picker.is_some());
        let _ = tab.update(
            Message::KeyEvent(key_pressed(
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
                iced::keyboard::Modifiers::NONE,
            )),
            &mut data,
            &mut shared,
        );
        assert!(tab.picker.is_none());
        assert!(tab.modal().is_none());
    }

    #[test]
    fn first_status_load_uses_managed_remaps() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(status_with(Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "esc".to_string(),
                    }],
                    raw: None,
                }))),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.toggle_key, "f8");
        assert_eq!(tab.remaps.len(), 1);
        assert_eq!(tab.remaps[0].source, "caps");
        assert_eq!(tab.remaps[0].target, "esc");
    }

    #[test]
    fn profile_switch_restores_the_visible_starter_list() {
        let mut tab = Tab {
            remaps: Vec::new(),
            ..Tab::default()
        };
        tab.profile_switch();
        assert!(
            tab.remaps
                .iter()
                .any(|row| row.source == "caps" && row.target == "7")
        );
        assert!(
            tab.remaps
                .iter()
                .any(|row| row.source == "r" && row.target == "5")
        );
        assert!(
            tab.remaps
                .iter()
                .any(|row| row.source == "v" && row.target == "f3")
        );
        assert!(!tab.remaps.iter().any(|row| row.source == "b"));
    }

    #[test]
    fn turning_on_use_kanata_applies_the_setup_without_a_second_step() {
        let mut tab = Tab {
            status: Some(KanataStatusReport {
                available: true,
                enabled: false,
                applied: false,
                ..KanataStatusReport::default()
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SetEnabled(true), &mut data, &mut shared);
        assert!(shared.busy);
        assert!(tab.message.is_none());
    }

    #[test]
    fn turning_on_use_kanata_with_no_remaps_explains_the_problem() {
        let mut tab = Tab {
            status: Some(KanataStatusReport {
                available: true,
                enabled: false,
                applied: false,
                ..KanataStatusReport::default()
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        let _ = tab.update(Message::ConfirmClearRemaps, &mut data, &mut shared);
        let _ = tab.update(Message::SetEnabled(true), &mut data, &mut shared);
        assert!(!shared.busy);
        assert!(tab.message.as_deref().is_some_and(|m| m.contains("remap")));
        assert!(shared.notices.at(Place::Toast).next().is_some());
    }

    #[test]
    fn validation_failure_is_shown_inline() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        let _ = tab.update(Message::ConfirmClearRemaps, &mut data, &mut shared);
        let _ = tab.update(Message::Validate, &mut data, &mut shared);
        assert!(tab.message.is_some());
        assert!(tab.check.is_none());
    }

    #[test]
    fn clicking_a_key_opens_an_editor_for_that_trigger() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::KeyClicked("a".to_string()), &mut data, &mut shared);
        let editor = tab.editor.as_ref().expect("editor");
        assert_eq!(editor.source, "a");
    }

    #[test]
    fn manual_key_names_reject_unknown_trigger_without_mutating_remaps() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "bogus".to_string(),
                target: "ret".to_string(),
                advanced: true,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let before = tab.remaps.clone();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SaveEditor, &mut data, &mut shared);
        assert_eq!(tab.remaps.len(), before.len());
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "bogus");
        assert_eq!(editor.target, "ret");
        assert!(
            editor
                .message
                .as_deref()
                .is_some_and(|m| m.contains("invalid Kanata"))
        );
    }

    #[test]
    fn manual_key_names_reject_unknown_target_without_mutating_remaps() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "b".to_string(),
                target: "bogus".to_string(),
                advanced: true,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let before = tab.remaps.clone();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SaveEditor, &mut data, &mut shared);
        assert_eq!(tab.remaps.len(), before.len());
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "b");
        assert_eq!(editor.target, "bogus");
        assert!(
            editor
                .message
                .as_deref()
                .is_some_and(|m| m.contains("invalid Kanata"))
        );
    }

    #[test]
    fn manual_off_unknown_target_is_reported_inline_without_saving() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "b".to_string(),
                target: "not_a_key".to_string(),
                advanced: false,
                capturing: false,
                message: None,
            }),
            ..Tab::default()
        };
        let before = tab.remaps.clone();
        let (_, target_error) = tab
            .editor_errors(tab.editor.as_ref().expect("editor"))
            .clone();
        assert!(target_error.is_some());
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SaveEditor, &mut data, &mut shared);
        assert_eq!(tab.remaps.len(), before.len());
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.target, "not_a_key");
        assert!(editor.message.is_some());
    }

    #[test]
    fn unsupported_key_event_reports_inline_feedback() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "a".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: true,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::KeyEvent(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Unidentified,
                modified_key: iced::keyboard::Key::Unidentified,
                physical_key: iced::keyboard::key::Physical::Unidentified(
                    iced::keyboard::key::NativeCode::Unidentified,
                ),
                location: iced::keyboard::Location::Standard,
                modifiers: iced::keyboard::Modifiers::NONE,
                text: None,
                repeat: false,
            }),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "a");
        assert!(editor.message.is_some());
        assert!(!editor.capturing);
    }

    #[test]
    fn f13_key_event_sets_the_trigger_instead_of_being_ignored() {
        let mut tab = Tab {
            editor: Some(Editor {
                index: None,
                source: "a".to_string(),
                target: "ret".to_string(),
                advanced: false,
                capturing: true,
                message: None,
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::KeyEvent(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::F13),
                physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::F13),
                location: iced::keyboard::Location::Standard,
                modifiers: iced::keyboard::Modifiers::NONE,
                text: None,
                repeat: false,
            }),
            &mut data,
            &mut shared,
        );
        let editor = tab.editor.as_ref().expect("editor stays open");
        assert_eq!(editor.source, "f13");
        assert!(!editor.capturing);
        assert!(editor.message.is_none());
    }

    #[test]
    fn default_toggle_key_has_no_inline_error() {
        let tab = Tab::default();
        assert!(tab.toggle_error().is_none());
    }

    #[test]
    fn invalid_or_conflicting_toggle_key_blocks_apply_with_inline_error() {
        let mut tab = Tab {
            status: Some(KanataStatusReport {
                available: true,
                enabled: true,
                applied: true,
                ..KanataStatusReport::default()
            }),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::ToggleKey("bogus".to_string()),
            &mut data,
            &mut shared,
        );
        assert!(
            tab.toggle_error()
                .as_deref()
                .is_some_and(|error| error.contains("toggle"))
        );
        let _ = tab.update(Message::Apply, &mut data, &mut shared);
        assert!(!shared.busy);
        assert!(tab.message.is_some());

        let _ = tab.update(Message::ToggleKey("f1".to_string()), &mut data, &mut shared);
        assert!(
            tab.toggle_error()
                .as_deref()
                .is_some_and(|error| error.contains("toggle"))
        );
        let _ = tab.update(Message::Apply, &mut data, &mut shared);
        assert!(!shared.busy);
        assert!(tab.message.as_deref().is_some_and(|m| m.contains("toggle")));
    }

    #[test]
    fn editor_rejects_a_duplicate_trigger() {
        let mut tab = Tab::default();
        let before = tab.remaps.len();
        let mut data = Data::default();
        let mut shared = Shared::default();
        tab.editor = Some(Editor {
            index: None,
            source: "caps".to_string(),
            target: "ret".to_string(),
            advanced: false,
            capturing: false,
            message: None,
        });
        let _ = tab.update(Message::SaveEditor, &mut data, &mut shared);
        assert_eq!(tab.remaps.len(), before);
        assert!(tab.editor.as_ref().unwrap().message.is_some());
    }

    #[test]
    fn success_feedback_is_a_toast_not_an_inline_banner() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::Applied(Ok(KanataApplyReport {
                config_path: "/tmp/hyprmcsr.kbd".to_string(),
                ..KanataApplyReport::default()
            })),
            &mut data,
            &mut shared,
        );
        assert!(
            shared
                .notices
                .at(Place::SettingsTab(SettingsTab::Input))
                .next()
                .is_none(),
            "success feedback must not push the tab body down"
        );
        assert!(shared.notices.at(Place::Toast).next().is_some());
    }

    #[test]
    fn binding_editor_is_a_modal_layer_only_while_open() {
        let mut tab = Tab::default();
        assert!(tab.modal().is_none());
        tab.open_editor(None, "a".to_string());
        assert!(tab.modal().is_some());
    }

    #[test]
    fn import_without_a_path_shows_an_inline_hint() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::Import, &mut data, &mut shared);
        assert!(tab.import_error);
        assert!(
            tab.import_status
                .as_deref()
                .is_some_and(|status| status.contains("Enter or choose the path"))
        );
        assert!(shared.error_text().is_empty());
    }

    #[test]
    fn file_picker_opens_as_a_modal() {
        let mut tab = Tab::default();
        assert!(tab.modal().is_none());
        tab.open_picker(super::PickerMode::Import);
        assert!(tab.modal().is_some());
        tab.picker = None;
        assert!(tab.modal().is_none());
    }

    #[test]
    fn legend_labels_stay_generic() {
        let tab = Tab {
            legend: LegendLayout::Qwertz,
            ..Tab::default()
        };
        assert_eq!(tab.legend.label(), "QWERTZ");
        assert!(super::main_keyboard_contains("ret"));
    }

    fn remap_row(source: &str, target: &str) -> super::RemapRow {
        super::RemapRow {
            label: super::human_label(source),
            source: source.to_string(),
            target: target.to_string(),
        }
    }

    #[test]
    fn import_with_unsaved_changes_requires_confirmation() {
        let mut tab = Tab {
            dirty: true,
            import_path: "~/custom.kbd".to_string(),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::Import, &mut data, &mut shared);
        assert_eq!(tab.pending_import.as_deref(), Some("~/custom.kbd"));
        assert!(!shared.busy);
        assert!(tab.import_status.is_none());
    }

    #[test]
    fn confirming_an_import_starts_the_request() {
        let mut tab = Tab {
            dirty: true,
            import_path: "/tmp/custom.kbd".to_string(),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::Import, &mut data, &mut shared);
        let _ = tab.update(Message::ConfirmImport, &mut data, &mut shared);
        assert!(tab.pending_import.is_none());
        assert!(shared.busy);
    }

    #[test]
    fn profile_switch_keeps_unsaved_editor_edits() {
        let mut tab = Tab {
            toggle_key: "f9".to_string(),
            remaps: vec![remap_row("caps", "esc")],
            dirty: true,
            ..Tab::default()
        };
        tab.profile_switch();
        assert_eq!(tab.toggle_key, "f9");
        assert_eq!(tab.remaps.len(), 1);
        assert!(tab.dirty);
        assert!(
            tab.import_status
                .as_deref()
                .is_some_and(|status| status.contains("Unsaved edits kept"))
        );
    }

    #[test]
    fn profile_switch_notes_an_unchanged_shared_config() {
        let mut tab = Tab {
            toggle_key: "f8".to_string(),
            remaps: vec![remap_row("caps", "ret")],
            ..Tab::default()
        };
        tab.profile_switch();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(status_with(Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "ret".to_string(),
                    }],
                    raw: None,
                }))),
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.load_status
                .as_deref()
                .is_some_and(|status| status.contains("unchanged"))
        );
    }

    #[test]
    fn profile_switch_notes_a_reloaded_editor() {
        let mut tab = Tab {
            toggle_key: "f8".to_string(),
            remaps: vec![remap_row("caps", "ret")],
            ..Tab::default()
        };
        tab.profile_switch();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(status_with(Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "esc".to_string(),
                    }],
                    raw: None,
                }))),
            },
            &mut data,
            &mut shared,
        );
        assert!(
            tab.load_status
                .as_deref()
                .is_some_and(|status| status.contains("reloaded"))
        );
    }

    #[test]
    fn clear_list_requires_confirmation_and_cancel_keeps_remaps() {
        let mut tab = Tab {
            remaps: vec![remap_row("caps", "ret")],
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        assert!(data.confirm.is_some());
        assert_eq!(tab.remaps.len(), 1);
    }

    #[test]
    fn switching_back_to_raw_refreshes_the_preview_from_visual_edits() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SetRawMode(true), &mut data, &mut shared);
        let _ = tab.update(Message::UseVisualEditor, &mut data, &mut shared);
        let _ = tab.update(Message::ToggleKey("f9".to_string()), &mut data, &mut shared);
        let _ = tab.update(Message::SetRawMode(true), &mut data, &mut shared);
        assert!(tab.raw_mode);
        assert!(tab.raw.text().contains("  f9\n"));
        assert!(!tab.raw.text().contains("  f8\n"));
    }

    #[test]
    fn confirming_clear_list_clears_the_draft() {
        let mut tab = Tab {
            remaps: vec![remap_row("caps", "ret")],
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::ClearRemaps, &mut data, &mut shared);
        assert!(data.confirm.is_some());
        let _ = tab.update(Message::ConfirmClearRemaps, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        assert!(tab.remaps.is_empty());
        assert!(tab.dirty);
    }

    #[test]
    fn raw_mode_switches_visibly_with_feedback_and_preserves_the_text() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::SetRawMode(true), &mut data, &mut shared);
        assert!(tab.raw_mode);
        assert_eq!(tab.bottom_tab, super::BottomTab::Advanced);
        assert!(!tab.raw.text().is_empty());
        assert!(
            tab.raw_feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("Raw mode is on"))
        );
        assert!(!tab.raw_feedback_error);
        let raw_before = tab.raw.text();

        let _ = tab.update(Message::UseVisualEditor, &mut data, &mut shared);
        assert!(!tab.raw_mode);
        assert_eq!(tab.raw.text(), raw_before);
        assert!(tab.raw_feedback.is_some());

        let _ = tab.update(Message::SetRawMode(true), &mut data, &mut shared);
        assert!(tab.raw_mode);
    }

    #[test]
    fn unsupported_raw_config_stays_in_raw_mode_with_inline_feedback() {
        let mut tab = Tab {
            raw_mode: true,
            raw: text_editor::Content::with_text(
                "(defcfg\n  process-unmapped-keys yes\n)\n(defsrc a)\n(deflayer base a)\n(defalias extra (macro a))\n",
            ),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(Message::UseVisualEditor, &mut data, &mut shared);
        assert!(tab.raw_mode);
        assert!(tab.raw_feedback_error);
        assert!(
            tab.raw_feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("cannot be mapped back"))
        );
    }

    #[test]
    fn switching_raw_without_edits_keeps_the_draft_clean() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(status_with(Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: "ret".to_string(),
                    }],
                    raw: None,
                }))),
            },
            &mut data,
            &mut shared,
        );
        let _ = tab.update(Message::SetRawMode(true), &mut data, &mut shared);
        let _ = tab.update(Message::UseVisualEditor, &mut data, &mut shared);
        assert!(!tab.raw_mode);
        assert!(!tab.dirty);
    }

    #[test]
    fn empty_export_path_uses_the_config_directory_default() {
        let default_path = "/tmp/cfg/hyprmcsr/kanata/hyprmcsr-export.kbd";
        let mut status = status_with(Setup::default());
        status.default_export_path = default_path.to_string();
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::StatusLoaded {
                profile: shared.profile.clone(),
                result: Box::new(Ok(status)),
            },
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.export_path, default_path);
        tab.export_path.clear();
        let _ = tab.update(Message::Export, &mut data, &mut shared);
        assert_eq!(tab.export_path, default_path);
        assert!(shared.busy);
    }

    #[test]
    fn apply_conflict_shows_inline_conflict_and_reload_adopts_disk_state() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let profile = shared.profile.clone();
        let status = |target: &str, hash: &str| Message::StatusLoaded {
            profile: profile.clone(),
            result: Box::new(Ok(KanataStatusReport {
                available: true,
                enabled: true,
                applied: true,
                config_hash: Some(hash.to_string()),
                setup: Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: target.to_string(),
                    }],
                    raw: None,
                },
                ..KanataStatusReport::default()
            })),
        };
        let _ = tab.update(status("ret", "oldhash"), &mut data, &mut shared);
        assert_eq!(tab.baseline_hash.as_deref(), Some("oldhash"));
        let _ = tab.update(Message::ToggleKey("f9".to_string()), &mut data, &mut shared);
        assert!(tab.dirty);
        assert_eq!(tab.toggle_key, "f9");

        let _ = tab.update(
            Message::Applied(Err(crate::client::CallError {
                message: hyprmcsr_core::kanata::CONFIG_CHANGED.to_string(),
                method: Some("kanata.apply".to_string()),
                code: Some(-32014),
                kind: Some("Conflict".to_string()),
            })),
            &mut data,
            &mut shared,
        );
        assert!(
            tab.config_conflict
                .as_deref()
                .is_some_and(|message| message.contains("changed on disk"))
        );
        assert_eq!(tab.toggle_key, "f9", "conflict keeps the draft");
        assert!(tab.dirty);
        assert_eq!(tab.baseline_hash.as_deref(), Some("oldhash"));
        assert!(tab.message.is_none());

        let _ = tab.update(Message::ReloadFromDisk, &mut data, &mut shared);
        assert!(data.confirm.is_some(), "dirty draft asks before discarding");
        assert_eq!(tab.toggle_key, "f9");
        assert_eq!(tab.baseline_hash.as_deref(), Some("oldhash"));

        let _ = tab.update(Message::ConfirmRefresh, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        assert!(!tab.dirty);
        let _ = tab.update(status("esc", "newhash"), &mut data, &mut shared);
        assert_eq!(tab.remaps[0].target, "esc");
        assert_eq!(tab.baseline_hash.as_deref(), Some("newhash"));
        assert!(tab.config_conflict.is_none());
        assert_eq!(tab.expected_config_hash(), "newhash");
        let _ = tab.update(Message::Apply, &mut data, &mut shared);
        assert!(shared.busy, "apply is possible again after reload");
    }

    #[test]
    fn clean_conflict_reloads_directly_without_overwriting_a_draft() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let profile = shared.profile.clone();
        let status = |target: &str, hash: &str| Message::StatusLoaded {
            profile: profile.clone(),
            result: Box::new(Ok(KanataStatusReport {
                available: true,
                enabled: true,
                applied: true,
                config_hash: Some(hash.to_string()),
                setup: Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: target.to_string(),
                    }],
                    raw: None,
                },
                ..KanataStatusReport::default()
            })),
        };
        let _ = tab.update(status("ret", "oldhash"), &mut data, &mut shared);
        let _ = tab.update(status("esc", "newhash"), &mut data, &mut shared);
        assert!(tab.config_conflict.is_some(), "status detects disk change");
        assert_eq!(tab.remaps[0].target, "ret", "baseline not silently updated");

        let _ = tab.update(Message::ReloadFromDisk, &mut data, &mut shared);
        assert!(data.confirm.is_none());
        let _ = tab.update(status("esc", "newhash"), &mut data, &mut shared);
        assert_eq!(tab.remaps[0].target, "esc");
        assert_eq!(tab.baseline_hash.as_deref(), Some("newhash"));
        assert!(tab.config_conflict.is_none());
        assert!(!tab.dirty);
    }

    #[test]
    fn dirty_input_draft_survives_session_refresh_and_shows_conflict() {
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let profile = shared.profile.clone();
        let status = |target: &str, hash: &str| Message::StatusLoaded {
            profile: profile.clone(),
            result: Box::new(Ok(KanataStatusReport {
                available: true,
                enabled: true,
                applied: true,
                config_hash: Some(hash.to_string()),
                setup: Setup {
                    toggle_key: "f8".to_string(),
                    remaps: vec![hyprmcsr_core::kanata::Remap {
                        source: "caps".to_string(),
                        target: target.to_string(),
                    }],
                    raw: None,
                },
                ..KanataStatusReport::default()
            })),
        };
        let _ = tab.update(status("ret", "oldhash"), &mut data, &mut shared);
        let _ = tab.update(Message::ToggleKey("f9".to_string()), &mut data, &mut shared);
        tab.refresh_from_disk_after_session();
        let _ = tab.update(status("esc", "newhash"), &mut data, &mut shared);
        assert_eq!(tab.toggle_key, "f9", "dirty draft kept");
        assert_eq!(tab.remaps[0].target, "ret");
        assert!(tab.dirty);
        assert!(tab.config_conflict.is_some());
    }

    #[test]
    fn apply_success_updates_the_baseline_hash_from_the_report() {
        let mut tab = Tab {
            config_conflict: Some("old conflict".to_string()),
            ..Tab::default()
        };
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::Applied(Ok(KanataApplyReport {
                config_path: "/tmp/hyprmcsr.kbd".to_string(),
                config_hash: "freshhash".to_string(),
                ..KanataApplyReport::default()
            })),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.baseline_hash.as_deref(), Some("freshhash"));
        assert!(tab.config_conflict.is_none());
        assert!(!tab.dirty);
    }

    #[test]
    fn export_success_reports_the_actual_path() {
        let path = "/tmp/cfg/hyprmcsr/kanata/hyprmcsr-export.kbd";
        let mut tab = Tab::default();
        let mut data = Data::default();
        let mut shared = Shared::default();
        let _ = tab.update(
            Message::Exported(Ok(KanataExportReport {
                path: path.to_string(),
            })),
            &mut data,
            &mut shared,
        );
        assert_eq!(tab.export_path, path);
        assert!(
            tab.export_status
                .as_deref()
                .is_some_and(|status| status.contains(path))
        );
        assert!(shared.notice_text().contains(path));
    }
}
