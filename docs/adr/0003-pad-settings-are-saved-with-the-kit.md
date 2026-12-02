---
status: accepted (built)
---

# Pad settings are saved with the kit, not exposed as host parameters

64 pads with about 19 settings each would be over 1,200 host parameters. Hosts list every parameter for automation and some choke on that many, and almost nobody automates a pad's trim or choke group. Only what a player would automate is a host parameter: **Volume**, **Voices** (the polyphony) and **Full level**. Everything per pad lives in `PadSettings` (`src/pad.rs`), a struct of atomics the editor writes and the audio thread reads, and is saved in the plugin's state through a `#[persist = "kit"]` field (`src/kit.rs`).

The editor edits a copy (`PadValues`) and writes it back when something changed, so one macro lists each setting once for the atomics, the copy and the saved format. Every saved field has a serde default, so a state from an older version keeps the defaults for what it lacks, and `PadValues::sanitized` clamps whatever it reads.

## Considered Options

- **Parameters for every pad setting:** automatable, but over 1,200 of them, and a project's parameter list would change every time a setting was added.
- **A few "selected pad" parameters:** automatable without the count, but they edit whichever pad is selected, which makes automation depend on the editor.
- **A mutex around the pad settings:** simple, but the audio thread would wait on the editor.

## Consequences

- Pad settings don't appear in the host's automation list and can't be modulated. Velocity, MIDI notes and the kit carry the performance.
- Reading a pad's settings while the editor writes them can mix old and new fields for one block, which is harmless.
- A new setting goes in the `pad_fields!` list with a default, and in `PadValues::sanitized`.
