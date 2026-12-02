//! Offline measurement harness for the nine pedal boxes.
//!
//! This is a development tool, not a plugin and not a shipped artifact. It
//! drives every box × mode through the same per-sample entry points
//! `Plugin::process` uses (`wet` for a mono chain, `process_stereo` for a
//! stereo pair) and reports the things a listening test cannot pin down:
//!
//! - **output gain at defaults** — is one mode 9 dB louder than its siblings?
//! - **sample-rate consistency** — does the same knob setting sound the same
//!   at 44.1 kHz, 48 kHz, and 96 kHz?
//! - **mode-switch step** — how big is the discontinuity when the chain
//!   changes, compared with the signal's own sample-to-sample motion?
//! - **tail and denormal residue** — how long does a mode ring, and does its
//!   output decay into the subnormal range?
//! - **CPU cost per second of stereo audio** (opt-in; wall-clock, so treat it
//!   as machine-specific).
//!
//! ```text
//! cargo run -p dsp_audit --release
//! cargo run -p dsp_audit --release -- --cpu
//! cargo run -p dsp_audit --release -- --md docs/DSP_MEASUREMENTS.md
//! cargo run -p dsp_audit --release -- --response hallpass:hall
//! ```
//!
//! Nothing here is a pass/fail gate: the golden harness in each box is the
//! regression gate. This tool produces the numbers quoted in
//! `docs/DSP_MEASUREMENTS.md`, and it is the fastest way to check a suspicion
//! about levels or sample-rate behavior before touching DSP.

use std::fmt::Write as _;
use std::time::Instant;

/// The rate the report measures at unless it is testing rate sensitivity.
const SR_MAIN: f32 = 48_000.0;
/// Rates compared by the sample-rate-consistency check.
const SR_COMPARE: [f32; 2] = [44_100.0, 96_000.0];
/// Stimulus frequency for the level, tail, and switch checks.
const TONE_HZ: f32 = 220.0;
/// Input amplitude for those checks: a sine peaking at -6 dBFS.
const TONE_AMP: f32 = 0.5;

// ---------------------------------------------------------------------------
// Box targets
// ---------------------------------------------------------------------------

/// One frame of a box at a fixed sample rate.
trait Stepper {
    /// Route one stereo frame through `mode`, exactly as the host would.
    fn frame(&mut self, mode: &str, left: f32, right: f32) -> (f32, f32);
}

type Build = fn(f32) -> Box<dyn Stepper>;

struct Target {
    name: &'static str,
    modes: Vec<String>,
    build: Build,
}

/// Build a [`Stepper`] wrapper for one box crate. Every box exposes the same
/// two offline entry points in its `render` module (`box_at`, `render_frame`),
/// so the wrapper differs only in the type names.
macro_rules! box_target {
    ($stepper:ident, $krate:ident, $box:path, $mode:path) => {
        struct $stepper {
            inner: $box,
            modes: Vec<(String, $mode)>,
            selected: usize,
        }

        impl $stepper {
            fn new(rate: f32) -> Self {
                Self {
                    inner: $krate::render::box_at(rate),
                    modes: <$mode>::all()
                        .into_iter()
                        .map(|mode| ($krate::render::mode_key(mode), mode))
                        .collect(),
                    selected: 0,
                }
            }
        }

        impl Stepper for $stepper {
            fn frame(&mut self, mode: &str, left: f32, right: f32) -> (f32, f32) {
                if self.modes[self.selected].0 != mode {
                    self.selected = self
                        .modes
                        .iter()
                        .position(|(key, _)| key == mode)
                        .unwrap_or_else(|| panic!("unknown mode key: {mode}"));
                }
                $krate::render::render_frame(
                    &mut self.inner,
                    self.modes[self.selected].1,
                    left,
                    right,
                )
            }
        }
    };
}

box_target!(DirtStepper, dirtbox, dirtbox::DirtBox, dirtbox::DirtMode);
box_target!(TimeStepper, timemachine, timemachine::TimeMachine, timemachine::TimeMode);
box_target!(HallStepper, hallpass, hallpass::HallPass, hallpass::HallMode);
box_target!(ModStepper, modpod, modpod::ModPod, modpod::ModMode);
box_target!(QueenStepper, filterqueen, filterqueen::FilterQueen, filterqueen::QueenMode);
box_target!(WitchStepper, pitchwitch, pitchwitch::PitchWitch, pitchwitch::WitchMode);
box_target!(DeskStepper, dynadesk, dynadesk::DynamicsDesk, dynadesk::DeskMode);
box_target!(GlitchStepper, glitchfab, glitchfab::GlitchFab, glitchfab::GlitchMode);
box_target!(StripStepper, utilstrip, utilstrip::UtilityStrip, utilstrip::UtilMode);

fn all_targets() -> Vec<Target> {
    vec![
        Target {
            name: "dirtbox",
            modes: dirtbox::render::mode_keys(),
            build: |rate| Box::new(DirtStepper::new(rate)),
        },
        Target {
            name: "timemachine",
            modes: timemachine::render::mode_keys(),
            build: |rate| Box::new(TimeStepper::new(rate)),
        },
        Target {
            name: "hallpass",
            modes: hallpass::render::mode_keys(),
            build: |rate| Box::new(HallStepper::new(rate)),
        },
        Target {
            name: "modpod",
            modes: modpod::render::mode_keys(),
            build: |rate| Box::new(ModStepper::new(rate)),
        },
        Target {
            name: "filterqueen",
            modes: filterqueen::render::mode_keys(),
            build: |rate| Box::new(QueenStepper::new(rate)),
        },
        Target {
            name: "pitchwitch",
            modes: pitchwitch::render::mode_keys(),
            build: |rate| Box::new(WitchStepper::new(rate)),
        },
        Target {
            name: "dynadesk",
            modes: dynadesk::render::mode_keys(),
            build: |rate| Box::new(DeskStepper::new(rate)),
        },
        Target {
            name: "glitchfab",
            modes: glitchfab::render::mode_keys(),
            build: |rate| Box::new(GlitchStepper::new(rate)),
        },
        Target {
            name: "utilstrip",
            modes: utilstrip::render::mode_keys(),
            build: |rate| Box::new(StripStepper::new(rate)),
        },
    ]
}

// ---------------------------------------------------------------------------
// Stimulus and analysis helpers
// ---------------------------------------------------------------------------

fn tone(i: usize, sample_rate: f32, amplitude: f32) -> f32 {
    amplitude * (std::f32::consts::TAU * TONE_HZ * i as f32 / sample_rate).sin()
}

/// Render `seconds` of `TONE_HZ` through `mode` and return the mono sum.
fn capture(
    stepper: &mut dyn Stepper,
    mode: &str,
    sample_rate: f32,
    amplitude: f32,
    seconds: f32,
) -> Vec<f32> {
    let n = (seconds * sample_rate) as usize;
    (0..n)
        .map(|i| {
            let x = tone(i, sample_rate, amplitude);
            let (left, right) = stepper.frame(mode, x, x);
            0.5 * (left + right)
        })
        .collect()
}

/// The part of a render that has settled: drop the first 10%, which is where
/// fuzz gates, compressor envelopes, and delay lines are still ramping.
fn settled(samples: &[f32]) -> &[f32] {
    let skip = samples.len() / 10;
    &samples[skip..]
}

struct Stats {
    rms: f32,
    peak: f32,
    dc: f32,
}

fn stats(samples: &[f32]) -> Stats {
    let region = settled(samples);
    let count = region.len().max(1) as f64;
    let sum_sq: f64 = region.iter().map(|&s| (s as f64) * (s as f64)).sum();
    let sum: f64 = region.iter().map(|&s| s as f64).sum();
    Stats {
        rms: (sum_sq / count).sqrt() as f32,
        peak: region.iter().fold(0.0f32, |acc, s| acc.max(s.abs())),
        dc: (sum / count) as f32,
    }
}

/// Level relative to the input's own RMS (a sine at `amplitude` has RMS
/// `amplitude / sqrt(2)`), so 0.0 dB means "unity gain at the defaults".
fn gain_db(rms: f32, amplitude: f32) -> f32 {
    let reference = amplitude / std::f32::consts::SQRT_2;
    20.0 * (rms.max(1e-9) / reference).log10()
}

/// Goertzel magnitude at one frequency.
fn goertzel(window: &[f32], freq: f32, sample_rate: f32) -> f32 {
    let coeff = 2.0 * (std::f32::consts::TAU * freq / sample_rate).cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &sample in window {
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0).sqrt()
}

/// Magnitude-weighted mean frequency over 24 log-spaced bands.
fn centroid(window: &[f32], sample_rate: f32) -> f32 {
    const BANDS: usize = 24;
    let (low, high) = (40.0f32, 16_000.0f32);
    let mut weighted = 0.0f64;
    let mut total = 0.0f64;
    for band in 0..BANDS {
        let freq = low * (high / low).powf(band as f32 / (BANDS - 1) as f32);
        let magnitude = goertzel(window, freq, sample_rate) as f64;
        weighted += freq as f64 * magnitude;
        total += magnitude;
    }
    if total > f64::EPSILON {
        (weighted / total) as f32
    } else {
        0.0
    }
}

/// Total harmonic distortion of the 220 Hz stimulus, harmonics 2..=8 over the
/// fundamental.
fn thd(window: &[f32], sample_rate: f32) -> f32 {
    let fundamental = goertzel(window, TONE_HZ, sample_rate);
    if fundamental <= 1e-6 {
        return 0.0;
    }
    let harmonics: f32 = (2..=8)
        .map(|h| {
            let magnitude = goertzel(window, TONE_HZ * h as f32, sample_rate);
            magnitude * magnitude
        })
        .sum();
    harmonics.sqrt() / fundamental
}

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

/// Largest step the signal takes per sample in the steady signal, and the
/// largest step in the first 2 ms after `to` replaces `from`.
fn switch_step(stepper: &mut dyn Stepper, from: &str, to: &str) -> (f32, f32) {
    let settle = (0.25 * SR_MAIN) as usize;
    let total = settle + (0.1 * SR_MAIN) as usize;
    let mut previous = 0.0f32;
    let mut steady = 0.0f32;
    let mut at_switch = 0.0f32;
    for i in 0..total {
        let x = tone(i, SR_MAIN, TONE_AMP);
        let mode = if i < settle { from } else { to };
        let (left, right) = stepper.frame(mode, x, x);
        let mono = 0.5 * (left + right);
        let step = (mono - previous).abs();
        if i < settle {
            steady = steady.max(step);
        } else if i < settle + (0.002 * SR_MAIN) as usize {
            at_switch = at_switch.max(step);
        }
        previous = mono;
    }
    (steady, at_switch)
}

/// Time in milliseconds of the strongest echo after an impulse. This is the
/// check a delay's user actually cares about at 96 kHz: the repeat should land
/// at the same instant in time, not at half of it.
fn echo_ms(stepper: &mut dyn Stepper, mode: &str, sample_rate: f32) -> Option<f32> {
    let n = (2.5 * sample_rate) as usize;
    let skip = (0.005 * sample_rate) as usize; // ignore the dry impulse itself
    let mut peak_position = 0usize;
    let mut peak_magnitude = 0.0f32;
    for i in 0..n {
        let x = if i == 0 { 1.0 } else { 0.0 };
        let (left, right) = stepper.frame(mode, x, x);
        let mono = 0.5 * (left + right);
        let magnitude = mono.abs();
        if i >= skip && magnitude > peak_magnitude {
            peak_magnitude = magnitude;
            peak_position = i;
        }
    }
    (peak_magnitude >= 1e-4).then_some(peak_position as f32 * 1000.0 / sample_rate)
}

/// Silence tail after a burst: seconds until the output is last above -60 dB
/// of the burst, and how many samples sat in the subnormal range.
fn tail(
    stepper: &mut dyn Stepper,
    mode: &str,
    burst_seconds: f32,
    silence_seconds: f32,
) -> (f32, usize) {
    let burst = (burst_seconds * SR_MAIN) as usize;
    let silence = (silence_seconds * SR_MAIN) as usize;
    let mut out = Vec::with_capacity(burst + silence);
    for i in 0..burst + silence {
        let x = if i < burst { tone(i, SR_MAIN, TONE_AMP) } else { 0.0 };
        let (left, right) = stepper.frame(mode, x, x);
        out.push(0.5 * (left + right));
    }
    let peak = out[..burst].iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
    let floor = peak * 0.001; // -60 dB
    let block = ((0.01 * SR_MAIN) as usize).max(1);
    let mut last_loud = 0usize;
    for (index, chunk) in out[burst..].chunks(block).enumerate() {
        if chunk.iter().fold(0.0f32, |acc, s| acc.max(s.abs())) >= floor {
            last_loud = (index + 1) * block;
        }
    }
    let min_normal = f32::MIN_POSITIVE;
    let denormals = out[burst..]
        .iter()
        .filter(|value| {
            let magnitude = value.abs();
            magnitude > 0.0 && magnitude < min_normal
        })
        .count();
    (last_loud as f32 / SR_MAIN, denormals)
}

/// Wall-clock microseconds spent rendering one second of stereo audio.
fn cpu_micros(stepper: &mut dyn Stepper, mode: &str) -> f64 {
    let n = SR_MAIN as usize;
    let start = Instant::now();
    let mut sink = 0.0f32;
    for i in 0..n {
        let x = tone(i, SR_MAIN, TONE_AMP);
        let (left, right) = stepper.frame(mode, x, x);
        sink += left + right;
    }
    let elapsed = start.elapsed().as_secs_f64() * 1e6;
    // Keep the loop from being optimised away in a release build.
    std::hint::black_box(sink);
    elapsed
}

struct Row {
    mode: String,
    gain_db: f32,
    peak: f32,
    dc: f32,
    thd: f32,
    rate_drift_db: f32,
    centroid_drift: f32,
    switch_excess: f32,
    switch_step_db: f32,
    tail_seconds: f32,
    denormals: usize,
    echo_delta_ms: Option<f32>,
    cpu_micros: Option<f64>,
}

fn db_from_amplitude(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-9).log10()
}

fn measure(target: &Target, with_cpu: bool) -> Vec<Row> {
    let mut rows = Vec::with_capacity(target.modes.len());
    for (index, mode) in target.modes.iter().enumerate() {
        let base = (target.build)(SR_MAIN);
        let mut base = base;
        let rendered = capture(base.as_mut(), mode, SR_MAIN, TONE_AMP, 2.0);
        let reference = stats(&rendered);
        let gain = gain_db(reference.rms, TONE_AMP);
        let centroid_48k = centroid(settled(&rendered), SR_MAIN);
        let distortion = thd(settled(&rendered), SR_MAIN);

        let mut rate_drift = 0.0f32;
        let mut centroid_drift = 0.0f32;
        for rate in SR_COMPARE {
            let mut stepper = (target.build)(rate);
            let rendered = capture(stepper.as_mut(), mode, rate, TONE_AMP, 2.0);
            let rate_gain = gain_db(stats(&rendered).rms, TONE_AMP);
            rate_drift = rate_drift.max((rate_gain - gain).abs());
            let rate_centroid = centroid(settled(&rendered), rate);
            if centroid_48k > 1.0 {
                centroid_drift =
                    centroid_drift.max((rate_centroid - centroid_48k).abs() / centroid_48k);
            }
        }

        // Switch into this mode from whichever mode comes before it, so the
        // measurement covers real transitions rather than a dry start.
        let from = if index == 0 {
            target.modes.get(1).map(String::as_str).unwrap_or(mode)
        } else {
            target.modes[index - 1].as_str()
        };
        let mut switching = (target.build)(SR_MAIN);
        let (steady, at_switch) = switch_step(switching.as_mut(), from, mode);
        let switch_excess = if steady > 1e-6 { at_switch / steady } else { 0.0 };

        let mut ringing = (target.build)(SR_MAIN);
        let (tail_seconds, denormals) = tail(ringing.as_mut(), mode, 1.0, 4.0);

        let cpu_micros = if with_cpu {
            let mut timed = (target.build)(SR_MAIN);
            Some(cpu_micros(timed.as_mut(), mode))
        } else {
            None
        };

        // Compare delay taps only for modes that are designed to produce a
        // discrete echo. A noise generator or pitch shifter may have a large
        // post-impulse sample that is not an echo at all.
        let echo_delta = if target.name == "timemachine"
            && matches!(
                mode.as_str(),
                "delay"
                    | "dual"
                    | "shimmer"
                    | "tape"
                    | "lo-fi"
                    | "freeze"
                    | "cascade"
                    | "ducking"
                    | "ping-pong"
            ) {
            let echo = |rate| echo_ms((target.build)(rate).as_mut(), mode, rate);
            match (echo(SR_MAIN), echo(96_000.0)) {
                (Some(at_48k), Some(at_96k)) => Some((at_96k - at_48k).abs()),
                _ => None,
            }
        } else {
            None
        };

        rows.push(Row {
            mode: mode.clone(),
            gain_db: gain,
            peak: reference.peak,
            dc: reference.dc,
            thd: distortion,
            rate_drift_db: rate_drift,
            centroid_drift,
            switch_excess,
            switch_step_db: db_from_amplitude(at_switch),
            tail_seconds,
            denormals,
            echo_delta_ms: echo_delta,
            cpu_micros,
        });
    }
    rows
}

// ---------------------------------------------------------------------------
// Frequency response / distortion
// ---------------------------------------------------------------------------

/// One band of the measured response: frequency, gain at -12 dBFS in, gain at
/// -1 dBFS in, and the THD at -1 dBFS.
struct Band {
    freq: f32,
    quiet_db: f32,
    loud_db: f32,
    thd: f32,
}

fn response(build: Build, mode: &str, sample_rate: f32, bands: usize) -> Vec<Band> {
    let (low, high) = (40.0f32, 16_000.0f32);
    let seconds = 0.5;
    let n = (seconds * sample_rate) as usize;
    let skip = n / 5;
    (0..bands)
        .map(|band| {
            let freq = (low * (high / low).powf(band as f32 / (bands - 1) as f32))
                .clamp(20.0, sample_rate * 0.45);
            let measure_at = |amplitude: f32| -> (f32, Vec<f32>) {
                let mut stepper = build(sample_rate);
                let rendered: Vec<f32> = (0..n)
                    .map(|i| {
                        let x = amplitude
                            * (std::f32::consts::TAU * freq * i as f32 / sample_rate).sin();
                        let (left, right) = stepper.frame(mode, x, x);
                        0.5 * (left + right)
                    })
                    .collect();
                let rms = stats(&rendered).rms;
                let gain = 20.0 * (rms.max(1e-9) / (amplitude / std::f32::consts::SQRT_2)).log10();
                (gain, rendered[skip..].to_vec())
            };
            let (quiet_db, _) = measure_at(0.25);
            let (loud_db, window) = measure_at(0.9);
            let fundamental = goertzel(&window, freq, sample_rate);
            let harmonics: f32 = (2..=8)
                .map(|h| {
                    let magnitude = goertzel(&window, freq * h as f32, sample_rate);
                    if freq * h as f32 >= sample_rate * 0.5 {
                        0.0
                    } else {
                        magnitude * magnitude
                    }
                })
                .sum();
            let thd = if fundamental > 1e-6 { harmonics.sqrt() / fundamental } else { 0.0 };
            Band { freq, quiet_db, loud_db, thd }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Reporting
// ---------------------------------------------------------------------------

fn flags(row: &Row) -> String {
    let mut notes: Vec<&str> = Vec::new();
    if row.peak >= 0.999 {
        notes.push("peak at ceiling");
    }
    if row.dc.abs() > 0.005 {
        notes.push("DC offset");
    }
    if row.rate_drift_db > 0.5 || row.centroid_drift > 0.15 {
        notes.push("rate-dependent");
    }
    if row.switch_step_db > -40.0 {
        notes.push("switch step");
    }
    if row.echo_delta_ms.is_some_and(|delta| delta > 2.0) {
        notes.push("echo timing");
    }
    notes.join(", ")
}

fn report(with_cpu: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# DSP measurements\n");
    let _ = writeln!(
        out,
        "Generated by `cargo run -p dsp_audit --release{}` on {}. Every row is the \
         box's own per-sample path at its default settings; an input sine at \
         {TONE_HZ:.0} Hz, -6 dBFS stereo (identical on both channels).\n",
        if with_cpu { " -- --cpu" } else { "" },
        today()
    );
    let _ = writeln!(
        out,
        "Column notes: **gain** is output RMS relative to input RMS at the \
         defaults (0 dB = unity, so a big number is a mode that jumps in level \
         when you switch to it); **THD** is harmonics 2–8 over the fundamental; \
         **SR drift** is the largest gain change across 44.1 kHz and 96 kHz; \
         **centroid drift** is the same comparison on spectral centroid (a pure \
         passthrough reads ~4%, so that is the noise floor of the metric); \
         **switch** is the largest sample-to-sample step in the 2 ms after a \
         mode change divided by the largest step in the steady signal, and \
         **switch dBFS** is that step in absolute terms (not a listening test); \
         **echo Δms** compares the strongest post-impulse tap between 48 kHz \
         and 96 kHz, within 2.5 seconds, for discrete delay modes only (a dash \
         means no comparison); **tail** is the time to fall 60 dB after input \
         stops, capped at the four-second observation window; **dens** counts \
         subnormal samples in the measured mono output, not internal state.\n"
    );

    for target in all_targets() {
        let rows = measure(&target, with_cpu);
        let _ = writeln!(out, "## {}\n", target.name);
        if with_cpu {
            let _ = writeln!(
                out,
                "| Mode | Gain dB | Peak | DC | THD | SR drift dB | Centroid drift | Switch | Switch dBFS | Echo Δms | Tail s | Dens | CPU µs/s | Notes |"
            );
            let _ = writeln!(
                out,
                "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |"
            );
        } else {
            let _ = writeln!(
                out,
                "| Mode | Gain dB | Peak | DC | THD | SR drift dB | Centroid drift | Switch | Switch dBFS | Echo Δms | Tail s | Dens | Notes |"
            );
            let _ = writeln!(
                out,
                "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |"
            );
        }
        for row in &rows {
            let cpu = match row.cpu_micros {
                Some(micros) => format!(" | {micros:.1}"),
                None => String::new(),
            };
            let _ = writeln!(
                out,
                "| {} | {:+.2} | {:.3} | {:+.4} | {:.3} | {:.2} | {:.1}% | {:.1}× | {:.1} | {} | {:.2} | {} |{} {} |",
                row.mode,
                row.gain_db,
                row.peak,
                row.dc,
                row.thd,
                row.rate_drift_db,
                100.0 * row.centroid_drift,
                row.switch_excess,
                row.switch_step_db,
                row.echo_delta_ms.map_or_else(|| "—".into(), |delta| format!("{delta:.1}")),
                row.tail_seconds,
                row.denormals,
                cpu,
                flags(row),
            );
        }
        let _ = writeln!(out);
    }
    out
}

fn response_report(target: &Target, mode: &str, sample_rate: f32) -> String {
    let box_name = target.name;
    let bands = response(target.build, mode, sample_rate, 18);
    let mut out = String::new();
    let _ = writeln!(out, "## {box_name} / {mode} — measured response\n");
    let _ = writeln!(
        out,
        "Sine sweep measured band by band at {sample_rate:.0} Hz, default \
         settings. `quiet` is -12 dBFS in, `loud` is -1 dBFS in, so the \
         difference between the two columns is the level dependence of the \
         stage, and THD is measured at the louder one.\n"
    );
    let _ = writeln!(out, "| Hz | quiet dB | loud dB | loud − quiet | THD |");
    let _ = writeln!(out, "| ---: | ---: | ---: | ---: | ---: |");
    for band in &bands {
        let _ = writeln!(
            out,
            "| {:.0} | {:+.2} | {:+.2} | {:+.2} | {:.3} |",
            band.freq,
            band.quiet_db,
            band.loud_db,
            band.loud_db - band.quiet_db,
            band.thd
        );
    }
    out
}

/// Current UTC date as YYYY-MM-DD, so a generated report says when it was
/// measured. Howard Hinnant's civil-from-days, so no date crate is needed.
fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = if month_position < 10 { month_position + 3 } else { month_position - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

#[derive(Debug)]
struct Options {
    cpu: bool,
    output: Option<String>,
    response: Option<(String, String)>,
    rate: Option<f32>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut args = args.into_iter();
    let mut options = Options { cpu: false, output: None, response: None, rate: None };
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .filter(|arg| !arg.is_empty() && !arg.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--cpu" => options.cpu = true,
            "--md" => options.output = Some(value()?),
            "--response" => {
                let spec = value()?;
                let (name, mode) = spec
                    .split_once(':')
                    .filter(|(name, mode)| !name.is_empty() && !mode.is_empty())
                    .ok_or_else(|| "--response requires BOX:MODE".to_owned())?;
                options.response = Some((name.to_owned(), mode.to_owned()));
            }
            "--rate" => {
                options.rate = Some(
                    value()?
                        .parse::<f32>()
                        .ok()
                        .filter(|rate| (8_000.0..=384_000.0).contains(rate))
                        .ok_or_else(|| {
                            "--rate requires a rate from 8000 to 384000 Hz".to_owned()
                        })?,
                );
            }
            "--help" | "-h" => return Ok(None),
            _ => return Err(format!("unknown argument: {flag}")),
        }
    }
    if options.rate.is_some() && options.response.is_none() {
        return Err("--rate is only used with --response".into());
    }
    if options.cpu && options.response.is_some() {
        return Err("--cpu is not used with --response".into());
    }
    Ok(Some(options))
}

fn run(options: Options) -> Result<(), String> {
    let rendered = match options.response {
        Some((name, mode)) => {
            let target = all_targets()
                .into_iter()
                .find(|target| target.name == name)
                .ok_or_else(|| format!("unknown box: {name}"))?;
            if !target.modes.contains(&mode) {
                return Err(format!(
                    "unknown mode {mode} for {name}; expected: {}",
                    target.modes.join(", ")
                ));
            }
            response_report(&target, &mode, options.rate.unwrap_or(SR_MAIN))
        }
        None => report(options.cpu),
    };
    print!("{rendered}");
    if let Some(path) = options.output {
        let path = std::path::Path::new(&path);
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(path, rendered)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    match parse(std::env::args().skip(1)) {
        Ok(None) => {
            println!("dsp_audit [--cpu] [--md PATH] [--response BOX:MODE [--rate HZ]]");
            ExitCode::SUCCESS
        }
        Ok(Some(options)) => match run(options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_malformed_and_unused_options() {
        for args in [
            &["--md"][..],
            &["--md", "--cpu"],
            &["--response", "hallpass"],
            &["--response", "hallpass:"],
            &["--rate", "48000"],
            &["--response", "hallpass:hall", "--rate", "NaN"],
        ] {
            assert!(parse(args.iter().map(|s| s.to_string())).is_err(), "{args:?}");
        }
    }

    #[test]
    fn response_rate_is_parsed() {
        let options = parse(["--response", "hallpass:hall", "--rate", "96000"].map(String::from))
            .unwrap()
            .unwrap();
        assert_eq!(options.rate, Some(96_000.0));
        assert_eq!(options.response, Some(("hallpass".into(), "hall".into())));
    }
}
