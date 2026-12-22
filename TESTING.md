# Testing status

## Automated coverage

Run `cargo test --locked --workspace --all-targets` for DSP, parameter, and
render tests. The golden render harness runs every mode on fixed stimuli at
48 kHz and compares selected output features with committed baselines.
Each multifx box has two render tests: a baseline comparison and
a repeatability check. These tests do not exercise a DAW. Regenerate
goldens only for intentional DSP changes, for
example with `cargo run --locked -p dirtbox --bin dirtbox_goldens`.

[Pluginval](https://github.com/Tracktion/pluginval) at strictness 5 is a
separate, manually dispatched workflow. A CI run is not a pluginval
result. A dash in the catalog means no listening check is recorded for
that plugin.

## Before publishing

1. Run [CI](.github/workflows/ci.yml) and the
   [manual validation workflow](.github/workflows/validate.yml) on the release
   commit. Both are manual: `gh workflow run ci.yml` and
   `gh workflow run validate.yml`.
2. Regenerate and review [screenshots](README.md#screenshots).
3. Review and include applicable third-party license notices for the binary
   distribution, including embedded egui fonts. Build and package the
   universal VST3 bundles; verify the checksum, both architectures in every
   bundle, and signing and stapling if applicable.
4. Install the candidate in a test location and check it in a DAW. Scan every
   shipping plugin; check audio, the editor, bypass, automation, and session
   save/reload. Record the macOS version, architecture, DAW version, and
   sample rates tested. A fat binary is not evidence of Intel runtime testing.

## Offline measurements

[DSP measurements](docs/DSP_MEASUREMENTS.md) records levels, distortion,
sample-rate differences, mode-switch steps, and tails for fixed inputs.
These measurements are not a release gate or a host benchmark.

```bash
cargo run --locked -p dsp_audit --release
cargo run --locked -p dsp_audit --release -- --response hallpass:hall
```

## Catalog

| Plugin | Crate | Modes | Documented listening |
| --- | --- | --- | --- |
| DirtBox | `dirtbox` | Fuzz · Gated Fuzz · Octave · Metal · Overdrive · Boost · Bass Sat · Tube Screamer | — |
| TimeMachine | `timemachine` | Delay · Dual · Shimmer · Tape · Lo-Fi · Freeze · Cascade · Ducking · Ping-Pong · Reverse · Stutter · Sparkle | — |
| HallPass | `hallpass` | Hall · Spring · Plate · Gated · Swell | — |
| ModPod | `modpod` | Chorus · Flanger · Phaser · Univibe · Vibrato · Tremolo · Sync Trem · Pan · Wow & Flutter | — |
| FilterQueen | `filterqueen` | Auto-Wah · Manual Wah · LFO Filter · Env Filter · Formant · 6-Band · Para-EQ · Tilt | — |
| PitchWitch | `pitchwitch` | Shift · Harmonize · Tape-Stop · Bend · Sub-Octave | — |
| DynamicsDesk | `dynadesk` | Comp · Opto · Limiter · Gate · Swell | — |
| GlitchFab | `glitchfab` | Glitch · BitCrush · Vinyl · Step-Gate · Ring-Mod · Noise · Granular | — |
| UtilityStrip | `utilstrip` | Mono · Widen · M/S · Doubler | — |
