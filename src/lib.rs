use nice_plug::midi::Key;
use nice_plug::prelude::*;
use nice_plug_egui::EguiEditorState;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

pub mod chop;
mod editor;
pub mod engine;
pub mod kit;
pub mod pad;
pub mod presets;
pub mod sample;
pub mod user_presets;
pub mod voice;

use engine::{Engine, CHUNK, MAX_POLYPHONY};
use kit::Kit;
use pad::{AUX_OUTPUTS, PADS};
use voice::Trigger;

/// What the audio thread and the editor tell each other, besides the kit.
pub struct Shared {
    /// How many voices each pad has playing, for lighting it.
    pub pad_voices: [AtomicU32; PADS],
    /// Where the newest voice playing each pad's sound is, as a fraction of the sample, or
    /// below 0 when none is.
    pub playheads: [AtomicF32; PADS],
    pub voices: AtomicU32,
    /// Clicks on the pads: the editor bumps `presses` after setting the velocity, and
    /// `releases` when the mouse lets go. The audio thread plays the difference.
    pub presses: [AtomicU32; PADS],
    pub releases: [AtomicU32; PADS],
    pub press_velocity: [AtomicF32; PADS],
    /// How many aux stereo outputs the host gave, so the editor can say when there are none.
    pub aux_outputs: AtomicU32,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            pad_voices: std::array::from_fn(|_| AtomicU32::new(0)),
            playheads: std::array::from_fn(|_| AtomicF32::new(-1.0)),
            voices: AtomicU32::new(0),
            presses: std::array::from_fn(|_| AtomicU32::new(0)),
            releases: std::array::from_fn(|_| AtomicU32::new(0)),
            press_velocity: std::array::from_fn(|_| AtomicF32::new(1.0)),
            aux_outputs: AtomicU32::new(AUX_OUTPUTS as u32),
        }
    }
}

#[derive(Params)]
pub struct PadSamplerParams {
    /// Every pad's settings and sample, with the audio embedded (ADR 0004).
    #[persist = "kit"]
    pub kit: Kit,

    /// The level of every output.
    #[id = "volume"]
    pub volume: FloatParam,
    /// How many voices can sound at once before the oldest is stolen.
    #[id = "voices"]
    pub voices: IntParam,
    /// Every note plays at full velocity.
    #[id = "full_level"]
    pub full_level: BoolParam,
}

impl Default for PadSamplerParams {
    fn default() -> Self {
        Self {
            kit: Kit::default(),
            volume: FloatParam::new(
                "Volume",
                util::db_to_gain(0.0),
                FloatRange::Skewed {
                    min: util::db_to_gain(-60.0),
                    max: util::db_to_gain(6.0),
                    factor: FloatRange::gain_skew_factor(-60.0, 6.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(20.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
            voices: IntParam::new(
                "Voices",
                32,
                IntRange::Linear {
                    min: 1,
                    max: MAX_POLYPHONY as i32,
                },
            ),
            full_level: BoolParam::new("Full level", false),
        }
    }
}

pub struct PadSampler {
    params: Arc<PadSamplerParams>,
    editor_state: Arc<EguiEditorState>,
    shared: Arc<Shared>,
    engine: Engine,
    seen_presses: [u32; PADS],
    seen_releases: [u32; PADS],
    gains: [f32; CHUNK],
}

impl Default for PadSampler {
    fn default() -> Self {
        Self {
            params: Arc::new(PadSamplerParams::default()),
            editor_state: editor::default_state(),
            shared: Arc::new(Shared::default()),
            engine: Engine::new(48_000.0),
            seen_presses: [0; PADS],
            seen_releases: [0; PADS],
            gains: [1.0; CHUNK],
        }
    }
}

/// Stereo pairs for the aux outputs, named after the channels they'd be on a mixer.
const AUX_PORTS: [NonZeroU32; AUX_OUTPUTS] = [new_nonzero_u32(2); AUX_OUTPUTS];
const AUX_NAMES: [&str; AUX_OUTPUTS] = ["Out 3-4", "Out 5-6", "Out 7-8", "Out 9-10", "Out 11-12", "Out 13-14", "Out 15-16", "Out 17-18"];

/// Writes a chunk of a bus, times the volume, into the host's channels from `at`.
fn write(channels: &mut [&mut [f32]], at: usize, sources: [&[f32]; 2], gains: &[f32]) {
    for (ch, source) in channels.iter_mut().zip(sources) {
        for ((out, x), g) in ch[at..].iter_mut().zip(source).zip(gains) {
            *out = x * g;
        }
    }
}

impl PadSampler {
    fn play_pad(&mut self, pad: usize, trigger: Trigger, velocity: f32) {
        let params = &*self.params;
        self.engine.note_on(
            &params.kit,
            pad,
            trigger,
            velocity,
            params.full_level.value(),
            params.voices.value() as usize,
        );
    }

    /// Plays the clicks on the pads since the last block.
    fn auditions(&mut self) {
        for pad in 0..PADS {
            let presses = self.shared.presses[pad].load(Ordering::Acquire);
            if presses != self.seen_presses[pad] {
                self.seen_presses[pad] = presses;
                let velocity = self.shared.press_velocity[pad].load(Ordering::Relaxed);
                self.play_pad(pad, Trigger::Audition, velocity);
            }
            let releases = self.shared.releases[pad].load(Ordering::Acquire);
            if releases != self.seen_releases[pad] {
                self.seen_releases[pad] = releases;
                self.engine.audition_off(pad);
            }
        }
    }

    fn render(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, from: usize, to: usize) {
        let aux_outputs = aux.outputs.len().min(AUX_OUTPUTS);
        let mut at = from;
        while at < to {
            let len = (to - at).min(CHUNK);
            self.params.volume.smoothed.next_block(&mut self.gains, len);
            let gains = &self.gains;
            self.engine.render(&self.params.kit, len, aux_outputs, |bus, left, right| {
                if bus == 0 {
                    write(buffer.as_slice(), at, [left, right], gains);
                } else {
                    write(aux.outputs[bus - 1].as_slice(), at, [left, right], gains);
                }
            });
            at += len;
        }
    }

    fn report(&self) {
        let shared = &*self.shared;
        let mut counts = [0u32; PADS];
        let mut newest = [(0u64, -1.0f32); PADS];
        for voice in self.engine.voices.iter().filter(|v| v.active) {
            counts[voice.pad] += 1;
            if voice.sounding() && voice.age > newest[voice.source].0 {
                newest[voice.source] = (voice.age, voice.position());
            }
        }
        for pad in 0..PADS {
            shared.pad_voices[pad].store(counts[pad], Ordering::Relaxed);
            shared.playheads[pad].store(newest[pad].1, Ordering::Relaxed);
        }
        shared.voices.store(self.engine.activity().voices as u32, Ordering::Relaxed);
    }
}

impl Plugin for PadSampler {
    const NAME: &'static str = "Open Pad Sampler";
    const VENDOR: &'static str = "hamelatoire";
    const URL: &'static str = "https://github.com/hamelatoire-plugins/open-pad-sampler";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Multi-out first: the main stereo output plus eight stereo aux outputs. Hosts that only
    // take one output use the second layout, and every pad plays through the main one
    // (ADR 0009).
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: None,
            main_output_channels: NonZeroU32::new(2),
            aux_input_ports: &[],
            aux_output_ports: &AUX_PORTS,
            names: PortNames {
                layout: Some("Multi-out"),
                main_input: None,
                main_output: Some("Main"),
                aux_inputs: &[],
                aux_outputs: &AUX_NAMES,
            },
        },
        AudioIOLayout {
            main_input_channels: None,
            main_output_channels: NonZeroU32::new(2),
            aux_input_ports: &[],
            aux_output_ports: &[],
            names: PortNames {
                layout: Some("Stereo"),
                main_input: None,
                main_output: Some("Main"),
                aux_inputs: &[],
                aux_outputs: &[],
            },
        },
    ];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type Editor = editor::Editor;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        editor::create(self.editor_state.clone(), self.params.clone(), self.shared.clone())
    }

    fn activate(
        &mut self,
        audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.engine.set_sample_rate(buffer_config.sample_rate);
        self.shared
            .aux_outputs
            .store(audio_io_layout.aux_output_ports.len() as u32, Ordering::Relaxed);
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
        self.params.volume.smoothed.reset(self.params.volume.value());
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let block_len = buffer.samples();
        self.engine.sync(&self.params.kit);
        self.auditions();

        let mut from = 0;
        while let Some(event) = context.next_event() {
            let timing = (event.timing() as usize).min(block_len);
            if timing > from {
                self.render(buffer, aux, from, timing);
                from = timing;
            }
            match event {
                NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => {
                    if velocity <= 0.0 {
                        self.engine.note_off(Some(note));
                        continue;
                    }
                    for pad in 0..PADS {
                        if self.params.kit.pads[pad].note() == note {
                            self.play_pad(pad, Trigger::Note(note), velocity);
                        }
                    }
                }
                // A wildcard key means every note.
                NoteEvent::NoteOff { key, .. } => self.engine.note_off(key.number()),
                NoteEvent::Choke { key, .. } => self.engine.choke_note(key.number()),
                _ => {}
            }
        }
        if block_len > from {
            self.render(buffer, aux, from, block_len);
        }
        self.report();
        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for PadSampler {
    const CLAP_ID: &'static str = "com.hamelatoire.pad-sampler";
    const CLAP_DESCRIPTION: Option<&'static str> = Some(
        "A 16-pad sampler with four banks, choke groups, 16 levels, slicing and multi-out",
    );
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::Instrument,
        ClapFeature::Sampler,
        ClapFeature::DrumMachine,
        ClapFeature::Stereo,
    ];
}

impl Vst3Plugin for PadSampler {
    const VST3_CLASS_ID: [u8; 16] = *b"HamelatoirePads_";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Instrument,
        Vst3SubCategory::Sampler,
        Vst3SubCategory::Drum,
    ];
}

nice_export_clap!(PadSampler);
nice_export_vst3!(PadSampler);
