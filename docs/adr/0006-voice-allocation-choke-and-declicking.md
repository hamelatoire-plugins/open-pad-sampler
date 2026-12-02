---
status: accepted (built)
---

# Voices: allocation, choke groups and declicking

The engine (`src/engine.rs`) has 64 voices plus 16 extra slots for voices that are fading out. Everything is allocated up front.

- **A note starts** by resolving what the pad plays (itself, or the source pad with 16 levels), then choking, then stealing, then taking a free slot.
- **Choke:** a pad with a choke group (1 to 16) fades out every sounding voice in the same group, including its own earlier hits, so a closed hi-hat cuts an open one and a repeated hat doesn't pile up.
- **Stealing:** with the **Voices** setting (1 to 64) reached, the oldest sounding voice fades out and the new note takes a free slot. Fading voices don't count toward the limit, which is what the extra slots are for. If every slot is busy, the fading voice nearest silence is reused.
- **Declicking:** a choked or stolen voice ramps its gain to zero over 4 ms (`DECLICK_MS`) instead of stopping. A trimmed end that cuts the sample mid-waveform fades over its last 1.5 ms. The start isn't faded: a slice's attack has to stay sharp.
- **Gate and one-shot:** a Gate pad releases its ADSR when the note ends. A One shot pad ignores the note-off and plays to the end of its trim. Sustain holds until the sample runs out.
- **Pitch:** playback reads with 4-point Hermite interpolation at a rate from the tune, fine tune and the sample-rate ratio. Pitch is read once per block, so a tune change moves live voices.
- **Notes and pads:** any channel; several pads on one MIDI note all play. Clicking a pad in the editor plays it the same way through counters the audio thread polls, with a velocity from where on the pad it was clicked.

## Considered Options

- **Cutting stolen voices at once:** simplest, but it clicks on any non-silent sample.
- **Releasing stolen voices through their own release time:** smoother on long releases, but a one-shot has no release and a long one would hold polyphony hostage.

## Consequences

- At most 64 sounding voices plus 16 fading. Raising either changes the memory and the per-block cost.
- The velocity law is the pad's gain scaled by `1 - sensitivity * (1 - velocity²)`, so half velocity is 12 dB down at full sensitivity.
