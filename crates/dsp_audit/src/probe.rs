//! The agent audio probe: render every box × mode through the real per-sample
//! path, measure what came out, and leave artifacts a human (or an agent with
//! eyes) can check: WAVs, waveform and spectrogram PNGs, and diagnostic reports.
//!
//! Two render paths are exercised and diffed:
//!
//! - **`frame`** — the golden-harness path (`render::render_frame`), the same
//!   per-sample entry points `Plugin::process` dispatches to.
//! - **`process`** — the real `Plugin::process` with a mock host context and a
//!   real `Buffer`, with the mode selected through the *actual parameter
//!   surface* (`ParamPtr`, exactly as a DAW writes it).
//!
//! Differences can expose processing-path wiring or state differences. The
//! mock host does not exercise the packaged plugin formats.

use std::path::Path;

use std::sync::Arc;

use nice_plug::prelude::*;

// ---------------------------------------------------------------------------
// Mock host
// ---------------------------------------------------------------------------

/// A transport that reports a steady 120 BPM song at `sample_rate`.
fn transport(sample_rate: f32) -> Transport {
    Transport {
        playing: true,
        recording: false,
        preroll_active: Some(false),
        sample_rate,
        tempo: Some(120.0),
        time_sig_numerator: Some(4),
        time_sig_denominator: Some(4),
        pos_samples: Some(0),
        pos_seconds: Some(0.0),
        pos_beats: Some(0.0),
        bar_start_pos_beats: Some(0.0),
        bar_number: Some(0),
        loop_range_samples: None,
        loop_range_seconds: None,
        loop_range_beats: None,
    }
}

/// A `ProcessContext` with no host behind it: events are dropped, transport
/// reports a steady tempo. Enough to drive `Plugin::process` offline.
pub struct MockProcessContext {
    transport: Transport,
}

impl MockProcessContext {
    pub fn new(sample_rate: f32) -> Self {
        Self { transport: transport(sample_rate) }
    }
}

impl<P: Plugin> ProcessContext<P> for MockProcessContext {
    fn plugin_api(&self) -> PluginApi {
        PluginApi::Standalone
    }

    fn execute_background(&self, _task: P::BackgroundTask) {}

    fn execute_gui(&self, _task: P::BackgroundTask) {}

    fn transport(&self) -> &Transport {
        &self.transport
    }

    fn next_event(&mut self) -> Option<PluginNoteEvent<P>> {
        None
    }

    fn try_send_event(
        &mut self,
        _event: PluginNoteEvent<P>,
    ) -> Result<(), (PluginNoteEvent<P>, nice_plug::context::process::SendEventError)> {
        Ok(())
    }

    fn set_latency_samples(&self, _samples: u32) {}

    fn request_restart(&self) {}

    fn set_current_voice_capacity(&self, _capacity: u32) {}
}

// ---------------------------------------------------------------------------
// The real parameter surface, poked the way a host pokes it
// ---------------------------------------------------------------------------

/// Set `id` to a normalized value through the real parameter surface, then
/// snap its smoother — the exact pair of calls a host wrapper makes.
/// Returns false when the id does not exist.
pub fn set_normalized(params: &Arc<dyn Params>, id: &str, value: f32, sample_rate: f32) -> bool {
    for (pid, ptr, _group) in params.param_map() {
        if pid == id {
            unsafe {
                ptr._internal_set_normalized_value(value.clamp(0.0, 1.0));
                ptr._internal_update_smoother(sample_rate, true);
            }
            return true;
        }
    }
    false
}

/// Every parameter id on the box's surface.
pub fn param_ids(params: &Arc<dyn Params>) -> Vec<String> {
    params.param_map().into_iter().map(|(id, _, _)| id).collect()
}

// ---------------------------------------------------------------------------
// Rendering through the real `Plugin::process`
// ---------------------------------------------------------------------------

/// Run one block through `Plugin::process` exactly as a host would: a real
/// `Buffer` over caller-owned channel slices, a mock context, in-place. The
/// work is chunked into 512-sample blocks like a DAW, so block-boundary
/// behavior gets exercised too.
///
/// # Safety
/// `left`/`right` must outlive `plugin`'s use of the buffer (they do: the
/// slices are only touched inside this call) and must not alias each other.
pub fn run_process_block<P: Plugin>(
    plugin: &mut P,
    left: &mut [f32],
    right: &mut [f32],
    sample_rate: f32,
) {
    const BLOCK: usize = 512;
    let total = left.len().min(right.len());
    let mut offset = 0usize;
    while offset < total {
        let end = (offset + BLOCK).min(total);
        let n = end - offset;
        let mut buffer = Buffer::default();
        // SAFETY: the two slices come from distinct allocations and are only
        // reachable through this `Buffer` until `process` returns. `Buffer`
        // keeps no state after drop.
        unsafe {
            buffer.set_slices(n, |slices| {
                slices.clear();
                slices.push(std::slice::from_raw_parts_mut(left.as_mut_ptr().add(offset), n));
                slices.push(std::slice::from_raw_parts_mut(right.as_mut_ptr().add(offset), n));
            });
        }
        let mut aux = AuxiliaryBuffers { inputs: &mut [], outputs: &mut [] };
        let mut ctx = MockProcessContext::new(sample_rate);
        let _status = plugin.process(&mut buffer, &mut aux, &mut ctx);
        offset = end;
    }
}

// ---------------------------------------------------------------------------
// Analysis
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct Analysis {
    pub rms: f32,
    pub peak: f32,
    pub dc: f32,
    pub clipped: usize,
    pub nonfinite: usize,
    /// Dominant periodicity in the steady region (Hz), when there is one.
    pub pitch_hz: Option<f32>,
}

/// Analyze one mono render.
pub fn analyze(samples: &[f32], sample_rate: f32) -> Analysis {
    let mut analysis = Analysis::default();
    if samples.is_empty() {
        return analysis;
    }

    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    for &s in samples {
        if !s.is_finite() {
            analysis.nonfinite += 1;
            continue;
        }
        sum += s as f64;
        sum_sq += (s as f64) * (s as f64);
        peak = peak.max(s.abs());
        if s.abs() >= 0.999 {
            analysis.clipped += 1;
        }
    }
    let finite = (samples.len() - analysis.nonfinite).max(1) as f64;
    analysis.rms = (sum_sq / finite).sqrt() as f32;
    analysis.dc = (sum / finite) as f32;
    analysis.peak = peak;

    analysis.pitch_hz = dominant_pitch(samples, sample_rate);
    analysis
}

/// Dominant pitch by normalized autocorrelation over the loudest window.
/// Returns `None` for noise-like or silent renders.
pub fn dominant_pitch(samples: &[f32], sample_rate: f32) -> Option<f32> {
    const WIN: usize = 4096;
    if samples.len() < WIN * 2 {
        return None;
    }
    // Use the loudest window so a tail-dominated render still reports the tone.
    let mut best_start = 0usize;
    let mut best_energy = 0.0f32;
    for start in (0..samples.len() - WIN).step_by(WIN / 2) {
        let energy: f32 = samples[start..start + WIN].iter().map(|s| s * s).sum();
        if energy > best_energy {
            best_energy = energy;
            best_start = start;
        }
    }
    if best_energy < 1e-8 {
        return None;
    }
    let window = &samples[best_start..best_start + WIN];

    let min_lag = (sample_rate / 1200.0).max(2.0) as usize;
    let max_lag = (sample_rate / 55.0).min(WIN as f32 / 2.0) as usize;
    if min_lag >= max_lag {
        return None;
    }

    let mut best_lag = 0usize;
    let mut best_corr = 0.0f32;
    let mut norm0 = 0.0f32;
    for &s in window {
        norm0 += s * s;
    }
    for lag in min_lag..max_lag {
        let mut corr = 0.0f32;
        let mut norm = 0.0f32;
        for i in 0..WIN - lag {
            corr += window[i] * window[i + lag];
            norm += window[i + lag] * window[i + lag];
        }
        let normalized = corr / (norm0 * norm).max(1e-12).sqrt();
        if normalized > best_corr {
            best_corr = normalized;
            best_lag = lag;
        }
    }
    // Below 0.5 correlation there is no convincing periodicity.
    (best_corr > 0.5 && best_lag > 0).then(|| sample_rate / best_lag as f32)
}

/// Short-time Fourier magnitudes in dB, `frames × bins` (linear frequency).
pub fn spectrogram(samples: &[f32], fft_size: usize, hop: usize) -> Vec<Vec<f32>> {
    let mut frames = Vec::new();
    if samples.len() < fft_size {
        return frames;
    }
    let mut re = vec![0.0f32; fft_size];
    let mut im = vec![0.0f32; fft_size];
    let mut start = 0usize;
    while start + fft_size <= samples.len() {
        for i in 0..fft_size {
            let hann = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (fft_size - 1) as f32).cos();
            re[i] = samples[start + i] * hann;
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let bins = fft_size / 2;
        let mut frame = Vec::with_capacity(bins);
        for k in 0..bins {
            let mag = (re[k] * re[k] + im[k] * im[k]).sqrt();
            frame.push((20.0 * mag.max(1e-10).log10()).clamp(-100.0, 0.0));
        }
        frames.push(frame);
        start += hop;
    }
    frames
}

/// In-place iterative radix-2 FFT.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (w_re, w_im) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cur_re, mut cur_im) = (1.0f32, 0.0f32);
            for offset in 0..len / 2 {
                let (u_re, u_im) = (re[start + offset], im[start + offset]);
                let (v_re, v_im) = (
                    re[start + offset + len / 2] * cur_re - im[start + offset + len / 2] * cur_im,
                    re[start + offset + len / 2] * cur_im + im[start + offset + len / 2] * cur_re,
                );
                re[start + offset] = u_re + v_re;
                im[start + offset] = u_im + v_im;
                re[start + offset + len / 2] = u_re - v_re;
                im[start + offset + len / 2] = u_im - v_im;
                let (n_re, n_im) = (cur_re * w_re - cur_im * w_im, cur_re * w_im + cur_im * w_re);
                cur_re = n_re;
                cur_im = n_im;
            }
        }
        len <<= 1;
    }
}

// ---------------------------------------------------------------------------
// Images (hand-rolled PNG, same trick as `ui_shots`: filter-0 rows + miniz)
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct RgbaImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    fn new(width: usize, height: usize) -> Self {
        Self { width, height, pixels: vec![0; width * height * 4] }
    }

    fn put(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8) {
        let i = (y * self.width + x) * 4;
        self.pixels[i] = r;
        self.pixels[i + 1] = g;
        self.pixels[i + 2] = b;
        self.pixels[i + 3] = 255;
    }
}

/// Waveform min/max envelope on a dark background.
pub fn waveform_image(samples: &[f32], width: usize, height: usize) -> RgbaImage {
    let mut image = RgbaImage::new(width, height);
    for x in 0..width {
        let start = x * samples.len() / width;
        let end = ((x + 1) * samples.len() / width).max(start + 1).min(samples.len());
        let mut lo = 0.0f32;
        let mut hi = 0.0f32;
        for &s in &samples[start..end] {
            lo = lo.min(s);
            hi = hi.max(s);
        }
        let mid = height / 2;
        let y_hi = ((0.5 - hi.clamp(-1.0, 1.0) * 0.5) * (height - 1) as f32) as usize;
        let y_lo = ((0.5 - lo.clamp(-1.0, 1.0) * 0.5) * (height - 1) as f32) as usize;
        for y in y_hi.min(mid)..=y_lo.max(mid) {
            image.put(x, y, 80, 220, 255);
        }
    }
    image
}

/// Spectrogram (log frequency, dB → brightness) on a dark background.
pub fn spectrogram_image(
    frames: &[Vec<f32>],
    sample_rate: f32,
    width: usize,
    height: usize,
) -> RgbaImage {
    let mut image = RgbaImage::new(width, height);
    if frames.is_empty() {
        return image;
    }
    let bins = frames[0].len();
    let f_min = 40.0f32;
    let f_max = sample_rate * 0.5;
    let log_min = f_min.log2();
    let log_max = f_max.max(f_min * 2.0).log2();
    for x in 0..width {
        let frame = &frames[x * frames.len() / width];
        for y in 0..height {
            // y = 0 is the top of the image = the top of the spectrum.
            let frac = 1.0 - y as f32 / (height - 1).max(1) as f32;
            let freq = 2f32.powf(log_min + frac * (log_max - log_min));
            let bin = ((freq / (sample_rate * 0.5)) * bins as f32) as usize;
            let db = frame.get(bin.min(bins - 1)).copied().unwrap_or(-100.0);
            let v = ((db + 100.0) / 100.0).clamp(0.0, 1.0);
            let (r, g, b) = if v < 0.5 {
                let t = v * 2.0;
                ((t * 60.0) as u8, (t * 20.0) as u8, (30.0 + t * 120.0) as u8)
            } else {
                let t = (v - 0.5) * 2.0;
                ((60.0 + t * 195.0) as u8, (20.0 + t * 220.0) as u8, (150.0 + t * 105.0) as u8)
            };
            image.put(x, y, r, g, b);
        }
    }
    image
}

/// Write 8-bit RGBA as a PNG: filter-0 rows, zlib-deflate, CRC'd chunks.
pub fn write_png(path: &Path, image: &RgbaImage) -> std::io::Result<()> {
    use std::io::Write as _;

    let stride = image.width * 4;
    let mut filtered = Vec::with_capacity(image.height * (stride + 1));
    for row in image.pixels.chunks_exact(stride) {
        filtered.push(0u8);
        filtered.extend_from_slice(row);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 6);

    let mut out = Vec::with_capacity(compressed.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(image.width as u32).to_be_bytes());
    header.extend_from_slice(&(image.height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, deflate, no interlace
    write_chunk(&mut out, b"IHDR", &header);
    write_chunk(&mut out, b"IDAT", &compressed);
    write_chunk(&mut out, b"IEND", &[]);

    let mut file = std::fs::File::create(path)?;
    file.write_all(&out)
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Crc32::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finish().to_be_bytes());
}

struct Crc32(u32);

impl Crc32 {
    fn new() -> Self {
        Self(0xFFFF_FFFF)
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            let mut c = (self.0 ^ byte as u32) & 0xFF;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            self.0 = c ^ (self.0 >> 8);
        }
    }

    fn finish(self) -> u32 {
        self.0 ^ 0xFFFF_FFFF
    }
}

// ---------------------------------------------------------------------------
// Stimuli
// ---------------------------------------------------------------------------

/// Deterministic stimuli shared with the golden harness naming.
pub fn stimulus(name: &str, sample_rate: f32, seconds: f32) -> Vec<f32> {
    let n = (seconds * sample_rate) as usize;
    match name {
        "impulse" => {
            let mut s = vec![0.0f32; n];
            s[0] = 1.0;
            s
        }
        "sine220" => (0..n)
            .map(|i| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sample_rate).sin())
            .collect(),
        "burst" => {
            // 0.5 s of 220 Hz, then silence: runaway feedback glows here.
            (0..n)
                .map(|i| {
                    if i < (0.5 * sample_rate) as usize {
                        0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sample_rate).sin()
                    } else {
                        0.0
                    }
                })
                .collect()
        }
        "sweep" => {
            let (f0, f1) = (40.0f32, 12_000.0f32);
            let mut phase = 0.0f32;
            (0..n)
                .map(|i| {
                    let t = i as f32 / n as f32;
                    let freq = f0 * (f1 / f0).powf(t);
                    phase += std::f32::consts::TAU * freq / sample_rate;
                    0.5 * phase.sin()
                })
                .collect()
        }
        "pluck" => {
            // Harmonic stack with exponential decay: musical-ish, rich.
            (0..n)
                .map(|i| {
                    let t = i as f32 / sample_rate;
                    let env = (-3.0 * t).exp();
                    let mut s = 0.0;
                    for (h, amp) in [(1.0, 1.0), (2.0, 0.5), (3.0, 0.33), (4.0, 0.25)] {
                        s += amp * (std::f32::consts::TAU * 220.0 * h * t).sin();
                    }
                    0.25 * env * s
                })
                .collect()
        }
        _ => panic!("unknown stimulus: {name}"),
    }
}

/// Stereo input with shared bass and different upper partials on each side.
/// The level step also exercises dynamics and level-dependent effects.
pub fn stereo_stimulus(sample_rate: f32, seconds: f32) -> (Vec<f32>, Vec<f32>) {
    let frames = (sample_rate * seconds) as usize;
    (0..frames)
        .map(|i| {
            let t = i as f64 / sample_rate as f64;
            let sine = |hz: f64| (std::f64::consts::TAU * hz * t).sin() as f32;
            let level = if i < frames / 3 { 0.12 } else { 1.0 };
            let mid = 0.29 * sine(173.0);
            (
                level * (mid + 0.17 * sine(3_071.0) + 0.11 * sine(6_013.0)),
                level * (mid + 0.17 * sine(2_473.0) + 0.11 * sine(5_231.0)),
            )
        })
        .unzip()
}

// ---------------------------------------------------------------------------
// The probe itself
// ---------------------------------------------------------------------------

pub struct ModeReport {
    pub box_name: String,
    pub mode: String,
    pub stimulus: String,
    pub analysis: Analysis,
    /// Largest sample-for-sample difference between the `frame` and `process`
    /// render paths at identical settings.
    pub path_diff: Option<f32>,
    /// Time from input end to last audible sample, for impulse and burst.
    pub tail_seconds: Option<f32>,
}

impl ModeReport {
    /// One-line verdict: what a reader should look at first.
    pub fn verdict(&self) -> Option<String> {
        let mut problems = Vec::new();
        if self.analysis.nonfinite > 0 {
            problems.push(format!("{} non-finite samples", self.analysis.nonfinite));
        }
        if self.stimulus != "impulse" && self.analysis.rms < 1e-5 {
            problems.push("SILENT".to_string());
        }
        if self.analysis.clipped > 0 {
            problems.push(format!("{} near-full-scale samples", self.analysis.clipped));
        }
        match self.path_diff {
            None => problems.push("could not select process mode".into()),
            Some(diff) if diff > 1e-5 => {
                problems.push(format!("process/frame paths disagree by {diff:.2e}"));
            }
            _ => {}
        }
        (!problems.is_empty()).then(|| problems.join("; "))
    }
}

/// Render one (box, mode, stimulus) through both paths and analyze. Each path
/// gets a **fresh** box instance — delay lines and filter state must never
/// carry one render's tail into the next comparison.
pub fn probe_one(
    build: &crate::targets::Build,
    box_name: &str,
    mode: &str,
    stimulus_name: &str,
    sample_rate: f32,
    seconds: f32,
) -> (ModeReport, Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = if stimulus_name == "stereo" {
        stereo_stimulus(sample_rate, seconds)
    } else {
        let mono = stimulus(stimulus_name, sample_rate, seconds);
        (mono.clone(), mono)
    };
    let mut golden = (build)(sample_rate);
    let frames: Vec<_> = left.iter().zip(&right).map(|(&l, &r)| golden.frame(mode, l, r)).collect();
    let mut host = (build)(sample_rate);
    let path_diff = host.select_mode_param(mode).then(|| {
        host.process_block(&mut left, &mut right);
        frames.iter().zip(left.iter().zip(&right)).fold(0.0f32, |worst, (&(fl, fr), (&l, &r))| {
            if [fl, fr, l, r].into_iter().all(f32::is_finite) {
                worst.max((fl - l).abs()).max((fr - r).abs())
            } else {
                f32::INFINITY
            }
        })
    });
    let mut analysis = analyze(&left, sample_rate);
    let right_analysis = analyze(&right, sample_rate);
    analysis.rms = ((analysis.rms.powi(2) + right_analysis.rms.powi(2)) * 0.5).sqrt();
    analysis.peak = analysis.peak.max(right_analysis.peak);
    if right_analysis.dc.abs() > analysis.dc.abs() {
        analysis.dc = right_analysis.dc;
    }
    analysis.nonfinite += right_analysis.nonfinite;
    analysis.clipped += right_analysis.clipped;
    let tail_seconds = match stimulus_name {
        "impulse" => Some(1),
        "burst" => Some((0.5 * sample_rate) as usize),
        _ => None,
    }
    .map(|end| {
        let floor = (analysis.peak * 0.001).max(1e-6);
        let last = left
            .iter()
            .zip(&right)
            .rposition(|(&l, &r)| [l, r].into_iter().any(|s| s.is_finite() && s.abs() >= floor));
        last.map_or(0.0, |i| (i + 1).saturating_sub(end) as f32 / sample_rate)
    });
    let report = ModeReport {
        box_name: box_name.to_string(),
        mode: mode.to_string(),
        stimulus: stimulus_name.to_string(),
        analysis,
        path_diff,
        tail_seconds,
    };
    (report, left, right)
}

/// One phase of the latch test: a label and what came out of it.
pub struct LatchPhase {
    pub label: String,
    pub rms: f32,
    pub peak: f32,
    pub nonfinite: usize,
}

/// Verify recovery after a single NaN, after a mode round trip and, for
/// TimeMachine, after sustained maximum Shimmer feedback.
pub fn latch_test(
    build: &crate::targets::Build,
    sample_rate: f32,
    modes: &[String],
) -> Vec<LatchPhase> {
    let primary = &modes[0];
    let other = modes.get(1).unwrap_or(primary);
    let mut phases = Vec::new();
    let mut stepper = (build)(sample_rate);
    let render = |stepper: &mut Box<dyn crate::targets::Stepper>,
                  label: &str,
                  seconds: f32,
                  poison: bool| {
        let mut left = stimulus("sine220", sample_rate, seconds);
        let mut right = left.clone();
        if poison {
            let midway = left.len() / 2;
            left[midway] = f32::NAN;
        }
        stepper.process_block(&mut left, &mut right);
        let l = analyze(&left, sample_rate);
        let r = analyze(&right, sample_rate);
        LatchPhase {
            label: label.into(),
            rms: l.rms.min(r.rms),
            peak: l.peak.max(r.peak),
            nonfinite: l.nonfinite + r.nonfinite,
        }
    };
    assert!(stepper.select_mode_param(primary));
    phases.push(render(&mut stepper, "baseline", 1.0, false));
    // Score recovery separately so pre-injection energy cannot hide a mute.
    phases.push(render(&mut stepper, "NaN injection", 1.0, true));
    phases.push(render(&mut stepper, "after NaN", 1.0, false));
    assert!(stepper.select_mode_param(other));
    phases.push(render(&mut stepper, "alternate mode", 1.0, false));
    assert!(stepper.select_mode_param(primary));
    phases.push(render(&mut stepper, "after mode switch", 1.0, false));
    if let Some(shimmer) = modes.iter().find(|mode| *mode == "shimmer") {
        assert!(stepper.select_mode_param(shimmer));
        let surface = stepper.params();
        assert!(set_normalized(&surface, "feedback", 1.0, sample_rate));
        assert!(set_normalized(&surface, "shimmer", 1.0, sample_rate));
        phases.push(render(&mut stepper, "maxed feedback + shimmer", 3.0, false));
        assert!(stepper.select_mode_param(primary));
        phases.push(render(&mut stepper, "after shimmer stress", 1.0, false));
    }
    phases
}

/// One sweep position, measured on the actual stereo process output.
pub struct SweepRow {
    pub normalized: f32,
    pub rms: f32,
    pub peak: f32,
    pub nonfinite: usize,
    pub near_full_scale: usize,
    pub side_rms: f32,
    pub difference_rms: f32,
    pub treble_proxy: f32,
}

/// Render each position on a fresh box. Report waveform distance from the
/// minimum position, not just RMS span: phase and stereo changes matter too.
pub fn sweep_param(
    build: &crate::targets::Build,
    mode: &str,
    param_id: &str,
    sample_rate: f32,
) -> Result<Vec<SweepRow>, String> {
    let input = stereo_stimulus(sample_rate, 2.5);
    let mut rows = Vec::new();
    let mut baseline = None;
    for position in [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
        let mut stepper = (build)(sample_rate);
        if !stepper.select_mode_param(mode) {
            return Err(format!("cannot select mode {mode}"));
        }
        if !set_normalized(&stepper.params(), param_id, position, sample_rate) {
            return Err(format!("unknown parameter {param_id}"));
        }
        let (mut left, mut right) = input.clone();
        stepper.process_block(&mut left, &mut right);
        let (ref_left, ref_right) = baseline.get_or_insert_with(|| (left.clone(), right.clone()));
        let mut row = SweepRow {
            normalized: position,
            rms: 0.0,
            peak: 0.0,
            nonfinite: 0,
            near_full_scale: 0,
            side_rms: 0.0,
            difference_rms: 0.0,
            treble_proxy: 0.0,
        };
        let (mut total, mut side, mut diff, mut treble) = (0.0f64, 0.0, 0.0, 0.0);
        let mut previous = [0.0; 2];
        for ((&l, &r), (&bl, &br)) in left.iter().zip(&right).zip(ref_left.iter().zip(&*ref_right))
        {
            let mut frame = [0.0; 2];
            for (ch, (sample, reference)) in [(l, bl), (r, br)].into_iter().enumerate() {
                if !sample.is_finite() {
                    row.nonfinite += 1;
                    continue;
                }
                frame[ch] = sample as f64;
                row.peak = row.peak.max(sample.abs());
                row.near_full_scale += usize::from(sample.abs() >= 0.999);
                total += frame[ch].powi(2);
                treble += (frame[ch] - previous[ch]).powi(2);
                if reference.is_finite() {
                    diff += (frame[ch] - reference as f64).powi(2);
                }
            }
            side += ((frame[0] - frame[1]) * 0.5).powi(2);
            previous = frame;
        }
        let frames = left.len().max(1) as f64;
        row.rms = (total / (2.0 * frames)).sqrt() as f32;
        row.side_rms = (side / frames).sqrt() as f32;
        row.difference_rms = (diff / (2.0 * frames)).sqrt() as f32;
        row.treble_proxy = (treble / (2.0 * frames)).sqrt() as f32;
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::all_targets;

    #[test]
    fn all_boxes_recover_from_nonfinite_host_input() {
        for target in all_targets() {
            let phases = latch_test(&target.build, 44_100.0, &target.modes);
            let baseline = phases[0].rms;
            assert!(baseline > 1e-4, "{} baseline muted", target.name);
            for phase in phases {
                assert_eq!(phase.nonfinite, 0, "{}: {}", target.name, phase.label);
                if phase.label.starts_with("after ") {
                    assert!(phase.rms > baseline * 0.1, "{}: {}", target.name, phase.label);
                }
            }
        }
    }

    #[test]
    fn sweep_distinguishes_real_responses_from_inactive_controls() {
        let targets = all_targets();
        let sweep = |name, mode, id| {
            let target = targets.iter().find(|target| target.name == name).unwrap();
            sweep_param(&target.build, mode, id, 16_000.0).unwrap()
        };
        let tone = sweep("dirtbox", "boost", "tone");
        assert!(tone.last().unwrap().difference_rms > 1e-3);
        assert!(tone.last().unwrap().treble_proxy > tone[0].treble_proxy);
        let center = sweep("utilstrip", "m-s", "center");
        assert!(center[0].rms > 1e-3 && center[0].side_rms > 1e-3);
        assert!(center.last().unwrap().difference_rms > 1e-3);
        let crush = sweep("glitchfab", "bitcrush", "crush");
        assert!(crush.iter().all(|row| row.difference_rms == 0.0));
        let bits = sweep("glitchfab", "bitcrush", "bits");
        assert!(bits.last().unwrap().difference_rms > 1e-3);
    }
}
