# Open Pad Sampler

A 16-pad sampler instrument in VST3 and CLAP formats (plus Audio Unit on macOS), written in Rust
with [nice-plug](https://codeberg.org/RustAudio/nice-plug) and egui: four banks of pads, a sample
on each, and per-pad tuning, filter, envelope, trim, choke groups, 16 levels, slicing and
multi-out.

<img src="docs/screenshots/plugin.png" alt="Open Pad Sampler: a four-by-four grid of pads with the kick, snare, hi-hats, clap and tom loaded, and the selected pad's waveform with its start and end markers above its tune, level, pan, filter, envelope, choke and output controls" width="760">

- **16 pads in a 4×4 grid, banks A to D** for 64 pads. Pad 1 is at the bottom left and pad 16 at
  the top right. Each pad plays a MIDI note (any channel), by default chromatic from C1 (note 36
  with middle C as C3) up to D#6. Click a pad to play it, harder near the top. Gate pads play
  while the mouse is down.
- **Samples** in WAV, AIFF or FLAC, loaded from a file dialog (the Load button, a double-click on
  an empty pad or the right-click menu). The ◀ and ▶ buttons step through the sample's folder.
  Drag a pad onto another to copy its sample and settings. The plugin window can't take files
  dropped from the desktop ([ADR 0014](docs/adr/0014-file-dialogs-instead-of-drag-and-drop.md)).
- **Embedded in the project:** the original files are saved inside the host's project, so it
  opens with its sounds on another machine ([ADR 0004](docs/adr/0004-samples-are-embedded-in-the-project.md)).
- **Per pad:** tune (±36 semitones) and fine tune (±100 cents), level, pan, a low-pass or
  high-pass filter with cutoff and resonance, an ADSR amp envelope, start and end **trim** on a
  waveform (drag the markers), **reverse**, **one shot or gate** playback, a **choke group**
  (1 to 16), an **output**, the MIDI note and how much **velocity** matters.
- **Presets** for a pad's sound: ten factory ones (Tight Hat, Open Hat, Soft Pad, Bass Note,
  Lo-fi Chop and more) and your own, saved as JSON files in
  `Documents\Hamelatoire\Open Pad Sampler\Presets` with the Save, Delete and Folder buttons
  ([ADR 0015](docs/adr/0015-factory-and-user-presets.md)). A preset never moves a pad's note,
  trim or output.
- **Full level** plays every note at full velocity.
- **16 levels:** spread one pad over the 16 pads of a bank, by velocity or by tune
  ([ADR 0008](docs/adr/0008-slicing-and-16-levels.md)).
- **Chop to pads:** slice a loop across the pads on an even grid or at its transients.
- **Polyphony** from 1 to 64 voices. The oldest voice is stolen when they run out, and stolen
  and choked voices fade out over 4 ms so they don't click.
- **Multi-out:** the main stereo output plus eight stereo aux outputs, chosen per pad. Hosts that
  only give a stereo output hear everything on it
  ([ADR 0009](docs/adr/0009-multi-out-and-the-stereo-fallback.md)).
- **Kits:** save and open a kit as a folder holding `kit.json` and the samples
  ([ADR 0007](docs/adr/0007-kit-folders.md)). Pad settings are saved with the project and the
  kit rather than being host parameters; only Volume, Voices and Full level are
  ([ADR 0003](docs/adr/0003-pad-settings-are-saved-with-the-kit.md)).

## How it works

A note picks the pads that have its MIDI note and turns each into a voice: it chokes the group,
steals the oldest voice if the polyphony is used up, and starts reading the sample between its
trim points (backwards if reversed) with Hermite interpolation at the tuned speed, through the
filter and the amp envelope. The sample table the audio thread reads is a copy refreshed
without locks, so loading never blocks playback. [`src/engine.rs`](src/engine.rs) and
[`src/voice.rs`](src/voice.rs) hold the playing, [`src/kit.rs`](src/kit.rs) the state.
Nothing is allocated on the audio thread.

Decisions behind the design, and the alternatives that were turned down, are recorded in
[`docs/adr/`](docs/adr). Check there before changing how something works. An ADR marked
`proposed` isn't built on `main` yet.

## Building

```sh
cargo xtask bundle pad_sampler --release
```

This writes `target/bundled/OpenPadSampler.vst3` and `OpenPadSampler.clap`. On Windows, copy them
to `C:\Program Files\Common Files\VST3` and `C:\Program Files\Common Files\CLAP`, or use the
installer below.

Every push to `main` and every pull request is built for Windows, Linux and macOS (universal:
Apple Silicon and Intel) by `.github/workflows/build.yml`. The bundles are attached to each run
as artifacts. A pull request that only changes the website or documentation (`site/`, `docs/`,
`.claude/`, `.github/workflows/pages.yml` or any `.md` file) skips the build steps, so its
required checks pass at once.

The macOS build also has `OpenPadSampler.component`, an Audio Unit instrument for Logic,
GarageBand and other hosts that only load Audio Units. It's the CLAP wrapped with
[clap-wrapper](https://github.com/free-audio/clap-wrapper), with the CLAP inside it, so it works
on its own. To build it on a Mac, run `./au/build.sh` after
`cargo xtask bundle-universal pad_sampler --release`. CI checks it with Apple's `auval`.

The macOS builds aren't signed, so macOS blocks them at first. After copying them to
`~/Library/Audio/Plug-Ins/VST3`, `~/Library/Audio/Plug-Ins/CLAP` and
`~/Library/Audio/Plug-Ins/Components`, clear the quarantine flag with
`xattr -dr com.apple.quarantine` on each bundle.

There's also a standalone app (play it with the computer's MIDI input):

```sh
cargo run --release --bin pad-sampler-standalone
```

### Installing on Windows with the wizard

Download `open-pad-sampler-<version>-windows-setup.exe` from the
[latest release](https://github.com/hamelatoire-plugins/open-pad-sampler/releases/latest) and run
it. It asks for administrator rights, then has a checkbox for each format: VST3 goes to
`C:\Program Files\Common Files\VST3` and CLAP to `C:\Program Files\Common Files\CLAP`. Run it
again to update. The installer isn't signed, so SmartScreen may warn about it. Choose
"More info", then "Run anyway".

To build the installer yourself, install [Inno Setup](https://jrsoftware.org/isinfo.php) 6,
bundle the plugin, then run `installer/windows/build.ps1`:

```powershell
cargo xtask bundle pad_sampler --release
./installer/windows/build.ps1
```

It writes the installer to `target/installer/`.

### Installing on macOS with the installer

Download `open-pad-sampler-<version>-macos.pkg` from the
[latest release](https://github.com/hamelatoire-plugins/open-pad-sampler/releases/latest) and open it.
Choose **Customize** to untick formats. The plugin (universal: Apple Silicon and Intel) goes to
`/Library/Audio/Plug-Ins/VST3`, `.../CLAP` and `.../Components` (the Audio Unit),
so the installer asks for an administrator password. Open a newer one to update.

The package isn't signed or notarized yet, so macOS refuses to open it at first:

- **macOS 15 Sequoia and later:** click **Done**, open **System Settings → Privacy & Security**,
  scroll down to the message about the package and click **Open Anyway**, then confirm with your
  password.
- **macOS 14 and earlier:** Control-click (or right-click) the package in Finder, choose
  **Open**, then **Open** again in the dialog.

Plugins installed by the package aren't quarantined, so they load without the `xattr` step the
zip needs. If you copied the plugin to `~/Library/Audio/Plug-Ins` before, delete that copy so
your host doesn't list it twice. macOS has no uninstaller for packages: to remove the plugin,
delete its bundles from the folders above, then forget its receipts:

```sh
pkgutil --pkgs | grep com.hamelatoire.open-pad-sampler
sudo pkgutil --forget com.hamelatoire.open-pad-sampler.vst3   # and .clap, .au
```

To build the package yourself on a Mac, bundle the plugin and the Audio Unit as above, then run
`./installer/macos/build.sh`. It writes the package to `target/installer/`. See
[ADR 0016](docs/adr/0016-macos-installer-with-pkgbuild.md).

### Installing on Linux with a package

Each release has a package for each distribution family, from the
[latest release](https://github.com/hamelatoire-plugins/open-pad-sampler/releases/latest):

- Debian and Ubuntu: `open-pad-sampler-<version>-linux-amd64.deb`, with `sudo apt install ./<file>`
- Fedora: `open-pad-sampler-<version>-linux-x86_64.rpm`, with `sudo dnf install ./<file>`
- Arch: `open-pad-sampler-<version>-linux-x86_64.pkg.tar.zst`, with `sudo pacman -U ./<file>`

The plugins go to `/usr/lib/vst3/OpenPadSampler.vst3` and `/usr/lib/clap/OpenPadSampler.clap`,
where hosts look by default. Installing needs root. Remove the plugin with the same package
manager: `sudo apt remove open-pad-sampler`, `sudo dnf remove open-pad-sampler` or
`sudo pacman -R open-pad-sampler`.

Without root, copy the bundles into `~/.vst3` and `~/.clap` from the zip instead. Then your host
may list the plugin twice if the package is installed too.

To build the packages yourself, bundle the plugin, then run `./installer/linux/build.sh`. It
builds whichever of `dpkg-deb`, `rpmbuild` and `makepkg` is installed, and writes to
`target/installer/`. Run `makepkg` as a normal user. See
[ADR 0017](docs/adr/0017-linux-packages.md).

## Tests

```sh
cargo test --lib
```

The tests check the pad defaults (a chromatic map from C1) and ranges, the voice allocation
(polyphony, stealing the oldest with a fade, a free slot first), choke groups cutting the others
without a click, the amp envelope's stages, trimmed and reversed playback landing on the exact
frames, tuning by octaves, gate and one-shot behaviour with MIDI and clicks, the velocity law
and full level, the 16 levels layers by velocity and tune, aux outputs and the fallback to the
main output, that a project's state round-trips with the audio embedded (and an old or partial
state keeps its defaults), kit folders, missing samples, WAV decoding, slicing by grid and by
transients, that the factory presets are valid, distinct and keep a pad's note, trim and output,
that user presets round-trip, skip bad files and survive renamed settings, and that rendering
never allocates.

## Releases

To publish a [release](https://github.com/hamelatoire-plugins/open-pad-sampler/releases), add a
label to the pull request before merging it:

| Label           | Example         |
| --------------- | --------------- |
| `release:patch` | 0.1.4 → 0.1.5   |
| `release:minor` | 0.1.4 → 0.2.0   |
| `release:major` | 0.1.4 → 1.0.0   |

A merge without one of these labels publishes nothing. The release has the VST3 and CLAP
bundles for Windows, Linux and macOS attached, the Audio Unit in the macOS zip, the Windows and macOS
installers, and the Linux packages (.deb, .rpm and Arch). To publish a specific version, push a tag such as `v0.2.0`. See
[ADR 0011](docs/adr/0011-release-label-on-the-pull-request.md).

After a release, run `/update-website` in Claude Code. The skill in
`.claude/skills/update-website/` compares the site in `site/` with what the release contains,
then opens a pull request for whatever is out of date.

## Licence

GPL-3.0-or-later; see `COPYING`.
