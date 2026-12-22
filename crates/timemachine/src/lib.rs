//! TimeMachine — delay & echo box. One `TimeMode` enum param
//! picks which stage chain runs; every mode is a verbatim copy of the source
//! pedal, whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Delay ← echowave, Dual ← dualecho, Shimmer ← halodelay, Tape ← reelecho,
//! Lo-Fi ← dustdelay, Freeze ← echohold, Cascade ← echocascade, Ducking ←
//! delayduck, Ping-Pong ← bouncepong, Reverse ← rewind, Stutter ←
//! stutterbug, Sparkle ← crystalline shimmer/ring-mod delay (original).
//! (`tapeloop` stays solo — its transport UI and RAM buffer are
//! a pedal within a pedal.)

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::sync::{draw_sync_row, Subdivision, SyncParams};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::{db_to_gain, lerp, safety_limit};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// Default delay time, in the middle of the Delay mode's window.
const DEFAULT_TIME_MS: f32 = 700.0;

/// The delay flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes. New modes are
/// appended so existing enum indices keep their automation slots.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeMode {
    #[id = "delay"]
    Delay,
    #[id = "dual"]
    Dual,
    #[id = "shimmer"]
    Shimmer,
    #[id = "tape"]
    Tape,
    #[id = "lofi"]
    LoFi,
    #[id = "freeze"]
    Freeze,
    #[id = "cascade"]
    Cascade,
    #[id = "ducking"]
    Ducking,
    #[id = "ping-pong"]
    PingPong,
    #[id = "reverse"]
    Reverse,
    #[id = "stutter"]
    Stutter,
    #[id = "sparkle"]
    Sparkle,
}

impl TimeMode {
    pub fn label(self) -> &'static str {
        match self {
            TimeMode::Delay => "Delay",
            TimeMode::Dual => "Dual",
            TimeMode::Shimmer => "Shimmer",
            TimeMode::Tape => "Tape",
            TimeMode::LoFi => "Lo-Fi",
            TimeMode::Freeze => "Freeze",
            TimeMode::Cascade => "Cascade",
            TimeMode::Ducking => "Ducking",
            TimeMode::PingPong => "Ping-Pong",
            TimeMode::Reverse => "Reverse",
            TimeMode::Stutter => "Stutter",
            TimeMode::Sparkle => "Sparkle",
        }
    }

    pub fn all() -> [TimeMode; 12] {
        [
            TimeMode::Delay,
            TimeMode::Dual,
            TimeMode::Shimmer,
            TimeMode::Tape,
            TimeMode::LoFi,
            TimeMode::Freeze,
            TimeMode::Cascade,
            TimeMode::Ducking,
            TimeMode::PingPong,
            TimeMode::Reverse,
            TimeMode::Stutter,
            TimeMode::Sparkle,
        ]
    }

    /// Dual and Ping-Pong process the L/R pair in one call; everything else
    /// is per-channel.
    fn is_stereo(self) -> bool {
        matches!(self, TimeMode::Dual | TimeMode::PingPong)
    }

    /// The Feedback knob has no meaning in Reverse or Stutter.
    fn uses_feedback(self) -> bool {
        !matches!(self, TimeMode::Reverse | TimeMode::Stutter)
    }

    /// The Stutter stage has no tone control.
    fn uses_tone(self) -> bool {
        self != TimeMode::Stutter
    }

    /// The Time knob's per-mode window in milliseconds. The knob itself is in
    /// milliseconds, so a mode only clamps the travel to its own window.
    ///
    /// Delay stops at one second rather than the buffer's two: the top half of
    /// that travel was a slap-back nobody asks a plain delay for. The opening
    /// 700 ms survives wherever it fits, and the two tight modes pull it down
    /// to 400 ms (Reverse) and 200 ms (Stutter).
    fn time_range_ms(self) -> (f32, f32) {
        match self {
            TimeMode::Delay => (1.0, 1_000.0),
            TimeMode::Dual | TimeMode::LoFi | TimeMode::Sparkle => (20.0, 1_200.0),
            TimeMode::PingPong => (1.0, 1_200.0),
            TimeMode::Reverse => (40.0, 400.0),
            TimeMode::Stutter => (5.0, 200.0),
            _ => (40.0, 1_200.0),
        }
    }
}

impl Knobs {
    /// Milliseconds for `mode`: the synced note value when Sync is engaged,
    /// otherwise the Time knob mapped onto that mode's range.
    fn time_ms(&self, mode: TimeMode) -> f32 {
        self.synced_ms.unwrap_or_else(|| map_time_ms(self.time, mode))
    }
}

/// Clamp the Time knob (already milliseconds) into a mode's window.
fn map_time_ms(value: f32, mode: TimeMode) -> f32 {
    let (min, max) = mode.time_range_ms();
    value.clamp(min, max)
}

pub struct TimeMachine {
    params: Arc<TimeMachineParams>,
    sample_rate: f32,
    /// Project tempo reported by the host, if it reports one.
    tempo: Option<f32>,
    channels: [ChannelState; MAX_CHANNELS],
    /// Shared stereo state for the Dual mode (the stage owns both lines).
    dual: stages::dual::State,
    /// Shared stereo state for the Ping-Pong mode (the stage owns both lines).
    pong: stages::pong::State,
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: TimeMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    delay: stages::delay::State,
    /// Per-channel tone low-pass state for Delay mode.
    echo_filter: f32,
    halo: stages::halo::State,
    tape: stages::tape::State,
    dusty: stages::dusty::State,
    hold: stages::hold::State,
    cascade: stages::cascade::State,
    duck: stages::duck::State,
    reverse: stages::reverse::State,
    stutter: stages::stutter::State,
    sparkle: stages::sparkle::State,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state at `sample_rate`. Every delay line in here holds a
    /// *duration*, so they are all sized from the host rate — otherwise a
    /// 96 kHz host gets half the delay range and half the loop lengths.
    fn new(sample_rate: f32) -> Self {
        Self::new_seeded(sample_rate, 0)
    }

    fn new_seeded(sample_rate: f32, channel_idx: usize) -> Self {
        Self {
            delay: stages::delay::State::new(sample_rate),
            echo_filter: 0.0,
            halo: stages::halo::State::new(sample_rate),
            tape: stages::tape::State::new(sample_rate),
            dusty: stages::dusty::State::new(sample_rate),
            hold: stages::hold::State::new(sample_rate),
            cascade: stages::cascade::State::new(sample_rate),
            duck: stages::duck::State::new(sample_rate),
            reverse: stages::reverse::State::new(sample_rate),
            stutter: stages::stutter::State::new(sample_rate),
            // Each channel gets its own fixed seed so the sparkle grains
            // decorrelate across the stereo field without any clock or RNG.
            sparkle: stages::sparkle::State::new_seeded(
                sample_rate,
                0x5EED_1234 ^ (channel_idx as u32 + 1).wrapping_mul(0x9E37_79B9),
            ),
            safety_env: 0.0,
        }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// The smoothed knob values, read once per sample (or per frame for the
/// stereo modes) so every stage sees the same values.
struct Knobs {
    time: f32,
    /// The synced note value in ms, when Sync is engaged.
    synced_ms: Option<f32>,
    feedback: f32,
    tone: f32,
    mix: f32,
    level_db: f32,
    diffusion: f32,
    time_r: f32,
    shimmer: f32,
    head1: f32,
    head2: f32,
    head3: f32,
    bits: f32,
    drive: f32,
    cascade: f32,
    duck: f32,
    speed: f32,
    aura: f32,
    sparkle: f32,
}

#[derive(Params)]
pub struct TimeMachineParams {
    #[id = "mode"]
    mode: EnumParam<TimeMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    /// Sync toggle, note value, and fallback BPM for the Time knob.
    #[nested]
    sync: SyncParams,

    #[id = "time"]
    time: FloatParam,

    #[id = "feedback"]
    feedback: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "diffusion"]
    diffusion: FloatParam,

    #[id = "time-r"]
    time_r: FloatParam,

    #[id = "shimmer"]
    shimmer: FloatParam,

    #[id = "head1"]
    head1: FloatParam,

    #[id = "head2"]
    head2: FloatParam,

    #[id = "head3"]
    head3: FloatParam,

    #[id = "bits"]
    bits: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "cascade"]
    cascade: FloatParam,

    #[id = "duck"]
    duck: FloatParam,

    #[id = "speed"]
    speed: FloatParam,

    #[id = "aura"]
    aura: FloatParam,

    #[id = "sparkle"]
    sparkle: FloatParam,

    #[id = "hold"]
    hold: BoolParam,

    #[id = "octave-up"]
    octave_up: BoolParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for TimeMachineParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", TimeMode::Delay),
            bypass: BoolParam::new("Bypass", false),
            sync: SyncParams::new(Subdivision::EighthDotted),
            time: FloatParam::new(
                "Time",
                DEFAULT_TIME_MS,
                // Square-root travel: the first half of the knob covers 1-500 ms
                // and the second half 500-2000, so short delays get the room.
                // The exponent comes from `skew_factor`; a bare negative factor
                // inverts the curve and normalizes the value past 1.0.
                FloatRange::Skewed {
                    min: 1.0,
                    max: 2_000.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_unit(" ms")
            .with_step_size(1.0)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            feedback: FloatParam::new("Feedback", stages::pong::DEFAULT_FEEDBACK, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            tone: FloatParam::new("Tone", stages::halo::DEFAULT_TONE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::halo::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            diffusion: FloatParam::new("Diffusion", 0.0, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            time_r: FloatParam::new(
                "Time R",
                DEFAULT_TIME_MS,
                // Same square-root travel as Time, so the two agree by eye.
                FloatRange::Skewed {
                    min: 1.0,
                    max: 2_000.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_unit(" ms")
            .with_step_size(1.0)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            shimmer: FloatParam::new("Shimmer", stages::halo::DEFAULT_SHIMMER, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            head1: FloatParam::new("Head 1", stages::tape::DEFAULT_HEAD1, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            head2: FloatParam::new("Head 2", stages::tape::DEFAULT_HEAD2, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            head3: FloatParam::new("Head 3", stages::tape::DEFAULT_HEAD3, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            bits: FloatParam::new("Bits", stages::dusty::DEFAULT_BITS, linear(1.0, 16.0))
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            drive: FloatParam::new("Drive", stages::dusty::DEFAULT_DRIVE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            cascade: FloatParam::new(
                "Cascade",
                stages::cascade::DEFAULT_CASCADE_ST,
                linear(0.0, 12.0),
            )
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(30.0)),
            duck: FloatParam::new("Duck", stages::duck::DEFAULT_DUCK, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            speed: FloatParam::new("Speed", stages::stutter::DEFAULT_SPEED, linear(0.25, 2.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            aura: FloatParam::new("Aura", stages::halo::DEFAULT_AURA, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            sparkle: FloatParam::new("Sparkle", stages::sparkle::DEFAULT_SPARKLE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            hold: BoolParam::new("Hold", false),
            octave_up: BoolParam::new("Octave Up", false),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(980, 652))),
        }
    }
}

/// Fresh channel states at `sample_rate`.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|channel_idx| ChannelState::new_seeded(sample_rate, channel_idx))
}

impl Default for TimeMachine {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let machine = Self {
            params: Arc::new(TimeMachineParams::default()),
            sample_rate,
            tempo: None,
            channels: fresh_channels(sample_rate),
            dual: stages::dual::State::new(sample_rate),
            pong: stages::pong::State::new(sample_rate),
            last_mode: TimeMode::Delay,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        machine.snap_smoothers();
        machine
    }
}

impl TimeMachine {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.time.smoothed.reset(params.time.default_plain_value());
        params.feedback.smoothed.reset(params.feedback.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.diffusion.smoothed.reset(params.diffusion.default_plain_value());
        params.time_r.smoothed.reset(params.time_r.default_plain_value());
        params.shimmer.smoothed.reset(params.shimmer.default_plain_value());
        params.head1.smoothed.reset(params.head1.default_plain_value());
        params.head2.smoothed.reset(params.head2.default_plain_value());
        params.head3.smoothed.reset(params.head3.default_plain_value());
        params.bits.smoothed.reset(params.bits.default_plain_value());
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.cascade.smoothed.reset(params.cascade.default_plain_value());
        params.duck.smoothed.reset(params.duck.default_plain_value());
        params.speed.smoothed.reset(params.speed.default_plain_value());
        params.aura.smoothed.reset(params.aura.default_plain_value());
        params.sparkle.smoothed.reset(params.sparkle.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            time: params.time.smoothed.next(),
            synced_ms: params.sync.synced_time_ms(self.tempo),
            feedback: params.feedback.smoothed.next(),
            tone: params.tone.smoothed.next(),
            mix: params.mix.smoothed.next(),
            level_db: params.level_db.smoothed.next(),
            diffusion: params.diffusion.smoothed.next(),
            time_r: params.time_r.smoothed.next(),
            shimmer: params.shimmer.smoothed.next(),
            head1: params.head1.smoothed.next(),
            head2: params.head2.smoothed.next(),
            head3: params.head3.smoothed.next(),
            bits: params.bits.smoothed.next(),
            drive: params.drive.smoothed.next(),
            cascade: params.cascade.smoothed.next(),
            duck: params.duck.smoothed.next(),
            speed: params.speed.smoothed.next(),
            aura: params.aura.smoothed.next(),
            sparkle: params.sparkle.smoothed.next(),
        }
    }

    /// Clear only the selected mode's DSP memory without reallocating buffers.
    fn clear_mode(&mut self, mode: TimeMode) {
        match mode {
            TimeMode::Dual => self.dual.clear(),
            TimeMode::PingPong => self.pong.clear(),
            _ => {
                for channel in &mut self.channels {
                    match mode {
                        TimeMode::Delay => {
                            channel.delay.clear();
                            channel.echo_filter = 0.0;
                        }
                        TimeMode::Shimmer => channel.halo.clear(),
                        TimeMode::Tape => channel.tape.clear(),
                        TimeMode::LoFi => channel.dusty.clear(),
                        TimeMode::Freeze => channel.hold.clear(),
                        TimeMode::Cascade => channel.cascade.clear(),
                        TimeMode::Ducking => channel.duck.clear(),
                        TimeMode::Reverse => channel.reverse.clear(),
                        TimeMode::Stutter => channel.stutter.clear(),
                        TimeMode::Sparkle => channel.sparkle.clear(),
                        TimeMode::Dual | TimeMode::PingPong => {}
                    }
                }
            }
        }
        for channel in &mut self.channels {
            channel.safety_env = 0.0;
        }
    }

    /// The newly selected mode starts fresh; inactive modes are never read.
    fn sync_mode(&mut self, mode: TimeMode) {
        if mode != self.last_mode {
            self.clear_mode(mode);
            self.last_mode = mode;
        }
    }

    /// Run one sample through the selected mono mode's stage chain. The
    /// shared macros map onto each stage's own params; stages that carry
    /// their own output trim get their neutral default because the box's
    /// Level knob is the single output trim.
    fn dispatch_channel(
        &mut self,
        mode: TimeMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let params = &self.params;
        let channel = &mut self.channels[channel_idx];

        match mode {
            TimeMode::Delay => {
                let delayed = stages::delay::process(
                    input,
                    &mut channel.delay,
                    &stages::delay::Params {
                        delay_ms: k.time_ms(TimeMode::Delay),
                        feedback: k.feedback * 0.98,
                        mix: 1.0,
                        diffusion: k.diffusion,
                    },
                    sample_rate,
                );
                // The tone filter shapes the wet output, not the feedback loop.
                let cutoff_hz = 200.0 + k.tone * 18_000.0;
                let alpha = (-2.0 * std::f32::consts::PI * cutoff_hz / sample_rate.max(1.0)).exp();
                if !channel.echo_filter.is_finite() {
                    channel.echo_filter = 0.0;
                }
                channel.echo_filter = delayed * (1.0 - alpha) + channel.echo_filter * alpha;
                channel.echo_filter
            }
            TimeMode::Shimmer => stages::halo::process(
                input,
                &mut channel.halo,
                &stages::halo::Params {
                    time_ms: k.time_ms(TimeMode::Shimmer),
                    feedback: k.feedback,
                    shimmer: k.shimmer,
                    tone: k.tone,
                    aura: k.aura,
                },
                sample_rate,
            ),
            TimeMode::Tape => {
                // ReelEcho sums dry + heads (no dry/wet knob), so the arm
                // returns the full-effect signal and the box mix scales it.
                input
                    + stages::tape::process(
                        input,
                        &mut channel.tape,
                        &stages::tape::Params {
                            time_ms: k.time_ms(TimeMode::Tape),
                            head_mix: [k.head1, k.head2, k.head3],
                            feedback: k.feedback,
                            tone: k.tone,
                        },
                        sample_rate,
                    )
            }
            TimeMode::LoFi => stages::dusty::process(
                input,
                &mut channel.dusty,
                &stages::dusty::Params {
                    time_ms: k.time_ms(TimeMode::LoFi),
                    feedback: k.feedback,
                    bits: k.bits,
                    tone: k.tone,
                    drive: k.drive,
                },
                sample_rate,
            ),
            TimeMode::Freeze => stages::hold::process(
                input,
                &mut channel.hold,
                &stages::hold::Params {
                    time_ms: k.time_ms(TimeMode::Freeze),
                    feedback: k.feedback,
                    hold: params.hold.value(),
                    tone: k.tone,
                },
                sample_rate,
            ),
            TimeMode::Cascade => stages::cascade::process(
                input,
                &mut channel.cascade,
                &stages::cascade::Params {
                    time_ms: k.time_ms(TimeMode::Cascade),
                    feedback: k.feedback,
                    cascade_st: k.cascade,
                    tone: k.tone,
                },
                sample_rate,
            ),
            TimeMode::Ducking => stages::duck::process(
                input,
                &mut channel.duck,
                &stages::duck::Params {
                    time_ms: k.time_ms(TimeMode::Ducking),
                    feedback: k.feedback,
                    duck: k.duck,
                    tone: k.tone,
                },
                sample_rate,
            ),
            TimeMode::Reverse => stages::reverse::process(
                input,
                &mut channel.reverse,
                &stages::reverse::Params {
                    span_ms: k.time_ms(TimeMode::Reverse),
                    octave_up: params.octave_up.value(),
                    tone: k.tone,
                },
                sample_rate,
            ),
            TimeMode::Stutter => stages::stutter::process(
                input,
                &mut channel.stutter,
                &stages::stutter::Params {
                    on: true,
                    len_ms: k.time_ms(TimeMode::Stutter),
                    speed: k.speed,
                    mix: 1.0,
                },
                sample_rate,
            ),
            TimeMode::Sparkle => stages::sparkle::process(
                input,
                &mut channel.sparkle,
                &stages::sparkle::Params {
                    time_ms: k.time_ms(TimeMode::Sparkle),
                    feedback: k.feedback,
                    sparkle: k.sparkle,
                    tone: k.tone,
                },
                sample_rate,
            ),
            // Stereo modes run through process_stereo instead.
            TimeMode::Dual | TimeMode::PingPong => input,
        }
    }

    /// The full mono effect path for one sample: state sync, stage
    /// dispatch, dry/wet mix, level trim, safety limit. Bypass crossfade
    /// happens above this, in `process()`.
    fn wet(&mut self, mode: TimeMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: TimeMode) -> impl FnMut(f32, usize) -> f32 + '_ {
        self.sync_mode(mode);
        let knobs = self.read_knobs();
        let mix = knobs.mix;
        let gain = db_to_gain(knobs.level_db);
        move |input, channel_idx| {
            let out = self.dispatch_channel(mode, input, channel_idx, &knobs);
            let mixed = lerp(input, out, mix);
            safety_limit(mixed * gain, &mut self.channels[channel_idx].safety_env, 1.0, 0.9975)
        }
    }

    #[cfg(test)]
    fn process_one(&mut self, input: f32, channel_idx: usize) -> f32 {
        let mode = self.params.mode.value();
        self.wet(mode, input, channel_idx)
    }

    /// The full stereo effect path for one frame of the Dual or Ping-Pong
    /// modes (one shared stage state, one safety env per side).
    fn process_stereo(&mut self, mode: TimeMode, l_in: f32, r_in: f32) -> (f32, f32) {
        self.sync_mode(mode);
        let k = self.read_knobs();
        let sample_rate = self.sample_rate;

        let (l_wet, r_wet) = match mode {
            TimeMode::Dual => stages::dual::process(
                l_in,
                r_in,
                &mut self.dual,
                &stages::dual::Params {
                    time_l_ms: k.time_ms(TimeMode::Dual),
                    time_r_ms: map_time_ms(k.time_r, TimeMode::Dual),
                    feedback: k.feedback,
                    tone: k.tone,
                },
                sample_rate,
            ),
            TimeMode::PingPong => stages::pong::process(
                l_in,
                r_in,
                &mut self.pong,
                &stages::pong::Params {
                    time_ms: k.time_ms(TimeMode::PingPong),
                    feedback: k.feedback,
                    tone: k.tone,
                    mix: 1.0,
                },
                sample_rate,
            ),
            // Mono modes never route through here; identity keeps the match
            // exhaustive without an unreachable panic in the audio path.
            _ => (l_in, r_in),
        };

        let level = db_to_gain(k.level_db);
        let l = lerp(l_in, l_wet, k.mix) * level;
        let r = lerp(r_in, r_wet, k.mix) * level;
        let [left, right] = &mut self.channels;
        (
            safety_limit(l, &mut left.safety_env, 1.0, 0.9975),
            safety_limit(r, &mut right.safety_env, 1.0, 0.9975),
        )
    }

    /// Advance the bypass crossfade one frame toward the target implied by
    /// `bypassed` (0.0 = dry, 1.0 = wet) and return the new weight. A ~5 ms
    /// linear ramp avoids an abrupt transition when toggling bypass.
    fn fade_step(&mut self, bypassed: bool) -> f32 {
        let target = if bypassed { 0.0 } else { 1.0 };
        let step = 1.0 / (0.005 * self.sample_rate.max(1.0));
        if self.bypass_fade < target {
            self.bypass_fade = (self.bypass_fade + step).min(target);
        } else if self.bypass_fade > target {
            self.bypass_fade = (self.bypass_fade - step).max(target);
        }
        self.bypass_fade
    }

    /// Linear crossfade between dry and wet.
    fn mix(dry: f32, wet: f32, fade: f32) -> f32 {
        dry + fade * (wet - dry)
    }
}

impl Plugin for TimeMachine {
    const NAME: &'static str = "TimeMachine";
    const VENDOR: &'static str = "David J. Haggerty";
    const URL: &'static str = "https://github.com/davidhaggerty/rust_vst";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type Editor = PedalEguiEditor;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let editor_state = self.params.editor_state.read().unwrap().state();
        let params = self.params.clone();

        pedal_editor(editor_state, move |ui, setter| {
            draw_ui(ui, setter, &params);
        })
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.channels = fresh_channels(self.sample_rate);
        self.dual = stages::dual::State::new(self.sample_rate);
        self.pong = stages::pong::State::new(self.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.transition = Default::default();
        for mode in TimeMode::all() {
            self.clear_mode(mode);
        }
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        self.tempo = context.transport().tempo.map(|tempo| tempo as f32);
        let mode = self.params.mode.value();
        let bypassed = self.params.bypass.value();
        if let [left, right, ..] = buffer.as_slice() {
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                let (wl, wr) = render::render_frame(self, mode, *l, *r);
                let fade = self.fade_step(bypassed);
                *l = Self::mix(*l, wl, fade);
                *r = Self::mix(*r, wr, fade);
            }
        }
        ProcessStatus::Normal
    }
}

/// Draw TimeMachine's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &TimeMachineParams) {
    pui::Palette::rewind().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(120, 220, 255);
    let background = egui::Color32::from_rgb(14, 18, 24);
    let band = egui::Color32::from_rgb(26, 34, 46);

    egui::CentralPanel::default()
        .frame(egui::Frame::default().fill(background).inner_margin(egui::Margin::same(16)))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter();
            let top_band =
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + 76.0));
            painter.rect_filled(rect, 14.0, background);
            painter.rect_filled(top_band, 14.0, band);
            painter.line_segment(
                [
                    egui::pos2(rect.min.x + 8.0, rect.min.y + 76.0),
                    egui::pos2(rect.max.x - 8.0, rect.min.y + 76.0),
                ],
                egui::Stroke::new(1.6_f32, accent),
            );

            pui::Scenery::deep_space(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("TIME MACHINE").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("Delay & Echo Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(218, 234, 242)),
                    );
                });
                let (milliseconds, readout) = if params.sync.is_synced() {
                    (None, params.sync.note.value().label().to_owned())
                } else {
                    let time = map_time_ms(params.time.value(), mode);
                    (Some(time), format!("{time:.0} ms"))
                };
                let preview = pui::Preview::Timing { milliseconds, label: &readout };
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, TimeMode::all(), TimeMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "DELAY", accent, |ui| {
                    draw_sync_row(ui, setter, &params.sync, accent);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        pui::draw_knob(ui, "Time", &params.time, setter, accent, KnobSize::large());
                        ui.add_enabled_ui(mode.uses_feedback(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Feedback",
                                &params.feedback,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_tone(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Tone",
                                &params.tone,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        pui::draw_knob(ui, "Mix", &params.mix, setter, accent, KnobSize::medium());
                    });
                });

                pui::draw_group(&mut cols[1], "OUTPUT", accent, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(
                            ui,
                            "Level",
                            &params.level_db,
                            setter,
                            accent,
                            KnobSize::medium(),
                        );
                    });
                });
            });
            ui.add_space(6.0);

            pui::draw_group(ui, "MODE EXTRAS", accent, |ui| {
                draw_extras(ui, setter, params, mode, accent);
            });
        });
}

impl ClapPlugin for TimeMachine {
    const CLAP_ID: &'static str = "com.dhaggerty.timemachine";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("TimeMachine: a delay and echo multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Delay];
}

impl Vst3Plugin for TimeMachine {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagTimeMach1000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

nice_export_clap!(TimeMachine);
nice_export_vst3!(TimeMachine);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &TimeMachineParams,
    mode: TimeMode,
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| match mode {
        TimeMode::Delay => {
            pui::draw_knob(ui, "Diffusion", &params.diffusion, setter, accent, KnobSize::medium());
        }
        TimeMode::Dual => {
            pui::draw_knob(ui, "Time R", &params.time_r, setter, accent, KnobSize::medium());
        }
        TimeMode::Shimmer => {
            pui::draw_knob(ui, "Shimmer", &params.shimmer, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Aura", &params.aura, setter, accent, KnobSize::medium());
            ui.label(
                egui::RichText::new("aura adds a fifth voice, breath, and air")
                    .size(11.0)
                    .color(egui::Color32::from_rgb(85, 125, 145)),
            );
        }
        TimeMode::Tape => {
            pui::draw_knob(ui, "Head 1", &params.head1, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Head 2", &params.head2, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Head 3", &params.head3, setter, accent, KnobSize::medium());
        }
        TimeMode::LoFi => {
            pui::draw_knob(ui, "Bits", &params.bits, setter, accent, KnobSize::medium());
            pui::draw_knob(ui, "Drive", &params.drive, setter, accent, KnobSize::medium());
        }
        TimeMode::Freeze => {
            pui::draw_mode_toggle(ui, setter, &params.hold, "Hold: Off", "Hold: On", accent);
        }
        TimeMode::Cascade => {
            pui::draw_knob(ui, "Cascade", &params.cascade, setter, accent, KnobSize::medium());
        }
        TimeMode::Ducking => {
            pui::draw_knob(ui, "Duck", &params.duck, setter, accent, KnobSize::medium());
        }
        TimeMode::PingPong => {
            ui.label(
                egui::RichText::new("echo bounces between channels automatically")
                    .size(11.0)
                    .color(egui::Color32::from_rgb(85, 125, 145)),
            );
        }
        TimeMode::Reverse => {
            pui::draw_mode_toggle(
                ui,
                setter,
                &params.octave_up,
                "Octave Up: Off",
                "Octave Up: On",
                accent,
            );
        }
        TimeMode::Stutter => {
            pui::draw_knob(ui, "Speed", &params.speed, setter, accent, KnobSize::medium());
        }
        TimeMode::Sparkle => {
            pui::draw_knob(ui, "Sparkle", &params.sparkle, setter, accent, KnobSize::medium());
            ui.label(
                egui::RichText::new("shimmers between 1 and 2 octaves, ring-mod air")
                    .size(11.0)
                    .color(egui::Color32::from_rgb(85, 125, 145)),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> TimeMachine {
        TimeMachine {
            sample_rate: 48_000.0,
            tempo: None,
            channels: fresh_channels(48_000.0),
            ..TimeMachine::default()
        }
    }

    /// Run the signal through one mode, choosing the mono or stereo path
    /// the way `process()` would; returns the left/mono output.
    fn run_mode(machine: &mut TimeMachine, mode: TimeMode, input: f32) -> f32 {
        if mode.is_stereo() {
            let (l, _) = machine.process_stereo(mode, input, input);
            l
        } else {
            machine.wet(mode, input, 0)
        }
    }

    #[test]
    fn mix_and_gain_advance_once_per_stereo_frame() {
        for mode in TimeMode::all() {
            let mut machine = box_at_48k();
            machine.params.mix.smoothed.set_target(48000.0, 1.0);
            machine.params.level_db.smoothed.set_target(48000.0, -6.0);
            for _ in 0..720 {
                crate::render::render_frame(&mut machine, mode, 0.1, 0.1);
            }
            assert_eq!(machine.params.mix.smoothed.steps_left(), 720);
            assert_eq!(machine.params.level_db.smoothed.steps_left(), 1680);
        }
    }

    #[test]
    fn magic_knobs_open_at_their_defaults_and_reach_the_stage() {
        let machine = box_at_48k();
        let knobs = machine.read_knobs();
        assert_eq!(knobs.aura, stages::halo::DEFAULT_AURA);
        assert_eq!(knobs.sparkle, stages::sparkle::DEFAULT_SPARKLE);
        let params = TimeMachineParams::default();
        assert_eq!(params.aura.value(), stages::halo::DEFAULT_AURA);
        assert_eq!(params.sparkle.value(), stages::sparkle::DEFAULT_SPARKLE);
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        // Two seconds: long enough for several feedback loops at the
        // longest default delay times.
        for mode in TimeMode::all() {
            let mut machine = box_at_48k();
            for i in 0..96_000 {
                let out = run_mode(&mut machine, mode, input_sine(i));
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence. Two seconds so every mode's default
        // time (the longest are Tape's 446 ms) has produced at least one echo.
        for mode in TimeMode::all() {
            let mut machine = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..96_000 {
                let out = run_mode(&mut machine, mode, input_sine(i));
                energy += out * out;
            }
            let rms = (energy / 96_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn returning_to_any_mode_clears_its_tail() {
        use crate::render::{box_at, render_frame};
        for mode in TimeMode::all() {
            let mut switched = box_at(48_000.0);
            for i in 0..48_000 {
                let sample = input_sine(i);
                render_frame(&mut switched, mode, sample, -sample * 0.5);
            }
            let other = if mode == TimeMode::Delay { TimeMode::Dual } else { TimeMode::Delay };
            render_frame(&mut switched, other, 0.0, 0.0);

            // Prime the fresh instance with the same previous output so the
            // five-ms mode ramp is identical, without copying delay memory.
            let mut fresh = box_at(48_000.0);
            fresh.last_mode = other;
            fresh.transition = switched.transition.clone();
            for i in 0..48_000 {
                // A single sample would miss stale data farther behind the tap.
                let sample = if i == 0 { 0.5 } else { 0.0 };
                assert_eq!(
                    render_frame(&mut switched, mode, sample, 0.0),
                    render_frame(&mut fresh, mode, sample, 0.0),
                    "{mode:?}, frame {i}"
                );
            }
        }
    }

    #[test]
    fn bypass_fade_is_click_free() {
        // Drive the effect hard so |wet - dry| is large — exactly when a
        // hard bypass switch clicks the loudest. Ported from the
        // tube-screamer crate, where the fade was born.
        let run = |stomp: Option<(usize, usize)>| -> (f32, f32, f32) {
            let mut machine = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = machine.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = machine.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = TimeMachine::mix(input, wet, fade);
                max_delta = max_delta.max((out - prev).abs());
                prev = out;
                end_fade = fade;
            }
            (max_delta, min_fade, end_fade)
        };

        let (clean_max, _, _) = run(None);
        let (stomp_max, stomp_min_fade, stomp_end_fade) = run(Some((480, 1_440)));

        assert!(
            stomp_max <= clean_max + 0.02,
            "bypass click: stomp delta {stomp_max} vs clean {clean_max}"
        );
        assert_eq!(stomp_min_fade, 0.0);
        assert_eq!(stomp_end_fade, 1.0);
    }

    /// The editor paints a knob from `modulated_normalized_value()` and prints
    /// it with `normalized_value_to_string`, so that pair — not `value()` on
    /// its own — decides what a player reads when the pedal opens.
    #[test]
    fn time_knob_opens_at_the_documented_default() {
        let params = TimeMachineParams::default();
        let normalized = params.time.modulated_normalized_value();
        let shown = params.time.normalized_value_to_string(normalized.clamp(0.0, 1.0), true);

        assert!(
            (0.0..=1.0).contains(&normalized),
            "opening position {normalized} sits outside the knob's travel"
        );
        assert_eq!(params.time.value(), DEFAULT_TIME_MS);
        assert_eq!(shown, "700 ms");
        assert_eq!(params.time_r.value(), DEFAULT_TIME_MS);
    }

    /// Travel has to rise with the value: a skewed range given the wrong
    /// exponent runs backwards and leaves the readout pinned at the maximum.
    #[test]
    fn time_knob_travel_rises_with_time() {
        let params = TimeMachineParams::default();
        let mut previous = f32::NEG_INFINITY;

        for step in 0..=20 {
            let position = step as f32 / 20.0;
            let milliseconds = params.time.preview_plain(position);

            assert!(
                milliseconds > previous,
                "position {position} reads {milliseconds} ms, not above {previous} ms"
            );
            previous = milliseconds;
        }
    }
}

#[cfg(test)]
mod param_audit {
    use super::*;

    /// Every parameter this pedal declares, checked for a range that lies.
    #[test]
    fn params_are_honest() {
        pedal_shared::param_audit::assert_params_are_honest(&TimeMachineParams::default());
    }
}
