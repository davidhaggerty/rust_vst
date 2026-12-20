pub(crate) mod dive;
pub(crate) mod duo;
pub(crate) mod glide;
pub(crate) mod pitch;
pub(crate) mod sub;

/// Keep recording through unison so a new shift has history to read. Blend
/// to the live signal within roughly one cent to avoid two fixed comb taps.
fn shift_sample(
    input: f32,
    buffer: &[f32],
    head: f32,
    delay: &mut f32,
    period: f32,
    ratio: f32,
) -> f32 {
    let wet = pedal_shared::read_windowed_pair(buffer, head, delay, period, ratio);
    pedal_shared::lerp(input, wet, ((ratio - 1.0).abs() * 1800.0).min(1.0))
}

/// Ring capacity rounds up to a power of two, but that padding must not
/// change the tap spacing (and therefore the comb response) at 44.1 kHz.
fn window_samples(capacity: usize, sample_rate: f32) -> f32 {
    capacity as f32 * 0.5 * sample_rate.max(1.0) / pedal_shared::TUNING_RATE
}
