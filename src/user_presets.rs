//! User presets: the selected pad's sound settings saved as JSON files in a per-user folder
//! (ADR 0015). The folder and file naming follow the other Hamelatoire plugins.
//!
//! A preset is one file, `<presets folder>/<name>.json`:
//!
//! ```json
//! { "format": 1, "plugin": "com.hamelatoire.pad-sampler", "name": "Dusty Chop",
//!   "values": { "tune": -5.0, "filter": "LowPass", "cutoff": 4500.0 } }
//! ```
//!
//! `values` is a pad's settings (`PadValues`). A setting the file lacks takes its default and
//! an unknown one is ignored, so presets survive settings being added. Loading never changes
//! the pad's MIDI note, trim points or output, which belong to the kit and not the sound
//! (`PadValues::with_sound_of`). A file that can't be read, is for another plugin or has a
//! newer format is skipped. Everything here runs on the GUI thread.

use crate::pad::PadValues;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The file format's version. Bump it only for a change older plugins can't read.
pub const FORMAT: u32 = 1;

/// The longest file name a preset gets, in characters, before `.json`.
const MAX_NAME_CHARS: usize = 64;

/// Names Windows reserves for devices, with or without an extension.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
    "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The folder user presets go in by default: `<base>/Hamelatoire/<plugin name>/Presets`, where
/// the base is the Documents folder on Windows and Linux and `~/Library/Audio/Presets` on
/// macOS. `None` if the system has no home folder.
pub fn default_dir(plugin_name: &str) -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        dirs::home_dir().map(|home| home.join("Library").join("Audio").join("Presets"))
    } else {
        dirs::document_dir().or_else(dirs::data_dir).or_else(dirs::home_dir)
    }?;
    let folder = sanitize(plugin_name).unwrap_or_else(|| "Plugin".to_owned());
    Some(base.join("Hamelatoire").join(folder).join("Presets"))
}

/// A file name for a preset name, safe on Windows, macOS and Linux: no path separators or
/// characters Windows forbids, no control characters, no leading dot or trailing dot or space,
/// not a reserved device name, at most `MAX_NAME_CHARS` characters. `None` if nothing is left.
pub fn sanitize(name: &str) -> Option<String> {
    let mut out: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(MAX_NAME_CHARS)
        .collect();
    out = out.trim_end_matches(['.', ' ']).trim_start().to_owned();
    if out.starts_with('.') {
        out.replace_range(..1, "_");
    }
    if out.is_empty() {
        return None;
    }
    let stem = out.split('.').next().unwrap_or("").trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        out.insert(0, '_');
    }
    Some(out)
}

/// The file as stored.
#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: u32,
    #[serde(default)]
    plugin: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    values: PadValues,
}

/// A user preset in memory.
#[derive(Clone, Debug, PartialEq)]
pub struct UserPreset {
    pub name: String,
    pub values: PadValues,
    /// The file it was read from, if any.
    pub path: Option<PathBuf>,
}

/// A folder of the plugin's preset files.
pub struct Store {
    dir: PathBuf,
    plugin_id: String,
}

impl Store {
    pub fn new(dir: PathBuf, plugin_id: &str) -> Self {
        Self { dir, plugin_id: plugin_id.to_owned() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the preset with this name lives, or `None` for a name with nothing usable in it.
    pub fn path(&self, name: &str) -> Option<PathBuf> {
        sanitize(name).map(|file| self.dir.join(format!("{file}.json")))
    }

    /// Whether saving under this name would replace a file.
    pub fn exists(&self, name: &str) -> bool {
        self.path(name).is_some_and(|p| p.exists())
    }

    /// Writes the preset, replacing any with the same file name. It's written to a temporary
    /// file first, so a failed write never leaves half a preset.
    pub fn save(&self, preset: &UserPreset) -> io::Result<PathBuf> {
        let path = self
            .path(&preset.name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the name is empty"))?;
        fs::create_dir_all(&self.dir)?;
        let file = PresetFile {
            format: FORMAT,
            plugin: self.plugin_id.clone(),
            name: preset.name.clone(),
            values: preset.values.sanitized(),
        };
        let json = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, json + "\n")?;
        fs::rename(&temp, &path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;
        Ok(path)
    }

    /// Reads one file. `None` if it isn't a preset this plugin can load.
    pub fn read(&self, path: &Path) -> Option<UserPreset> {
        let text = fs::read_to_string(path).ok()?;
        let file: PresetFile = serde_json::from_str(&text).ok()?;
        if file.format == 0 || file.format > FORMAT || (!file.plugin.is_empty() && file.plugin != self.plugin_id) {
            return None;
        }
        let stem = path.file_stem()?.to_str()?;
        // The file name wins, so renaming the file renames the preset; the stored name only
        // brings back the characters the file name couldn't hold.
        let name = match sanitize(&file.name) {
            Some(s) if s.eq_ignore_ascii_case(stem) => file.name.trim().to_owned(),
            _ => stem.to_owned(),
        };
        Some(UserPreset { name, values: file.values.sanitized(), path: Some(path.to_owned()) })
    }

    /// Every preset in the folder, sorted by name, and how many `.json` files were skipped.
    /// A missing folder has none.
    pub fn load_all(&self) -> (Vec<UserPreset>, usize) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return (Vec::new(), 0);
        };
        let mut skipped = 0;
        let mut presets: Vec<UserPreset> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
            .filter_map(|p| {
                let preset = self.read(&p);
                skipped += usize::from(preset.is_none());
                preset
            })
            .collect();
        presets.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
        (presets, skipped)
    }

    /// Deletes a preset's file.
    pub fn delete(&self, preset: &UserPreset) -> io::Result<()> {
        match preset.path.clone().or_else(|| self.path(&preset.name)) {
            Some(path) => fs::remove_file(path),
            None => Err(io::Error::new(io::ErrorKind::NotFound, "no such preset")),
        }
    }

    /// Shows the folder in the system's file manager, creating it first.
    pub fn open_folder(&self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let program = if cfg!(target_os = "windows") {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(program).arg(&self.dir).spawn().map(drop)
    }
}

enum Dialog {
    None,
    /// Asking for a name. `overwrite` once the user was warned the name is taken.
    Save { name: String, overwrite: bool },
    Delete(UserPreset),
}

/// What the user chose in the menu.
pub enum Choice {
    /// A factory preset, by index.
    Factory(usize),
    /// A user preset's settings.
    User(PadValues),
}

/// The editor's preset menu with Save, Delete and Folder. Keep one in the editor, call
/// `refresh` when the window opens and `ui` where the menu goes.
pub struct PresetMenu {
    store: Option<Store>,
    /// The user preset last loaded or saved, by name, or empty.
    selected: String,
    presets: Vec<UserPreset>,
    skipped: usize,
    dialog: Dialog,
    error: Option<String>,
    menu_was_open: bool,
}

impl PresetMenu {
    /// `plugin_name` names the folder (`Plugin::NAME`) and `plugin_id` goes in every file.
    pub fn new(plugin_name: &str, plugin_id: &str) -> Self {
        Self::with_store(default_dir(plugin_name).map(|dir| Store::new(dir, plugin_id)))
    }

    pub fn with_store(store: Option<Store>) -> Self {
        Self {
            store,
            selected: String::new(),
            presets: Vec::new(),
            skipped: 0,
            dialog: Dialog::None,
            error: None,
            menu_was_open: false,
        }
    }

    /// Reads the folder again.
    pub fn refresh(&mut self) {
        (self.presets, self.skipped) = self.store.as_ref().map(Store::load_all).unwrap_or_default();
    }

    pub fn presets(&self) -> &[UserPreset] {
        &self.presets
    }

    /// The selected user preset, if it still exists.
    fn selected_preset(&self) -> Option<&UserPreset> {
        (!self.selected.is_empty()).then(|| self.presets.iter().find(|p| p.name == self.selected)).flatten()
    }

    /// The name the menu shows: the selected user preset while the pad matches it, else the
    /// factory preset it matches, else "Custom".
    pub fn current_name<'a>(&'a self, pad: &PadValues, factory: &[crate::presets::Preset], current_factory: Option<usize>) -> &'a str
    where
        'static: 'a,
    {
        match self.selected_preset() {
            Some(p) if pad.with_sound_of(&p.values) == *pad => &p.name,
            _ => current_factory.and_then(|i| factory.get(i)).map_or("Custom", |f| f.name),
        }
    }

    /// The menu and its buttons, left to right. Returns what the user picked, for the editor to
    /// apply to the pad.
    pub fn ui(&mut self, ui: &mut egui::Ui, pad: &PadValues, factory: &[crate::presets::Preset]) -> Option<Choice> {
        let current_factory = factory.iter().position(|f| pad.with_sound_of(&f.values()) == *pad);
        let mut choice = None;
        let shown = self.current_name(pad, factory, current_factory).to_owned();
        let user_shown = self.selected_preset().is_some_and(|p| p.name == shown);

        let menu = egui::ComboBox::from_id_salt("preset").width(150.0).selected_text(shown.as_str()).show_ui(ui, |ui| {
            if !self.menu_was_open {
                self.refresh();
            }
            let weak = ui.visuals().weak_text_color();
            ui.label(egui::RichText::new("FACTORY").size(10.0).color(weak));
            for (i, f) in factory.iter().enumerate() {
                if ui.selectable_label(!user_shown && current_factory == Some(i), f.name).on_hover_text(f.description).clicked() {
                    choice = Some(Choice::Factory(i));
                }
            }
            ui.separator();
            ui.label(egui::RichText::new("USER").size(10.0).color(weak));
            if self.store.is_none() {
                ui.label(egui::RichText::new("No presets folder on this system").color(weak));
            } else if self.presets.is_empty() {
                ui.label(egui::RichText::new("None yet: use Save").color(weak));
            }
            for p in &self.presets {
                if ui.selectable_label(user_shown && p.name == shown, p.name.as_str()).clicked() {
                    choice = Some(Choice::User(p.values));
                    self.selected.clone_from(&p.name);
                }
            }
            if self.skipped > 0 {
                ui.label(egui::RichText::new(format!("{} file(s) couldn't be read", self.skipped)).size(10.0).color(weak))
                    .on_hover_text("Files that aren't valid presets for this plugin, or are from a newer version");
            }
        });
        self.menu_was_open = menu.inner.is_some();
        if matches!(choice, Some(Choice::Factory(_))) {
            self.selected.clear();
        }
        if choice.is_some() {
            self.error = None;
        }

        let has_store = self.store.is_some();
        if ui.add_enabled(has_store, egui::Button::new("Save")).on_hover_text("Save this pad's sound settings as a user preset").clicked() {
            self.dialog = Dialog::Save { name: self.selected.clone(), overwrite: false };
            self.error = None;
        }
        let deletable = self.selected_preset().cloned();
        let hover = deletable.as_ref().map_or("Select a user preset to delete it".to_owned(), |p| format!("Delete the user preset \"{}\"", p.name));
        if ui.add_enabled(deletable.is_some(), egui::Button::new("Delete")).on_hover_text(hover).clicked() {
            if let Some(p) = deletable {
                self.dialog = Dialog::Delete(p);
            }
        }
        let folder_hover = self.store.as_ref().map_or("No presets folder on this system".to_owned(), |s| s.dir().display().to_string());
        if ui.add_enabled(has_store, egui::Button::new("Folder")).on_hover_text(format!("Open the presets folder: {folder_hover}")).clicked() {
            if let Some(Err(e)) = self.store.as_ref().map(Store::open_folder) {
                self.error = Some(format!("Couldn't open the folder: {e}"));
            }
        }
        if let Some(e) = &self.error {
            ui.label(egui::RichText::new(e).color(ui.visuals().error_fg_color));
        }

        self.dialogs(ui.ctx(), pad);
        choice
    }

    fn dialogs(&mut self, ctx: &egui::Context, pad: &PadValues) {
        match std::mem::replace(&mut self.dialog, Dialog::None) {
            Dialog::None => {}
            Dialog::Save { mut name, mut overwrite } => {
                let mut save = false;
                let mut cancel = false;
                let response = egui::Modal::new(egui::Id::unique("user-preset-save")).show(ctx, |ui| {
                    ui.set_width(300.0);
                    ui.heading("Save preset");
                    let edit = ui.add(egui::TextEdit::singleline(&mut name).hint_text("Preset name").desired_width(f32::INFINITY));
                    if !edit.has_focus() && !overwrite {
                        edit.request_focus();
                    }
                    if edit.changed() {
                        overwrite = false;
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if overwrite {
                        ui.label(format!("\"{}\" already exists. Replace it?", name.trim()));
                    }
                    if let Some(e) = &self.error {
                        ui.label(egui::RichText::new(e).color(ui.visuals().error_fg_color));
                    }
                    ui.horizontal(|ui| {
                        let valid = sanitize(&name).is_some();
                        save = ui.add_enabled(valid, egui::Button::new(if overwrite { "Replace" } else { "Save" })).clicked() || (enter && valid);
                        cancel = ui.button("Cancel").clicked();
                    });
                });
                if cancel || response.should_close() {
                    self.error = None;
                    return;
                }
                if save {
                    if !overwrite && self.store.as_ref().is_some_and(|s| s.exists(&name)) {
                        overwrite = true;
                    } else if let Some(store) = &self.store {
                        let preset = UserPreset { name: name.trim().to_owned(), values: *pad, path: None };
                        match store.save(&preset) {
                            Ok(_) => {
                                self.selected.clone_from(&preset.name);
                                self.refresh();
                                self.error = None;
                                return;
                            }
                            Err(e) => self.error = Some(format!("Couldn't save: {e}")),
                        }
                    }
                }
                self.dialog = Dialog::Save { name, overwrite };
            }
            Dialog::Delete(preset) => {
                let mut delete = false;
                let mut cancel = false;
                let response = egui::Modal::new(egui::Id::unique("user-preset-delete")).show(ctx, |ui| {
                    ui.set_width(300.0);
                    ui.heading("Delete preset");
                    ui.label(format!("Delete the user preset \"{}\"? Its file goes too.", preset.name));
                    ui.horizontal(|ui| {
                        delete = ui.button("Delete").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
                if cancel || response.should_close() {
                    return;
                }
                if delete {
                    if let Some(store) = &self.store {
                        match store.delete(&preset) {
                            Ok(()) => self.selected.clear(),
                            Err(e) => self.error = Some(format!("Couldn't delete: {e}")),
                        }
                    }
                    self.refresh();
                    return;
                }
                self.dialog = Dialog::Delete(preset);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::{FilterMode, PlayMode};

    fn temp_store(test: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("open-pad-sampler-presets-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::new(dir, "com.hamelatoire.pad-sampler")
    }

    fn sound() -> PadValues {
        PadValues { tune: -5.0, cents: 12.0, filter: FilterMode::LowPass, mode: PlayMode::Gate, choke: 4, reverse: true, ..PadValues::default() }
    }

    #[test]
    fn save_then_load_round_trips() {
        let store = temp_store("round-trip");
        let preset = UserPreset { name: "Dusty Chop".into(), values: sound(), path: None };
        store.save(&preset).unwrap();
        let (loaded, skipped) = store.load_all();
        assert_eq!(skipped, 0);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Dusty Chop");
        assert_eq!(loaded[0].values, sound());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn loading_keeps_the_pad_s_note_trim_and_output() {
        let pad = PadValues { note: 60, start: 0.1, end: 0.9, output: 2, ..PadValues::default() };
        let applied = pad.with_sound_of(&sound());
        assert_eq!((applied.note, applied.start, applied.end, applied.output), (60, 0.1, 0.9, 2));
        assert_eq!(applied.tune, -5.0);
    }

    #[test]
    fn missing_settings_take_defaults_and_unknown_ones_are_ignored() {
        let store = temp_store("partial");
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(
            store.dir().join("Old.json"),
            r#"{"format":1,"name":"Old","values":{"tune":3.0,"from_the_future":true}}"#,
        )
        .unwrap();
        let (loaded, skipped) = store.load_all();
        assert_eq!(skipped, 0);
        assert_eq!(loaded[0].values.tune, 3.0);
        assert_eq!(loaded[0].values.decay_ms, PadValues::default().decay_ms);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn bad_files_are_skipped() {
        let store = temp_store("bad");
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("junk.json"), "not json").unwrap();
        fs::write(store.dir().join("newer.json"), r#"{"format":99,"values":{}}"#).unwrap();
        fs::write(store.dir().join("other.json"), r#"{"format":1,"plugin":"com.hamelatoire.delay","values":{}}"#).unwrap();
        fs::write(store.dir().join("wrong-type.json"), r#"{"format":1,"values":{"tune":"high"}}"#).unwrap();
        fs::write(store.dir().join("notes.txt"), "ignored").unwrap();
        store.save(&UserPreset { name: "Good".into(), values: sound(), path: None }).unwrap();
        let (loaded, skipped) = store.load_all();
        assert_eq!(loaded.len(), 1);
        assert_eq!(skipped, 4);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_missing_folder_has_no_presets() {
        let store = temp_store("missing");
        assert_eq!(store.load_all().0.len(), 0);
    }

    #[test]
    fn saving_replaces_renamed_files_win_and_delete_removes_the_file() {
        let store = temp_store("files");
        let first = UserPreset { name: "B sound".into(), values: sound(), path: None };
        store.save(&first).unwrap();
        store.save(&UserPreset { name: "a sound".into(), values: PadValues::default(), path: None }).unwrap();
        assert!(store.exists("B sound"));
        store.save(&UserPreset { name: "B sound".into(), values: PadValues { tune: 1.0, ..sound() }, path: None }).unwrap();
        let (loaded, _) = store.load_all();
        let names: Vec<_> = loaded.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a sound", "B sound"]);
        assert_eq!(loaded[1].values.tune, 1.0);
        fs::rename(store.dir().join("a sound.json"), store.dir().join("Renamed.json")).unwrap();
        assert!(store.load_all().0.iter().any(|p| p.name == "Renamed"));
        let renamed = store.load_all().0.into_iter().find(|p| p.name == "Renamed").unwrap();
        store.delete(&renamed).unwrap();
        assert!(!store.dir().join("Renamed.json").exists());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize("A/B: sound?").as_deref(), Some("A_B_ sound_"));
        assert_eq!(sanitize("  "), None);
        assert_eq!(sanitize(".hidden").as_deref(), Some("_hidden"));
        assert_eq!(sanitize("nul").as_deref(), Some("_nul"));
        assert_eq!(sanitize("end. ").as_deref(), Some("end"));
        assert_eq!(sanitize(&"x".repeat(100)).unwrap().chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn the_default_folder_is_per_plugin() {
        let dir = default_dir("Open Pad Sampler").unwrap();
        assert!(dir.ends_with("Hamelatoire/Open Pad Sampler/Presets") || dir.ends_with("Hamelatoire\\Open Pad Sampler\\Presets"));
    }
}
