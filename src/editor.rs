use crate::chop;
use crate::kit::{LevelsMode, LevelsValues};
use crate::pad::{
    note_name, pad_name, FilterMode, PadValues, PlayMode, AUX_OUTPUTS, BANKS, BANK_PADS, CHOKE_GROUPS, PADS,
};
use crate::presets::PRESETS;
use crate::sample::{Sample, EXTENSIONS};
use crate::user_presets::{Choice, PresetMenu};
use crate::{PadSamplerParams, Shared};
use egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use nice_plug::{context::gui::GuiContext, editor::dpi::LogicalSize, prelude::*};
use nice_plug_egui::widgets::ParamSlider;
use nice_plug_egui::{
    create_egui_editor, resizable_window::ResizableWindow, EguiEditor, EguiEditorState, EguiNiceSettings,
    NiceEguiApp, RepaintNotifier,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const BACKGROUND: Color32 = Color32::from_rgb(18, 22, 28);
const PANEL: Color32 = Color32::from_rgb(27, 34, 43);
const GRAPH: Color32 = Color32::from_rgb(13, 17, 23);
const PAD: Color32 = Color32::from_rgb(38, 46, 58);
const PAD_LOADED: Color32 = Color32::from_rgb(48, 60, 76);
const LABEL: Color32 = Color32::from_rgb(130, 142, 158);
const TEXT: Color32 = Color32::from_gray(220);
const ACCENT: Color32 = Color32::from_rgb(240, 150, 60);
const WAVE: Color32 = Color32::from_rgb(110, 200, 220);
const ERROR: Color32 = Color32::from_rgb(235, 90, 80);
const DIM: Color32 = Color32::from_gray(80);

const WINDOW_SIZE: LogicalSize<f32> = LogicalSize::new(1140.0, 650.0);
const MIN_SIZE: LogicalSize<f32> = LogicalSize::new(1100.0, 620.0);

pub type Editor = EguiEditor<PadSamplerEditor>;

pub fn default_state() -> Arc<EguiEditorState> {
    EguiEditorState::from_size(WINDOW_SIZE, 1.0)
}

pub fn create(editor_state: Arc<EguiEditorState>, params: Arc<PadSamplerParams>, shared: Arc<Shared>) -> Option<Editor> {
    create_egui_editor(
        editor_state,
        RepaintNotifier::new(),
        EguiNiceSettings::new().with_resize_hint(ResizeHint::resizable().with_min_logical_size(MIN_SIZE)),
        PadSamplerEditor {
            params,
            shared,
            gui: None,
            bank: 0,
            selected: 0,
            pressed: None,
            dragging: None,
            marker: None,
            presets: PresetMenu::new(<crate::PadSampler as Plugin>::NAME, <crate::PadSampler as ClapPlugin>::CLAP_ID),
            jobs: Arc::new(Mutex::new(Vec::new())),
            busy: Arc::new(AtomicBool::new(false)),
            message: None,
            chop_slices: 16,
            chop_transients: true,
            chop_sensitivity: 0.5,
        },
    )
}

/// What a dialog and the file work behind it finished with.
enum Done {
    Sample(usize, Result<Sample, String>),
    KitLoaded(Result<PathBuf, String>),
    KitSaved(Result<PathBuf, String>),
}

/// The waveform marker being dragged.
#[derive(Clone, Copy, PartialEq)]
enum Marker {
    Start,
    End,
}

pub struct PadSamplerEditor {
    params: Arc<PadSamplerParams>,
    shared: Arc<Shared>,
    gui: Option<GuiContext>,
    /// The bank the grid shows, from 0 (A) to 3 (D).
    bank: usize,
    /// The pad the right-hand side edits.
    selected: usize,
    /// The pad being held down with the mouse.
    pressed: Option<usize>,
    /// The pad being dragged onto another, to copy it.
    dragging: Option<usize>,
    marker: Option<Marker>,
    /// The preset menu for the selected pad's sound.
    presets: PresetMenu,
    jobs: Arc<Mutex<Vec<Done>>>,
    /// A dialog is open or a file is loading.
    busy: Arc<AtomicBool>,
    /// The last thing that happened, and whether it was an error.
    message: Option<(String, bool, Instant)>,
    chop_slices: usize,
    chop_transients: bool,
    chop_sensitivity: f32,
}

/// Runs a dialog and the file work after it. Dialogs block, so on Windows and Linux they run on
/// their own thread and the host stays responsive. macOS only allows dialogs on the main thread,
/// which is where the editor runs there; the work after it still gets a thread.
fn run_dialog<D, W>(busy: &Arc<AtomicBool>, jobs: &Arc<Mutex<Vec<Done>>>, dialog: D, work: W)
where
    D: FnOnce() -> Option<PathBuf> + Send + 'static,
    W: FnOnce(PathBuf) -> Done + Send + 'static,
{
    if busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let busy = busy.clone();
    let jobs = jobs.clone();
    let finish = move |picked: Option<PathBuf>| {
        if let Some(path) = picked {
            let done = work(path);
            if let Ok(mut jobs) = jobs.lock() {
                jobs.push(done);
            }
        }
        busy.store(false, Ordering::Release);
    };
    if cfg!(target_os = "macos") {
        let picked = dialog();
        std::thread::spawn(move || finish(picked));
    } else {
        std::thread::spawn(move || finish(dialog()));
    }
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

impl PadSamplerEditor {
    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error, Instant::now()));
    }

    fn sample_folder(&self) -> Option<PathBuf> {
        let sample = self.params.kit.sample(self.selected)?;
        Path::new(&sample.path).parent().filter(|p| p.is_dir()).map(Path::to_owned)
    }

    fn open_sample_dialog(&self, pad: usize) {
        let folder = self.sample_folder();
        run_dialog(
            &self.busy,
            &self.jobs,
            move || {
                let mut dialog = rfd::FileDialog::new()
                    .set_title(format!("Load a sample on pad {}", pad_name(pad)))
                    .add_filter("WAV, AIFF and FLAC", EXTENSIONS);
                if let Some(folder) = folder {
                    dialog = dialog.set_directory(folder);
                }
                dialog.pick_file()
            },
            move |path| Done::Sample(pad, Sample::load(&path)),
        );
    }

    fn open_kit_dialog(&self) {
        let params = self.params.clone();
        run_dialog(
            &self.busy,
            &self.jobs,
            || rfd::FileDialog::new().set_title("Open a kit folder").pick_folder(),
            move |path| Done::KitLoaded(params.kit.load_folder(&path).map(|_| path)),
        );
    }

    fn save_kit_dialog(&self) {
        let params = self.params.clone();
        run_dialog(
            &self.busy,
            &self.jobs,
            || {
                rfd::FileDialog::new()
                    .set_title("Save the kit: choose or make an empty folder")
                    .pick_folder()
            },
            move |path| Done::KitSaved(params.kit.save_folder(&path).map(|_| path)),
        );
    }

    /// Loads the previous or next audio file in the selected sample's folder.
    fn step_sample(&mut self, direction: isize) {
        let Some(sample) = self.params.kit.sample(self.selected) else { return };
        let current = PathBuf::from(&sample.path);
        let Some(folder) = current.parent() else { return };
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && is_audio_file(p))
            .collect();
        if files.is_empty() {
            return;
        }
        files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        let n = files.len() as isize;
        let next = match files.iter().position(|p| *p == current) {
            Some(i) => (i as isize + direction).rem_euclid(n),
            None => 0,
        };
        let path = files[next as usize].clone();
        let pad = self.selected;
        match Sample::load(&path) {
            Ok(sample) => self.put_sample(pad, sample),
            Err(e) => self.say(format!("{}: {e}", path.display()), true),
        }
    }

    /// Puts a freshly loaded sample on a pad, with the whole sample played.
    fn put_sample(&mut self, pad: usize, sample: Sample) {
        let name = sample.name.clone();
        self.params.kit.set_sample(pad, Some(Arc::new(sample)));
        let mut values = self.params.kit.pads[pad].get();
        values.start = 0.0;
        values.end = 1.0;
        self.params.kit.pads[pad].set(&values);
        self.say(format!("{name} on {}", pad_name(pad)), false);
    }

    fn finish_jobs(&mut self) {
        let done: Vec<Done> = self.jobs.lock().map(|mut j| std::mem::take(&mut *j)).unwrap_or_default();
        for job in done {
            match job {
                Done::Sample(pad, Ok(sample)) => self.put_sample(pad, sample),
                Done::Sample(_, Err(e)) => self.say(e, true),
                Done::KitLoaded(Ok(path)) => {
                    let warnings = self.params.kit.take_warnings();
                    if warnings.is_empty() {
                        self.say(format!("Opened the kit {}", path.display()), false);
                    } else {
                        self.say(format!("Opened the kit, but: {}", warnings.join("; ")), true);
                    }
                }
                Done::KitLoaded(Err(e)) | Done::KitSaved(Err(e)) => self.say(e, true),
                Done::KitSaved(Ok(path)) => self.say(format!("Saved the kit in {}", path.display()), false),
            }
        }
        // A project that opened with missing samples says so.
        let warnings = self.params.kit.take_warnings();
        if !warnings.is_empty() {
            self.say(format!("Some samples couldn't be restored: {}", warnings.join("; ")), true);
        }
    }

    /// Copies a pad's sample and settings onto another, keeping the target's MIDI note.
    fn copy_pad(&mut self, from: usize, to: usize) {
        let kit = &self.params.kit;
        let note = kit.pads[to].get().note;
        kit.pads[to].set(&PadValues { note, ..kit.pads[from].get() });
        kit.set_sample(to, kit.sample(from));
        self.say(format!("Copied {} to {}", pad_name(from), pad_name(to)), false);
    }

    /// Spreads the selected pad's sample over pads, one slice each, from the selected pad on.
    fn chop(&mut self) {
        let kit = &self.params.kit;
        let Some(sample) = kit.sample(self.selected) else { return };
        let available = PADS - self.selected;
        let count = self.chop_slices.min(available);
        let slices = if self.chop_transients {
            chop::transients(&sample, count, self.chop_sensitivity)
        } else {
            chop::grid(count)
        };
        let base = kit.pads[self.selected].get();
        let changes: Vec<_> = (0..slices.len()).map(|i| (self.selected + i, Some(sample.clone()))).collect();
        for (i, &(start, end)) in slices.iter().enumerate() {
            let pad = self.selected + i;
            let note = kit.pads[pad].get().note;
            kit.pads[pad].set(&PadValues { note, start, end, reverse: false, ..base });
        }
        kit.set_samples(&changes);
        let last = self.selected + slices.len() - 1;
        self.say(
            format!("{} slices on {} to {}", slices.len(), pad_name(self.selected), pad_name(last)),
            false,
        );
    }
}

impl NiceEguiApp for PadSamplerEditor {
    fn build(
        &mut self,
        ctx: egui::Context,
        gui: GuiContext,
        _frame: &mut nice_plug_egui::Frame,
    ) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        let mut style = (*ctx.global_style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.7);
        style.visuals.slider_trailing_fill = true;
        style.spacing.slider_width = 110.0;
        ctx.set_global_style(style);
        self.gui = Some(gui);
        self.presets.refresh();
        Ok(())
    }

    fn editor_closed(&mut self) {
        self.gui = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut nice_plug_egui::Frame) {
        let Some(gui) = self.gui.clone() else {
            return;
        };
        let setter = &gui.param_setter();
        ui.ctx().request_repaint();
        self.params.kit.collect();
        self.finish_jobs();

        ResizableWindow::new("resize")
            .min_size(Vec2::new(MIN_SIZE.width, MIN_SIZE.height))
            .show(ui, |ui| {
                egui::Frame::default().inner_margin(10.0).show(ui, |ui| {
                    self.top_bar(ui);
                    ui.add_space(8.0);
                    let full = ui.available_rect_before_wrap();
                    ui.allocate_rect(full, Sense::hover());
                    let grid_side = (full.height() - 100.0).min(full.width() * 0.42);
                    let grid_rect = Rect::from_min_size(full.min, Vec2::new(grid_side, grid_side));
                    let controls_rect = Rect::from_min_size(
                        Pos2::new(full.left(), grid_rect.bottom() + 10.0),
                        Vec2::new(grid_rect.width(), 30.0),
                    );
                    let status_rect = Rect::from_min_max(
                        Pos2::new(full.left(), controls_rect.bottom() + 6.0),
                        Pos2::new(grid_rect.right(), full.bottom()),
                    );
                    let side = Rect::from_min_max(Pos2::new(grid_rect.right() + 12.0, full.top()), full.max);
                    self.pad_grid(ui, grid_rect);
                    self.output_controls(ui, setter, controls_rect);
                    self.status_line(ui, status_rect);
                    self.pad_editor(ui, side);
                });
            });
    }
}

impl PadSamplerEditor {
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let params = self.params.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("OPEN PAD SAMPLER").size(17.0).strong().color(TEXT));
            ui.add_space(14.0);
            for bank in 0..BANKS {
                let text = RichText::new(format!("{}", (b'A' + bank as u8) as char)).strong();
                if ui
                    .add_sized([30.0, 24.0], egui::Button::selectable(self.bank == bank, text))
                    .on_hover_text(format!("Bank {}: pads {} to {}", (b'A' + bank as u8) as char, pad_name(bank * 16), pad_name(bank * 16 + 15)))
                    .clicked()
                {
                    self.bank = bank;
                    self.selected = bank * BANK_PADS + self.selected % BANK_PADS;
                }
            }
            ui.add_space(14.0);

            let mut levels = params.kit.levels();
            let was = levels;
            if ui
                .add_sized([92.0, 24.0], egui::Button::selectable(levels.enabled, "16 LEVELS"))
                .on_hover_text("Spread the selected pad's sound over the 16 pads of this bank, by velocity or by tune")
                .clicked()
            {
                levels = if levels.enabled {
                    LevelsValues { enabled: false, ..levels }
                } else {
                    LevelsValues { enabled: true, source: self.selected, bank: self.bank, ..levels }
                };
            }
            egui::ComboBox::from_id_salt("levels-mode")
                .width(84.0)
                .selected_text(match levels.mode {
                    LevelsMode::Velocity => "Velocity",
                    LevelsMode::Tune => "Tune",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut levels.mode, LevelsMode::Velocity, "Velocity");
                    ui.selectable_value(&mut levels.mode, LevelsMode::Tune, "Tune");
                });
            if levels.enabled {
                ui.label(RichText::new(format!("{} on bank {}", pad_name(levels.source), (b'A' + levels.bank as u8) as char)).color(LABEL));
            }
            if levels != was {
                params.kit.set_levels(levels);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Save kit…").on_hover_text("Save the kit as a folder: kit.json and the samples").clicked() {
                    self.save_kit_dialog();
                }
                if ui.button("Open kit…").on_hover_text("Open a kit folder saved here").clicked() {
                    self.open_kit_dialog();
                }
            });
        });
    }

    /// Volume, voices and full level, below the pads.
    fn output_controls(&mut self, ui: &mut egui::Ui, setter: &ParamSetter, rect: Rect) {
        let params = self.params.clone();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut child;
        let full = params.full_level.value();
        if ui
            .add_sized([92.0, 24.0], egui::Button::selectable(full, "FULL LEVEL"))
            .on_hover_text("Play every note at full velocity")
            .clicked()
        {
            setter.begin_set_parameter(&params.full_level);
            setter.set_parameter(&params.full_level, !full);
            setter.end_set_parameter(&params.full_level);
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Voices").color(LABEL));
        ui.add(ParamSlider::for_param(&params.voices, setter).with_width(60.0));
        ui.add_space(8.0);
        ui.label(RichText::new("Volume").color(LABEL));
        ui.add(ParamSlider::for_param(&params.volume, setter).with_width(90.0));
    }

    fn pad_grid(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let params = self.params.clone();
        let kit = &params.kit;
        let levels = kit.levels();
        let gap = 8.0;
        let size = (rect.width() - gap * 3.0) / 4.0;
        let pointer = ui.ctx().pointer_latest_pos();
        let mut hovered_pad = None;
        let mut pad_rects = [Rect::NOTHING; BANK_PADS];
        for (i, slot) in pad_rects.iter_mut().enumerate() {
            // Pad 1 is at the bottom left and pad 16 at the top right.
            let (row, col) = (3 - i / 4, i % 4);
            *slot = Rect::from_min_size(
                rect.min + Vec2::new(col as f32 * (size + gap), row as f32 * (size + gap)),
                Vec2::splat(size),
            );
        }
        for (i, &r) in pad_rects.iter().enumerate() {
            let pad = self.bank * BANK_PADS + i;
            let response = ui.interact(r, ui.make_persistent_id(("pad", pad)), Sense::click_and_drag());
            if pointer.is_some_and(|p| r.contains(p)) {
                hovered_pad = Some(pad);
            }
            if response.is_pointer_button_down_on() && self.pressed.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                let y = pointer.map_or(0.5, |p| (p.y - r.top()) / r.height());
                let velocity = (1.0 - y).clamp(0.0, 1.0) * 0.75 + 0.25;
                self.shared.press_velocity[pad].store(velocity, Ordering::Relaxed);
                self.shared.presses[pad].fetch_add(1, Ordering::AcqRel);
                self.pressed = Some(pad);
                self.selected = pad;
            }
            if response.drag_started() {
                self.dragging = Some(pad);
            }
            response.context_menu(|ui| {
                if ui.button("Load sample…").clicked() {
                    self.open_sample_dialog(pad);
                    ui.close();
                }
                if ui.button("Clear").clicked() {
                    self.params.kit.set_sample(pad, None);
                    ui.close();
                }
                if ui.button("Reset settings").clicked() {
                    self.params.kit.pads[pad].set(&PadValues::for_pad(pad));
                    ui.close();
                }
            });
            if response.double_clicked() && kit.sample(pad).is_none() {
                self.open_sample_dialog(pad);
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            if let Some(pad) = self.pressed.take() {
                self.shared.releases[pad].fetch_add(1, Ordering::AcqRel);
            }
            if let Some(from) = self.dragging.take() {
                if let Some(to) = hovered_pad.filter(|&to| to != from) {
                    self.copy_pad(from, to);
                    self.selected = to;
                }
            }
        }

        let painter = ui.painter_at(rect.expand(2.0));
        for (i, &r) in pad_rects.iter().enumerate() {
            let pad = self.bank * BANK_PADS + i;
            let values = kit.pads[pad].get();
            let layer = levels.layer(pad);
            let sound = layer.map_or(pad, |l| l.0);
            let sample = kit.sample(sound);
            let lit = self.shared.pad_voices[pad].load(Ordering::Relaxed) > 0;
            let fill = if lit {
                ACCENT
            } else if sample.is_some() {
                PAD_LOADED
            } else {
                PAD
            };
            painter.rect_filled(r, CornerRadius::same(6), fill);
            if pad == self.selected {
                painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(2.0, TEXT), StrokeKind::Inside);
            } else if self.dragging.is_some() && hovered_pad == Some(pad) {
                painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(2.0, WAVE), StrokeKind::Inside);
            }
            let text = if lit { BACKGROUND } else { TEXT };
            let label = if lit { BACKGROUND } else { LABEL };
            painter.text(r.left_top() + Vec2::new(8.0, 6.0), Align2::LEFT_TOP, pad_name(pad), FontId::proportional(14.0), text);
            painter.text(r.right_top() + Vec2::new(-8.0, 7.0), Align2::RIGHT_TOP, note_name(values.note), FontId::proportional(11.0), label);
            if let Some(sample) = &sample {
                let name = Path::new(&sample.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let name = ellipsize(&name, (r.width() / 7.0) as usize);
                painter.text(r.left_bottom() + Vec2::new(8.0, -7.0), Align2::LEFT_BOTTOM, name, FontId::proportional(12.0), text);
            }
            let mut tags = Vec::new();
            if let Some((_, velocity, semitones)) = layer {
                tags.push(match velocity {
                    Some(v) => format!("vel {}", (v * 127.0).round()),
                    None => format!("{semitones:+} st"),
                });
            } else {
                if values.choke > 0 {
                    tags.push(format!("choke {}", values.choke));
                }
                if values.output > 0 {
                    tags.push(output_name(values.output).to_owned());
                }
            }
            if !tags.is_empty() {
                painter.text(r.left_top() + Vec2::new(8.0, 26.0), Align2::LEFT_TOP, tags.join(" · "), FontId::proportional(10.5), label);
            }
        }
        if let (Some(from), Some(p)) = (self.dragging, pointer) {
            if hovered_pad != Some(from) {
                ui.painter().text(p + Vec2::new(12.0, 0.0), Align2::LEFT_CENTER, format!("copy {}", pad_name(from)), FontId::proportional(12.0), WAVE);
            }
        }
    }

    fn status_line(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let voices = self.shared.voices.load(Ordering::Relaxed);
        let aux = self.shared.aux_outputs.load(Ordering::Relaxed);
        let right = format!("{voices} voices{}", if aux == 0 { " · stereo only" } else { "" });
        painter.text(rect.right_center(), Align2::RIGHT_CENTER, right, FontId::proportional(12.0), LABEL);
        if let Some((text, error, at)) = &self.message {
            if at.elapsed().as_secs_f32() < 8.0 || *error {
                let text = ellipsize(text, (rect.width() / 7.5) as usize);
                painter.text(rect.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(12.0), if *error { ERROR } else { LABEL });
            }
        } else {
            painter.text(
                rect.left_center(),
                Align2::LEFT_CENTER,
                "Click to play · drag a pad onto another to copy it · right-click for more",
                FontId::proportional(12.0),
                DIM,
            );
        }
    }

    fn pad_editor(&mut self, ui: &mut egui::Ui, rect: Rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(6), PANEL);
        let inner = rect.shrink(12.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut child;
        let pad = self.selected;
        let params = self.params.clone();
        let kit = &params.kit;
        let sample = kit.sample(pad);

        ui.horizontal(|ui| {
            ui.label(RichText::new(pad_name(pad)).size(16.0).strong().color(ACCENT));
            let name = sample.as_ref().map_or("No sample".to_owned(), |s| s.name.clone());
            ui.label(RichText::new(ellipsize(&name, 34)).size(14.0).color(TEXT))
                .on_hover_text(sample.as_ref().map_or(String::new(), |s| s.path.clone()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(sample.is_some(), egui::Button::new("Clear")).clicked() {
                    kit.set_sample(pad, None);
                }
                if ui.add_enabled(sample.is_some(), egui::Button::new("▶")).on_hover_text("The next file in the folder").clicked() {
                    self.step_sample(1);
                }
                if ui.add_enabled(sample.is_some(), egui::Button::new("◀")).on_hover_text("The previous file in the folder").clicked() {
                    self.step_sample(-1);
                }
                let busy = self.busy.load(Ordering::Relaxed);
                if ui.add_enabled(!busy, egui::Button::new("Load…")).on_hover_text("Load a WAV, AIFF or FLAC file").clicked() {
                    self.open_sample_dialog(pad);
                }
            });
        });
        ui.add_space(6.0);

        let mut values = kit.pads[pad].get();
        let before = values;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Preset").color(LABEL));
            match self.presets.ui(ui, &before, &PRESETS) {
                Some(Choice::Factory(i)) => values = before.with_sound_of(&PRESETS[i].values()),
                Some(Choice::User(sound)) => values = before.with_sound_of(&sound),
                None => {}
            }
        });
        ui.add_space(4.0);
        let wave_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 130.0));
        ui.allocate_rect(wave_rect, Sense::hover());
        self.waveform(ui, wave_rect, sample.as_deref(), &mut values);
        if let Some(sample) = &sample {
            let length = sample.seconds() * (values.end - values.start) as f64;
            ui.label(
                RichText::new(format!(
                    "{:.0} Hz · {} · {:.3} s of {:.3} s",
                    sample.sample_rate,
                    if sample.stereo { "stereo" } else { "mono" },
                    length,
                    sample.seconds()
                ))
                .size(11.0)
                .color(LABEL),
            );
        } else {
            ui.label(RichText::new("Load a sample, or right-click a pad").size(11.0).color(LABEL));
        }
        ui.add_space(6.0);

        let column_width = (ui.available_width() - 16.0) / 2.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(column_width);
                section(ui, "SOUND");
                egui::Grid::new("sound").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                    row(ui, "Tune", egui::Slider::new(&mut values.tune, -36.0..=36.0).step_by(1.0).suffix(" st"));
                    row(ui, "Fine", egui::Slider::new(&mut values.cents, -100.0..=100.0).step_by(1.0).suffix(" ct"));
                    row(ui, "Level", egui::Slider::new(&mut values.level_db, -60.0..=12.0).step_by(0.1).suffix(" dB"));
                    row(ui, "Pan", egui::Slider::new(&mut values.pan, -1.0..=1.0).custom_formatter(|v, _| pan_text(v as f32)));
                    row(ui, "Velocity", egui::Slider::new(&mut values.velocity, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)))
                        .on_hover_text("How much the velocity changes the level");
                });
                ui.add_space(6.0);
                section(ui, "FILTER");
                egui::Grid::new("filter").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                    ui.label(RichText::new("Type").color(LABEL));
                    ui.horizontal(|ui| {
                        for mode in FilterMode::ALL {
                            ui.selectable_value(&mut values.filter, mode, mode.name());
                        }
                    });
                    ui.end_row();
                    let on = values.filter != FilterMode::Off;
                    ui.label(RichText::new("Cutoff").color(LABEL));
                    ui.add_enabled(on, egui::Slider::new(&mut values.cutoff, 20.0..=20_000.0).logarithmic(true).custom_formatter(|v, _| hz_text(v as f32)));
                    ui.end_row();
                    ui.label(RichText::new("Resonance").color(LABEL));
                    ui.add_enabled(on, egui::Slider::new(&mut values.resonance, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                    ui.end_row();
                });
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(column_width);
                section(ui, "AMP ENVELOPE");
                egui::Grid::new("envelope").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                    row(ui, "Attack", egui::Slider::new(&mut values.attack_ms, 0.0..=2000.0).logarithmic(true).custom_formatter(|v, _| ms_text(v as f32)));
                    row(ui, "Decay", egui::Slider::new(&mut values.decay_ms, 1.0..=10_000.0).logarithmic(true).custom_formatter(|v, _| ms_text(v as f32)));
                    row(ui, "Sustain", egui::Slider::new(&mut values.sustain, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                    row(ui, "Release", egui::Slider::new(&mut values.release_ms, 1.0..=10_000.0).logarithmic(true).custom_formatter(|v, _| ms_text(v as f32)))
                        .on_hover_text("Gate mode only: how long the sound fades after the note ends");
                });
                ui.add_space(6.0);
                section(ui, "PLAYBACK");
                egui::Grid::new("playback").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                    ui.label(RichText::new("Mode").color(LABEL));
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut values.mode, PlayMode::OneShot, "One shot").on_hover_text("Plays to the end whatever the note's length");
                        ui.selectable_value(&mut values.mode, PlayMode::Gate, "Gate").on_hover_text("Plays while the note is held");
                        ui.checkbox(&mut values.reverse, "Reverse");
                    });
                    ui.end_row();
                    ui.label(RichText::new("Choke").color(LABEL)).on_hover_text("A pad in a group cuts off the others in it, like a closed hi-hat an open one");
                    egui::ComboBox::from_id_salt("choke")
                        .width(90.0)
                        .selected_text(if values.choke == 0 { "Off".to_owned() } else { format!("Group {}", values.choke) })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut values.choke, 0, "Off");
                            for g in 1..=CHOKE_GROUPS {
                                ui.selectable_value(&mut values.choke, g, format!("Group {g}"));
                            }
                        });
                    ui.end_row();
                    ui.label(RichText::new("Output").color(LABEL));
                    egui::ComboBox::from_id_salt("output")
                        .width(90.0)
                        .selected_text(output_name(values.output))
                        .show_ui(ui, |ui| {
                            for o in 0..=AUX_OUTPUTS as u8 {
                                ui.selectable_value(&mut values.output, o, output_name(o));
                            }
                        })
                        .response
                        .on_hover_text("Aux outputs need the multi-out layout in the host. Without it, every pad plays through Main");
                    ui.end_row();
                    ui.label(RichText::new("MIDI note").color(LABEL));
                    ui.add(egui::DragValue::new(&mut values.note).range(0..=127).custom_formatter(|v, _| format!("{} ({})", note_name(v as u8), v as u8)));
                    ui.end_row();
                });
            });
        });
        if values != before {
            kit.pads[pad].set(&values);
        }

        ui.add_space(8.0);
        section(ui, "CHOP");
        ui.horizontal(|ui| {
            ui.label(RichText::new("Slices").color(LABEL));
            ui.add(egui::DragValue::new(&mut self.chop_slices).range(2..=64));
            ui.selectable_value(&mut self.chop_transients, false, "Even grid");
            ui.selectable_value(&mut self.chop_transients, true, "Transients");
            ui.add_enabled(
                self.chop_transients,
                egui::Slider::new(&mut self.chop_sensitivity, 0.0..=1.0).show_value(false).text("sensitivity"),
            );
            let available = PADS - pad;
            if ui
                .add_enabled(sample.is_some(), egui::Button::new("Chop to pads"))
                .on_hover_text(format!(
                    "Spread this sample over up to {} pads from {} on, one slice each, with this pad's settings",
                    self.chop_slices.min(available),
                    pad_name(pad)
                ))
                .clicked()
            {
                self.chop();
            }
        });
    }

    /// The waveform, with the start and end markers to drag and the playhead.
    fn waveform(&mut self, ui: &mut egui::Ui, rect: Rect, sample: Option<&Sample>, values: &mut PadValues) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(4), GRAPH);
        let Some(sample) = sample else {
            painter.text(rect.center(), Align2::CENTER_CENTER, "Empty pad", FontId::proportional(13.0), DIM);
            return;
        };
        let x_of = |f: f32| rect.left() + f * rect.width();
        let f_of = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let n = sample.peaks.len();
        let mid = rect.center().y;
        let half = rect.height() * 0.45;
        let peak_max = sample.peaks.iter().copied().fold(1e-6, f32::max);
        let scale = if peak_max < 0.25 { 0.25 / peak_max.max(1e-6) } else { 1.0 }.min(16.0);
        for (i, peak) in sample.peaks.iter().enumerate() {
            let f = (i as f32 + 0.5) / n as f32;
            let x = x_of(f);
            let h = (peak * scale).min(1.0) * half;
            let inside = f >= values.start && f <= values.end;
            painter.line_segment(
                [Pos2::new(x, mid - h.max(0.5)), Pos2::new(x, mid + h.max(0.5))],
                Stroke::new(1.0, if inside { WAVE } else { WAVE.gamma_multiply(0.25) }),
            );
        }
        // Shade what's trimmed off.
        let shade = Color32::from_black_alpha(110);
        painter.rect_filled(Rect::from_min_max(rect.min, Pos2::new(x_of(values.start), rect.bottom())), 0.0, shade);
        painter.rect_filled(Rect::from_min_max(Pos2::new(x_of(values.end), rect.top()), rect.max), 0.0, shade);

        let response = ui.interact(rect, ui.make_persistent_id("waveform"), Sense::click_and_drag());
        if response.drag_started() {
            if let Some(p) = response.interact_pointer_pos() {
                let to_start = (p.x - x_of(values.start)).abs();
                let to_end = (p.x - x_of(values.end)).abs();
                self.marker = Some(if to_start <= to_end { Marker::Start } else { Marker::End });
            }
        }
        if response.dragged() {
            if let (Some(marker), Some(p)) = (self.marker, response.interact_pointer_pos()) {
                let min_gap = 1.0 / sample.frames().max(1) as f32;
                match marker {
                    Marker::Start => values.start = f_of(p.x).min(values.end - min_gap).max(0.0),
                    Marker::End => values.end = f_of(p.x).max(values.start + min_gap).min(1.0),
                }
            }
        }
        if response.drag_stopped() {
            self.marker = None;
        }
        if response.double_clicked() {
            values.start = 0.0;
            values.end = 1.0;
        }
        let response = response.on_hover_text("Drag the markers to trim. Double-click to play the whole sample");
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        for (f, label) in [(values.start, "S"), (values.end, "E")] {
            let x = x_of(f);
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(2.0, ACCENT));
            let tab = Rect::from_center_size(Pos2::new(x, rect.top() + 8.0), Vec2::new(14.0, 14.0));
            painter.rect_filled(tab, CornerRadius::same(2), ACCENT);
            painter.text(tab.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.0), BACKGROUND);
        }
        if values.reverse {
            painter.text(rect.right_bottom() + Vec2::new(-6.0, -4.0), Align2::RIGHT_BOTTOM, "REVERSE", FontId::proportional(10.0), ACCENT);
        }
        let playhead = self.shared.playheads[self.levels_source(self.selected)].load(Ordering::Relaxed);
        if playhead >= 0.0 {
            let x = x_of(playhead);
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0, TEXT));
        }
    }

    /// The pad whose sound a pad plays: itself, or the source with 16 levels.
    fn levels_source(&self, pad: usize) -> usize {
        self.params.kit.levels().layer(pad).map_or(pad, |l| l.0)
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(11.0).strong().color(LABEL));
}

fn row(ui: &mut egui::Ui, label: &str, slider: egui::Slider) -> egui::Response {
    ui.label(RichText::new(label).color(LABEL));
    let response = ui.add(slider);
    ui.end_row();
    response
}

fn output_name(output: u8) -> &'static str {
    const NAMES: [&str; AUX_OUTPUTS + 1] =
        ["Main", "Out 3-4", "Out 5-6", "Out 7-8", "Out 9-10", "Out 11-12", "Out 13-14", "Out 15-16", "Out 17-18"];
    NAMES[(output as usize).min(AUX_OUTPUTS)]
}

fn ellipsize(text: &str, max: usize) -> String {
    let max = max.max(4);
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max - 1).collect::<String>())
    }
}

fn pan_text(pan: f32) -> String {
    let percent = (pan * 100.0).round();
    if percent == 0.0 {
        "C".into()
    } else if percent < 0.0 {
        format!("{:.0} L", -percent)
    } else {
        format!("{percent:.0} R")
    }
}

fn hz_text(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

fn ms_text(ms: f32) -> String {
    if ms >= 1000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else if ms < 10.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    }
}
