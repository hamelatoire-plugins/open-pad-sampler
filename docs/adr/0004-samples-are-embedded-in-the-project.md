---
status: accepted (built)
---

# The original sample files are embedded in the project

A project that only remembered file paths would lose its sounds when it moved to another machine, or when someone tidied the sample folder. So the plugin's state carries each pad's sample: the **original file's bytes** (WAV, AIFF or FLAC as loaded), base64-encoded in the JSON the host saves. On opening, they're decoded again with symphonia. The path is saved too, but only for display and as a fallback for a kit folder that has lost its files.

A sample used on several pads (a sliced loop) is saved once, and the pads refer to it by index.

## Considered Options

- **Paths only:** tiny projects, but they break when moved. Most samplers offer this only as a choice.
- **Decoded PCM:** simple to read back, but 4 to 10 times the size of a FLAC or a 16-bit WAV.
- **Re-encoding to FLAC:** smaller, but it needs an encoder dependency and the original file is already as small as the user chose.
- **A sidecar folder next to the project:** the host doesn't tell a plugin where the project is, so the plugin can't find it.

## Consequences

- Projects grow by the size of their samples (base64 adds a third). Loading is capped at 10 minutes of audio per file (`sample::MAX_SECONDS`).
- Decoding happens when the host restores the state, on its own thread, never the audio thread. A file that no longer decodes leaves its pad empty and the editor says so.
- Saving the state re-encodes every sample, which takes a moment for big kits.
- Kit folders (ADR 0007) keep the original files beside a `kit.json` instead.
