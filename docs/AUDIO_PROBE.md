# Offline audio probe

Render a pedal mode without a DAW:

```bash
cargo run --locked --release -p dsp_audit --bin audio_probe -- --box timemachine --mode ping-pong
```

The probe writes stereo WAVs and matching PNGs for a sine, pluck, sweep, burst,
and impulse under `target/audio_probe/`. Use `--out DIR` to choose another
directory. The report compares the per-sample render with `Plugin::process`.

## Read the stereo plots

Both waveform strips use the same amplitude scale (−1 to +1) and share the
spectrogram's time axis. Frequency is logarithmic, from 40 Hz to Nyquist.

- **Cyan** means more energy on the left, **amber** means more on the right,
  and **near-white** means similar magnitudes. Intermediate colors show the
  balance; the hue reaches its limit at an 18 dB difference.
- **Brightness** is the larger of the two channel levels in that time and
  frequency region. The fixed −90 to 0 dBFS scale lets you compare renders
  without per-image normalization. A full-scale, bin-centered sine measures
  0 dBFS; off-bin tones and transients spread across bins.
- **Equal level isn't equal phase.** A polarity-inverted pair can look neutral
  in the spectrogram; check the waveform strips, stereo WAV, or side RMS when
  diagnosing phase or mono compatibility.

The probe uses centered Hann windows with overlapping analysis frames. The
window stays near 43 ms across sample rates (rounded to a power of two); the
header gives the exact FFT size and hop in samples. The example below uses a stereo input; it was rendered with the public probe variant.

![TimeMachine Ping-Pong stereo spectrogram with cyan and amber bands](../assets/probe/timemachine-ping-pong-stereo.png)

### Earlier examples

These renders use the original single-channel plot style. Harmonics show up
as parallel lines, repeats as regularly spaced vertical stripes, and pitch
movement as a slope.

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
