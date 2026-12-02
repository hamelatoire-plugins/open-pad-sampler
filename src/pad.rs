//! A pad's settings. They live in atomics so the editor can change them while the audio thread
//! reads them, and they are saved with the kit rather than exposed as host parameters (ADR 0003).

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};

/// Pads per bank.
pub const BANK_PADS: usize = 16;
/// Banks A to D.
pub const BANKS: usize = 4;
pub const PADS: usize = BANK_PADS * BANKS;
/// The note pad A01 plays by default: C1 with middle C as C3, the usual drum-map start. The
/// other pads follow chromatically up to D#6.
pub const FIRST_NOTE: u8 = 36;
/// Aux stereo outputs besides the main one.
pub const AUX_OUTPUTS: usize = 8;
/// Choke groups 1 to 16. 0 is none.
pub const CHOKE_GROUPS: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlayMode {
    /// Plays to the end of the sample whatever the note's length.
    #[default]
    OneShot,
    /// Plays while the note is held, then releases.
    Gate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterMode {
    #[default]
    Off,
    LowPass,
    HighPass,
}

impl FilterMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::LowPass, Self::HighPass];
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::LowPass => "Low-pass",
            Self::HighPass => "High-pass",
        }
    }
}

/// Values that fit in an atomic `u32`.
pub trait Bits: Copy {
    fn to_bits(self) -> u32;
    fn from_bits(bits: u32) -> Self;
}

impl Bits for f32 {
    fn to_bits(self) -> u32 {
        f32::to_bits(self)
    }
    fn from_bits(bits: u32) -> Self {
        f32::from_bits(bits)
    }
}

impl Bits for bool {
    fn to_bits(self) -> u32 {
        self as u32
    }
    fn from_bits(bits: u32) -> Self {
        bits != 0
    }
}

impl Bits for u8 {
    fn to_bits(self) -> u32 {
        self as u32
    }
    fn from_bits(bits: u32) -> Self {
        bits as u8
    }
}

impl Bits for PlayMode {
    fn to_bits(self) -> u32 {
        self as u32
    }
    fn from_bits(bits: u32) -> Self {
        if bits == 1 {
            Self::Gate
        } else {
            Self::OneShot
        }
    }
}

impl Bits for FilterMode {
    fn to_bits(self) -> u32 {
        self as u32
    }
    fn from_bits(bits: u32) -> Self {
        match bits {
            1 => Self::LowPass,
            2 => Self::HighPass,
            _ => Self::Off,
        }
    }
}

macro_rules! pad_fields {
    ($($(#[$doc:meta])* $name:ident: $ty:ty = $default:expr,)*) => {
        /// One pad's settings as plain values: what the editor edits, the audio thread reads and
        /// the kit saves.
        #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct PadValues {
            $($(#[$doc])* pub $name: $ty,)*
        }

        impl Default for PadValues {
            fn default() -> Self {
                Self { $($name: $default,)* }
            }
        }

        /// One pad's settings, shared between the editor and the audio thread.
        pub struct PadSettings {
            $($name: AtomicU32,)*
        }

        impl PadSettings {
            pub fn new(values: PadValues) -> Self {
                Self { $($name: AtomicU32::new(Bits::to_bits(values.$name)),)* }
            }

            /// The current values. Real-time safe. A read that races an edit can mix old and
            /// new fields for one block, which is harmless.
            pub fn get(&self) -> PadValues {
                PadValues { $($name: Bits::from_bits(self.$name.load(Ordering::Relaxed)),)* }
            }

            /// Just the MIDI note, for matching incoming notes cheaply.
            pub fn note(&self) -> u8 {
                self.note.load(Ordering::Relaxed) as u8
            }

            pub fn set(&self, values: &PadValues) {
                let values = values.sanitized();
                $(self.$name.store(Bits::to_bits(values.$name), Ordering::Relaxed);)*
            }
        }
    };
}

pad_fields! {
    /// The MIDI note that plays the pad, on any channel.
    note: u8 = FIRST_NOTE,
    /// Transposition in semitones, from -36 to 36.
    tune: f32 = 0.0,
    /// Fine tuning in cents, from -100 to 100.
    cents: f32 = 0.0,
    /// The pad's level in dB, from -60 to 12.
    level_db: f32 = 0.0,
    /// From -1 (left) to 1 (right). A stereo sample is balanced rather than panned.
    pan: f32 = 0.0,
    filter: FilterMode = FilterMode::Off,
    /// The filter's cutoff in Hz.
    cutoff: f32 = 2_000.0,
    /// From 0 (gentle, Q 0.5) to 1 (close to self-oscillation).
    resonance: f32 = 0.2,
    /// The amp envelope's times in milliseconds, and its sustain level from 0 to 1.
    attack_ms: f32 = 0.0,
    decay_ms: f32 = 200.0,
    sustain: f32 = 1.0,
    release_ms: f32 = 60.0,
    /// Where playback starts and ends, as fractions of the sample's length.
    start: f32 = 0.0,
    end: f32 = 1.0,
    reverse: bool = false,
    mode: PlayMode = PlayMode::OneShot,
    /// A new note in a choke group cuts every other voice in it. 0 is none.
    choke: u8 = 0,
    /// 0 is the main output, 1 to 8 the aux outputs.
    output: u8 = 0,
    /// How much the velocity changes the level, from 0 (not at all) to 1 (fully).
    velocity: f32 = 1.0,
}

impl PadValues {
    /// The default settings of pad `index`, with its note on the chromatic map.
    pub fn for_pad(index: usize) -> Self {
        Self {
            note: (FIRST_NOTE as usize + index).min(127) as u8,
            ..Self::default()
        }
    }

    /// The values clamped to their ranges, with NaNs replaced by the defaults.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let c = |v: f32, min: f32, max: f32, default: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                default
            }
        };
        let start = c(self.start, 0.0, 1.0, 0.0);
        let end = c(self.end, 0.0, 1.0, 1.0);
        Self {
            note: self.note.min(127),
            tune: c(self.tune, -36.0, 36.0, 0.0).round(),
            cents: c(self.cents, -100.0, 100.0, 0.0),
            level_db: c(self.level_db, -60.0, 12.0, 0.0),
            pan: c(self.pan, -1.0, 1.0, 0.0),
            filter: self.filter,
            cutoff: c(self.cutoff, 20.0, 20_000.0, d.cutoff),
            resonance: c(self.resonance, 0.0, 1.0, d.resonance),
            attack_ms: c(self.attack_ms, 0.0, 10_000.0, d.attack_ms),
            decay_ms: c(self.decay_ms, 1.0, 10_000.0, d.decay_ms),
            sustain: c(self.sustain, 0.0, 1.0, d.sustain),
            release_ms: c(self.release_ms, 1.0, 10_000.0, d.release_ms),
            start: start.min(end),
            end: end.max(start),
            reverse: self.reverse,
            mode: self.mode,
            choke: self.choke.min(CHOKE_GROUPS),
            output: self.output.min(AUX_OUTPUTS as u8),
            velocity: c(self.velocity, 0.0, 1.0, 1.0),
        }
    }

    /// These values with everything about the sound taken from `sound`. The MIDI note, the trim
    /// points and the output stay: they belong to the pad's place in the kit, not to its sound,
    /// so a preset never moves them (ADR 0015).
    pub fn with_sound_of(&self, sound: &PadValues) -> PadValues {
        PadValues {
            note: self.note,
            start: self.start,
            end: self.end,
            output: self.output,
            ..sound.sanitized()
        }
    }

    /// The playback rate before the sample-rate conversion, with `extra` semitones on top.
    pub fn pitch_ratio(&self, extra: f32) -> f64 {
        2f64.powf((self.tune + extra + self.cents / 100.0) as f64 / 12.0)
    }

    /// The gain for a note of `velocity` (0 to 1), before the envelope and the pan.
    pub fn gain(&self, velocity: f32) -> f32 {
        let velocity = velocity.clamp(0.0, 1.0);
        // A squared curve sounds even across the range: half velocity is about -12 dB at full
        // sensitivity.
        let scaled = 1.0 - self.velocity * (1.0 - velocity * velocity);
        db_to_gain(self.level_db) * scaled
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    if db <= -60.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// A pad's name: its bank letter and number, such as A01.
pub fn pad_name(index: usize) -> String {
    let bank = (b'A' + (index / BANK_PADS) as u8) as char;
    format!("{bank}{:02}", index % BANK_PADS + 1)
}

/// A MIDI note's name with middle C (60) as C3, as most drum maps print it.
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[note as usize % 12], note as i32 / 12 - 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_map_is_chromatic_from_c1() {
        assert_eq!(PadValues::for_pad(0).note, 36);
        assert_eq!(note_name(36), "C1");
        assert_eq!(PadValues::for_pad(15).note, 51);
        assert_eq!(PadValues::for_pad(63).note, 99);
        assert_eq!(pad_name(0), "A01");
        assert_eq!(pad_name(17), "B02");
    }

    #[test]
    fn settings_round_trip_through_the_atomics() {
        let values = PadValues {
            note: 40,
            tune: -5.0,
            cents: 12.5,
            filter: FilterMode::HighPass,
            reverse: true,
            mode: PlayMode::Gate,
            choke: 3,
            output: 8,
            start: 0.25,
            end: 0.5,
            ..PadValues::default()
        };
        let settings = PadSettings::new(PadValues::default());
        settings.set(&values);
        assert_eq!(settings.get(), values);
    }

    #[test]
    fn sanitizing_clamps_and_keeps_start_before_end() {
        let v = PadValues {
            tune: 99.0,
            level_db: f32::NAN,
            start: 0.8,
            end: 0.2,
            choke: 200,
            output: 50,
            ..PadValues::default()
        }
        .sanitized();
        assert_eq!(v.tune, 36.0);
        assert_eq!(v.level_db, 0.0);
        assert!(v.start <= v.end);
        assert_eq!(v.choke, CHOKE_GROUPS);
        assert_eq!(v.output, AUX_OUTPUTS as u8);
    }

    #[test]
    fn velocity_sensitivity_scales_the_gain() {
        let full = PadValues::default();
        assert_eq!(full.gain(1.0), 1.0);
        assert!((full.gain(0.5) - 0.25).abs() < 1e-6);
        let none = PadValues { velocity: 0.0, ..full };
        assert_eq!(none.gain(0.1), 1.0);
    }
}
