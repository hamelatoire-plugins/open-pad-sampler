---
status: accepted (built)
---

# Presets are for a pad's sound; factory ones are built in and user ones are JSON files

A preset sets the selected pad's **sound**: tune, fine tune, level, pan, velocity sensitivity, filter, amp envelope, reverse, one-shot or gate, and choke group. It never changes the pad's **MIDI note, start and end trim or output**, which belong to the pad's place in the kit and the sample on it (`PadValues::with_sound_of`). The menu sits above the waveform and shows the preset's name for as long as the pad still matches it, and "Custom" after any change.

- **Factory presets** (`src/presets.rs`) are ten starting sounds, each a list of changes to the default settings, so applying one always lands on the same sound: Init, Punchy Hit, Tight Hat, Open Hat (the two hats share choke group 1), Snare Snap, Pluck, Soft Pad, Bass Note, Reverse Swell and Lo-fi Chop. The names describe the sound; none is a product's name. There are no factory *kits*, because the plugin ships no samples.
- **User presets** (`src/user_presets.rs`) save the selected pad's sound under a name, load it on any pad, and delete it. Save asks for a name and asks before replacing a preset. The folder and naming follow the other Hamelatoire plugins: one `<name>.json` per preset in `Documents\Hamelatoire\Open Pad Sampler\Presets` (Linux: the XDG documents folder; macOS: `~/Library/Audio/Presets/Hamelatoire/Open Pad Sampler/Presets`), the same for every host and format, with a Folder button that opens it. File names are made safe on every system, and the file is written to a temporary file and renamed so a failed write never leaves half a preset.

```json
{ "format": 1, "plugin": "com.hamelatoire.pad-sampler", "name": "Dusty Chop",
  "values": { "tune": -5.0, "filter": "LowPass", "cutoff": 4500.0 } }
```

`values` is a `PadValues`, so a setting the file lacks takes its default and an unknown one is ignored. A file that isn't valid JSON, has a value of the wrong type, is for another plugin or has a newer `format` is skipped, and the menu counts the skipped files.

## Considered Options

- **The family's parameter-based preset module** (open-lofi's `user_presets.rs`): it reads and sets host parameters through the GUI context. Pad settings aren't host parameters ([ADR 0003](0003-pad-settings-are-saved-with-the-kit.md)), so this keeps its file layout, folder and dialogs but works on `PadValues`.
- **Presets for the whole kit:** that's what a kit folder is ([ADR 0007](0007-kit-folders.md)). Sounds are what people want to reuse across samples.
- **Applying through the host:** pad settings aren't host parameters, so a preset change isn't undoable from the host.

## Consequences

- The `format` and the `PadValues` field names are saved in users' files: renaming one breaks presets, so add new settings with a default.
- Changing `Plugin::NAME` moves the presets folder.
- All file access is on the GUI thread; the audio thread never touches presets.
