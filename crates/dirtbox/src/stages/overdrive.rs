//! 3-knob soft-clip overdrive stage.
//!
//! Classic topology: `drive` pre-gains the signal into a soft clipper
//! (a slightly *asymmetric* tanh blend, which gives the warm even-harmonic
//! character of a real diode clipper), `tone` darkens the clipped top with a
//! one-pole LP, and `level` sets the output. The transfer curve is monotonic
//! and gain-limited, so the stage can never fold back or clip destructively.

use pedal_shared::{fast_tanh, lerp, one_pole_lp};

pub const DEFAULT_DRIVE: f32 = 0.4;
pub const DEFAULT_LEVEL_DB: f32 = 0.0;

/// Bias on the asymmetric clipper. This is what gives the diode click its even
/// harmonics, and it is also what used to leave the stage sitting above zero.
const ASYM_BIAS: f32 = 0.08;

/// Per-channel state.
#[derive(Clone, Default)]
pub struct State {
    pub tone_state: f32,
}

/// Immutable per-sample parameters.
pub struct Params {
    /// Drive 0..1 (pre-gain into the clipper).
    pub drive: f32,
    /// Tone 0..1 (wet LP brightness).
    pub tone: f32,
    /// Output level in dB (post clip).
    pub level_db: f32,
}

/// Process one sample.
pub fn process(input: f32, state: &mut State, params: &Params, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(1.0);

    let drive = params.drive.clamp(0.0, 1.0);

    // True bypass at zero drive: no clipper, no tone color.
    if drive < 0.001 {
        return input * pedal_shared::db_to_gain(params.level_db);
    }

    let gain = 1.0 + drive * 30.0;

    // Soft clip with a touch of asymmetry (the diode character). The bias is
    // subtracted from its own zero-input value: without that the clipper sat
    // about 0.03 above zero at idle, the tone filter passed it straight
    // through, and the stage kept a constant output forever after the input
    // stopped. The curve is unchanged, so the even harmonics stay.
    let pre = input * gain;
    let sym = fast_tanh(pre);
    let asym = fast_tanh(pre * 1.05 + ASYM_BIAS) - fast_tanh(ASYM_BIAS);
    let clipped = lerp(sym, asym, 0.35);

    // Tone: LP on the clipped signal; bright at 1.
    let cutoff = 600.0 + params.tone * 11_000.0;
    state.tone_state = one_pole_lp(clipped, state.tone_state, cutoff, sr);
    let wet = state.tone_state;

    // Level: the clipped signal plus a touch of dry for punch.
    let out = wet * (1.0 + drive * 0.3) + input * drive * 0.05;
    out * pedal_shared::db_to_gain(params.level_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(drive: f32, tone: f32, level: f32) -> Params {
        Params { drive, tone, level_db: level }
    }

    #[test]
    fn low_drive_is_nearly_clean() {
        let mut state = State::default();
        let input = 0.05; // small signal
        let out = process(input, &mut state, &params(0.0, 1.0, 0.0), 44_100.0);
        assert!((out - input).abs() < 1e-3, "drive 0 should pass small signals");
    }

    #[test]
    fn high_drive_compresses_peaks() {
        // A hot signal through max drive must come out softer than the
        // input peak (the clipper's ceiling), i.e. compression, not boost.
        let sr = 44_100.0;
        let mut state = State::default();
        let mut peak = 0.0_f32;
        for i in 0..sr as usize {
            let input = 3.0 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let out = process(input, &mut state, &params(1.0, 0.5, 0.0), sr);
            peak = peak.max(out.abs());
        }
        assert!(peak < 1.5, "clipper should cap hot input, peak {peak}");
        assert!(peak > 0.3, "but it should still pass signal, peak {peak}");
    }

    #[test]
    fn idle_output_decays_to_silence() {
        // The asymmetric clipper leaves a standing offset at its output. That
        // offset was constant forever: stop playing and the box kept a level on
        // the output. Feed a burst, then silence, and require the settled tail
        // to be exactly nothing — not merely quiet.
        let sr = 48_000.0;
        let mut state = State::default();
        for i in 0..(sr as usize) {
            let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / sr).sin();
            let _ = process(input, &mut state, &params(0.4, 0.5, 0.0), sr);
        }
        // Skip the release itself (the tone filter ringing down, a few
        // samples) and measure the settled tail.
        for _ in 0..(0.01 * sr) as usize {
            let _ = process(0.0, &mut state, &params(0.4, 0.5, 0.0), sr);
        }
        let mut energy = 0.0f32;
        let mut late = 0.0f32;
        let samples = (0.2 * sr) as usize;
        for _ in 0..samples {
            late = process(0.0, &mut state, &params(0.4, 0.5, 0.0), sr);
            energy += late * late;
        }
        let rms = (energy / samples as f32).sqrt();
        assert!(rms < 1e-6, "overdrive keeps sounding after the input stops (rms {rms})");
        assert!(late.abs() < 1e-6, "overdrive holds a DC offset of {late}");
    }

    #[test]
    fn transfer_is_monotonic() {
        // No foldback: increasing input never decreases output at any drive.
        // The sweep starts from a warm filter (settled at x = -2) so the
        // initial transient doesn't count as a foldback.
        for drive in [0.0_f32, 0.5, 1.0] {
            let mut state = State::default();
            for _ in 0..100 {
                process(-2.0, &mut state, &params(drive, 1.0, 0.0), 44_100.0);
            }
            let mut prev = process(-2.0, &mut state, &params(drive, 1.0, 0.0), 44_100.0);
            for x in -199..=200 {
                let input = x as f32 / 100.0;
                let out = process(input, &mut state, &params(drive, 1.0, 0.0), 44_100.0);
                assert!(
                    out >= prev - 1e-3,
                    "transfer must be monotonic at drive {drive}: {out} < {prev} at x={input}"
                );
                prev = out;
            }
        }
    }
}
