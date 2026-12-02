//! Knob readouts for the macro controls that stand for a duration.
//!
//! Most pedals expose their envelope and bend times as a normalized 0..1 knob
//! and convert it to milliseconds or seconds inside the stage. That keeps the
//! knob's feel stable, but a bare `0.35` tells a player nothing. These
//! formatters reuse the stage's own conversion, so the readout under the knob
//! is the time the DSP will actually use — one source of truth, no drift
//! between display and sound.

use std::sync::Arc;

/// Knob readout in whole milliseconds: `map(value)` already returns ms.
pub fn ms_display(map: fn(f32) -> f32) -> Arc<dyn Fn(f32) -> String + Send + Sync> {
    Arc::new(move |value| format_ms(map(value)))
}

/// Knob readout in whole milliseconds: `map(value)` returns seconds.
pub fn secs_display(map: fn(f32) -> f32) -> Arc<dyn Fn(f32) -> String + Send + Sync> {
    Arc::new(move |value| format_ms(map(value) * 1000.0))
}

/// `350 ms`, or `0.8 ms` below a millisecond so a fast attack never reads as
/// `0 ms`.
fn format_ms(ms: f32) -> String {
    if ms < 1.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn milliseconds_render_rounded() {
        assert_eq!(format_ms(350.4), "350 ms");
        assert_eq!(format_ms(1200.0), "1200 ms");
    }

    #[test]
    fn sub_millisecond_keeps_a_decimal() {
        assert_eq!(format_ms(0.8), "0.8 ms");
        assert_eq!(format_ms(0.0), "0.0 ms");
    }

    #[test]
    fn secs_display_scales_to_ms() {
        let readout = secs_display(|value| 0.05 + value * 2.0);
        assert_eq!(readout(0.0), "50 ms");
        assert_eq!(readout(1.0), "2050 ms");
    }
}
