//! Voice allocation: which voice plays a new note, chokes, stealing and mixing the voices into
//! the outputs (ADR 0006).

use crate::kit::Kit;
use crate::pad::{PadValues, AUX_OUTPUTS, PADS};
use crate::sample::Sample;
use crate::voice::{Trigger, Voice};
use std::sync::Arc;

/// The most voices the Voices setting allows.
pub const MAX_POLYPHONY: usize = 64;
/// Extra voices for the ones fading out after a choke or a steal, so a new note never waits for
/// a fade to finish.
const FADE_SLOTS: usize = 16;
/// The engine renders in chunks of at most this many samples.
pub const CHUNK: usize = 128;
/// The main output plus the aux ones.
pub const BUSES: usize = AUX_OUTPUTS + 1;

/// What the editor shows of the voices.
#[derive(Clone, Copy, Default)]
pub struct Activity {
    /// How many voices are sounding.
    pub voices: usize,
}

pub struct Engine {
    pub voices: Vec<Voice>,
    /// The audio thread's copy of the kit's samples (ADR 0005).
    samples: [Option<Arc<Sample>>; PADS],
    seen: u32,
    next_age: u64,
    sample_rate: f32,
    /// Each pad's settings, read once per chunk.
    values: [PadValues; PADS],
    /// Left and right of each bus, for one chunk.
    scratch: Vec<[[f32; CHUNK]; 2]>,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            voices: (0..MAX_POLYPHONY + FADE_SLOTS).map(|_| Voice::default()).collect(),
            samples: std::array::from_fn(|_| None),
            seen: 0,
            next_age: 0,
            sample_rate,
            values: [PadValues::default(); PADS],
            scratch: vec![[[0.0; CHUNK]; 2]; BUSES],
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
        self.reset();
    }

    /// Silences every voice at once.
    pub fn reset(&mut self) {
        for voice in &mut self.voices {
            voice.stop();
        }
    }

    /// Picks up sample changes from the kit. Real-time safe.
    pub fn sync(&mut self, kit: &Kit) {
        kit.sync(&mut self.samples, &mut self.seen);
    }

    /// Plays pad `pad`. `velocity` is from 0 to 1. Returns whether a voice started.
    pub fn note_on(
        &mut self,
        kit: &Kit,
        pad: usize,
        trigger: Trigger,
        velocity: f32,
        full_level: bool,
        polyphony: usize,
    ) -> bool {
        let (source, forced_velocity, extra) = kit.levels().layer(pad).unwrap_or((pad, None, 0.0));
        let Some(sample) = self.samples.get(source).cloned().flatten() else {
            return false;
        };
        let values = kit.pads[source].get();
        let velocity = if full_level { 1.0 } else { forced_velocity.unwrap_or(velocity) };

        if values.choke > 0 {
            for voice in &mut self.voices {
                if voice.sounding() && voice.choke == values.choke {
                    voice.kill();
                }
            }
        }

        let polyphony = polyphony.clamp(1, MAX_POLYPHONY);
        let sounding = self.voices.iter().filter(|v| v.sounding()).count();
        if sounding >= polyphony {
            // Steal the oldest. It fades out in a free slot while the new note starts.
            if let Some(oldest) = self.voices.iter_mut().filter(|v| v.sounding()).min_by_key(|v| v.age) {
                oldest.kill();
            }
        }

        let slot = match self.voices.iter().position(|v| !v.active) {
            Some(i) => i,
            // Every slot is busy: take the fading voice closest to silent, or else the oldest.
            None => (0..self.voices.len())
                .filter(|&i| !self.voices[i].sounding())
                .min_by(|&a, &b| self.voices[a].fade().total_cmp(&self.voices[b].fade()))
                .unwrap_or_else(|| (0..self.voices.len()).min_by_key(|&i| self.voices[i].age).unwrap_or(0)),
        };
        self.next_age += 1;
        self.voices[slot].start(
            pad,
            source,
            trigger,
            sample,
            &values,
            velocity,
            extra,
            self.next_age,
            self.sample_rate,
        )
    }

    /// Releases the gated voices a MIDI note started, or every note's with `None`. One-shot
    /// voices play on.
    pub fn note_off(&mut self, note: Option<u8>) {
        self.release_where(|v| match (note, v.trigger) {
            (Some(note), Some(trigger)) => trigger == Trigger::Note(note),
            (None, Some(Trigger::Note(_))) => true,
            _ => false,
        });
    }

    /// Releases the gated voices a click on `pad` started.
    pub fn audition_off(&mut self, pad: usize) {
        self.release_where(|v| v.trigger == Some(Trigger::Audition) && v.pad == pad);
    }

    fn release_where(&mut self, matches: impl Fn(&Voice) -> bool) {
        for voice in &mut self.voices {
            if voice.active && voice.mode == crate::pad::PlayMode::Gate && matches(voice) {
                voice.release();
            }
        }
    }

    /// Fades out every voice a MIDI note started, or every voice with `None`: the host's choke
    /// event.
    pub fn choke_note(&mut self, note: Option<u8>) {
        for voice in &mut self.voices {
            if note.is_none() || voice.trigger == Some(Trigger::Note(note.unwrap_or(0))) {
                voice.kill();
            }
        }
    }

    /// Fades out every voice.
    pub fn kill_all(&mut self) {
        for voice in &mut self.voices {
            voice.kill();
        }
    }

    /// Renders `len` samples (at most [`CHUNK`]) and hands each bus's left and right to `out`,
    /// with its index: 0 for the main output, 1 to 8 for the aux ones. With `aux_outputs` fewer
    /// than 8, pads routed to a missing output play through the main one.
    pub fn render(&mut self, kit: &Kit, len: usize, aux_outputs: usize, mut out: impl FnMut(usize, &[f32], &[f32])) {
        let len = len.min(CHUNK);
        for bus in &mut self.scratch {
            bus[0][..len].fill(0.0);
            bus[1][..len].fill(0.0);
        }
        let mut read = [false; PADS];
        for voice in &mut self.voices {
            if !voice.active {
                continue;
            }
            let source = voice.source;
            if !read[source] {
                self.values[source] = kit.pads[source].get();
                read[source] = true;
            }
            let output = voice.output as usize;
            let bus = if output <= aux_outputs { output } else { 0 };
            let [left, right] = &mut self.scratch[bus];
            voice.render(&self.values[source], &mut left[..len], &mut right[..len]);
        }
        for (bus, [left, right]) in self.scratch.iter().enumerate().take(aux_outputs + 1) {
            out(bus, &left[..len], &right[..len]);
        }
    }

    pub fn activity(&self) -> Activity {
        Activity {
            voices: self.voices.iter().filter(|v| v.sounding()).count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::{LevelsMode, LevelsValues};
    use crate::pad::PlayMode;

    const RATE: f32 = 48_000.0;

    fn constant(frames: usize) -> Arc<Sample> {
        Arc::new(Sample::from_frames("dc", RATE, vec![1.0; frames], None))
    }

    fn ramp(frames: usize) -> Arc<Sample> {
        Arc::new(Sample::from_frames("ramp", RATE, (0..frames).map(|n| n as f32).collect(), None))
    }

    fn setup(pads: &[(usize, Arc<Sample>, PadValues)]) -> (Kit, Engine) {
        let kit = Kit::default();
        for (pad, sample, values) in pads {
            kit.set_sample(*pad, Some(sample.clone()));
            kit.pads[*pad].set(values);
        }
        let mut engine = Engine::new(RATE);
        engine.sync(&kit);
        (kit, engine)
    }

    /// Renders `len` samples of the main output's left channel.
    fn run(engine: &mut Engine, kit: &Kit, len: usize) -> Vec<f32> {
        let mut result = Vec::new();
        let mut done = 0;
        while done < len {
            let n = (len - done).min(CHUNK);
            engine.render(kit, n, 0, |bus, left, _| {
                if bus == 0 {
                    result.extend_from_slice(left);
                }
            });
            done += n;
        }
        result
    }

    /// Unity gain for a centred mono pad: the equal-power pan law is compensated.
    fn flat() -> PadValues {
        PadValues { velocity: 0.0, release_ms: 1.0, ..PadValues::default() }
    }

    #[test]
    fn plays_the_trimmed_part_forwards_and_in_reverse() {
        let sample = ramp(100);
        let values = PadValues { start: 0.2, end: 0.3, ..flat() };
        let (kit, mut engine) = setup(&[(0, sample.clone(), values)]);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        let out = run(&mut engine, &kit, 20);
        let expected: Vec<f32> = (20..30).map(|n| n as f32).collect();
        // The end is cut mid-sample, so its last frames fade out; the rest is exact.
        for (got, want) in out[..7].iter().zip(&expected) {
            assert!((got - want).abs() < 1e-3, "{got} vs {want}");
        }
        assert!(out[10..].iter().all(|x| *x == 0.0));
        assert!(!engine.voices.iter().any(|v| v.active));

        kit.pads[0].set(&PadValues { reverse: true, start: 0.0, end: 0.1, ..flat() });
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        let out = run(&mut engine, &kit, 12);
        for (n, got) in out[..9].iter().enumerate() {
            assert!((got - (9 - n) as f32).abs() < 1e-3, "{n}: {got}");
        }
        assert!(out[10..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn tuning_up_an_octave_plays_twice_as_fast() {
        let (kit, mut engine) = setup(&[(0, ramp(1000), PadValues { tune: 12.0, ..flat() })]);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        let out = run(&mut engine, &kit, 10);
        for (n, got) in out.iter().enumerate() {
            assert!((got - 2.0 * n as f32).abs() < 1e-3);
        }
    }

    #[test]
    fn steals_the_oldest_voice_with_a_fade() {
        let (kit, mut engine) = setup(&[(0, constant(48_000), flat())]);
        for _ in 0..3 {
            engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 2);
        }
        let sounding: Vec<u64> = engine.voices.iter().filter(|v| v.sounding()).map(|v| v.age).collect();
        assert_eq!(sounding.len(), 2);
        assert!(!sounding.contains(&1), "the oldest voice was stolen");
        // The stolen voice fades over a few milliseconds rather than stopping dead.
        assert!(engine.voices.iter().any(|v| v.active && !v.sounding()));
        run(&mut engine, &kit, (RATE * 0.01) as usize);
        assert_eq!(engine.voices.iter().filter(|v| v.active).count(), 2);
    }

    #[test]
    fn a_choke_group_cuts_the_others_smoothly() {
        let open = PadValues { choke: 1, ..flat() };
        let closed = PadValues { choke: 1, ..flat() };
        let (kit, mut engine) = setup(&[(0, constant(48_000), open), (1, constant(48_000), closed), (2, constant(48_000), flat())]);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 16);
        engine.note_on(&kit, 2, Trigger::Note(38), 1.0, false, 16);
        let before = run(&mut engine, &kit, 64);
        assert!((before[63] - 2.0).abs() < 1e-3);
        engine.note_on(&kit, 1, Trigger::Note(37), 1.0, false, 16);
        let after = run(&mut engine, &kit, (RATE * 0.01) as usize);
        // The open pad fades out (no jump to 0.5) while the closed one and the unchoked one play.
        let steps = after.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(steps < 0.01, "a click of {steps}");
        assert!((after.last().unwrap() - 2.0).abs() < 1e-3);
        let pads: Vec<usize> = engine.voices.iter().filter(|v| v.active).map(|v| v.pad).collect();
        assert_eq!(pads.len(), 2);
        assert!(pads.contains(&1) && pads.contains(&2));
    }

    #[test]
    fn gate_mode_releases_on_note_off_and_one_shot_plays_on() {
        let gate = PadValues { mode: PlayMode::Gate, release_ms: 5.0, ..flat() };
        let (kit, mut engine) = setup(&[(0, constant(48_000), gate), (1, constant(48_000), flat())]);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        engine.note_on(&kit, 1, Trigger::Note(37), 1.0, false, 8);
        engine.note_off(Some(36));
        engine.note_off(Some(37));
        run(&mut engine, &kit, 4800);
        let pads: Vec<usize> = engine.voices.iter().filter(|v| v.active).map(|v| v.pad).collect();
        assert_eq!(pads, vec![1]);
    }

    #[test]
    fn auditions_release_their_own_pad_only() {
        let gate = PadValues { mode: PlayMode::Gate, release_ms: 1.0, ..flat() };
        let (kit, mut engine) = setup(&[(0, constant(48_000), gate), (1, constant(48_000), gate)]);
        engine.note_on(&kit, 0, Trigger::Audition, 1.0, false, 8);
        engine.note_on(&kit, 1, Trigger::Audition, 1.0, false, 8);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        engine.audition_off(0);
        run(&mut engine, &kit, 2000);
        let active: Vec<(usize, Option<Trigger>)> =
            engine.voices.iter().filter(|v| v.active).map(|v| (v.pad, v.trigger)).collect();
        assert_eq!(active.len(), 2);
        assert!(active.contains(&(1, Some(Trigger::Audition))));
        assert!(active.contains(&(0, Some(Trigger::Note(36)))));
    }

    #[test]
    fn velocity_and_full_level() {
        let (kit, mut engine) = setup(&[(0, constant(48_000), PadValues { velocity: 1.0, ..flat() })]);
        engine.note_on(&kit, 0, Trigger::Note(36), 0.5, false, 8);
        let soft = run(&mut engine, &kit, 4)[3];
        engine.reset();
        engine.note_on(&kit, 0, Trigger::Note(36), 0.5, true, 8);
        let full = run(&mut engine, &kit, 4)[3];
        assert!((soft - 0.25).abs() < 1e-3, "{soft}");
        assert!((full - 1.0).abs() < 1e-3, "{full}");
    }

    #[test]
    fn sixteen_levels_play_the_source_pad_by_velocity_and_tune() {
        let (kit, mut engine) = setup(&[(5, constant(48_000), PadValues { velocity: 1.0, ..flat() })]);
        kit.set_levels(LevelsValues { enabled: true, source: 5, mode: LevelsMode::Velocity, bank: 1 });
        // Pad B08 (index 23) has no sample of its own but plays pad 5 at 8/16 velocity.
        assert!(engine.note_on(&kit, 23, Trigger::Note(59), 1.0, false, 8));
        let level = run(&mut engine, &kit, 4)[3];
        assert!((level - 0.25).abs() < 1e-3, "{level}");
        let voice = engine.voices.iter().find(|v| v.active).unwrap();
        assert_eq!((voice.pad, voice.source), (23, 5));
        engine.reset();
        // Pads outside the levels bank play as usual.
        assert!(!engine.note_on(&kit, 3, Trigger::Note(39), 1.0, false, 8));

        let ramp_kit = Kit::default();
        ramp_kit.set_sample(5, Some(ramp(1000)));
        ramp_kit.pads[5].set(&flat());
        ramp_kit.set_levels(LevelsValues { enabled: true, source: 5, mode: LevelsMode::Tune, bank: 0 });
        let mut engine = Engine::new(RATE);
        engine.sync(&ramp_kit);
        // Pad 16 is 8 semitones up from pad 8, which plays as tuned.
        engine.note_on(&ramp_kit, 7, Trigger::Note(43), 1.0, false, 8);
        assert!((run(&mut engine, &ramp_kit, 2)[1] - 1.0).abs() < 1e-3);
        engine.reset();
        engine.note_on(&ramp_kit, 15, Trigger::Note(51), 1.0, false, 8);
        let up = run(&mut engine, &ramp_kit, 2)[1];
        assert!((up - 2f32.powf(8.0 / 12.0)).abs() < 1e-3, "{up}");
    }

    #[test]
    fn aux_outputs_and_the_fallback_to_main() {
        let (kit, mut engine) = setup(&[(0, constant(48_000), PadValues { output: 3, ..flat() })]);
        engine.note_on(&kit, 0, Trigger::Note(36), 1.0, false, 8);
        let mut per_bus = [0.0f32; BUSES];
        engine.render(&kit, 16, AUX_OUTPUTS, |bus, left, _| per_bus[bus] = left[15]);
        assert_eq!(per_bus[0], 0.0);
        assert!((per_bus[3] - 1.0).abs() < 1e-3);
        // A host that only gives the stereo output hears it on the main one.
        let mut main = 0.0;
        engine.render(&kit, 16, 0, |bus, left, _| {
            assert_eq!(bus, 0);
            main = left[15];
        });
        assert!((main - 1.0).abs() < 1e-3);
    }

    #[test]
    fn rendering_never_allocates() {
        let (kit, mut engine) = setup(&[(0, constant(48_000), flat()), (1, ramp(4800), PadValues { choke: 2, filter: crate::pad::FilterMode::LowPass, ..flat() })]);
        nice_assert_no_alloc::assert_no_alloc(|| {
            for n in 0..200 {
                engine.sync(&kit);
                engine.note_on(&kit, n % 2, Trigger::Note(36), 0.8, false, 4);
                engine.render(&kit, CHUNK, AUX_OUTPUTS, |_, _, _| {});
            }
            engine.kill_all();
            engine.render(&kit, CHUNK, AUX_OUTPUTS, |_, _, _| {});
        });
    }
}
