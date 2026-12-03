# Offline audio probe

`audio_probe` is a developer tool for hearing, seeing, and measuring what the pedals produce without a DAW. It's built from this repository; it isn't part of the installed plugin UI or release archive. Use it to investigate DSP regressions, compare modes, and attach concrete audio evidence to a bug report.

## Render a mode

```bash
cargo run --locked --release -p dsp_audit --bin audio_probe -- --box timemachine --mode shimmer
```

Look in `target/audio_probe/` (or pass `--out DIR`):

- `report.md`: stereo RMS, peak, near-full-scale and non-finite sample counts, worst-channel DC offset, estimated **left-channel** pitch, tail duration for impulse/burst, and the largest sample difference between the golden render path and `Plugin::process`.
- `<box>/<mode>.<stimulus>.wav`: stereo, 16-bit PCM from `Plugin::process`. The WAV quantizes and clamps samples; the report measures the float output first.
- `<box>/<mode>.<stimulus>.png`: left-channel waveform and spectrogram of the same render. Use the WAV to check the stereo image.

Each stimulus starts on a fresh instance. The six inputs include a sine, pluck, frequency sweep, tone burst, impulse, and a stereo multitone with a level step. Tail time is measured only inside the three-second render, so a tail that reaches the end may be longer. Pitch estimates are most useful on tonal inputs; don't treat them as a tuning measurement for noise or complex signals. A report flag is a review cue, not automatically a DSP defect (the full-scale impulse can legitimately touch the ceiling).

Omit `--mode` for the entire box or both filters for all boxes. Add `--report-only` to skip WAV and PNG generation on broad audits. `--rate` defaults to 48000 Hz and accepts integers from 16000 to 384000; try 44100 and 96000 when debugging sample-rate behavior.

## Reading the images

Each `<box>/<mode>.<stimulus>.png` puts a waveform strip over a spectrogram.
Time runs left to right; the spectrogram's vertical axis is frequency on a log
scale from 40 Hz to Nyquist, with darker meaning quieter and brighter meaning
louder. Harmonics read as parallel lines, repeats as regularly spaced vertical
stripes, and pitch movement as a slope.

![TimeMachine Delay, 220 Hz sine: repeats at fixed intervals](../assets/probe/timemachine-delay-sine220.png)

*TimeMachine Delay on a 220 Hz sine: evenly spaced repeats, each slightly darker than the last.*

![TimeMachine Shimmer, pluck: feedback taps climbing in pitch](../assets/probe/timemachine-shimmer-pluck.png)

*TimeMachine Shimmer on a pluck: the repeats step up in pitch while the waveform decays.*

![HallPass Hall, impulse: an exponentially decaying tail](../assets/probe/hallpass-hall-impulse.png)

*HallPass Hall on an impulse: one hit, then a smooth decay from lows to highs.*

![DirtBox Overdrive, frequency sweep: harmonic series generated above the fundamental](../assets/probe/dirtbox-overdrive-sweep.png)

*DirtBox Overdrive on a sweep: the fundamental rising, with the harmonic series it generates.*

![ModPod Chorus, stereo multitone: modulation sidebands around each tone](../assets/probe/modpod-chorus-stereo.png)

*ModPod Chorus on the stereo multitone: modulation sweeping around each partial.*

The images are a reading aid, not a pass/fail gate: `report.md` next to them
carries the numbers, and it is what the tool exits non-zero on.

## Check a control or a recovery path

```bash
cargo run --locked --release -p dsp_audit --bin audio_probe -- --sweep --box dirtbox --mode boost --param tone
cargo run --locked --release -p dsp_audit --bin audio_probe -- --sweep --box utilstrip --mode m-s --param center
cargo run --locked --release -p dsp_audit --bin audio_probe -- --latch --box timemachine
```

The parameter sweep uses seven normalized positions, with other settings at their defaults. Each position runs a fresh stereo multitone through `Plugin::process`. The report includes stereo RMS, side RMS (`(L−R)/2`), a first-difference RMS treble proxy, and stereo waveform RMS distance from the minimum position. The distance detects changes that leave overall level alone, including phase and stereo changes. `--verbose` prints every position for every matched parameter; a targeted `--param` does this automatically.

**“No change under probe” is not “broken knob.”** The host parameter surface includes inactive controls to keep automation IDs stable across modes. Some controls also need another setting changed before they have an effect. For example, GlitchFab BitCrush uses **Bits** for resolution; the separate **Crush** macro is disabled in that editor mode and applies to Glitch and Granular. DirtBox Boost’s **Tone** needs upper partials to show its effect. UtilityStrip M/S **Center** at minimum removes the mid signal, but should not remove side information; dual mono alone cannot test that distinction.

The latch check injects one NaN into the left channel in each box’s first mode and scores a clean recovery window separately, then checks a mode round trip. TimeMachine also gets a sustained max-feedback/max-shimmer phase in Shimmer mode. This is a targeted fault-recovery check, not exhaustive fault injection.

Render mode exits nonzero if the report flags a render; sweep mode exits nonzero on non-finite output, not on quiet or unchanged controls. Latch mode exits nonzero on a failed recovery check or non-finite output. Invalid options or unmatched filters exit with status 2.

## How the harness works

The probe drives the plugins the way a host does, not by reading DSP state:

- **Two render paths, diffed.** Every render runs through the golden path
  (`render::render_frame`) and through the real `Plugin::process` with a mock
  `ProcessContext`, a real `Buffer`, and 512-frame blocks. The report prints
  the largest sample difference between them, so a drift between the golden
  harness and the plugin's own entry point shows up as a number.
- **Real parameter surface.** Mode and control values are written through
  `ParamPtr`, exactly as a DAW does, so the probe exercises the same
  normalization, smoothing, and mode-switch path the plugin ships.
- **Hand-written instrumentation.** The analysis is part of the tool: an
  iterative radix-2 FFT, Hann-windowed STFT magnitudes in dB, a log-frequency
  colour map for the spectrogram, a min/max envelope for the waveform, and a
  PNG writer that assembles raw RGBA rows into CRC'd chunks deflated with
  `miniz_oxide`. No audio or imaging crates.
- **Repeatable.** Fixed stimuli, fixed block size, a fresh instance per
  stimulation, and no randomness — the same checkout renders the same PNGs and
  report numbers every run.

That combination is what makes a run reviewable without a DAW and without
listening: `report.md` carries the level, pitch, tail, and cross-path numbers,
and the PNGs beside it show timing and spectrum.

## Audit findings

The 48 kHz sweep covered 1,160 parameter/mode pairs with no non-finite or near-full-scale output. The two quiet cases were DynamicsDesk Swell at high Threshold (the test input never opens the envelope) and minimum Depth (the swell has no output gain). Both agree with the stage’s design. The default-settings render flagged the same behavior on the decaying pluck: its envelope does not cross Swell’s trigger threshold.

The corrected latch check exposed a persistent one-channel mute in DirtBox, FilterQueen, and GlitchFab that a left/right or whole-window average can miss. The plugin input boundary now replaces NaN and infinity with silence before either DSP or bypass; all nine boxes pass this recovery check. This protects against bad host input, not every possible source of invalid internal DSP state.

## What this does not replace

The probe calls the Rust processor with a mock transport (120 BPM, 512-frame blocks). It does not load the distributed VST3/CLAP bundles, exercise DAW automation or UI, or validate real-time deadlines. Use the [testing checklist](../TESTING.md) for host checks, the [offline DSP measurements](DSP_MEASUREMENTS.md) for broader response and sample-rate measurements, and the workspace golden tests for regression coverage.
