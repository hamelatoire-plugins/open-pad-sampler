# Open Pad Sampler

A 16-pad sampler instrument (VST3 and CLAP, plus an Audio Unit on macOS) in Rust, built with nice-plug and egui: four banks of pads, samples embedded in the project, per-pad tune, filter, ADSR, trim, reverse, choke groups, 16 levels, slicing, kits and multi-out. `README.md` covers the features, how to build it and the release process. `docs/adr/` records why things are the way they are: read the ADR before changing what it covers. An ADR marked `proposed` isn't built on `main`. Don't use another sampler's brand, names or look in code, docs or UI: describe it generically.

## Commands

```sh
cargo test --lib                                  # voice, choke, envelope, trim, kit and state tests
cargo xtask bundle pad_sampler --release          # target/bundled/OpenPadSampler.vst3 and .clap
cargo run --release --bin pad-sampler-standalone
```

Check changes to the editor in a host or the standalone, since the tests only cover the engine and the state. Listen to changes to the voices, the filter or the declicking with real drum hits and loops: the tests check values and continuity, not how it sounds.

## Where things are

- `src/pad.rs`: a pad's settings as atomics (`pad_fields!`), their ranges and the velocity law (ADR 0003).
- `src/sample.rs`: decoding WAV, AIFF and FLAC with symphonia, keeping the original bytes (ADR 0004).
- `src/kit.rs`: the 64 pads, the sample table the audio thread copies (ADR 0005), 16 levels, the saved state and kit folders (ADR 0007).
- `src/voice.rs`: one voice: ADSR, filter, Hermite playback, trim, reverse and the fade-out. `src/engine.rs`: voice allocation, choke, stealing, buses (ADR 0006, ADR 0009).
- `src/chop.rs`: slicing (ADR 0008). `src/lib.rs`: parameters, MIDI and the audio layouts. `src/editor.rs`: the window; samples load from file dialogs (ADR 0014).
- `src/presets.rs`: the factory pad presets. `src/user_presets.rs`: user presets as JSON files and the menu (ADR 0015). A preset never changes a pad's note, trim or output.
- `installer/`: the Windows installer (`windows/`, ADR 0012), the macOS package (`macos/`, ADR 0016) and the Linux packages (`linux/build.sh`: .deb, .rpm and Arch, system-wide, ADR 0017).

## Rules the code depends on

- **Real-time safe `process`:** allocate nothing and never wait for a lock on the audio thread. Samples are decoded elsewhere and handed over through `Kit::sync`; a sample taken off a pad stays on the kit's retired list until nobody else holds it, so the audio thread never frees one (ADR 0005). `assert_process_allocs` fails debug builds that allocate in `process`, and `rendering_never_allocates` makes the same check in the tests; keep it passing.
- **Choke and steal fade out:** a voice never stops dead while it's sounding (`a_choke_group_cuts_the_others_smoothly`, `steals_the_oldest_voice_with_a_fade`).
- **Saved identities are permanent:** hosts and projects save the parameter `#[id]`s, the `kit` persist key and the field names of `PadValues`, `SavedKit` and `SavedSample`, the user presets' `format` and file layout (ADR 0015), the enum variant names serde writes (`PlayMode`, `FilterMode`, `LevelsMode`), `CLAP_ID`, `VST3_CLASS_ID`, the AU's type, manufacturer and subtype codes in `au/CMakeLists.txt` (ADR 0013), the installer's `AppId` (ADR 0012), the macOS package identifiers (ADR 0016) and the Linux package names (ADR 0017). Renaming one breaks saved projects, kits or installs, so add new ones beside the old ones, with a serde default.
- **GPL-3.0-or-later:** the project's licence (ADR 0002). A new dependency needs a GPL-compatible licence (symphonia is MPL-2.0, which is).

## Pull requests

- `main` only accepts pull requests, and a ruleset requires the checks `Build windows`, `Build linux` and `Build macos-universal` by name. Renaming the build job in `.github/workflows/build.yml` means updating the ruleset. Auto-merge is on, so a pull request can be set to merge once those checks pass.
- A merged pull request publishes a release only when it has a `release:patch`, `release:minor` or `release:major` label (ADR 0011). Leave the label to the user unless they name one.
- Commit with the GitHub noreply address. The repository is public, so personal email addresses, local paths and credentials stay out of commits.
- Stage files by exact path.
- Show visible changes with screenshots in the pull request description. For changes with nothing visible, say so instead.
- After a release, `/update-website` brings `site/` up to date with it.
