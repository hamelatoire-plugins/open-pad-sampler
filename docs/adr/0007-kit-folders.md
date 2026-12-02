---
status: accepted (built)
---

# A kit is a folder with a JSON file and the samples

**Save kit** writes a chosen folder holding `kit.json` (every pad's settings, the 16 levels setup and which sample each pad uses) and a `samples/` folder with the original files. **Open kit** reads it back. It's the same data as the plugin's state (ADR 0003, ADR 0004) with the audio beside the JSON instead of inside it. Samples used on several pads are written once, and two different samples with the same name get different file names.

Opening a kit replaces everything, including the MIDI notes. Missing files leave their pads empty and the editor lists them.

## Considered Options

- **One file with the audio embedded:** easy to move, but opaque, and you can't swap one sample by hand.
- **A zip:** the same, plus a dependency.
- **Importing other samplers' formats:** the formats are proprietary or loosely specified. A readable JSON keeps the door open for importers later.

## Consequences

- A kit folder can be copied, versioned or edited by hand. Unknown fields are ignored and missing ones take defaults.
- The folder dialog both opens and saves; to save, pick an existing or new empty folder.
