# rust_vst

Nine pedal-style audio effects for macOS, written in Rust with
[nice-plug](https://codeberg.org/RustAudio/nice-plug). Each plugin groups
related effects behind one mode selector: drive, delay, reverb, modulation,
filters and EQ, pitch, dynamics, glitch, or stereo utilities.

[Install](#install) · [Editors](#editors) · [Effects and modes](#effects-and-modes) · [Testing](TESTING.md)

[![TimeMachine in Delay mode: cyan mode tabs, timing preview, and delay controls](assets/timemachine.png)](assets/timemachine.png)

## Install

Use a **macOS DAW that hosts VST3** and insert the plugin on a stereo track or
bus. The release build targets Apple Silicon and Intel in one archive; that
does not imply validation on every Mac or DAW. The source also exports CLAP,
but the installer and release archive are VST3 only. Windows and Linux builds
are not packaged or tested here.

### From a release zip

If a macOS build is available on
[Releases](https://github.com/davidhaggerty/rust_vst/releases), download the
`rust_vst-<version>-macos-universal.zip` and its matching `SHA256SUMS.txt` into
the same folder. If there is no binary release yet, [build from source](#from-source).

In Terminal, change to the download folder and replace `VERSION` with the
version in the archive’s filename:

```bash
shasum -a 256 -c SHA256SUMS.txt &&
  mkdir rust_vst-release &&
  unzip rust_vst-VERSION-macos-universal.zip -d rust_vst-release &&
  cd rust_vst-release && ./install.sh
```

If the checksum fails, stop and download the files again. A matching checksum
checks the archive against the published digest; it does not authenticate the
publisher. The installer requires no `sudo`. It replaces matching bundles in
`~/Library/Audio/Plug-Ins/VST3` and attempts to clear their quarantine attributes,
so only run it on a release you trust. Use `./install.sh --list` to preview or
`./install.sh --dest /path/to/VST3` to choose another destination. After installing,
restart your DAW or rescan its plugins.

### From source

Requires macOS, the Xcode command-line tools (`xcode-select --install`), and a
current stable [Rust toolchain](https://rustup.rs/).

```bash
git clone https://github.com/davidhaggerty/rust_vst.git
cd rust_vst
./scripts/install.sh --build
```

Use `./scripts/install.sh --only timemachine --build` to install just one plugin.
First-generation VST3 and CLAP bundles are kept unless you explicitly pass
`--prune-legacy`. Older projects may still use them.

## Editors

All nine editors put mode tabs and the **Engaged / Bypassed** switch in the same
place. The preview beside the switch shows a setting, not a live audio meter:
for example, the dry/wet blend, TimeMachine’s delay time, GlitchFab’s programmed
Step-Gate pattern, or UtilityStrip’s width. You can read these with playback stopped.

Drag a knob to adjust it, hold **Shift** while dragging for fine control, scroll
to nudge it, or double-click to reset it. Select any image below for the full-size
render of the default editor. FilterQueen also has a [Tilt response preview](assets/filterqueen-tilt.png).

| | | |
| --- | --- | --- |
| [![DirtBox in Overdrive mode](assets/dirtbox.png)](assets/dirtbox.png)<br>**DirtBox** · Drive | [![TimeMachine in Delay mode](assets/timemachine.png)](assets/timemachine.png)<br>**TimeMachine** · Delay | [![HallPass in Hall mode](assets/hallpass.png)](assets/hallpass.png)<br>**HallPass** · Reverb |
| [![ModPod in Chorus mode](assets/modpod.png)](assets/modpod.png)<br>**ModPod** · Modulation | [![FilterQueen in Auto-Wah mode](assets/filterqueen.png)](assets/filterqueen.png)<br>**FilterQueen** · Filters and EQ | [![PitchWitch in Shift mode](assets/pitchwitch.png)](assets/pitchwitch.png)<br>**PitchWitch** · Pitch and harmony |
| [![DynamicsDesk in Comp mode](assets/dynadesk.png)](assets/dynadesk.png)<br>**DynamicsDesk** · Dynamics | [![GlitchFab in Glitch mode](assets/glitchfab.png)](assets/glitchfab.png)<br>**GlitchFab** · Lo-fi and glitch | [![UtilityStrip in Doubler mode](assets/utilstrip.png)](assets/utilstrip.png)<br>**UtilityStrip** · Stereo utilities |

## Effects and modes

<!-- BEGIN GENERATED CATALOG -->

| Plugin | Modes |
| --- | --- |
| **DirtBox** | Fuzz · Gated Fuzz · Octave · Metal · Overdrive · Boost · Bass Sat · Tube Screamer |
| **TimeMachine** | Delay · Dual · Shimmer · Tape · Lo-Fi · Freeze · Cascade · Ducking · Ping-Pong · Reverse · Stutter |
| **HallPass** | Hall · Spring · Plate · Gated · Swell |
| **ModPod** | Chorus · Flanger · Phaser · Univibe · Vibrato · Tremolo · Sync Trem · Pan · Wow & Flutter |
| **FilterQueen** | Auto-Wah · Manual Wah · LFO Filter · Env Filter · Formant · 6-Band · Para-EQ · Tilt |
| **PitchWitch** | Shift · Harmonize · Tape-Stop · Bend · Sub-Octave |
| **DynamicsDesk** | Comp · Opto · Limiter · Gate · Swell |
| **GlitchFab** | Glitch · BitCrush · Vinyl · Step-Gate · Ring-Mod · Noise · Granular |
| **UtilityStrip** | Mono · Widen · M/S · Doubler |

<!-- END GENERATED CATALOG -->

### Tempo sync

Where a **Free / Sync** switch is available, Free uses the knob and Sync uses
a note division. The BPM knob provides a fallback when the host does not provide
a tempo. The mode can limit the resulting range.

| Plugin | Control |
| --- | --- |
| TimeMachine | Time; in Dual mode, Time R remains independent |
| HallPass | Pre-delay in Hall and Plate |
| FilterQueen | LFO rate in LFO Filter and Env Filter |
| GlitchFab | Step-Gate pattern rate |
| UtilityStrip | Doubler modulation rate |

ModPod’s **Sync Trem** has its own BPM knob and subdivision selector. It does
not follow the project tempo.

### Known limitations

- **The plugins declare stereo input and output.** Mono insert availability
  depends on how your DAW routes plugins with stereo buses.
- **Mode changes can be audible.** They reset effect state, cut any existing
  tail, and can allocate on the audio thread. Change modes outside playback or
  recording if you need an uninterrupted take. Bypass uses a short crossfade.
- **Higher sample rates can use more memory.** Delay buffers sized by duration
  hold more samples at higher rates. See the [offline DSP measurements](docs/DSP_MEASUREMENTS.md)
  for measurements and test conditions.

## Development

CI checks formatting, Clippy, the generated catalog, and tests on macOS. It is
manual only — `gh workflow run ci.yml` — so pushes never spend Actions minutes.
Run the same commands locally before merging:

```bash
cargo test --locked --workspace --all-targets
./scripts/bundle.sh --only timemachine
```

### Offline audio diagnostics

The [offline audio probe](docs/AUDIO_PROBE.md) renders the pedals without a DAW
and produces stereo WAVs, waveform and spectrogram images, and diagnostic
reports. Use it to investigate regressions, sweep controls, or check recovery
after a bad sample. It is a developer tool, not a feature of the installed
plugins or a substitute for DAW testing.

Each render leaves a waveform strip over a log-frequency spectrogram, so a
mode's timing and pitch behaviour is visible at a glance: TimeMachine Delay
shows evenly spaced repeats of a 220 Hz sine, and Shimmer shows each feedback
tap climbing in pitch.

![TimeMachine Delay: a 220 Hz sine with discrete repeats](assets/probe/timemachine-delay-sine220.png)

![TimeMachine Shimmer: a pluck whose repeats step up in pitch](assets/probe/timemachine-shimmer-pluck.png)

The analysis is hand-written: a radix-2 FFT on a Hann window, a log-frequency
dB colour map, a min/max waveform envelope, and an RGBA PNG writer. A render
needs no audio or imaging crates, so it runs offline from a clean checkout.
[More examples](docs/AUDIO_PROBE.md#reading-the-images).

To try the editor without a DAW:

```bash
cargo run --locked -p timemachine --features standalone --bin timemachine_standalone -- --backend dummy
```

### Screenshots

The gallery renders the default editors at 2× scale with no audio input. The
renderer uses the same drawing functions as the plugins, without a window or
Screen Recording permissions. It does not test host embedding or interaction.

```bash
cargo run --locked -p ui_shots --release                    # update all gallery PNGs
cargo run --locked -p ui_shots --release -- --only dirtbox  # update one
```

### Releasing

Follow the [release checklist](TESTING.md#before-publishing) before pushing a
`v<version>` tag. The [release workflow](.github/workflows/release.yml) builds
from the tag. See [signing and notarization](AGENTS.md#signing-and-notarization)
for the optional credentialed steps. A universal build is not necessarily signed
or notarized. Released tags are immutable. To replace assets for an existing
tag, run `gh workflow run release.yml -f version=<version>` (without `v`); the
workflow checks out that tag and updates its assets in place.

## License

Project source is available under the [MIT License](LICENSE). Dependencies
are distributed under their own licenses. The release zip includes
[notices for the bundled fonts](third_party/README.md).
