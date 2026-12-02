//! The factory presets: starting sounds for a pad (ADR 0015).
//!
//! A preset is a change to the default pad settings, so applying one always lands on the same
//! sound whatever the pad had before. It never changes the pad's MIDI note, trim points or
//! output (`PadValues::with_sound_of`). The names are generic descriptions of the sound.

use crate::pad::{FilterMode, PadValues, PlayMode};

pub struct Preset {
    pub name: &'static str,
    pub description: &'static str,
    /// The settings this preset changes from the defaults.
    change: fn(&mut PadValues),
}

impl Preset {
    /// The preset's settings: the defaults with its changes.
    pub fn values(&self) -> PadValues {
        let mut values = PadValues::default();
        (self.change)(&mut values);
        values.sanitized()
    }
}

pub const PRESETS: [Preset; 10] = [
    Preset {
        name: "Init",
        description: "Every setting at its default: the whole sample, one shot, no filter",
        change: |_| {},
    },
    Preset {
        name: "Punchy Hit",
        description: "A drum hit that plays through, a little softer when played softly, with a short release",
        change: |v| {
            v.velocity = 0.8;
            v.release_ms = 40.0;
        },
    },
    Preset {
        name: "Tight Hat",
        description: "A short closed hi-hat that cuts the open hat in choke group 1",
        change: |v| {
            v.choke = 1;
            v.filter = FilterMode::HighPass;
            v.cutoff = 400.0;
            v.sustain = 0.0;
            v.decay_ms = 120.0;
            v.release_ms = 20.0;
        },
    },
    Preset {
        name: "Open Hat",
        description: "A ringing open hi-hat in choke group 1, so a closed hat cuts it off",
        change: |v| {
            v.choke = 1;
            v.filter = FilterMode::HighPass;
            v.cutoff = 300.0;
            v.sustain = 0.0;
            v.decay_ms = 700.0;
        },
    },
    Preset {
        name: "Snare Snap",
        description: "A snare with the low end rolled off and a quick decay",
        change: |v| {
            v.filter = FilterMode::HighPass;
            v.cutoff = 150.0;
            v.sustain = 0.0;
            v.decay_ms = 350.0;
        },
    },
    Preset {
        name: "Pluck",
        description: "A held note that decays to nothing in a quarter of a second, then releases",
        change: |v| {
            v.mode = PlayMode::Gate;
            v.sustain = 0.0;
            v.decay_ms = 250.0;
            v.release_ms = 80.0;
            v.velocity = 0.7;
        },
    },
    Preset {
        name: "Soft Pad",
        description: "A slow swell that sounds while the note is held and fades out slowly after it",
        change: |v| {
            v.mode = PlayMode::Gate;
            v.attack_ms = 250.0;
            v.decay_ms = 600.0;
            v.sustain = 0.8;
            v.release_ms = 900.0;
            v.velocity = 0.4;
        },
    },
    Preset {
        name: "Bass Note",
        description: "An octave down, low-passed, held while the note is down",
        change: |v| {
            v.mode = PlayMode::Gate;
            v.tune = -12.0;
            v.filter = FilterMode::LowPass;
            v.cutoff = 1_200.0;
            v.resonance = 0.25;
            v.attack_ms = 3.0;
            v.release_ms = 120.0;
        },
    },
    Preset {
        name: "Reverse Swell",
        description: "The sample backwards with a gentle fade in and a softened top",
        change: |v| {
            v.reverse = true;
            v.attack_ms = 80.0;
            v.filter = FilterMode::LowPass;
            v.cutoff = 6_000.0;
        },
    },
    Preset {
        name: "Lo-fi Chop",
        description: "Down five semitones and a little flat, with the top rolled off and a bit of grit from the resonance",
        change: |v| {
            v.tune = -5.0;
            v.cents = -12.0;
            v.filter = FilterMode::LowPass;
            v.cutoff = 4_500.0;
            v.resonance = 0.3;
            v.velocity = 0.6;
            v.level_db = -2.0;
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_is_valid_and_distinct() {
        for preset in &PRESETS {
            let values = preset.values();
            assert_eq!(values, values.sanitized(), "{} has a value out of range", preset.name);
            assert!(!preset.description.is_empty());
        }
        for (i, a) in PRESETS.iter().enumerate() {
            for b in &PRESETS[i + 1..] {
                assert_ne!(a.name, b.name);
                assert_ne!(a.values(), b.values(), "{} and {} are the same", a.name, b.name);
            }
        }
    }

    #[test]
    fn a_preset_keeps_the_pad_s_place_in_the_kit() {
        let pad = PadValues { note: 50, start: 0.25, end: 0.5, output: 3, tune: 7.0, choke: 9, ..PadValues::default() };
        for preset in &PRESETS {
            let applied = pad.with_sound_of(&preset.values());
            assert_eq!((applied.note, applied.start, applied.end, applied.output), (50, 0.25, 0.5, 3));
            // Everything else comes from the preset, whatever the pad had.
            assert_eq!(applied.tune, preset.values().tune);
            assert_eq!(applied.choke, preset.values().choke);
        }
    }

    #[test]
    fn the_hats_share_a_choke_group() {
        let closed = PRESETS.iter().find(|p| p.name == "Tight Hat").unwrap().values();
        let open = PRESETS.iter().find(|p| p.name == "Open Hat").unwrap().values();
        assert!(closed.choke > 0);
        assert_eq!(closed.choke, open.choke);
    }

    #[test]
    fn an_applied_preset_is_recognised() {
        let pad = PadValues { note: 44, ..PadValues::default() };
        let applied = pad.with_sound_of(&PRESETS[3].values());
        assert_eq!(applied.with_sound_of(&PRESETS[3].values()), applied);
        assert_ne!(applied.with_sound_of(&PRESETS[2].values()), applied);
    }
}
