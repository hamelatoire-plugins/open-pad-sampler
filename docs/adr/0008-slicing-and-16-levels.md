---
status: accepted (built)
---

# Slicing and 16 levels

**Chop to pads** spreads the selected pad's sample over up to 64 pads from the selected one, each with its start and end set, all sharing one decoded sample and copying the selected pad's other settings. The cuts come from an **even grid** or from **transients** (`src/chop.rs`): the level in 256-frame hops is compared with the average of the four before it, a rise above 3 to 12 dB (the sensitivity setting) is an onset, the strongest onsets at least 50 ms apart are kept, and each cut lands on the quietest frame just before its onset so the attack stays whole.

**16 levels** makes the 16 pads of one bank play one source pad's sound, by **velocity** (pad 1 softest, pad 16 loudest, whatever you hit them with) or by **tune** (pad 1 seven semitones down to pad 16 eight up, pad 8 as tuned). It's a setting of the kit, saved with it, and it works at the point where a note is turned into a voice (`LevelsValues::layer`), so MIDI and clicks behave the same. Full level overrides the layer velocity.

## Considered Options

- **A transient detector on a spectral flux:** better on dense material, but needs an FFT for a tool that's used on drum loops. The level rise works for them.
- **Copying the sample per pad for slices:** wasteful and it would bloat the project; they share one `Arc` and one saved copy.

## Consequences

- Chopping overwrites the target pads' sample and settings, but keeps their MIDI notes.
- Transient detection is a starting point: fix a cut by dragging the pad's start and end markers.
