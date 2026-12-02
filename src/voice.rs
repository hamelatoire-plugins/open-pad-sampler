//! One playing sound: a sample read at a pitch through a filter and an amp envelope.

use crate::pad::{FilterMode, PadValues, PlayMode};
use crate::sample::Sample;
use std::f32::consts::PI;
use std::sync::Arc;

/// How long a choked or stolen voice takes to fade out, so it doesn't click (ADR 0006).
pub const DECLICK_MS: f32 = 4.0;
/// How long the end of a trimmed sample fades over, so cutting it mid-waveform doesn't click.
pub const END_FADE_MS: f32 = 1.5;
/// The envelope counts as silent below this.
const SILENT: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Attack,
    Decay,
    Sustain,
    Release,
    Done,
}

/// A linear attack, then exponential decay and release. The decay and release times are how
/// long they take to fall 60 dB.
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    pub stage: Stage,
    pub level: f32,
    attack_step: f32,
    decay_coef: f32,
    sustain: f32,
    release_coef: f32,
}

fn sixty_db_coef(ms: f32, sample_rate: f32) -> f32 {
    let samples = (ms * sample_rate / 1000.0).max(1.0);
    (0.001f32.ln() / samples).exp()
}

impl Envelope {
    pub fn new(values: &PadValues, sample_rate: f32) -> Self {
        let attack_samples = values.attack_ms * sample_rate / 1000.0;
        let (stage, level, attack_step) = if attack_samples < 1.0 {
            (Stage::Decay, 1.0, 1.0)
        } else {
            (Stage::Attack, 0.0, 1.0 / attack_samples)
        };
        Self {
            stage,
            level,
            attack_step,
            decay_coef: sixty_db_coef(values.decay_ms, sample_rate),
            sustain: values.sustain,
            release_coef: sixty_db_coef(values.release_ms, sample_rate),
        }
    }

    pub fn release(&mut self) {
        if self.stage != Stage::Done {
            self.stage = Stage::Release;
        }
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f32 {
        match self.stage {
            Stage::Attack => {
                self.level += self.attack_step;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level = self.sustain + (self.level - self.sustain) * self.decay_coef;
                if (self.level - self.sustain).abs() < SILENT {
                    self.level = self.sustain;
                    self.stage = if self.sustain < SILENT { Stage::Done } else { Stage::Sustain };
                }
            }
            Stage::Sustain => {}
            Stage::Release => {
                self.level *= self.release_coef;
                if self.level < SILENT {
                    self.level = 0.0;
                    self.stage = Stage::Done;
                }
            }
            Stage::Done => self.level = 0.0,
        }
        self.level
    }
}

/// A state-variable filter in the topology-preserving form: stable at any cutoff and smooth to
/// sweep.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    state: [[f32; 2]; 2],
}

impl Filter {
    pub fn set(&mut self, cutoff: f32, resonance: f32, sample_rate: f32) {
        let cutoff = cutoff.clamp(10.0, sample_rate * 0.49);
        self.g = (PI * cutoff / sample_rate).tan();
        // Q from 0.5 to about 25.
        self.k = 2.0 - 1.92 * resonance.clamp(0.0, 1.0);
        self.a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        self.a2 = self.g * self.a1;
        self.a3 = self.g * self.a2;
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 2]; 2];
    }

    /// The low-pass and high-pass outputs for channel `ch`.
    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> (f32, f32) {
        let [ic1, ic2] = &mut self.state[ch];
        let v3 = x - *ic2;
        let v1 = self.a1 * *ic1 + self.a2 * v3;
        let v2 = *ic2 + self.a2 * *ic1 + self.a3 * v3;
        *ic1 = 2.0 * v1 - *ic1;
        *ic2 = 2.0 * v2 - *ic2;
        let low = v2;
        let high = x - self.k * v1 - v2;
        (low, high)
    }
}

/// 4-point Hermite interpolation of `data` at `pos`, clamped to its ends.
#[inline]
pub fn hermite(data: &[f32], pos: f64) -> f32 {
    let last = data.len() as isize - 1;
    let i = pos.floor() as isize;
    let t = (pos - i as f64) as f32;
    let at = |n: isize| data[n.clamp(0, last) as usize];
    let (xm1, x0, x1, x2) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + x0
}

/// What started a voice, so the matching note-off finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Note(u8),
    /// A click on the pad in the editor.
    Audition,
}

#[derive(Default)]
pub struct Voice {
    pub active: bool,
    /// The pad that was played, which lights up.
    pub pad: usize,
    /// The pad whose sound plays: the same pad, or the source pad with 16 levels.
    pub source: usize,
    pub trigger: Option<Trigger>,
    pub sample: Option<Arc<Sample>>,
    /// Higher is newer.
    pub age: u64,
    pub mode: PlayMode,
    pub choke: u8,
    pub output: u8,
    velocity: f32,
    extra_semitones: f32,
    pos: f64,
    /// The first frame played and the frame after the last one.
    from: f64,
    to: f64,
    reverse: bool,
    /// Frames before the end over which a cut end fades out. 0 when the end is the sample's own.
    end_fade: f64,
    pub env: Option<Envelope>,
    filter: Filter,
    /// 1 while playing. Falls to 0 once the voice is choked or stolen.
    fade: f32,
    fade_step: f32,
    sample_rate: f32,
}

/// The values a voice reads each block.
#[derive(Clone, Copy)]
struct Block {
    step: f64,
    left: f32,
    right: f32,
    filter: FilterMode,
}

impl Voice {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        pad: usize,
        source: usize,
        trigger: Trigger,
        sample: Arc<Sample>,
        values: &PadValues,
        velocity: f32,
        extra_semitones: f32,
        age: u64,
        sample_rate: f32,
    ) -> bool {
        let frames = sample.frames() as f64;
        let from = (values.start as f64 * frames).round().clamp(0.0, frames);
        let to = (values.end as f64 * frames).round().clamp(from, frames);
        if to - from < 1.0 {
            return false;
        }
        let cut = if values.reverse { from > 0.0 } else { to < frames };
        let end_fade = if cut {
            (END_FADE_MS as f64 * sample.sample_rate as f64 / 1000.0).min((to - from) / 4.0)
        } else {
            0.0
        };
        // Dropping the voice's old sample never frees it here: the engine's table or the kit's
        // retired list still holds it (ADR 0005).
        *self = Voice {
            active: true,
            pad,
            source,
            trigger: Some(trigger),
            sample: Some(sample),
            age,
            mode: values.mode,
            choke: values.choke,
            output: values.output,
            velocity,
            extra_semitones,
            pos: if values.reverse { to - 1.0 } else { from },
            from,
            to,
            reverse: values.reverse,
            end_fade,
            env: Some(Envelope::new(values, sample_rate)),
            filter: Filter::default(),
            fade: 1.0,
            fade_step: 0.0,
            sample_rate,
        };
        true
    }

    /// Whether it is sounding and not on its way out.
    pub fn sounding(&self) -> bool {
        self.active && self.fade_step == 0.0
    }

    /// Fades the voice out quickly: a choke or a steal.
    pub fn kill(&mut self) {
        if self.active && self.fade_step == 0.0 {
            self.fade_step = 1.0 / (DECLICK_MS * self.sample_rate / 1000.0).max(1.0);
        }
    }

    /// How much of the fade-out is left, from 0 to 1.
    pub fn fade(&self) -> f32 {
        self.fade
    }

    pub fn release(&mut self) {
        if let Some(env) = &mut self.env {
            env.release();
        }
    }

    /// The play position as a fraction of the sample's length.
    pub fn position(&self) -> f32 {
        match &self.sample {
            Some(s) => (self.pos / s.frames() as f64) as f32,
            None => 0.0,
        }
    }

    /// Stops the voice at once. Its sample is still held by the engine's table or the kit's
    /// retired list, so letting go of it doesn't free memory on the audio thread.
    pub fn stop(&mut self) {
        self.active = false;
        self.trigger = None;
        self.sample = None;
        self.env = None;
    }

    /// Adds the voice's next `left.len()` samples to `left` and `right`.
    pub fn render(&mut self, values: &PadValues, left: &mut [f32], right: &mut [f32]) {
        let Some(sample) = self.sample.clone() else {
            self.stop();
            return;
        };
        let Some(mut env) = self.env else {
            self.stop();
            return;
        };
        let direction = if self.reverse { -1.0 } else { 1.0 };
        let gain = values.gain(self.velocity);
        // Equal-power pan; for a stereo sample it's a balance that keeps the centre at unity.
        let angle = (values.pan + 1.0) * PI / 4.0;
        let (pan_l, pan_r) = if sample.stereo {
            ((1.0 - values.pan).min(1.0), (1.0 + values.pan).min(1.0))
        } else {
            (angle.cos() * std::f32::consts::SQRT_2, angle.sin() * std::f32::consts::SQRT_2)
        };
        let block = Block {
            step: values.pitch_ratio(self.extra_semitones) * sample.sample_rate as f64 / self.sample_rate as f64
                * direction,
            left: gain * pan_l,
            right: gain * pan_r,
            filter: values.filter,
        };
        if block.filter != FilterMode::Off {
            self.filter.set(values.cutoff, values.resonance, self.sample_rate);
        }

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let remaining = if self.reverse { self.pos - self.from + 1.0 } else { self.to - self.pos };
            if remaining <= 0.0 {
                self.stop();
                break;
            }
            let mut x_l = hermite(&sample.left, self.pos);
            let mut x_r = if sample.stereo { hermite(&sample.right, self.pos) } else { x_l };
            match block.filter {
                FilterMode::Off => {}
                FilterMode::LowPass => {
                    x_l = self.filter.process(0, x_l).0;
                    x_r = if sample.stereo { self.filter.process(1, x_r).0 } else { x_l };
                }
                FilterMode::HighPass => {
                    x_l = self.filter.process(0, x_l).1;
                    x_r = if sample.stereo { self.filter.process(1, x_r).1 } else { x_l };
                }
            }
            let mut amp = env.next() * self.fade;
            if remaining < self.end_fade {
                amp *= (remaining / self.end_fade) as f32;
            }
            *l += x_l * amp * block.left;
            *r += x_r * amp * block.right;

            self.pos += block.step;
            if self.fade_step > 0.0 {
                self.fade -= self.fade_step;
                if self.fade <= 0.0 {
                    self.fade = 0.0;
                    self.stop();
                    break;
                }
            }
            if env.stage == Stage::Done {
                self.stop();
                break;
            }
        }
        self.env = Some(env);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> PadValues {
        PadValues::default()
    }

    #[test]
    fn envelope_attacks_decays_sustains_and_releases() {
        let v = PadValues { attack_ms: 1.0, decay_ms: 10.0, sustain: 0.5, release_ms: 10.0, ..values() };
        let mut env = Envelope::new(&v, 1000.0 * 100.0);
        // 1 ms at 100 kHz is 100 samples of linear attack.
        for _ in 0..50 {
            env.next();
        }
        assert!((env.level - 0.5).abs() < 0.02);
        for _ in 0..51 {
            env.next();
        }
        assert_eq!(env.stage, Stage::Decay);
        for _ in 0..2000 {
            env.next();
        }
        assert_eq!(env.stage, Stage::Sustain);
        assert_eq!(env.level, 0.5);
        env.release();
        // 10 ms to fall 60 dB: after 1000 samples it's at -60 dB of 0.5.
        for _ in 0..1000 {
            env.next();
        }
        assert!(env.level < 0.5 * 0.0011);
        for _ in 0..600 {
            env.next();
        }
        assert_eq!(env.stage, Stage::Done);
    }

    #[test]
    fn zero_sustain_ends_after_the_decay() {
        let v = PadValues { attack_ms: 0.0, decay_ms: 5.0, sustain: 0.0, ..values() };
        let mut env = Envelope::new(&v, 48_000.0);
        assert!(env.next() > 0.9);
        for _ in 0..48_000 {
            env.next();
        }
        assert_eq!(env.stage, Stage::Done);
    }

    #[test]
    fn hermite_is_exact_on_whole_frames() {
        let data = [0.0, 1.0, -0.5, 0.25, 0.75];
        for (i, x) in data.iter().enumerate() {
            assert_eq!(hermite(&data, i as f64), *x);
        }
        let mid = hermite(&data, 1.5);
        assert!(mid < 1.0 && mid > -0.5);
    }

    #[test]
    fn low_pass_passes_dc_and_high_pass_blocks_it() {
        let mut f = Filter::default();
        f.set(1000.0, 0.2, 48_000.0);
        let (mut low, mut high) = (0.0, 0.0);
        for _ in 0..10_000 {
            (low, high) = f.process(0, 1.0);
        }
        assert!((low - 1.0).abs() < 1e-3);
        assert!(high.abs() < 1e-3);
    }
}
