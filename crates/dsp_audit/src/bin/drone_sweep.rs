//! Drone sweep: does a mode keep a *tonal* tail going after its input stops?
//!
//! The golden harness measures how long a tail lasts; it cannot tell a decaying
//! reverb from a mode that latches a pitch and holds it. The difference is
//! decay: a tail loses level, a drone does not. This renders a 220 Hz burst
//! followed by two seconds of silence and reports, per box × mode:
//!
//! - `release` — RMS of the first 50 ms after the input stops (the tail's
//!   starting level, which is what a listener hears as the switch-off).
//! - `late` — RMS of the last second of the silent window.
//! - `decay` — `late / release` in dB. A decaying tail is very negative; a
//!   drone sits near 0 dB.
//! - `pitch` / `tonal` — autocorrelation of the late window. A sustained hiss
//!   is not a drone; a sustained *tone* is.
//! - `pitch @220` / `pitch @660` — the steady-state output pitch for two
//!   different inputs. A mode whose output pitch is the same for both is not
//!   tracking the source, it is generating a tone of its own.
//!
//! A mode is flagged when it is still loud, still tonal, and barely decayed.
//! Modes that are supposed to keep sounding (the noise and vinyl generators,
//! the modes whose own retrigger rate or sidebands create periodicity) are
//! listed with the reason instead of flagged.
//!
//! `cargo run -p dsp_audit --release --bin drone_sweep`

use std::fmt::Write as _;

use dsp_audit::targets::{all_targets, Target};

const SAMPLE_RATE: f32 = 48_000.0;
const STIMULUS_SECONDS: f32 = 1.0;
const TAIL_SECONDS: f32 = 2.0;
const TONE_HZ: f32 = 220.0;
const TONE_AMP: f32 = 0.5;
/// Second pitch for the lock test. A mode whose output pitch is the same for
/// both inputs is not tracking the source — it is droning.
const TONE_HZ_HIGH: f32 = 660.0;

/// Modes that are supposed to keep sounding with no input, or are supposed to
/// invent periodicity of their own. Reported, never flagged — but listed here
/// with the reason, so the next reader does not have to re-derive it.
const EXPECTED: &[(&str, &str, &str)] = &[
    ("glitchfab", "vinyl", "crackle and rumble are generators"),
    ("glitchfab", "noise", "the mode is a noise generator"),
    ("glitchfab", "ring-mod", "sidebands land on a shared period, by design"),
    ("glitchfab", "granular", "grains retrigger at a fixed rate"),
    ("glitchfab", "glitch", "slices retrigger at a fixed rate"),
];

fn expectation(box_name: &str, mode: &str) -> Option<&'static str> {
    EXPECTED
        .iter()
        .find(|(role_box, role_mode, _)| *role_box == box_name && *role_mode == mode)
        .map(|(_, _, reason)| *reason)
}

struct Row {
    box_name: &'static str,
    mode: String,
    release: f32,
    late: f32,
    peak_tail: f32,
    decay_db: f32,
    pitch_hz: Option<f32>,
    tonal: f32,
    /// Steady-state output pitch for a 220 Hz and a 660 Hz input.
    pitch_low: Option<f32>,
    pitch_high: Option<f32>,
    tonal_low: f32,
    tonal_high: f32,
}

impl Row {
    /// Still loud, still periodic, and barely down from the release.
    fn drones(&self) -> bool {
        self.late > 1e-3 && self.decay_db > -6.0 && self.tonal > 0.5
    }

    /// The output pitch barely moved while the input pitch tripled: the mode is
    /// generating a tone of its own instead of passing the source's.
    fn pitch_locked(&self) -> bool {
        let (Some(low), Some(high)) = (self.pitch_low, self.pitch_high) else {
            return false;
        };
        self.tonal_low > 0.6
            && self.tonal_high > 0.6
            && low > 0.0
            && (high / low - 1.0).abs() < 0.06
    }
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (energy / samples.len() as f64).sqrt() as f32
}

/// Normalized autocorrelation peak and the pitch it implies.
///
/// The reported lag is the first *local maximum* at least 90% as strong as the
/// global best. The raw argmax reports a multiple of the period (a 660 Hz tone
/// "measuring" 220 Hz); the shortest passing lag reports a fraction of it (a
/// 220 Hz tone "measuring" 236 Hz). A peak does neither.
fn periodicity(window: &[f32], sample_rate: f32) -> (f32, Option<f32>) {
    let norm0: f32 = window.iter().map(|s| s * s).sum();
    if norm0 < 1e-9 {
        return (0.0, None);
    }
    let min_lag = (sample_rate / 1200.0).max(2.0) as usize;
    let max_lag = ((sample_rate / 55.0) as usize).min(window.len() / 2);
    if min_lag >= max_lag {
        return (0.0, None);
    }
    let mut scores = Vec::with_capacity(max_lag - min_lag);
    let mut best = 0.0f32;
    for lag in min_lag..max_lag {
        let mut corr = 0.0f32;
        let mut norm = 0.0f32;
        for i in 0..window.len() - lag {
            corr += window[i] * window[i + lag];
            norm += window[i + lag] * window[i + lag];
        }
        let normalized = corr / (norm0 * norm).max(1e-12).sqrt();
        best = best.max(normalized);
        scores.push(normalized);
    }
    if best <= 0.5 {
        return (best, None);
    }
    let threshold = best * 0.9;
    let mut chosen = None;
    for i in 1..scores.len() - 1 {
        if scores[i] >= threshold && scores[i] >= scores[i - 1] && scores[i] >= scores[i + 1] {
            chosen = Some(min_lag + i);
            break;
        }
    }
    let lag = chosen.unwrap_or_else(|| {
        let index = scores
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(index, _)| index)
            .unwrap_or(0);
        min_lag + index
    });
    (best, (lag > 0).then(|| sample_rate / lag as f32))
}

/// Steady-state pitch of one mode driven by a plain sine: the part a listener
/// would call "the sound", as opposed to the switch-off tail.
fn steady_pitch(target: &Target, mode: &str, input_hz: f32) -> (f32, Option<f32>) {
    let mut stepper = (target.build)(SAMPLE_RATE);
    let len = SAMPLE_RATE as usize;
    let mut out = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    for _ in 0..len {
        phase += std::f32::consts::TAU * input_hz / SAMPLE_RATE;
        if phase > std::f32::consts::TAU {
            phase -= std::f32::consts::TAU;
        }
        let x = TONE_AMP * phase.sin();
        let (left, right) = stepper.frame(mode, x, x);
        out.push(0.5 * (left + right));
    }
    let window = &out[out.len() - (0.3 * SAMPLE_RATE) as usize..];
    periodicity(window, SAMPLE_RATE)
}

fn sweep(target: &Target, mode: &str) -> Row {
    let mut stepper = (target.build)(SAMPLE_RATE);
    let stimulus_len = (STIMULUS_SECONDS * SAMPLE_RATE) as usize;
    let tail_len = (TAIL_SECONDS * SAMPLE_RATE) as usize;

    let mut tail = Vec::with_capacity(tail_len);
    let mut phase = 0.0f32;
    for i in 0..stimulus_len + tail_len {
        let x = if i < stimulus_len {
            phase += std::f32::consts::TAU * TONE_HZ / SAMPLE_RATE;
            if phase > std::f32::consts::TAU {
                phase -= std::f32::consts::TAU;
            }
            TONE_AMP * phase.sin()
        } else {
            0.0
        };
        let (left, right) = stepper.frame(mode, x, x);
        if i >= stimulus_len {
            tail.push(0.5 * (left + right));
        }
    }

    let release_window = &tail[..(0.05 * SAMPLE_RATE) as usize];
    let late_window = &tail[tail.len() - SAMPLE_RATE as usize..];
    let release = rms(release_window);
    let late = rms(late_window);
    let decay_db = 20.0 * (late.max(1e-9) / release.max(1e-9)).log10();
    let peak_tail = tail.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
    let (tonal, pitch_hz) = periodicity(late_window, SAMPLE_RATE);
    let (tonal_low, pitch_low) = steady_pitch(target, mode, TONE_HZ);
    let (tonal_high, pitch_high) = steady_pitch(target, mode, TONE_HZ_HIGH);

    Row {
        box_name: target.name,
        mode: mode.to_string(),
        release,
        late,
        peak_tail,
        decay_db,
        pitch_hz,
        tonal,
        pitch_low,
        pitch_high,
        tonal_low,
        tonal_high,
    }
}

fn main() {
    let mut rows = Vec::new();
    for target in &all_targets() {
        for mode in &target.modes {
            rows.push(sweep(target, mode));
        }
    }

    rows.sort_by(|a, b| b.decay_db.total_cmp(&a.decay_db));

    let mut out = String::new();
    let _ = writeln!(
        out,
        "| Box | Mode | Release | Late | Peak tail | Decay dB | Tail pitch | Tail tonal \
         | Pitch @220 | Pitch @660 | Locked | Drones |"
    );
    let _ = writeln!(
        out,
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |"
    );
    for row in &rows {
        let hz =
            |pitch: Option<f32>| pitch.map_or_else(|| "-".to_string(), |hz| format!("{hz:.1}"));
        let _ = writeln!(
            out,
            "| {} | {} | {:.5} | {:.6} | {:.4} | {:+.1} | {} | {:.2} | {} | {} | {} | {} |",
            row.box_name,
            row.mode,
            row.release,
            row.late,
            row.peak_tail,
            row.decay_db,
            hz(row.pitch_hz),
            row.tonal,
            hz(row.pitch_low),
            hz(row.pitch_high),
            if row.pitch_locked() { "**yes**" } else { "" },
            if row.drones() { "**yes**" } else { "" },
        );
    }
    print!("{out}");

    let droning: Vec<&Row> = rows
        .iter()
        .filter(|row| row.drones() && expectation(row.box_name, &row.mode).is_none())
        .collect();
    let locked: Vec<&Row> = rows
        .iter()
        .filter(|row| row.pitch_locked() && expectation(row.box_name, &row.mode).is_none())
        .collect();
    let expected: Vec<&Row> =
        rows.iter().filter(|row| expectation(row.box_name, &row.mode).is_some()).collect();

    println!();
    if expected.is_empty() {
        println!("Nothing expected to keep sounding.");
    } else {
        println!("Expected (documented, not a defect):");
        for row in &expected {
            println!(
                "  {}/{} — {}",
                row.box_name,
                row.mode,
                expectation(row.box_name, &row.mode).unwrap_or_default()
            );
        }
    }

    println!();
    if droning.is_empty() && locked.is_empty() {
        println!("No mode kept sounding or locked a pitch that should not have.");
    } else {
        for row in &droning {
            println!(
                "DRONES: {}/{} still at {:.5} after 2 s of silence ({} Hz, tonal {:.2})",
                row.box_name,
                row.mode,
                row.late,
                row.pitch_hz.unwrap_or(0.0),
                row.tonal
            );
        }
        for row in &locked {
            println!(
                "LOCKED: {}/{} outputs {:.1} Hz for both a {TONE_HZ:.0} Hz and a \
                 {TONE_HZ_HIGH:.0} Hz input",
                row.box_name,
                row.mode,
                row.pitch_low.unwrap_or_default()
            );
        }
    }
}
