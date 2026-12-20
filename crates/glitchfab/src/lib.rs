//! Seven lo-fi and glitch effects selected by `GlitchMode`.
//!
//! Glitch and Granular use a 24 Hz input DC blocker and a 0.9 wet trim.
//! Granular runs unison, chorus, grain, and lo-fi stages in series.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::sync::{draw_sync_row, Subdivision, SyncParams};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::{db_to_gain, lerp, one_pole_hp, safety_limit};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// The seven glitch flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GlitchMode {
    #[id = "glitch"]
    Glitch,
    #[id = "bitcrush"]
    BitCrush,
    #[id = "vinyl"]
    Vinyl,
    #[id = "step-gate"]
    StepGate,
    #[id = "ring-mod"]
    RingMod,
    #[id = "noise"]
    Noise,
    #[id = "granular"]
    Granular,
}

// The Rate knob controls pattern cycles per second only in Step-Gate.
fn step_gate_rate_hz(knob: f32, synced_hz: Option<f32>) -> f32 {
    synced_hz.unwrap_or(0.1 + knob * 11.9)
}

impl GlitchMode {
    pub fn label(self) -> &'static str {
        match self {
            GlitchMode::Glitch => "Glitch",
            GlitchMode::BitCrush => "BitCrush",
            GlitchMode::Vinyl => "Vinyl",
            GlitchMode::StepGate => "Step-Gate",
            GlitchMode::RingMod => "Ring-Mod",
            GlitchMode::Noise => "Noise",
            GlitchMode::Granular => "Granular",
        }
    }

    pub fn all() -> [GlitchMode; 7] {
        [
            GlitchMode::Glitch,
            GlitchMode::BitCrush,
            GlitchMode::Vinyl,
            GlitchMode::StepGate,
            GlitchMode::RingMod,
            GlitchMode::Noise,
            GlitchMode::Granular,
        ]
    }

    /// The Rate knob is event density on Glitch, the sample-hold divider
    /// on BitCrush, the pattern tempo on Step-Gate, and the chorus rate
    /// on Granular.
    fn uses_rate(self) -> bool {
        !matches!(self, GlitchMode::Vinyl | GlitchMode::RingMod | GlitchMode::Noise)
    }

    /// The Depth knob is chaos on Glitch, pattern depth on Step-Gate,
    /// carrier mix on Ring-Mod, and chorus depth on Granular.
    fn uses_depth(self) -> bool {
        !matches!(self, GlitchMode::BitCrush | GlitchMode::Vinyl | GlitchMode::Noise)
    }

    /// The Size knob is the glitch slice size and the grain size.
    fn uses_size(self) -> bool {
        matches!(self, GlitchMode::Glitch | GlitchMode::Granular)
    }

    /// The Crush knob is the glitch bit-depth and the lo-fi stage's.
    fn uses_crush(self) -> bool {
        matches!(self, GlitchMode::Glitch | GlitchMode::Granular)
    }

    /// The Tone knob exists wherever a source has one.
    fn uses_tone(self) -> bool {
        !matches!(self, GlitchMode::StepGate | GlitchMode::RingMod | GlitchMode::Noise)
    }
}

pub struct GlitchFab {
    params: Arc<GlitchFabParams>,
    sample_rate: f32,
    /// Project tempo reported by the host, if it reports one.
    tempo: Option<f32>,
    channels: [ChannelState; MAX_CHANNELS],
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: GlitchMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

struct ChannelState {
    glitch: stages::glitch::State,
    crush: stages::crush::State,
    vinyl: stages::vinyl::State,
    chopper: stages::chopper::State,
    ring: stages::ring::State,
    gen: stages::gen::State,
    unison: stages::unison::State,
    chorus: stages::chorus::State,
    grain: stages::grain::State,
    lofi: stages::lofi::State,
    /// Shared 24 Hz DC-block state (Glitch and Granular both lead with it
    /// the way their sources do).
    dc_prev_in: f32,
    dc_prev_out: f32,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state at `sample_rate`. The glitch, unison, chorus and grain
    /// buffers hold durations, so the rate has to reach their constructors.
    fn new(sample_rate: f32) -> Self {
        Self {
            glitch: stages::glitch::State::new(sample_rate),
            crush: stages::crush::State::default(),
            vinyl: stages::vinyl::State::default(),
            chopper: stages::chopper::State::default(),
            ring: stages::ring::State::default(),
            gen: stages::gen::State::default(),
            unison: stages::unison::State::new(sample_rate),
            chorus: stages::chorus::State::new(sample_rate),
            grain: stages::grain::State::new(sample_rate),
            lofi: stages::lofi::State::default(),
            dc_prev_in: 0.0,
            dc_prev_out: 0.0,
            safety_env: 0.0,
        }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// The smoothed knob values, read once per sample so every stage sees the
/// same values. Mix and Level live on the params directly — only `wet()`
/// reads them, next to where they are applied.
struct Knobs {
    rate: f32,
    depth: f32,
    size: f32,
    crush: f32,
    tone: f32,
    motion: f32,
    bits: f32,
    crackle: f32,
    rumble: f32,
    freq: f32,
    width: f32,
    drive: f32,
    color: f32,
    noise_level: f32,
    detune: f32,
    spread: f32,
    spray: f32,
}

#[derive(Params)]
pub struct GlitchFabParams {
    #[id = "mode"]
    mode: EnumParam<GlitchMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    /// Sync toggle, note value, and fallback BPM for the modulation rate.
    #[nested]
    sync: SyncParams,

    #[id = "rate"]
    rate: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    #[id = "size"]
    size: FloatParam,

    #[id = "crush"]
    crush: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "motion"]
    motion: FloatParam,

    #[id = "hyper"]
    hyper: BoolParam,

    #[id = "bits"]
    bits: FloatParam,

    #[id = "over"]
    over: EnumParam<stages::crush::OverMode>,

    #[id = "pattern"]
    pattern: EnumParam<stages::chopper::Pattern>,

    #[id = "crackle"]
    crackle: FloatParam,

    #[id = "rumble"]
    rumble: FloatParam,

    #[id = "freq"]
    freq: FloatParam,

    #[id = "shape"]
    shape: EnumParam<stages::ring::CarrierShape>,

    #[id = "width"]
    width: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "color"]
    color: FloatParam,

    #[id = "noise-level"]
    noise_level: FloatParam,

    #[id = "detune"]
    detune: FloatParam,

    #[id = "spread"]
    spread: FloatParam,

    #[id = "spray"]
    spray: FloatParam,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for GlitchFabParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", GlitchMode::Glitch),
            bypass: BoolParam::new("Bypass", false),
            sync: SyncParams::new(Subdivision::Eighth),
            rate: FloatParam::new("Rate", stages::crush::DEFAULT_RATE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::glitch::DEFAULT_CHAOS, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            size: FloatParam::new("Size", stages::glitch::DEFAULT_SIZE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            crush: FloatParam::new("Crush", stages::glitch::DEFAULT_CRUSH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            tone: FloatParam::new("Tone", stages::vinyl::DEFAULT_TONE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::crush::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            motion: FloatParam::new("Motion", stages::glitch::DEFAULT_MOTION, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            hyper: BoolParam::new("Hyper", stages::glitch::DEFAULT_MODE_HYPER),
            bits: FloatParam::new("Bits", stages::crush::DEFAULT_BITS, linear(1.0, 16.0))
                .with_unit(" bit")
                .with_step_size(1.0)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            over: EnumParam::new("Over", stages::crush::OverMode::Clip),
            pattern: EnumParam::new("Pattern", stages::chopper::Pattern::Straight),
            crackle: FloatParam::new("Crackle", stages::vinyl::DEFAULT_CRACKLE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            rumble: FloatParam::new("Rumble", stages::vinyl::DEFAULT_RUMBLE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            freq: FloatParam::new("Freq", stages::ring::DEFAULT_FREQ_HZ, linear(20.0, 2_000.0))
                .with_unit(" Hz")
                .with_step_size(1.0)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            shape: EnumParam::new("Shape", stages::ring::CarrierShape::Sine),
            width: FloatParam::new("Width", stages::ring::DEFAULT_WIDTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            drive: FloatParam::new("Drive", stages::ring::DEFAULT_DRIVE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            color: FloatParam::new("Color", stages::gen::DEFAULT_COLOR, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            noise_level: FloatParam::new(
                "Noise Level",
                stages::gen::DEFAULT_LEVEL_DB,
                linear(-60.0, 6.0),
            )
            .with_unit(" dB")
            .with_step_size(0.1)
            .with_smoother(SmoothingStyle::Linear(40.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            detune: FloatParam::new("Detune", stages::unison::DEFAULT_DETUNE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            spread: FloatParam::new("Spread", stages::unison::DEFAULT_SPREAD, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            spray: FloatParam::new("Spray", stages::grain::DEFAULT_SPRAY, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(980, 692))),
        }
    }
}

/// Fresh channel states at `sample_rate` — the glitch, unison, chorus and
/// grain buffers are sized in time, so the argument matters.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::new(sample_rate))
}

impl Default for GlitchFab {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let ghetto = Self {
            params: Arc::new(GlitchFabParams::default()),
            sample_rate,
            tempo: None,
            channels: fresh_channels(sample_rate),
            last_mode: GlitchMode::Glitch,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        ghetto.snap_smoothers();
        ghetto
    }
}

impl GlitchFab {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.rate.smoothed.reset(params.rate.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
        params.size.smoothed.reset(params.size.default_plain_value());
        params.crush.smoothed.reset(params.crush.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.motion.smoothed.reset(params.motion.default_plain_value());
        params.bits.smoothed.reset(params.bits.default_plain_value());
        params.crackle.smoothed.reset(params.crackle.default_plain_value());
        params.rumble.smoothed.reset(params.rumble.default_plain_value());
        params.freq.smoothed.reset(params.freq.default_plain_value());
        params.width.smoothed.reset(params.width.default_plain_value());
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.color.smoothed.reset(params.color.default_plain_value());
        params.noise_level.smoothed.reset(params.noise_level.default_plain_value());
        params.detune.smoothed.reset(params.detune.default_plain_value());
        params.spread.smoothed.reset(params.spread.default_plain_value());
        params.spray.smoothed.reset(params.spray.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            rate: params.rate.smoothed.next(),
            depth: params.depth.smoothed.next(),
            size: params.size.smoothed.next(),
            crush: params.crush.smoothed.next(),
            tone: params.tone.smoothed.next(),
            motion: params.motion.smoothed.next(),
            bits: params.bits.smoothed.next(),
            crackle: params.crackle.smoothed.next(),
            rumble: params.rumble.smoothed.next(),
            freq: params.freq.smoothed.next(),
            width: params.width.smoothed.next(),
            drive: params.drive.smoothed.next(),
            color: params.color.smoothed.next(),
            noise_level: params.noise_level.smoothed.next(),
            detune: params.detune.smoothed.next(),
            spread: params.spread.smoothed.next(),
            spray: params.spray.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence.
    fn sync_mode(&mut self, mode: GlitchMode) {
        if mode != self.last_mode {
            self.channels = fresh_channels(self.sample_rate);
            self.last_mode = mode;
        }
    }

    /// The shared 24 Hz DC block the glitchy sources lead with.
    fn dc_block(input: f32, channel: &mut ChannelState, sample_rate: f32) -> f32 {
        one_pole_hp(input, &mut channel.dc_prev_in, &mut channel.dc_prev_out, 24.0, sample_rate)
    }

    /// Run one sample through the selected mode's stage chain. The shared
    /// macros map onto each stage's own params; stages that carry their
    /// own output trim get their neutral default because the box's Level
    /// knob is the single output trim.
    #[cfg(test)]
    fn dispatch(&mut self, mode: GlitchMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: GlitchMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let params = &self.params;
        let side = if channel_idx == 0 { -1.0 } else { 1.0 };
        let channel = &mut self.channels[channel_idx];

        match mode {
            GlitchMode::Glitch => {
                // Remove DC before the stage and trim the wet return.
                let dc = Self::dc_block(input, channel, sample_rate);
                let wet = stages::glitch::process(
                    dc,
                    &mut channel.glitch,
                    sample_rate,
                    side,
                    stages::glitch::Params {
                        density: k.rate,
                        chaos: k.depth,
                        size: k.size,
                        crush: k.crush,
                        motion: k.motion,
                        tone: k.tone,
                        mix: 1.0,
                        mode_hyper: params.hyper.value(),
                    },
                );
                // The stage now crossfades its slices against dry instead of
                // running fully wet, so its output is quieter; this trim keeps
                // Glitch level with its siblings in the box.
                wet * 1.35
            }
            GlitchMode::BitCrush => stages::crush::process(
                input,
                &mut channel.crush,
                &stages::crush::Params {
                    bits: k.bits,
                    downsample: stages::crush::rate_to_downsample(k.rate),
                    over: params.over.value(),
                    tone: k.tone,
                    mix: 1.0,
                },
                sample_rate,
            ),
            GlitchMode::Vinyl => stages::vinyl::process(
                input,
                &mut channel.vinyl,
                &stages::vinyl::Params { crackle: k.crackle, rumble: k.rumble, tone: k.tone },
                sample_rate,
            ),
            GlitchMode::StepGate => stages::chopper::process(
                input,
                &mut channel.chopper,
                &stages::chopper::Params {
                    rate_hz: step_gate_rate_hz(k.rate, params.sync.synced_rate_hz(self.tempo)),
                    depth: k.depth,
                    pattern: params.pattern.value(),
                },
                sample_rate,
            ),
            GlitchMode::RingMod => stages::ring::process(
                input,
                &mut channel.ring,
                side,
                &stages::ring::Params {
                    carrier_hz: k.freq,
                    shape: params.shape.value(),
                    depth: k.depth,
                    width: k.width * std::f32::consts::PI,
                    drive: k.drive,
                },
                sample_rate,
            ),
            GlitchMode::Noise => stages::gen::process(
                input,
                &mut channel.gen,
                &stages::gen::Params { color: k.color, level_db: k.noise_level },
            ),
            GlitchMode::Granular => {
                // ChoirGrain's chain: DC block → unison → chorus → grain →
                // lo-fi, with each stage's source mix level and mode
                // default baked in (the box mix is the blend point).
                let dc = Self::dc_block(input, channel, sample_rate);
                let unison = stages::unison::process(
                    dc,
                    &mut channel.unison,
                    sample_rate,
                    side,
                    stages::unison::Params {
                        detune: k.detune,
                        spread: k.spread,
                        mix: stages::unison::DEFAULT_MIX,
                        mode_wide: stages::unison::DEFAULT_MODE_WIDE,
                    },
                );
                let chorus = stages::chorus::process(
                    unison,
                    &mut channel.chorus,
                    sample_rate,
                    side,
                    stages::chorus::Params {
                        rate: k.rate,
                        depth: k.depth,
                        mix: stages::chorus::DEFAULT_MIX,
                        mode_warm: stages::chorus::DEFAULT_MODE_WARM,
                    },
                );
                let grain = stages::grain::process(
                    chorus,
                    &mut channel.grain,
                    sample_rate,
                    stages::grain::Params {
                        size: k.size,
                        spray: k.spray,
                        mix: stages::grain::DEFAULT_MIX,
                        mode_scatter: stages::grain::DEFAULT_MODE_SCATTER,
                    },
                );
                let lofi = stages::lofi::process(
                    grain,
                    &mut channel.lofi,
                    sample_rate,
                    stages::lofi::Params {
                        crush: k.crush,
                        tone: k.tone,
                        mix: stages::lofi::DEFAULT_MIX,
                        mode_tape: stages::lofi::DEFAULT_MODE_TAPE,
                    },
                );
                lofi * 0.9
            }
        }
    }

    /// The full effect path for one sample: state sync, stage dispatch,
    /// dry/wet mix, level trim, safety limit. Bypass crossfade happens
    /// above this, in `process()`.
    fn wet(&mut self, mode: GlitchMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: GlitchMode) -> impl FnMut(f32, usize) -> f32 + '_ {
        self.sync_mode(mode);
        let mix = self.params.mix.smoothed.next();
        let gain = db_to_gain(self.params.level_db.smoothed.next());
        let knobs = self.read_knobs();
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

impl Plugin for GlitchFab {
    const NAME: &'static str = "GlitchFab";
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
        self.reset();
        true
    }

    fn reset(&mut self) {
        self.transition = Default::default();
        self.channels = fresh_channels(self.sample_rate);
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

/// Draw GlitchFab's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &GlitchFabParams) {
    pui::Palette::glitch().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(255, 145, 108);
    let background = egui::Color32::from_rgb(20, 13, 19);
    let band = egui::Color32::from_rgb(38, 24, 31);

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

            pui::Scenery::glitch_static(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("GLITCH FAB").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("7-Mode Lo-Fi & Glitch Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(246, 223, 211)),
                    );
                });
                let steps;
                let preview = if mode == GlitchMode::StepGate {
                    steps = params.pattern.value().steps();
                    pui::Preview::Steps(&steps)
                } else {
                    pui::Preview::Mix(params.mix.value())
                };
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(
                ui,
                setter,
                &params.mode,
                GlitchMode::all(),
                GlitchMode::label,
                accent,
            );
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "GLITCH", accent, |ui| {
                    if mode == GlitchMode::StepGate {
                        draw_sync_row(ui, setter, &params.sync, accent);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let synced = mode == GlitchMode::StepGate && params.sync.is_synced();
                        ui.add_enabled_ui(mode.uses_rate() && !synced, |ui| {
                            pui::draw_knob(
                                ui,
                                "Rate",
                                &params.rate,
                                setter,
                                accent,
                                KnobSize::large(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_depth(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Depth",
                                &params.depth,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(mode.uses_size(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Size",
                                &params.size,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
                        ui.add_enabled_ui(mode.uses_crush(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Crush",
                                &params.crush,
                                setter,
                                accent,
                                KnobSize::medium(),
                            );
                        });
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
                    });
                });

                pui::draw_group(&mut cols[1], "OUTPUT", accent, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(ui, "Mix", &params.mix, setter, accent, KnobSize::medium());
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

impl ClapPlugin for GlitchFab {
    /// Frozen at the pre-rename identifier: a CLAP ID is how a host resolves
    /// the plugin saved in a session, so renaming it would orphan every project
    /// that already used this box. The display name changed; the identity did
    /// not, and it must not change again.
    const CLAP_ID: &'static str = "com.dhaggerty.glitchghetto";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("GlitchFab: a 7-mode lo-fi and glitch multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Distortion];
}

impl Vst3Plugin for GlitchFab {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagGlitch100000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

nice_export_clap!(GlitchFab);
nice_export_vst3!(GlitchFab);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// Compact button row for an enum param.
fn draw_enum_row<T: Enum + PartialEq + Copy + 'static>(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &EnumParam<T>,
    variants: &[(T, &'static str)],
    accent: egui::Color32,
) {
    ui.horizontal_wrapped(|ui| {
        for &(value, label) in variants {
            let selected = param.value() == value;
            let text = egui::RichText::new(label).size(10.0).color(if selected {
                egui::Color32::from_rgb(20, 13, 19)
            } else {
                egui::Color32::from_rgb(246, 223, 211)
            });
            let button = egui::Button::new(text)
                .fill(if selected { accent } else { egui::Color32::from_rgb(38, 24, 31) })
                .min_size(egui::vec2(44.0, 22.0));
            if ui.add(button).clicked() {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, value);
                setter.end_set_parameter(param);
            }
            ui.add_space(2.0);
        }
    });
}

/// The active mode's extra controls. Only the knobs the selected stage
/// actually reads are shown; the params themselves always exist so their
/// IDs stay frozen.
fn draw_extras(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    params: &GlitchFabParams,
    mode: GlitchMode,
    accent: egui::Color32,
) {
    match mode {
        GlitchMode::Glitch => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Motion", &params.motion, setter, accent, KnobSize::medium());
                pui::draw_mode_toggle(ui, setter, &params.hyper, "Hyper: Off", "Hyper: On", accent);
            });
        }
        GlitchMode::BitCrush => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Bits", &params.bits, setter, accent, KnobSize::medium());
            });
            let overs =
                [(stages::crush::OverMode::Clip, "Clip"), (stages::crush::OverMode::Fold, "Fold")];
            draw_enum_row(ui, setter, &params.over, &overs, accent);
        }
        GlitchMode::Vinyl => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Crackle", &params.crackle, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Rumble", &params.rumble, setter, accent, KnobSize::medium());
            });
        }
        GlitchMode::StepGate => {
            let patterns = [
                (stages::chopper::Pattern::Straight, "Straight"),
                (stages::chopper::Pattern::Dotted, "Dotted"),
                (stages::chopper::Pattern::Swing, "Swing"),
                (stages::chopper::Pattern::Random, "Random"),
            ];
            draw_enum_row(ui, setter, &params.pattern, &patterns, accent);
        }
        GlitchMode::RingMod => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Freq", &params.freq, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Width", &params.width, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Drive", &params.drive, setter, accent, KnobSize::medium());
            });
            let shapes = [
                (stages::ring::CarrierShape::Sine, "Sine"),
                (stages::ring::CarrierShape::Triangle, "Tri"),
                (stages::ring::CarrierShape::Square, "Sq"),
                (stages::ring::CarrierShape::Saw, "Saw"),
            ];
            draw_enum_row(ui, setter, &params.shape, &shapes, accent);
        }
        GlitchMode::Noise => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Color", &params.color, setter, accent, KnobSize::medium());
                pui::draw_knob(
                    ui,
                    "Level",
                    &params.noise_level,
                    setter,
                    accent,
                    KnobSize::medium(),
                );
            });
        }
        GlitchMode::Granular => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Detune", &params.detune, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Spread", &params.spread, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Spray", &params.spray, setter, accent, KnobSize::medium());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_grid_rate_bypasses_the_normalized_knob_mapping() {
        let quarter_note_hz = pedal_shared::sync::sync_rate_hz(120.0, Subdivision::Quarter);
        assert_eq!(step_gate_rate_hz(0.0, Some(quarter_note_hz)), 2.0);
        assert_eq!(step_gate_rate_hz(1.0, Some(quarter_note_hz)), 2.0);
        assert_eq!(step_gate_rate_hz(0.0, None), 0.1);
        assert!((step_gate_rate_hz(1.0, None) - 12.0).abs() < 1e-6);
    }

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> GlitchFab {
        GlitchFab {
            sample_rate: 48_000.0,
            channels: fresh_channels(48_000.0),
            ..GlitchFab::default()
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in GlitchMode::all() {
            let mut ghetto = box_at_48k();
            for i in 0..48_000 {
                let out = ghetto.wet(mode, input_sine(i), i % 2);
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence. (Noise mode ignores its input and
        // generates, so it passes on its own output.)
        for mode in GlitchMode::all() {
            let mut ghetto = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = ghetto.wet(mode, input_sine(i), i % 2);
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn glitch_decays_instead_of_droning_after_the_source_stops() {
        // The slice engine triggers on input activity, and it used to re-arm
        // from whatever it had already stored. Once the source stopped the
        // mode kept feeding its own buffer into the event gate, which is heard
        // as a sustained pitch that never ends. Measured before the fix: the
        // tail was still at its full level 4 seconds after the input stopped.
        let mut ghetto = box_at_48k();
        let mut tail = Vec::new();
        for i in 0..(48_000 * 2) {
            let _ = ghetto.wet(GlitchMode::Glitch, input_sine(i), 0);
        }
        for _ in 0..24_000 {
            tail.push(ghetto.wet(GlitchMode::Glitch, 0.0, 0));
        }

        let rms = |samples: &[f32]| {
            (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
        };
        let opening = rms(&tail[..2_400]); // 0-50 ms: the slice release
        let settled = rms(&tail[14_400..]); // 300-500 ms: must be quiet
        assert!(
            settled < opening * 0.25,
            "glitch tail did not decay: {opening:.5} -> {settled:.5}"
        );
        assert!(settled < 0.01, "glitch kept droning at {settled:.5} rms after the input stopped");
    }

    #[test]
    fn granular_decays_instead_of_droning_after_the_source_stops() {
        // The grain reader holds 130 ms of source; after the input stops the
        // only output should be the grains already in flight, not a new
        // sustained note from re-reading them.
        let mut ghetto = box_at_48k();
        for i in 0..(48_000 * 2) {
            let _ = ghetto.wet(GlitchMode::Granular, input_sine(i), 0);
        }
        let mut tail = Vec::new();
        for _ in 0..24_000 {
            tail.push(ghetto.wet(GlitchMode::Granular, 0.0, 0));
        }
        let rms = |samples: &[f32]| {
            (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
        };
        let opening = rms(&tail[..2_400]);
        let settled = rms(&tail[14_400..]);
        assert!(
            settled < opening * 0.5,
            "granular tail did not decay: {opening:.5} -> {settled:.5}"
        );
        assert!(
            settled < 0.01,
            "granular kept droning at {settled:.5} rms after the input stopped"
        );
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Granular chain hard so all four stages are charged, then
        // simulate the mode switch (sync_mode is what process_one calls
        // when params.mode changes) and confirm the stage behaves like a
        // never-used box. The param layer is host-owned, so the test
        // drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode actually lands on Glitch (dispatch alone would
            // leave it at the default and the reset would never fire).
            let _ = switched.wet(GlitchMode::Glitch, input_sine(i), 0);
        }
        switched.sync_mode(GlitchMode::Granular);
        let after_switch = switched.dispatch(GlitchMode::Glitch, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(GlitchMode::Glitch, 0.5, 0);

        assert!(
            (after_switch - first).abs() < 1e-6,
            "stale state survived the mode switch: {after_switch} vs {first}"
        );
    }

    #[test]
    fn bypass_fade_is_click_free() {
        // Drive the effect hard so |wet - dry| is large — exactly when a
        // hard bypass switch clicks the loudest. Ported from the
        // tube-screamer crate, where the fade was born.
        let run = |stomp: Option<(usize, usize)>| -> (f32, f32, f32) {
            let mut ghetto = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = ghetto.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = ghetto.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = GlitchFab::mix(input, wet, fade);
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
}

#[cfg(test)]
mod param_audit {
    use super::*;

    /// Every parameter this pedal declares, checked for a range that lies.
    #[test]
    fn params_are_honest() {
        pedal_shared::param_audit::assert_params_are_honest(&GlitchFabParams::default());
    }
}
