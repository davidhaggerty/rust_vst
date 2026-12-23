# rust_vst

Pedal-style audio effects for macOS, written in Rust with
[nice-plug](https://codeberg.org/RustAudio/nice-plug). Each plugin groups
related effects behind one mode selector: drive, delay, reverb, modulation,
filters and EQ, pitch, dynamics, glitch, or stereo utilities.

[Install](#install) · [Editors](#editors) · [Effects and modes](#effects-and-modes) · [Testing](TESTING.md)

[![TimeMachine in Delay mode: cyan mode tabs, timing preview, and delay controls](assets/timemachine.png)](assets/timemachine.png)

## Install

Use a **macOS DAW that hosts VST3** and insert the plugin on a stereo track or
bus. Build from source on macOS. The installer packages VST3 only, although
the source also exports CLAP. Windows and Linux builds are not packaged or tested here.

### From source

Requires macOS, the Xcode command-line tools (`xcode-select --install`), and a
current stable [Rust toolchain](https://rustup.rs/).

```bash
git clone https://github.com/davidhaggerty/rust_vst.git
cd rust_vst
./scripts/install.sh --build
```

The installer writes to `~/Library/Audio/Plug-Ins/VST3` without `sudo`. Restart
your DAW or rescan its plugins after installation.

Use `./scripts/install.sh --only timemachine --build` to install just one plugin.
First-generation VST3 and CLAP bundles are kept unless you explicitly pass
`--prune-legacy`. Older projects may still use them.

## Editors

The editors put mode tabs and the **Engaged / Bypassed** switch in the same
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
| **TimeMachine** | Delay · Dual · Shimmer · Tape · Lo-Fi · Freeze · Cascade · Ducking · Ping-Pong · Reverse · Stutter · Sparkle |
| **HallPass** | Hall · Spring · Plate · Gated · Swell |
| **ModPod** | Chorus · Flanger · Phaser · Univibe · Vibrato · Tremolo · Sync Trem · Pan · Wow & Flutter |
| **FilterQueen** | Auto-Wah · Manual Wah · LFO Filter · Env Filter · Formant · 6-Band · Para-EQ · Tilt |
| **PitchWitch** | Shift · Harmonize · Tape-Stop · Bend · Sub-Octave |
| **DynamicsDesk** | Comp · Opto · Limiter · Gate · Swell |
| **GlitchFab** | Glitch · BitCrush · Vinyl · Step-Gate · Ring-Mod · Noise · Granular |
| **UtilityStrip** | Mono · Widen · M/S · Doubler |

<!-- END GENERATED CATALOG -->

### Sound and controls

- **DirtBox → 1x / 2x:** 1x is the default. Select 2x to reduce aliasing from
  drive stages at the cost of more CPU. Switching resets the drive state.
- **ModPod → Flanger:** Manual sets the moving head relative to a 10 ms
  reference. Depth sweeps through zero near the center without flipping
  polarity. The reference delay is part of the effect; Mix at zero is dry.
- **TimeMachine → Stutter:** Time captures 5–200 ms, including when synced.
  At Speed 1x the captured segment plays twice before the next refresh.
- **FilterQueen → Env Filter:** Source blends the input envelope with the LFO.
  Attack and Release share their settings with Auto-Wah. Turn Source fully
  toward the envelope to hear their full effect.
- **TimeMachine → Cascade:** the first echo stays at the original pitch. Set
  Feedback above zero and Cascade to +12 semitones to hear each repeat climb
  an octave. Set Cascade to zero for unshifted repeats.
- **TimeMachine → Shimmer:** Shimmer blends the octave-up repeat against the
  clean echo. Aura adds a parallel fifth-up voice, a slow detune breath, and
  an air sheen; at zero it is the original octave-only shimmer.
- **TimeMachine → Sparkle:** a crystalline echo whose feedback path shifts
  up one or two octaves — a slow sweep and each grain's random blend morph
  between the two and all the mixtures in between — then ring-modulates into
  the air band and gates into sparse twinkling grains. Sparkle sets both the
  glitter blend and how often grains open; the left and right channels use
  separate deterministic seeds.
- **PitchWitch → Shift:** center Shift (0.50) and set Cents and Width to zero
  for unison. Width detunes the two channels in opposite directions.
  Check Level when reopening older projects: corrected crossfades can make
  shifted voices and TimeMachine’s Reverse mode louder.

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
- **Mode changes use a 5 ms ramp** from the previous output. They cut the
  previous tail and can allocate on the audio thread. Change modes outside playback or
  recording if you need an uninterrupted take. Bypass uses a short crossfade.
- **Higher sample rates can use more memory.** Delay buffers sized by duration
  hold more samples at higher rates. See the [offline DSP measurements](docs/DSP_MEASUREMENTS.md)
  for measurements and test conditions.

## Development

DirtyVerb is an experimental driven reverb. Build it with `cargo build -p dirtyverb`.
It is tested in the workspace but not in the shipping installer or gallery.

CI checks formatting, Clippy, the generated catalog, and tests on macOS. It is
manual only — `gh workflow run ci.yml` — so pushes never spend Actions minutes.
To run the tests and bundle one plugin locally:

```bash
cargo test --locked --workspace --all-targets
./scripts/bundle.sh --only timemachine
```

To try the editor without a DAW:

```bash
cargo run --locked -p timemachine --features standalone --bin timemachine_standalone -- --backend dummy
```

### Offline audio diagnostics

The [offline audio probe](docs/AUDIO_PROBE.md) renders stereo WAVs, color-coded
stereo spectrograms, separate left/right waveforms, and a diagnostic report.
It is a developer tool, not part of the installed plugins.

![TimeMachine Ping-Pong stereo spectrogram](assets/probe/timemachine-ping-pong-stereo.png)

### Screenshots

The gallery renders the default editors at 2× scale with no audio input. The
renderer uses the same drawing functions as the plugins, without a window or
Screen Recording permissions. It does not test host embedding or interaction.

```bash
cargo run --locked -p ui_shots --release                    # update all gallery PNGs
cargo run --locked -p ui_shots --release -- --only dirtbox  # update one
```

## License

Starting with 0.2.1, this project uses the [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE).
It grants MIT-style permissions, including commercial use, except to Anthropic,
PBC and the other excluded parties defined in Section 2. Redistributions must
retain the notices and exclusion. Earlier versions distributed under MIT
remain under MIT.

Dependencies are distributed under their own licenses. The release zip includes
[notices for the bundled fonts](third_party/README.md).
