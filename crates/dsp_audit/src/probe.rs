//! The agent audio probe: render every box × mode through the real per-sample
//! path, measure what came out, and leave artifacts a human (or an agent with
//! eyes) can check — WAVs to listen to, waveform + spectrogram PNGs to look at,
//! and a verdict report that flags the usual DSP crimes.
//!
//! Two render paths are exercised and diffed:
//!
//! - **`frame`** — the golden-harness path (`render::render_frame`), the same
//!   per-sample entry points `Plugin::process` dispatches to.
//! - **`process`** — the real `Plugin::process` with a mock host context and a
//!   real `Buffer`, with the mode selected through the *actual parameter
//!   surface* (`ParamPtr`, exactly as a DAW writes it).
//!
//! If those two disagree sample-for-sample, the box's `process()` wiring is
//! lying about what the editor shows — that class of bug is invisible to the
//! golden harness by construction.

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

/// Set a parameter from its display string (mode labels, note values, ...).
pub fn set_from_string(params: &Arc<dyn Params>, id: &str, shown: &str) -> bool {
    for (pid, ptr, _group) in params.param_map() {
        if pid == id {
            let Some(normalized) = (unsafe { ptr.string_to_normalized_value(shown) }) else {
                return false;
            };
            let sample_rate = 48_000.0;
            unsafe {
                ptr._internal_set_normalized_value(normalized);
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
    /// Seconds of tail after the stimulus before output drops below -60 dBFS
    /// of the render's peak.
    pub tail_seconds: f32,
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

    // Tail: last sample above -60 dBFS of peak, measured from the render end.
    if peak > 1e-6 {
        let floor = peak * 0.001;
        let last_loud =
            samples.iter().rposition(|s| s.is_finite() && s.abs() >= floor).unwrap_or(0);
        analysis.tail_seconds = (samples.len() - last_loud) as f32 / sample_rate.max(1.0);
    }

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
            problems.push(format!("{} clipped", self.analysis.clipped));
        }
        if let Some(diff) = self.path_diff {
            if diff > 1e-5 {
                problems.push(format!("process/frame paths disagree by {diff:.2e}"));
            }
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
) -> ModeReport {
    let input = stimulus(stimulus_name, sample_rate, seconds);

    // Path 1: the golden per-sample entry points.
    let mut golden = (build)(sample_rate);
    let mut frame_left = Vec::with_capacity(input.len());
    let mut frame_right = Vec::with_capacity(input.len());
    for &x in &input {
        let (l, r) = golden.frame(mode, x, x);
        frame_left.push(l);
        frame_right.push(r);
    }

    // Path 2: the real Plugin::process, mode selected through the parameter
    // surface exactly as a host writes it.
    let mut host = (build)(sample_rate);
    let set_ok = host.select_mode_param(mode);
    let mut proc_left = input.clone();
    let mut proc_right = input.clone();
    if set_ok {
        host.process_block(&mut proc_left, &mut proc_right);
    }

    let path_diff = if set_ok {
        let mut worst = 0.0f32;
        for ((a, b), r) in frame_left.iter().zip(proc_left.iter()).zip(frame_right.iter()) {
            let _ = r;
            worst = worst.max((a - b).abs());
        }
        for (a, b) in frame_right.iter().zip(proc_right.iter()) {
            worst = worst.max((a - b).abs());
        }
        Some(worst)
    } else {
        None
    };

    ModeReport {
        box_name: box_name.to_string(),
        mode: mode.to_string(),
        stimulus: stimulus_name.to_string(),
        analysis: analyze(&frame_left, sample_rate),
        path_diff,
    }
}

/// One phase of the latch test: a label and what came out of it.
pub struct LatchPhase {
    pub label: String,
    pub rms: f32,
    pub peak: f32,
    pub nonfinite: usize,
}

/// The latch test: can one bad moment silence the box forever?
///
/// A user report ("the first delay mode makes no sound, no matter the
/// settings") smells like a *latch* — a NaN or inf caught in an IIR state or
/// the safety limiter, which then mutes every later sample no matter what the
/// knobs say. This walks one box through the crime scene and reports each
/// phase:
///
/// 1. First mode at defaults (baseline — must be audible)
/// 2. First mode with a single NaN injected mid-stream (can it recover?)
/// 3. First mode after switching away and back (does a mode switch heal it?)
/// 4. Last mode at max feedback + max shimmer (runaway machine, when those
///    knobs exist)
/// 5. First mode again (did the runaway poison shared state?)
pub fn latch_test(
    build: &crate::targets::Build,
    sample_rate: f32,
    modes: &[String],
) -> Vec<LatchPhase> {
    let primary = modes.first().cloned().unwrap_or_default();
    let other = modes.get(1).cloned().unwrap_or_else(|| primary.clone());
    let mut phases = Vec::new();
    let mut stepper = (build)(sample_rate);

    let render = |stepper: &mut Box<dyn crate::targets::Stepper>,
                  mode: &str,
                  poison_at: Option<usize>|
     -> (f32, f32, usize) {
        let input = stimulus("sine220", sample_rate, 1.0);
        let mut out = Vec::with_capacity(input.len());
        for (i, &x) in input.iter().enumerate() {
            let x = if Some(i) == poison_at { f32::NAN } else { x };
            let (l, _) = stepper.frame(mode, x, x);
            out.push(l);
        }
        let a = analyze(&out, sample_rate);
        (a.rms, a.peak, a.nonfinite)
    };

    // Phase 1: baseline.
    stepper.select_mode_param(&primary);
    let (rms, peak, nonfinite) = render(&mut stepper, &primary, None);
    phases.push(LatchPhase { label: "baseline".into(), rms, peak, nonfinite });

    // Phase 2: one NaN in the stream.
    let (rms, peak, nonfinite) = render(&mut stepper, &primary, Some(24_000));
    phases.push(LatchPhase { label: "after 1 NaN".into(), rms, peak, nonfinite });

    // Phase 3: mode switch round trip.
    stepper.select_mode_param(&other);
    let _ = render(&mut stepper, &other, None);
    stepper.select_mode_param(&primary);
    let (rms, peak, nonfinite) = render(&mut stepper, &primary, None);
    phases.push(LatchPhase { label: "after mode switch".into(), rms, peak, nonfinite });

    // Phase 4: the runaway machine — max feedback + max shimmer where those
    // knobs exist.
    stepper.select_mode_param(&other);
    let surface = stepper.params();
    set_normalized(&surface, "feedback", 1.0, sample_rate);
    set_normalized(&surface, "shimmer", 1.0, sample_rate);
    let input = stimulus("sine220", sample_rate, 3.0);
    let mut out = Vec::with_capacity(input.len());
    for &x in &input {
        let (l, _) = stepper.frame(&other, x, x);
        out.push(l);
    }
    let a = analyze(&out, sample_rate);
    phases.push(LatchPhase {
        label: "maxed feedback+shimmer".into(),
        rms: a.rms,
        peak: a.peak,
        nonfinite: a.nonfinite,
    });

    // Phase 5: back to the first mode — is shared state poisoned?
    stepper.select_mode_param(&primary);
    let (rms, peak, nonfinite) = render(&mut stepper, &primary, None);
    phases.push(LatchPhase { label: "after runaway".into(), rms, peak, nonfinite });

    phases
}

/// One row of a knob sweep: a parameter position and what came out.
pub struct SweepRow {
    pub param: String,
    pub normalized: f32,
    pub rms: f32,
    pub peak: f32,
    pub nonfinite: usize,
}

/// Walk `param_id` across its travel on a fresh box, rendering a short sine at
/// each position. "Makes no sound no matter the settings" becomes a table:
/// the silent rows name the knob position that killed the output.
pub fn sweep_param(
    build: &crate::targets::Build,
    mode: &str,
    param_id: &str,
    sample_rate: f32,
) -> Vec<SweepRow> {
    let steps = [0.0f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0];
    let mut rows = Vec::new();
    for &position in &steps {
        let mut stepper = (build)(sample_rate);
        if !stepper.select_mode_param(mode) {
            return rows;
        }
        let surface = stepper.params();
        set_normalized(&surface, param_id, position, sample_rate);
        // 2.5 s so a 700 ms delay's second repeat (where feedback and
        // diffusion actually live) is inside the render.
        let input = stimulus("sine220", sample_rate, 2.5);
        let mut out = Vec::with_capacity(input.len());
        for &x in &input {
            let (l, _) = stepper.frame(mode, x, x);
            out.push(l);
        }
        let a = analyze(&out, sample_rate);
        rows.push(SweepRow {
            param: param_id.to_string(),
            normalized: position,
            rms: a.rms,
            peak: a.peak,
            nonfinite: a.nonfinite,
        });
    }
    rows
}
