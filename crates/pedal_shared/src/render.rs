//! Deterministic render-harness signals and feature analysis for the
//! multi-effect boxes (AGENTS.md, "Multifx boxes"): fixed stimuli through a
//! box's modes, a feature JSON per box, and tolerance comparison — so DSP
//! regressions surface as named feature drift instead of needing ears.
//!
//! Each box keeps a thin `src/render.rs` (its mode keys + how to construct
//! itself), a `<crate>_goldens` bin, and a `tests/render_harness.rs` gate.
//! Regenerate goldens in the debug profile (what the tests use):
//! `cargo run -p <box> --bin <box>_goldens`

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Sample rate every harness render runs at.
pub const SAMPLE_RATE: f32 = 48_000.0;
/// Length of the stimulus in seconds.
pub const INPUT_SECONDS: f32 = 1.0;
/// Silent run-in after the stimulus, so tail/decay has room to be measured.
pub const TAIL_SECONDS: f32 = 0.5;

/// The four deterministic stimuli from the plan.
pub const SIGNAL_NAMES: [&str; 4] = ["sine220", "noise", "impulse", "sweep"];

/// Bump when the feature set or stimulus definitions change — goldens from
/// an older version must be regenerated, not silently compared.
pub const GOLDEN_VERSION: u32 = 1;

/// Keyed features for one (mode, signal) render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Features {
    /// RMS level over the stimulus region.
    pub rms: f32,
    /// Peak absolute sample over the stimulus region.
    pub peak: f32,
    /// Mean sample (DC offset) over the stimulus region.
    pub dc: f32,
    /// Magnitude-weighted mean frequency (Hz) over the stimulus region.
    pub spectral_centroid: f32,
    /// Harmonic distortion over the fundamental, sine stimulus only,
    /// 0.0 for the other signals.
    pub thd: f32,
    /// Seconds from stimulus end to the last output above -40 dB of the
    /// loudest tail sample (falling back to the stimulus-region peak when
    /// the tail is silent, so a dry passthrough still reads 0); capped at
    /// the tail window length.
    pub tail_seconds: f32,
}

/// On-disk shape of a box's `tests/golden/features.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldenFile {
    pub version: u32,
    pub sample_rate: f32,
    pub input_seconds: f32,
    pub tail_seconds: f32,
    /// `"<mode key>.<signal>"` → features, e.g. `"metal.sine220"`.
    pub entries: BTreeMap<String, Features>,
}

/// Where a box's committed goldens live: `<manifest dir>/tests/golden/features.json`.
pub fn golden_path(manifest_dir: impl AsRef<Path>) -> PathBuf {
    manifest_dir.as_ref().join("tests/golden/features.json")
}

/// Deterministic stimulus by name.
pub fn generate(signal: &str, len: usize, sample_rate: f32) -> Vec<f32> {
    match signal {
        "sine220" => (0..len)
            .map(|i| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sample_rate).sin())
            .collect(),
        "noise" => {
            // xorshift32 with a fixed seed: same stream on every machine,
            // every run, forever.
            let mut state: u32 = 0x9E37_79B9;
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as f32 / u32::MAX as f32 - 0.5
                })
                .collect()
        }
        "impulse" => {
            let mut out = vec![0.0; len];
            if let Some(first) = out.first_mut() {
                *first = 1.0;
            }
            out
        }
        "sweep" => {
            // Exponential 100 Hz -> 16 kHz, phase accumulated and wrapped to
            // keep f32 precision (and results) stable.
            let mut phase = 0.0f32;
            let (f0, f1) = (100.0f32, 16_000.0f32);
            (0..len)
                .map(|i| {
                    let t = i as f32 / len as f32;
                    let freq = f0 * (f1 / f0).powf(t);
                    phase += std::f32::consts::TAU * freq / sample_rate;
                    if phase > std::f32::consts::TAU {
                        phase -= std::f32::consts::TAU;
                    }
                    0.5 * phase.sin()
                })
                .collect()
        }
        other => panic!("unknown harness signal: {other}"),
    }
}

/// The stimulus followed by `TAIL_SECONDS` of silence — feed the whole thing
/// to a mode so tail/decay is measurable.
pub fn stimulus_with_tail(input: &[f32]) -> Vec<f32> {
    let tail_len = (TAIL_SECONDS * SAMPLE_RATE) as usize;
    input.iter().copied().chain(std::iter::repeat_n(0.0, tail_len)).collect()
}

/// Compute the feature set for one render. `input_len` marks the end of the
/// stimulus region; everything after it is tail.
pub fn analyze(rendered: &[f32], input_len: usize, signal: &str, sample_rate: f32) -> Features {
    let region = &rendered[..input_len.min(rendered.len())];

    let rms = {
        let energy: f32 = region.iter().map(|s| s * s).sum();
        (energy / region.len().max(1) as f32).sqrt()
    };
    let peak = region.iter().fold(0.0f32, |max, s| max.max(s.abs()));
    let dc = region.iter().sum::<f32>() / region.len().max(1) as f32;

    // Analysis window: the first 8192 samples of the stimulus (37 cycles of
    // 220 Hz at 48 kHz is plenty for the Goertzel magnitudes below).
    let window = &region[..region.len().min(8_192)];

    let spectral_centroid = {
        let bands = 32;
        let (f_lo, f_hi) = (40.0f32, 16_000.0f32);
        let mut weighted = 0.0f64;
        let mut total = 0.0f64;
        for band in 0..bands {
            let freq = f_lo * (f_hi / f_lo).powf(band as f32 / (bands - 1) as f32);
            let magnitude = goertzel_magnitude(window, freq, sample_rate) as f64;
            weighted += freq as f64 * magnitude;
            total += magnitude;
        }
        if total > f64::EPSILON {
            (weighted / total) as f32
        } else {
            0.0
        }
    };

    let thd = if signal == "sine220" {
        let fundamental = goertzel_magnitude(window, 220.0, sample_rate);
        if fundamental > 1e-6 {
            let harmonics: f32 = (2..=5)
                .map(|h| {
                    let mag = goertzel_magnitude(window, 220.0 * h as f32, sample_rate);
                    mag * mag
                })
                .sum();
            (harmonics.sqrt() / fundamental).min(100.0)
        } else {
            0.0
        }
    } else {
        0.0
    };

    let tail_seconds = {
        let tail = &rendered[input_len.min(rendered.len())..];
        // Reference the decay to the tail's own loudest sample: a dry
        // impulse in the stimulus otherwise dwarfs every reverb tail and
        // the metric collapses to zero. Silent tails fall back to the
        // stimulus peak so a pure passthrough still reads 0.
        let tail_peak = tail.iter().fold(0.0f32, |max, s| max.max(s.abs()));
        let reference = if tail_peak > 0.0 { tail_peak } else { peak };
        let threshold = reference * 0.01; // -40 dB
        let block = ((0.010 * sample_rate) as usize).max(1); // 10 ms blocks
                                                             // The tail runs until the LAST block above the floor: sparse
                                                             // echoes have silent gaps between repeats, so "first block below"
                                                             // would measure the gap instead of how long the echoes persist.
        let mut tail_len = 0;
        for (block_idx, chunk) in tail.chunks(block).enumerate() {
            let block_peak = chunk.iter().fold(0.0f32, |max, s| max.max(s.abs()));
            if block_peak >= threshold {
                tail_len = (block_idx + 1) * block;
            }
        }
        tail_len as f32 / sample_rate
    };

    Features { rms, peak, dc, spectral_centroid, thd, tail_seconds }
}

/// Goertzel-style single-frequency magnitude (no trig per sample).
fn goertzel_magnitude(window: &[f32], freq: f32, sample_rate: f32) -> f32 {
    let coeff = 2.0 * (std::f32::consts::TAU * freq / sample_rate).cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &sample in window {
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0).sqrt()
}

/// Render every (mode, signal) pair at fixed settings. `render` maps a mode
/// key plus one stimulus (no tail) to the box's output; pad with
/// [`stimulus_with_tail`] inside it so tails are measurable.
pub fn render_all<K: AsRef<str>, F>(mode_keys: &[K], render: F) -> BTreeMap<String, Features>
where
    F: Fn(&str, &[f32]) -> Vec<f32>,
{
    let input_len = (INPUT_SECONDS * SAMPLE_RATE) as usize;
    let mut out = BTreeMap::new();
    for mode_key in mode_keys {
        let mode_key = mode_key.as_ref();
        for signal in SIGNAL_NAMES {
            let input = generate(signal, input_len, SAMPLE_RATE);
            let rendered = render(mode_key, &input);
            out.insert(
                format!("{mode_key}.{signal}"),
                analyze(&rendered, input_len, signal, SAMPLE_RATE),
            );
        }
    }
    out
}

/// Build the on-disk golden wrapper around finished entries.
pub fn golden_file(entries: BTreeMap<String, Features>) -> GoldenFile {
    GoldenFile {
        version: GOLDEN_VERSION,
        sample_rate: SAMPLE_RATE,
        input_seconds: INPUT_SECONDS,
        tail_seconds: TAIL_SECONDS,
        entries,
    }
}

/// Compare one actual feature set against its golden within tolerance;
/// returns human-readable mismatches (empty = pass). Non-finite values
/// always fail.
pub fn compare(key: &str, expected: &Features, actual: &Features) -> Vec<String> {
    let mut problems = Vec::new();
    let mut check = |field: &str, expected: f32, actual: f32, rel: f32, abs: f32| {
        if !actual.is_finite() {
            problems.push(format!("{key}.{field}: actual is not finite ({actual})"));
            return;
        }
        let tolerance = expected.abs() * rel + abs;
        if (actual - expected).abs() > tolerance {
            problems.push(format!(
                "{key}.{field}: {actual} vs golden {expected} (tolerance {tolerance})"
            ));
        }
    };

    check("rms", expected.rms, actual.rms, 0.01, 1e-4);
    check("peak", expected.peak, actual.peak, 0.01, 1e-4);
    check("dc", expected.dc, actual.dc, 0.0, 2e-4);
    check("spectral_centroid", expected.spectral_centroid, actual.spectral_centroid, 0.02, 10.0);
    check("thd", expected.thd, actual.thd, 0.05, 2e-3);
    check("tail_seconds", expected.tail_seconds, actual.tail_seconds, 0.0, 0.02);

    problems
}

/// Full golden check: config fields, key sets, and per-feature tolerances.
/// Returns human-readable problems; empty = pass.
pub fn golden_problems(golden: &GoldenFile, actual: &BTreeMap<String, Features>) -> Vec<String> {
    let mut problems = Vec::new();
    if golden.version != GOLDEN_VERSION {
        problems.push(format!(
            "golden format version {} != {GOLDEN_VERSION} — regenerate and review the diff",
            golden.version
        ));
    }
    if golden.sample_rate != SAMPLE_RATE {
        problems.push(format!("golden sample_rate {} != {SAMPLE_RATE}", golden.sample_rate));
    }
    if golden.input_seconds != INPUT_SECONDS || golden.tail_seconds != TAIL_SECONDS {
        problems.push(format!(
            "golden stimulus window {}/{}s != {INPUT_SECONDS}/{TAIL_SECONDS}s",
            golden.input_seconds, golden.tail_seconds
        ));
    }
    for (key, expected) in &golden.entries {
        match actual.get(key) {
            None => problems.push(format!("{key}: in golden but no longer produced")),
            Some(features) => problems.extend(compare(key, expected, features)),
        }
    }
    for key in actual.keys() {
        if !golden.entries.contains_key(key) {
            problems.push(format!("{key}: rendered but missing from golden"));
        }
    }
    problems
}

/// Load a box's golden file, with an actionable error when it is missing
/// or corrupt.
pub fn load_golden(path: &Path) -> Result<GoldenFile, String> {
    let raw = fs::read_to_string(path).map_err(|error| {
        format!(
            "golden file missing at {} ({error}) — run \
             `cargo run -p <box> --bin <box>_goldens`",
            path.display()
        )
    })?;
    serde_json::from_str(&raw)
        .map_err(|error| format!("golden file {} is not valid JSON: {error}", path.display()))
}

/// Write a box's golden file (creating `tests/golden/` as needed).
pub fn save_golden(path: &Path, golden: &GoldenFile) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(golden).expect("golden serializes");
    fs::write(path, json)
}

/// Minimal 16-bit PCM mono WAV writer — enough to eyeball a render in any
/// audio app; the goldens themselves are the feature JSON, not these files.
pub fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut file = fs::File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?; // PCM
    file.write_all(&1u16.to_le_bytes())?; // mono
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&(sample_rate * 2).to_le_bytes())?; // byte rate
    file.write_all(&2u16.to_le_bytes())?; // block align
    file.write_all(&16u16.to_le_bytes())?; // bits per sample
    file.write_all(b"data")?;
    file.write_all(&data_len.to_le_bytes())?;
    for &sample in samples {
        let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        file.write_all(&pcm.to_le_bytes())?;
    }
    Ok(())
}

/// Dump one WAV per (mode, signal) into `dir` for listening checks.
pub fn write_wavs<K: AsRef<str>, F>(dir: &Path, mode_keys: &[K], render: F) -> io::Result<()>
where
    F: Fn(&str, &[f32]) -> Vec<f32>,
{
    fs::create_dir_all(dir)?;
    let input_len = (INPUT_SECONDS * SAMPLE_RATE) as usize;
    for mode_key in mode_keys {
        let mode_key = mode_key.as_ref();
        for signal in SIGNAL_NAMES {
            let input = generate(signal, input_len, SAMPLE_RATE);
            let rendered = render(mode_key, &input);
            let file = dir.join(format!("{mode_key}_{signal}.wav"));
            write_wav(&file, &rendered, SAMPLE_RATE as u32)?;
        }
    }
    Ok(())
}

/// `--wavs [dir]` (default `target/render_wavs`) — the render_goldens bin's
/// only argument. Returns `None` when the flag is absent; exits 2 on
/// anything else.
pub fn wavs_dir_from_args() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut dir = None;
    for (idx, arg) in args.iter().enumerate() {
        match arg.as_str() {
            "--wavs" => {
                dir = Some(
                    args.get(idx + 1)
                        .cloned()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("target/render_wavs")),
                );
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }
    dir
}
