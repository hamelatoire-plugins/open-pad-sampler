//! The kit: every pad's settings and sample, the 16 levels setup, and how they are saved, in the
//! plugin's state (ADR 0004) and as a kit folder (ADR 0007).

use crate::pad::{PadSettings, PadValues, BANKS, BANK_PADS, PADS};
use crate::sample::Sample;
use base64::Engine as _;
use nice_plug::params::persist::PersistentField;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The name of the file in a kit folder.
pub const KIT_FILE: &str = "kit.json";
/// The folder inside a kit folder that holds the samples.
pub const SAMPLES_FOLDER: &str = "samples";
/// The saved format's version, for future changes.
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LevelsMode {
    /// Pad 1 plays the softest and pad 16 the loudest.
    #[default]
    Velocity,
    /// Pad 1 plays 7 semitones down and pad 16 8 up. Pad 8 plays the sample as tuned.
    Tune,
}

/// 16 levels: one pad's sound spread over the 16 pads of a bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelsValues {
    pub enabled: bool,
    /// The pad whose sample and settings the levels play.
    pub source: usize,
    pub mode: LevelsMode,
    /// The bank whose pads become the levels.
    pub bank: usize,
}

impl Default for LevelsValues {
    fn default() -> Self {
        Self {
            enabled: false,
            source: 0,
            mode: LevelsMode::Velocity,
            bank: 0,
        }
    }
}

impl LevelsValues {
    /// What pad `pad` plays with 16 levels on: the pad whose sound it uses, the velocity it forces
    /// and the semitones it adds. `None` when 16 levels doesn't apply to the pad.
    pub fn layer(&self, pad: usize) -> Option<(usize, Option<f32>, f32)> {
        if !self.enabled || pad / BANK_PADS != self.bank {
            return None;
        }
        let level = pad % BANK_PADS;
        Some(match self.mode {
            LevelsMode::Velocity => (self.source, Some((level + 1) as f32 / BANK_PADS as f32), 0.0),
            LevelsMode::Tune => (self.source, None, level as f32 - 7.0),
        })
    }
}

#[derive(Default)]
struct Levels {
    enabled: AtomicBool,
    source: AtomicU32,
    tune: AtomicBool,
    bank: AtomicU32,
}

/// The saved kit.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedKit {
    pub version: u32,
    pub pads: Vec<PadValues>,
    /// Each distinct sample once, even when slicing put it on several pads.
    pub samples: Vec<SavedSample>,
    /// Each pad's index into `samples`.
    pub pad_samples: Vec<Option<usize>>,
    pub levels: LevelsValues,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSample {
    pub name: String,
    /// Where the file was loaded from. Used only when the audio isn't embedded and the kit
    /// folder doesn't have the file.
    pub path: String,
    /// The original file, base64-encoded. This is how the plugin's state saves samples.
    pub data: Option<String>,
    /// The file's name in the kit folder's samples folder. This is how a kit folder saves them.
    pub file: Option<String>,
}

/// The kit, shared by the editor, the audio thread and the host's state calls.
pub struct Kit {
    pub pads: [PadSettings; PADS],
    samples: Mutex<[Option<Arc<Sample>>; PADS]>,
    /// Bumped whenever a sample changes, so the audio thread knows to copy the table.
    generation: AtomicU32,
    /// Samples taken off pads, kept until no voice and no copy of the table uses them, so the
    /// audio thread never frees one.
    retired: Mutex<Vec<Arc<Sample>>>,
    levels: Levels,
    /// Problems with the last restore or kit load, for the editor.
    pub warnings: Mutex<Vec<String>>,
}

impl Default for Kit {
    fn default() -> Self {
        Self {
            pads: std::array::from_fn(|i| PadSettings::new(PadValues::for_pad(i))),
            samples: Mutex::new(std::array::from_fn(|_| None)),
            generation: AtomicU32::new(1),
            retired: Mutex::new(Vec::new()),
            levels: Levels::default(),
            warnings: Mutex::new(Vec::new()),
        }
    }
}

impl Kit {
    pub fn sample(&self, pad: usize) -> Option<Arc<Sample>> {
        self.samples.lock().ok()?.get(pad)?.clone()
    }

    /// Puts `sample` on `pad`, or clears it.
    pub fn set_sample(&self, pad: usize, sample: Option<Arc<Sample>>) {
        self.set_samples(&[(pad, sample)]);
    }

    /// Changes several pads at once.
    pub fn set_samples(&self, changes: &[(usize, Option<Arc<Sample>>)]) {
        if let Ok(mut samples) = self.samples.lock() {
            let mut retired = self.retired.lock().unwrap_or_else(|e| e.into_inner());
            for (pad, sample) in changes {
                if let Some(slot) = samples.get_mut(*pad) {
                    if let Some(old) = std::mem::replace(slot, sample.clone()) {
                        retired.push(old);
                    }
                }
            }
            self.generation.fetch_add(1, Ordering::Release);
        }
        self.collect();
    }

    /// Frees the retired samples nothing uses any more. Call from the editor or the host's
    /// thread, never the audio thread.
    pub fn collect(&self) {
        if let Ok(mut retired) = self.retired.lock() {
            retired.retain(|s| Arc::strong_count(s) > 1);
        }
    }

    /// Copies the sample table into `local` if it changed since `seen`. Real-time safe: it never
    /// waits for the lock, and the samples it replaces are still held by the kit's retired list,
    /// so dropping them here never frees memory.
    pub fn sync(&self, local: &mut [Option<Arc<Sample>>; PADS], seen: &mut u32) {
        let generation = self.generation.load(Ordering::Acquire);
        if generation == *seen {
            return;
        }
        if let Ok(samples) = self.samples.try_lock() {
            for (local, shared) in local.iter_mut().zip(samples.iter()) {
                let same = match (&*local, shared) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    *local = shared.clone();
                }
            }
            *seen = generation;
        }
    }

    pub fn levels(&self) -> LevelsValues {
        LevelsValues {
            enabled: self.levels.enabled.load(Ordering::Relaxed),
            source: (self.levels.source.load(Ordering::Relaxed) as usize).min(PADS - 1),
            mode: if self.levels.tune.load(Ordering::Relaxed) {
                LevelsMode::Tune
            } else {
                LevelsMode::Velocity
            },
            bank: (self.levels.bank.load(Ordering::Relaxed) as usize).min(BANKS - 1),
        }
    }

    pub fn set_levels(&self, levels: LevelsValues) {
        self.levels.source.store(levels.source.min(PADS - 1) as u32, Ordering::Relaxed);
        self.levels.tune.store(levels.mode == LevelsMode::Tune, Ordering::Relaxed);
        self.levels.bank.store(levels.bank.min(BANKS - 1) as u32, Ordering::Relaxed);
        self.levels.enabled.store(levels.enabled, Ordering::Relaxed);
    }

    /// Takes the warnings left by the last restore or kit load.
    pub fn take_warnings(&self) -> Vec<String> {
        self.warnings.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
    }

    fn warn(&self, warning: String) {
        if let Ok(mut w) = self.warnings.lock() {
            w.push(warning);
        }
    }

    /// The kit as saved. With `embed`, each sample's file goes in base64; otherwise each gets a
    /// unique file name for a kit folder, and the returned list says which sample to write
    /// under each name.
    pub fn save(&self, embed: bool) -> (SavedKit, Vec<(String, Arc<Sample>)>) {
        let samples = self.samples.lock().map(|s| s.clone()).unwrap_or_else(|_| std::array::from_fn(|_| None));
        let mut unique: Vec<Arc<Sample>> = Vec::new();
        let pad_samples = samples
            .iter()
            .map(|sample| {
                let sample = sample.as_ref()?;
                Some(match unique.iter().position(|u| Arc::ptr_eq(u, sample) || Arc::ptr_eq(&u.bytes, &sample.bytes)) {
                    Some(i) => i,
                    None => {
                        unique.push(sample.clone());
                        unique.len() - 1
                    }
                })
            })
            .collect();
        let mut used_names = HashSet::new();
        let mut files = Vec::new();
        let saved_samples = unique
            .iter()
            .map(|sample| {
                let (data, file) = if embed {
                    (Some(base64::engine::general_purpose::STANDARD.encode(&sample.bytes)), None)
                } else {
                    let name = unique_file_name(sample, &mut used_names);
                    files.push((name.clone(), sample.clone()));
                    (None, Some(name))
                };
                SavedSample {
                    name: sample.name.clone(),
                    path: sample.path.clone(),
                    data,
                    file,
                }
            })
            .collect();
        let saved = SavedKit {
            version: VERSION,
            pads: self.pads.iter().map(PadSettings::get).collect(),
            samples: saved_samples,
            pad_samples,
            levels: self.levels(),
        };
        (saved, files)
    }

    /// Replaces the whole kit with a saved one. Sample files are looked for in `folder` first
    /// when the audio isn't embedded. Pads a saved kit doesn't have get their defaults.
    pub fn restore(&self, saved: &SavedKit, folder: Option<&Path>) {
        let decoded: Vec<Option<Arc<Sample>>> = saved
            .samples
            .iter()
            .map(|s| match decode_saved(s, folder) {
                Ok(sample) => Some(Arc::new(sample)),
                Err(e) => {
                    self.warn(format!("{}: {e}", s.name));
                    None
                }
            })
            .collect();
        for (i, pad) in self.pads.iter().enumerate() {
            pad.set(&saved.pads.get(i).copied().unwrap_or_else(|| PadValues::for_pad(i)));
        }
        let changes: Vec<_> = (0..PADS)
            .map(|i| {
                let sample = saved
                    .pad_samples
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(|s| decoded.get(s).cloned().flatten());
                (i, sample)
            })
            .collect();
        self.set_samples(&changes);
        self.set_levels(saved.levels);
    }

    /// Saves the kit as a folder: `kit.json` and a `samples` folder with each sample's original
    /// file.
    pub fn save_folder(&self, folder: &Path) -> Result<(), String> {
        let (saved, files) = self.save(false);
        let samples = folder.join(SAMPLES_FOLDER);
        std::fs::create_dir_all(&samples).map_err(|e| e.to_string())?;
        for (name, sample) in files {
            std::fs::write(samples.join(name), &sample.bytes[..]).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        std::fs::write(folder.join(KIT_FILE), json).map_err(|e| e.to_string())
    }

    /// Loads a kit folder saved by [`save_folder`](Self::save_folder). `path` may be the folder
    /// or its `kit.json`.
    pub fn load_folder(&self, path: &Path) -> Result<(), String> {
        let (folder, file) = if path.is_dir() {
            (path.to_path_buf(), path.join(KIT_FILE))
        } else {
            (path.parent().map(Path::to_path_buf).unwrap_or_default(), path.to_path_buf())
        };
        let json = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let saved: SavedKit = serde_json::from_str(&json).map_err(|e| format!("Not a kit file ({e})"))?;
        self.restore(&saved, Some(&folder));
        Ok(())
    }
}

fn unique_file_name(sample: &Sample, used: &mut HashSet<String>) -> String {
    let stem: String = Path::new(&sample.name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' })
        .collect();
    let stem = if stem.trim().is_empty() { "sample".to_owned() } else { stem };
    let extension = sample.extension();
    let mut name = format!("{stem}.{extension}");
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{stem} ({n}).{extension}");
        n += 1;
    }
    name
}

fn decode_saved(saved: &SavedSample, folder: Option<&Path>) -> Result<Sample, String> {
    let extension = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_lowercase());
    if let Some(data) = &saved.data {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| format!("damaged embedded audio ({e})"))?;
        let ext = extension(Path::new(&saved.name));
        return Sample::decode(saved.name.clone(), saved.path.clone(), bytes.into(), ext.as_deref());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let (Some(folder), Some(file)) = (folder, &saved.file) {
        candidates.push(folder.join(SAMPLES_FOLDER).join(file));
    }
    if !saved.path.is_empty() {
        candidates.push(PathBuf::from(&saved.path));
    }
    let found = candidates.iter().find(|p| p.is_file()).ok_or("file not found")?;
    let mut sample = Sample::load(found)?;
    sample.name = saved.name.clone();
    Ok(sample)
}

impl<'a> PersistentField<'a, SavedKit> for Kit {
    fn set(&self, new_value: SavedKit) {
        self.restore(&new_value, None);
    }

    fn map<F, R>(&self, f: F) -> R
    where
        F: Fn(&SavedKit) -> R,
    {
        f(&self.save(true).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::PlayMode;

    fn tone(name: &str, frames: usize) -> Arc<Sample> {
        Arc::new(Sample::from_frames(
            name,
            44_100.0,
            (0..frames).map(|n| (n as f32 * 0.05).sin()).collect(),
            None,
        ))
    }

    #[test]
    fn state_round_trips_with_the_audio_embedded() {
        let kit = Kit::default();
        let kick = tone("kick.wav", 500);
        kit.set_sample(0, Some(kick.clone()));
        kit.set_sample(5, Some(kick.clone()));
        kit.set_sample(9, Some(tone("snare.wav", 300)));
        kit.pads[5].set(&PadValues {
            tune: 7.0,
            mode: PlayMode::Gate,
            choke: 2,
            start: 0.5,
            ..PadValues::for_pad(5)
        });
        kit.set_levels(LevelsValues { enabled: true, source: 9, mode: LevelsMode::Tune, bank: 2 });

        let json = serde_json::to_string(&kit.save(true).0).unwrap();
        let saved: SavedKit = serde_json::from_str(&json).unwrap();
        // The kick is on two pads but saved once.
        assert_eq!(saved.samples.len(), 2);

        let restored = Kit::default();
        restored.restore(&saved, None);
        assert!(restored.take_warnings().is_empty());
        for pad in 0..PADS {
            assert_eq!(restored.pads[pad].get(), kit.pads[pad].get());
        }
        assert_eq!(restored.sample(0).unwrap().left, kick.left);
        assert_eq!(restored.sample(9).unwrap().name, "snare.wav");
        assert!(restored.sample(1).is_none());
        // The shared sample is still shared after restoring.
        assert!(Arc::ptr_eq(&restored.sample(0).unwrap(), &restored.sample(5).unwrap()));
        assert_eq!(restored.levels(), kit.levels());
    }

    #[test]
    fn an_old_or_partial_state_keeps_the_defaults() {
        let saved: SavedKit = serde_json::from_str(r#"{"pads":[{"tune":3.0}]}"#).unwrap();
        let kit = Kit::default();
        kit.restore(&saved, None);
        assert_eq!(kit.pads[0].get().tune, 3.0);
        assert_eq!(kit.pads[0].get().note, PadValues::default().note);
        assert_eq!(kit.pads[1].get(), PadValues::for_pad(1));
    }

    #[test]
    fn a_kit_folder_round_trips() {
        let folder = std::env::temp_dir().join(format!("open-pad-sampler-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let kit = Kit::default();
        kit.set_sample(0, Some(tone("hat.wav", 200)));
        kit.set_sample(1, Some(tone("hat.wav", 100)));
        kit.pads[1].set(&PadValues { reverse: true, ..PadValues::for_pad(1) });
        kit.save_folder(&folder).unwrap();
        // Two different samples with the same name get two files.
        assert_eq!(std::fs::read_dir(folder.join(SAMPLES_FOLDER)).unwrap().count(), 2);

        let loaded = Kit::default();
        loaded.load_folder(&folder.join(KIT_FILE)).unwrap();
        assert_eq!(loaded.sample(0).unwrap().frames(), 200);
        assert_eq!(loaded.sample(1).unwrap().frames(), 100);
        assert!(loaded.pads[1].get().reverse);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_missing_sample_is_a_warning() {
        let saved = SavedKit {
            samples: vec![SavedSample { name: "gone.wav".into(), path: "/nowhere/gone.wav".into(), ..Default::default() }],
            pad_samples: vec![Some(0)],
            ..Default::default()
        };
        let kit = Kit::default();
        kit.restore(&saved, None);
        assert!(kit.sample(0).is_none());
        assert_eq!(kit.take_warnings().len(), 1);
    }

    #[test]
    fn the_audio_thread_copy_keeps_replaced_samples_alive_elsewhere() {
        let kit = Kit::default();
        let mut local: [Option<Arc<Sample>>; PADS] = std::array::from_fn(|_| None);
        let mut seen = 0;
        kit.set_sample(3, Some(tone("a", 10)));
        kit.sync(&mut local, &mut seen);
        assert!(local[3].is_some());
        kit.set_sample(3, Some(tone("b", 10)));
        // The first sample is retired, not freed, while the audio thread's copy holds it.
        let old = local[3].clone().unwrap();
        assert_eq!(Arc::strong_count(&old), 3);
        drop(old);
        kit.sync(&mut local, &mut seen);
        assert_eq!(local[3].as_ref().unwrap().name, "b");
        kit.collect();
        assert!(kit.retired.lock().unwrap().is_empty());
    }

    #[test]
    fn sixteen_levels_layers() {
        let levels = LevelsValues { enabled: true, source: 20, mode: LevelsMode::Velocity, bank: 1 };
        assert_eq!(levels.layer(3), None);
        assert_eq!(levels.layer(16), Some((20, Some(1.0 / 16.0), 0.0)));
        assert_eq!(levels.layer(31), Some((20, Some(1.0), 0.0)));
        let tune = LevelsValues { mode: LevelsMode::Tune, ..levels };
        assert_eq!(tune.layer(16), Some((20, None, -7.0)));
        assert_eq!(tune.layer(23), Some((20, None, 0.0)));
        assert_eq!(tune.layer(31), Some((20, None, 8.0)));
        assert_eq!(LevelsValues { enabled: false, ..levels }.layer(16), None);
    }
}
