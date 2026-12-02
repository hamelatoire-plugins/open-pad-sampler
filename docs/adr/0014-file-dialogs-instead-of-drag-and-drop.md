---
status: accepted (built)
---

# Samples load from a file dialog, not by dropping files on the window

The editor is egui running in a window made by baseview. baseview reports dropped files to its window handler on Windows and macOS, but egui-baseview 0.9 ignores those events, so egui never sees a dropped file and a drop onto the plugin window does nothing. Making it work would mean forking egui-baseview and nice-plug-egui, for a feature two of the three platforms would have.

So a pad loads a sample from a file dialog (the Load button, double-clicking an empty pad or the pad's right-click menu), with buttons that step to the previous and next file in the sample's folder to audition a folder of sounds. **Dragging a pad onto another pad copies its sample and settings**, which is drag and drop inside the window.

## Considered Options

- **Forking egui-baseview:** it would also work with the host's own drag and drop, but it's a maintenance burden for one feature.
- **Polling a watched folder:** works on every platform but is odd to use.

## Consequences

- The dialogs are rfd's: on Windows and Linux they run on their own thread so the host stays responsive, and on macOS on the main thread, where the editor runs.
- When egui-baseview forwards drops, loading a dropped file is one call to `put_sample`.
