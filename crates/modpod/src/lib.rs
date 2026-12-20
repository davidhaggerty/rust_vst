//! ModPod — a 9-mode modulation box. One `ModMode` enum param picks which
//! stage chain runs; every mode is a verbatim copy of the source pedal,
//! whose crate has since been retired (see AGENTS.md, "Multifx boxes").
//!
//! Mode ↔ source pedal:
//! Chorus ← aquachorus, Flanger ← jetflange, Phaser ← astrophaser,
//! Univibe ← vibewheel, Vibrato ← warpvibe, Tremolo ← pulsewave,
//! Sync Trem ← pulsesync, Pan ← swaypan, Wow & Flutter ← flutter.

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::prelude::*;
use pedal_shared::editor::{egui, pedal_editor, EditorState, PedalEguiEditor};
use pedal_shared::ui::{self as pui, KnobSize};
use pedal_shared::units;
use pedal_shared::{db_to_gain, lerp, safety_limit, LfoShape};

pub mod render;
mod stages;

const MAX_CHANNELS: usize = 2;

/// The nine modulation flavors in the box. The `#[id]`s freeze at first
/// release: they are what hosts store in automation lanes.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModMode {
    #[id = "chorus"]
    Chorus,
    #[id = "flanger"]
    Flanger,
    #[id = "phaser"]
    Phaser,
    #[id = "univibe"]
    Univibe,
    #[id = "vibrato"]
    Vibrato,
    #[id = "tremolo"]
    Tremolo,
    #[id = "sync-trem"]
    SyncTrem,
    #[id = "pan"]
    Pan,
    #[id = "wow-flutter"]
    WowFlutter,
}

impl ModMode {
    pub fn label(self) -> &'static str {
        match self {
            ModMode::Chorus => "Chorus",
            ModMode::Flanger => "Flanger",
            ModMode::Phaser => "Phaser",
            ModMode::Univibe => "Univibe",
            ModMode::Vibrato => "Vibrato",
            ModMode::Tremolo => "Tremolo",
            ModMode::SyncTrem => "Sync Trem",
            ModMode::Pan => "Pan",
            ModMode::WowFlutter => "Wow & Flutter",
        }
    }

    pub fn all() -> [ModMode; 9] {
        [
            ModMode::Chorus,
            ModMode::Flanger,
            ModMode::Phaser,
            ModMode::Univibe,
            ModMode::Vibrato,
            ModMode::Tremolo,
            ModMode::SyncTrem,
            ModMode::Pan,
            ModMode::WowFlutter,
        ]
    }

    /// Pan processes the stereo pair in one call; everything else is
    /// per-channel.
    fn is_stereo(self) -> bool {
        self == ModMode::Pan
    }

    /// The rate knob's per-mode range: Hz for free-running modes, BPM for
    /// the synced tremolo. (Wow & Flutter has no rate control.)
    fn rate_range(self) -> (f32, f32) {
        match self {
            ModMode::Chorus => (0.05, 8.0),
            ModMode::Flanger | ModMode::Phaser => (0.02, 10.0),
            ModMode::Univibe => (0.1, 8.0),
            ModMode::Vibrato => (0.1, 12.0),
            ModMode::Tremolo => (0.05, 20.0),
            ModMode::SyncTrem => (40.0, 240.0),
            ModMode::Pan => (0.05, 6.0),
            ModMode::WowFlutter => (1.0, 1.0),
        }
    }

    /// The Tone knob is read by these stages only.
    fn uses_tone(self) -> bool {
        matches!(self, ModMode::Chorus | ModMode::Flanger | ModMode::Vibrato | ModMode::WowFlutter)
    }

    /// The Width knob (LFO phase spread between channels, scaled to
    /// radians where the stage wants radians) feeds these stages.
    fn uses_width(self) -> bool {
        matches!(
            self,
            ModMode::Chorus
                | ModMode::Flanger
                | ModMode::Vibrato
                | ModMode::Tremolo
                | ModMode::SyncTrem
        )
    }
}

/// Map the Rate macro onto a mode's range (Hz, or BPM for Sync Trem).
fn map_rate(value: f32, mode: ModMode) -> f32 {
    let (min, max) = mode.rate_range();
    min + value * (max - min)
}

/// The waveform shape the shared LFO stages consume. `pedal_shared`'s
/// `LfoShape` does not derive `Enum`, so the box carries its own copy and
/// converts at the dispatch edge.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModShape {
    #[id = "sine"]
    Sine,
    #[id = "triangle"]
    Triangle,
    #[id = "saw"]
    Saw,
    #[id = "square"]
    Square,
    #[id = "sample-and-hold"]
    SampleAndHold,
    #[id = "smooth-random"]
    SmoothRandom,
}

impl ModShape {
    pub fn label(self) -> &'static str {
        match self {
            ModShape::Sine => "Sine",
            ModShape::Triangle => "Tri",
            ModShape::Saw => "Saw",
            ModShape::Square => "Square",
            ModShape::SampleAndHold => "S&H",
            ModShape::SmoothRandom => "Smooth",
        }
    }

    fn to_lfo(self) -> LfoShape {
        match self {
            ModShape::Sine => LfoShape::Sine,
            ModShape::Triangle => LfoShape::Triangle,
            ModShape::Saw => LfoShape::Saw,
            ModShape::Square => LfoShape::Square,
            ModShape::SampleAndHold => LfoShape::SampleAndHold,
            ModShape::SmoothRandom => LfoShape::SmoothRandom,
        }
    }
}

pub struct ModPod {
    params: Arc<ModPodParams>,
    sample_rate: f32,
    channels: [ChannelState; MAX_CHANNELS],
    /// Shared stereo state for the Pan mode (the stage owns the panner).
    pan: stages::pan::State,
    /// The mode the channel states were last reset for, so switching modes
    /// starts the new stage from silence instead of a stale buffer.
    last_mode: ModMode,
    /// Bypass crossfade weight: 1.0 = fully wet, 0.0 = fully dry.
    bypass_fade: f32,
    transition: pedal_shared::ModeTransition,
}

#[derive(Clone)]
struct ChannelState {
    chorus: stages::chorus::State,
    flanger: stages::flanger::State,
    phaser: stages::phaser::State,
    vibe: stages::vibe::State,
    vibrato: stages::vibrato::State,
    trem: stages::tremolo::State,
    sync_trem: stages::synctrem::State,
    wobble: stages::wobble::State,
    safety_env: f32,
}

impl ChannelState {
    /// Channel state at `sample_rate`. The chorus, flanger, vibrato and wobble
    /// lines hold durations, so the rate has to reach their constructors; the
    /// modulation-only stages are rate-free.
    fn new(sample_rate: f32) -> Self {
        Self {
            chorus: stages::chorus::State::new(sample_rate),
            flanger: stages::flanger::State::new(sample_rate),
            phaser: stages::phaser::State::default(),
            vibe: stages::vibe::State::default(),
            vibrato: stages::vibrato::State::new(sample_rate),
            trem: stages::tremolo::State::default(),
            sync_trem: stages::synctrem::State::default(),
            wobble: stages::wobble::State::new(sample_rate),
            safety_env: 0.0,
        }
    }
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new(pedal_shared::TUNING_RATE)
    }
}

/// The smoothed knob values, read once per sample (or per frame for Pan)
/// so every stage sees the same values. Mix and Level live on the params
/// directly — only `wet()` reads them, next to where they are applied.
struct Knobs {
    rate: f32,
    depth: f32,
    tone: f32,
    width: f32,
    manual: f32,
    regen: f32,
    center: f32,
    spread: f32,
    blend: f32,
    rise: f32,
    fall: f32,
    drive: f32,
    wow: f32,
    flutter: f32,
}

#[derive(Params)]
pub struct ModPodParams {
    #[id = "mode"]
    mode: EnumParam<ModMode>,

    #[id = "bypass"]
    bypass: BoolParam,

    #[id = "rate"]
    rate: FloatParam,

    #[id = "depth"]
    depth: FloatParam,

    #[id = "tone"]
    tone: FloatParam,

    #[id = "mix"]
    mix: FloatParam,

    #[id = "level-db"]
    level_db: FloatParam,

    #[id = "width"]
    width: FloatParam,

    #[id = "manual"]
    manual: FloatParam,

    #[id = "regen"]
    regen: FloatParam,

    #[id = "center"]
    center: FloatParam,

    #[id = "spread"]
    spread: FloatParam,

    #[id = "blend"]
    blend: FloatParam,

    #[id = "rise"]
    rise: FloatParam,

    #[id = "fall"]
    fall: FloatParam,

    #[id = "drive"]
    drive: FloatParam,

    #[id = "wow"]
    wow: FloatParam,

    #[id = "flutter"]
    flutter: FloatParam,

    #[id = "shape"]
    shape: EnumParam<ModShape>,

    #[id = "subdiv"]
    subdiv: EnumParam<stages::synctrem::Subdivision>,

    #[id = "sync-shape"]
    sync_shape: EnumParam<stages::synctrem::TremShape>,

    #[id = "trem-mode"]
    trem_mode: EnumParam<stages::tremolo::TremMode>,

    #[id = "phaser-stages"]
    phaser_stages: EnumParam<stages::phaser::PhaserStages>,

    #[id = "pan-shape"]
    pan_shape: EnumParam<stages::pan::PanShape>,

    #[persist = "editor-state"]
    editor_state: Arc<std::sync::RwLock<EditorState>>,
}

impl Default for ModPodParams {
    fn default() -> Self {
        let linear = |min, max| FloatRange::Linear { min, max };
        Self {
            mode: EnumParam::new("Mode", ModMode::Chorus),
            bypass: BoolParam::new("Bypass", false),
            rate: FloatParam::new("Rate", 0.3, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            depth: FloatParam::new("Depth", stages::chorus::DEFAULT_DEPTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            tone: FloatParam::new("Tone", stages::chorus::DEFAULT_TONE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            mix: FloatParam::new("Mix", stages::chorus::DEFAULT_MIX, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            level_db: FloatParam::new("Level", 0.0, linear(-12.0, 12.0))
                .with_unit(" dB")
                .with_step_size(0.1)
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
            width: FloatParam::new("Width", stages::chorus::DEFAULT_WIDTH, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            manual: FloatParam::new("Manual", stages::flanger::DEFAULT_MANUAL, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::ms_display(stages::flanger::manual_to_ms)),
            regen: FloatParam::new("Regen", stages::flanger::DEFAULT_REGEN, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            center: FloatParam::new("Center", stages::phaser::DEFAULT_CENTER, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            spread: FloatParam::new("Spread", stages::phaser::DEFAULT_SPREAD, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            blend: FloatParam::new("Blend", stages::vibe::DEFAULT_BLEND, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            rise: FloatParam::new("Rise", stages::vibrato::DEFAULT_RISE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::ms_display(stages::vibrato::rise_to_ms)),
            fall: FloatParam::new("Fall", stages::vibrato::DEFAULT_FALL, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0))
                .with_value_to_string(units::ms_display(stages::vibrato::fall_to_ms)),
            drive: FloatParam::new("Drive", stages::wobble::DEFAULT_DRIVE, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            wow: FloatParam::new("Wow", stages::wobble::DEFAULT_WOW, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            flutter: FloatParam::new("Flutter", stages::wobble::DEFAULT_FLUTTER, linear(0.0, 1.0))
                .with_step_size(0.01)
                .with_smoother(SmoothingStyle::Linear(30.0)),
            shape: EnumParam::new("Shape", ModShape::Sine),
            subdiv: EnumParam::new("Subdivision", stages::synctrem::Subdivision::Eighth),
            sync_shape: EnumParam::new("Sync Shape", stages::synctrem::TremShape::Sine),
            trem_mode: EnumParam::new("Trem Mode", stages::tremolo::TremMode::Optical),
            phaser_stages: EnumParam::new("Stages", stages::phaser::PhaserStages::Six),
            pan_shape: EnumParam::new("Pan Shape", stages::pan::PanShape::Sine),
            editor_state: Arc::new(std::sync::RwLock::new(EditorState::new(980, 672))),
        }
    }
}

/// Fresh channel states at `sample_rate` — the modulated delay lines are
/// sized in time, so the argument matters.
fn fresh_channels(sample_rate: f32) -> [ChannelState; MAX_CHANNELS] {
    core::array::from_fn(|_| ChannelState::new(sample_rate))
}

impl Default for ModPod {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        let pod = Self {
            params: Arc::new(ModPodParams::default()),
            sample_rate,
            channels: fresh_channels(sample_rate),
            pan: stages::pan::State::default(),
            last_mode: ModMode::Chorus,
            bypass_fade: 1.0,
            transition: Default::default(),
        };
        pod.snap_smoothers();
        pod
    }
}

impl ModPod {
    /// Snap every smoother to its default value. The host normally does
    /// this during `initialize()`; offline renders and unit tests have no
    /// host, and a smoother that never got its target sits at 0.0 forever
    /// (which silently turns the box into a dry passthrough).
    fn snap_smoothers(&self) {
        let params = &self.params;
        params.rate.smoothed.reset(params.rate.default_plain_value());
        params.depth.smoothed.reset(params.depth.default_plain_value());
        params.tone.smoothed.reset(params.tone.default_plain_value());
        params.mix.smoothed.reset(params.mix.default_plain_value());
        params.level_db.smoothed.reset(params.level_db.default_plain_value());
        params.width.smoothed.reset(params.width.default_plain_value());
        params.manual.smoothed.reset(params.manual.default_plain_value());
        params.regen.smoothed.reset(params.regen.default_plain_value());
        params.center.smoothed.reset(params.center.default_plain_value());
        params.spread.smoothed.reset(params.spread.default_plain_value());
        params.blend.smoothed.reset(params.blend.default_plain_value());
        params.rise.smoothed.reset(params.rise.default_plain_value());
        params.fall.smoothed.reset(params.fall.default_plain_value());
        params.drive.smoothed.reset(params.drive.default_plain_value());
        params.wow.smoothed.reset(params.wow.default_plain_value());
        params.flutter.smoothed.reset(params.flutter.default_plain_value());
    }

    fn read_knobs(&self) -> Knobs {
        let params = &self.params;
        Knobs {
            rate: params.rate.smoothed.next(),
            depth: params.depth.smoothed.next(),
            tone: params.tone.smoothed.next(),
            width: params.width.smoothed.next(),
            manual: params.manual.smoothed.next(),
            regen: params.regen.smoothed.next(),
            center: params.center.smoothed.next(),
            spread: params.spread.smoothed.next(),
            blend: params.blend.smoothed.next(),
            rise: params.rise.smoothed.next(),
            fall: params.fall.smoothed.next(),
            drive: params.drive.smoothed.next(),
            wow: params.wow.smoothed.next(),
            flutter: params.flutter.smoothed.next(),
        }
    }

    /// Reset every stage's state when the selected mode changes, so the
    /// newly selected stage starts from silence.
    fn sync_mode(&mut self, mode: ModMode) {
        if mode != self.last_mode {
            self.channels = fresh_channels(self.sample_rate);
            self.pan = stages::pan::State::default();
            self.last_mode = mode;
        }
    }

    /// Run one sample through the selected mono mode's stage chain. The
    /// shared macros map onto each stage's own params; stages that carry
    /// their own output trim get their neutral default because the box's
    /// Level knob is the single output trim.
    #[cfg(test)]
    fn dispatch(&mut self, mode: ModMode, input: f32, channel_idx: usize) -> f32 {
        self.dispatch_channel(mode, input, channel_idx, &self.read_knobs())
    }

    fn dispatch_channel(
        &mut self,
        mode: ModMode,
        input: f32,
        channel_idx: usize,
        k: &Knobs,
    ) -> f32 {
        let sample_rate = self.sample_rate;
        let params = &self.params;
        let side = if channel_idx == 0 { -1.0 } else { 1.0 };
        let channel = &mut self.channels[channel_idx];

        match mode {
            ModMode::Chorus => stages::chorus::process(
                input,
                &mut channel.chorus,
                side,
                &stages::chorus::Params {
                    rate_hz: map_rate(k.rate, ModMode::Chorus),
                    depth: k.depth,
                    width: k.width * std::f32::consts::PI,
                    tone: k.tone,
                },
                sample_rate,
            ),
            ModMode::Flanger => stages::flanger::process(
                input,
                &mut channel.flanger,
                side,
                &stages::flanger::Params {
                    rate_hz: map_rate(k.rate, ModMode::Flanger),
                    depth: k.depth,
                    manual: k.manual,
                    regen: k.regen,
                    mix: 1.0,
                    tone: k.tone,
                    width: k.width * std::f32::consts::PI,
                    shape: params.shape.value().to_lfo(),
                },
                sample_rate,
            ),
            ModMode::Phaser => stages::phaser::process(
                input,
                &mut channel.phaser,
                side,
                &stages::phaser::Params {
                    rate_hz: map_rate(k.rate, ModMode::Phaser),
                    depth: k.depth,
                    center: k.center,
                    regen: k.regen,
                    mix: 1.0,
                    stages: params.phaser_stages.value().count(),
                    spread: k.spread * std::f32::consts::PI,
                    shape: params.shape.value().to_lfo(),
                },
                sample_rate,
            ),
            ModMode::Univibe => stages::vibe::process(
                input,
                &mut channel.vibe,
                &stages::vibe::Params {
                    rate_hz: map_rate(k.rate, ModMode::Univibe),
                    depth: k.depth,
                    blend: k.blend,
                    mix: 1.0,
                },
                sample_rate,
            ),
            ModMode::Vibrato => stages::vibrato::process(
                input,
                &mut channel.vibrato,
                side,
                &stages::vibrato::Params {
                    depth_ms: 0.05 + k.depth * 7.95,
                    rate_hz: map_rate(k.rate, ModMode::Vibrato),
                    rise_ms: stages::vibrato::rise_to_ms(k.rise),
                    fall_ms: stages::vibrato::fall_to_ms(k.fall),
                    width: k.width * std::f32::consts::PI,
                    tone: k.tone,
                    shape: params.shape.value().to_lfo(),
                    mix: 1.0,
                },
                sample_rate,
            ),
            ModMode::Tremolo => stages::tremolo::process(
                input,
                &mut channel.trem,
                side,
                &stages::tremolo::Params {
                    rate_hz: map_rate(k.rate, ModMode::Tremolo),
                    depth: k.depth,
                    shape: params.shape.value().to_lfo(),
                    mode: params.trem_mode.value(),
                    stereo_offset: k.width * std::f32::consts::PI,
                    drive: k.drive,
                },
                sample_rate,
            ),
            ModMode::SyncTrem => {
                // The Rate knob becomes BPM here; the subdivision lives on
                // its own enum param (SyncTrem has no free-running rate).
                let bpm = map_rate(k.rate, ModMode::SyncTrem);
                stages::synctrem::process(
                    input,
                    &mut channel.sync_trem,
                    side,
                    &stages::synctrem::Params {
                        rate_hz: stages::synctrem::sync_rate_hz(bpm, params.subdiv.value()),
                        depth: k.depth,
                        width: k.width * std::f32::consts::PI,
                        shape: params.sync_shape.value(),
                    },
                    sample_rate,
                )
            }
            ModMode::WowFlutter => stages::wobble::process(
                input,
                &mut channel.wobble,
                &stages::wobble::Params {
                    wow: k.wow,
                    flutter: k.flutter,
                    drive: k.drive,
                    tone: k.tone,
                },
                sample_rate,
            ),
            // Pan runs through process_stereo instead.
            ModMode::Pan => input,
        }
    }

    /// The full mono effect path for one sample: state sync, stage
    /// dispatch, dry/wet mix, level trim, safety limit. Bypass crossfade
    /// happens above this, in `process()`.
    fn wet(&mut self, mode: ModMode, input: f32, channel_idx: usize) -> f32 {
        self.begin_frame(mode)(input, channel_idx)
    }

    /// Advance shared smoothers once, then apply the same settings to both channels.
    fn begin_frame(&mut self, mode: ModMode) -> impl FnMut(f32, usize) -> f32 + '_ {
        self.sync_mode(mode);
        let mix = self.params.mix.smoothed.next();
        let gain = db_to_gain(self.params.level_db.smoothed.next());
        let knobs = self.read_knobs();
        move |input, channel_idx| {
            let out = self.dispatch_channel(mode, input, channel_idx, &knobs);
            let dry = if mode == ModMode::Flanger {
                lerp(input, self.channels[channel_idx].flanger.dry, (mix * 10.0).min(1.0))
            } else {
                input
            };
            let mixed = lerp(dry, out, mix);
            safety_limit(mixed * gain, &mut self.channels[channel_idx].safety_env, 1.0, 0.9975)
        }
    }

    #[cfg(test)]
    fn process_one(&mut self, input: f32, channel_idx: usize) -> f32 {
        let mode = self.params.mode.value();
        self.wet(mode, input, channel_idx)
    }

    /// The full stereo path for one frame of Pan mode: the source pedal
    /// mono-sums, pans the pair, and the box blend/level/safety apply per
    /// side.
    fn process_stereo(&mut self, mode: ModMode, l_in: f32, r_in: f32) -> (f32, f32) {
        self.sync_mode(mode);
        let k = self.read_knobs();
        let sample_rate = self.sample_rate;
        let params = &self.params;

        let (l_wet, r_wet) = match mode {
            ModMode::Pan => {
                let mono = (l_in + r_in) * 0.5;
                stages::pan::process(
                    mono,
                    &mut self.pan,
                    &stages::pan::Params {
                        rate_hz: map_rate(k.rate, ModMode::Pan),
                        depth: k.depth,
                        shape: params.pan_shape.value(),
                    },
                    sample_rate,
                )
            }
            // Mono modes never route through here; identity keeps the match
            // exhaustive without an unreachable panic in the audio path.
            _ => (l_in, r_in),
        };

        let mix = params.mix.smoothed.next();
        let level = db_to_gain(params.level_db.smoothed.next());
        let l = lerp(l_in, l_wet, mix) * level;
        let r = lerp(r_in, r_wet, mix) * level;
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

impl Plugin for ModPod {
    const NAME: &'static str = "ModPod";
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
        self.pan = stages::pan::State::default();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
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

/// Draw ModPod's editor into `ui`.
///
/// The single copy of the drawing code: `Plugin::editor` wraps this in
/// the host's editor closure, and `ui_shots` paints it offscreen through
/// the same function, so a screenshot cannot drift from what the plugin
/// actually draws.
pub fn draw_ui(ui: &mut egui::Ui, setter: &ParamSetter, params: &ModPodParams) {
    pui::Palette::vibe().apply(ui.ctx());
    let accent = egui::Color32::from_rgb(140, 200, 255);
    let background = egui::Color32::from_rgb(13, 15, 24);
    let band = egui::Color32::from_rgb(25, 29, 46);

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

            pui::Scenery::cactus_dawn(accent).paint(ui, rect);
            let mode = params.mode.value();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(egui::RichText::new("MOD POD").color(accent).size(26.0));
                    ui.label(
                        egui::RichText::new("9-Mode Modulation Station")
                            .size(12.0)
                            .color(egui::Color32::from_rgb(222, 230, 242)),
                    );
                });
                let preview = pui::Preview::Mix(params.mix.value());
                pui::draw_header_controls(ui, setter, &params.bypass, preview, accent);
            });
            ui.add_space(6.0);

            pui::draw_mode_tabs(ui, setter, &params.mode, ModMode::all(), ModMode::label, accent);
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                pui::draw_group(&mut cols[0], "MODULATION", accent, |ui| {
                    ui.horizontal(|ui| {
                        pui::draw_knob(ui, "Rate", &params.rate, setter, accent, KnobSize::large());
                        pui::draw_knob(
                            ui,
                            "Depth",
                            &params.depth,
                            setter,
                            accent,
                            KnobSize::medium(),
                        );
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
                        ui.add_enabled_ui(mode.uses_width(), |ui| {
                            pui::draw_knob(
                                ui,
                                "Width",
                                &params.width,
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

impl ClapPlugin for ModPod {
    const CLAP_ID: &'static str = "com.dhaggerty.modpod";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("ModPod: a 9-mode modulation multi-effect box");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Tremolo];
}

impl Vst3Plugin for ModPod {
    const VST3_CLASS_ID: [u8; 16] = *b"DhagModPodV10000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Modulation];
}

nice_export_clap!(ModPod);
nice_export_vst3!(ModPod);

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// Compact button row for any of the box's enum params.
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
                egui::Color32::from_rgb(13, 15, 24)
            } else {
                egui::Color32::from_rgb(222, 230, 242)
            });
            let button = egui::Button::new(text)
                .fill(if selected { accent } else { egui::Color32::from_rgb(25, 29, 46) })
                .min_size(egui::vec2(40.0, 22.0));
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
    params: &ModPodParams,
    mode: ModMode,
    accent: egui::Color32,
) {
    use stages::phaser::PhaserStages;
    use stages::tremolo::TremMode;

    let shape_variants: [(ModShape, &'static str); 6] = [
        (ModShape::Sine, "Sine"),
        (ModShape::Triangle, "Tri"),
        (ModShape::Saw, "Saw"),
        (ModShape::Square, "Sq"),
        (ModShape::SampleAndHold, "S&H"),
        (ModShape::SmoothRandom, "Smo"),
    ];

    match mode {
        ModMode::Chorus => {
            ui.label(hint("chorus runs on the shared knobs alone"));
        }
        ModMode::Flanger => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Manual", &params.manual, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Regen", &params.regen, setter, accent, KnobSize::medium());
            });
            draw_enum_row(ui, setter, &params.shape, &shape_variants, accent);
        }
        ModMode::Phaser => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Center", &params.center, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Regen", &params.regen, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Spread", &params.spread, setter, accent, KnobSize::medium());
            });
            let stage_variants = [
                (PhaserStages::Four, "4"),
                (PhaserStages::Six, "6"),
                (PhaserStages::Eight, "8"),
                (PhaserStages::Twelve, "12"),
            ];
            draw_enum_row(ui, setter, &params.phaser_stages, &stage_variants, accent);
            draw_enum_row(ui, setter, &params.shape, &shape_variants, accent);
        }
        ModMode::Univibe => {
            pui::draw_knob(ui, "Blend", &params.blend, setter, accent, KnobSize::medium());
        }
        ModMode::Vibrato => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Rise", &params.rise, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Fall", &params.fall, setter, accent, KnobSize::medium());
            });
            draw_enum_row(ui, setter, &params.shape, &shape_variants, accent);
        }
        ModMode::Tremolo => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Drive", &params.drive, setter, accent, KnobSize::medium());
            });
            let mode_variants = [(TremMode::Optical, "Optical"), (TremMode::Harmonic, "Harmonic")];
            draw_enum_row(ui, setter, &params.trem_mode, &mode_variants, accent);
            draw_enum_row(ui, setter, &params.shape, &shape_variants, accent);
        }
        ModMode::SyncTrem => {
            draw_enum_row(ui, setter, &params.subdiv, &subdivision_variants(), accent);
            let sync_shapes = trem_shape_variants();
            draw_enum_row(ui, setter, &params.sync_shape, &sync_shapes, accent);
        }
        ModMode::Pan => {
            let pan_shapes = pan_shape_variants();
            draw_enum_row(ui, setter, &params.pan_shape, &pan_shapes, accent);
        }
        ModMode::WowFlutter => {
            ui.horizontal_wrapped(|ui| {
                pui::draw_knob(ui, "Wow", &params.wow, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Flutter", &params.flutter, setter, accent, KnobSize::medium());
                pui::draw_knob(ui, "Drive", &params.drive, setter, accent, KnobSize::medium());
            });
        }
    }
}

fn hint(text: &str) -> egui::RichText {
    egui::RichText::new(text).size(11.0).color(egui::Color32::from_rgb(95, 110, 145))
}

/// Variant tables for the enums that arrive with their copied stage files.
fn subdivision_variants() -> Vec<(stages::synctrem::Subdivision, &'static str)> {
    use stages::synctrem::Subdivision;
    [(Subdivision::Half, "1/2"), (Subdivision::Quarter, "1/4"), (Subdivision::Eighth, "1/8")]
        .into_iter()
        .chain([(Subdivision::Sixteenth, "1/16")])
        .chain([(Subdivision::EighthTriplet, "1/8T"), (Subdivision::SixteenthTriplet, "1/16T")])
        .collect()
}

fn trem_shape_variants() -> Vec<(stages::synctrem::TremShape, &'static str)> {
    use stages::synctrem::TremShape;
    [(TremShape::Sine, "Sine"), (TremShape::Triangle, "Tri")].into_iter().collect()
}

fn pan_shape_variants() -> Vec<(stages::pan::PanShape, &'static str)> {
    use stages::pan::PanShape;
    [(PanShape::Sine, "Sine"), (PanShape::Triangle, "Tri"), (PanShape::SampleHold, "S&H")]
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_sine(i: usize) -> f32 {
        0.9 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin()
    }

    /// A box running at 48 kHz with fresh states and snapped smoothers.
    fn box_at_48k() -> ModPod {
        ModPod { sample_rate: 48_000.0, channels: fresh_channels(48_000.0), ..ModPod::default() }
    }

    /// Run the signal through one mode, choosing the mono or stereo path
    /// the way `process()` would; returns the left/mono output.
    fn run_mode(pod: &mut ModPod, mode: ModMode, input: f32) -> f32 {
        if mode.is_stereo() {
            let (l, _) = pod.process_stereo(mode, input, input);
            l
        } else {
            pod.wet(mode, input, 0)
        }
    }

    #[test]
    fn every_mode_output_stays_bounded() {
        for mode in ModMode::all() {
            let mut pod = box_at_48k();
            for i in 0..48_000 {
                let out = run_mode(&mut pod, mode, input_sine(i));
                assert!(out.abs() <= 2.1, "{:?} output ran away: {out}", mode);
            }
        }
    }

    #[test]
    fn every_mode_produces_signal() {
        // Guards against a mis-wired dispatch arm passing the bound test
        // by simply outputting silence.
        for mode in ModMode::all() {
            let mut pod = box_at_48k();
            let mut energy = 0.0f32;
            for i in 0..48_000 {
                let out = run_mode(&mut pod, mode, input_sine(i));
                energy += out * out;
            }
            let rms = (energy / 48_000.0f32).sqrt();
            assert!(rms > 1e-3, "{:?} came out silent (rms {rms})", mode);
        }
    }

    #[test]
    fn mode_switch_starts_from_silence() {
        // Run the Phaser stage hard so its allpass chain is charged, then
        // simulate the mode switch (sync_mode is what process_one calls
        // when params.mode changes) and confirm the stage behaves like a
        // never-used box. The param layer is host-owned, so the test
        // drives the switch mechanism directly.
        let mut switched = box_at_48k();
        for i in 0..48_000 {
            // wet() routes through sync_mode the way process() does, so
            // last_mode lands on Phaser (dispatch alone would leave it at
            // the default and the reset would never fire).
            let _ = switched.wet(ModMode::Phaser, input_sine(i), 0);
        }
        switched.sync_mode(ModMode::Chorus);
        let after_switch = switched.dispatch(ModMode::Phaser, 0.5, 0);

        let mut fresh = box_at_48k();
        let first = fresh.dispatch(ModMode::Phaser, 0.5, 0);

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
            let mut pod = box_at_48k();
            let mut prev = 0.0f32;
            let mut max_delta = 0.0f32;
            let mut min_fade = 1.0f32;
            let mut end_fade = 0.0f32;
            for i in 0..2_400 {
                let input = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin();
                let wet = pod.process_one(input, 0);
                let stomped = match stomp {
                    Some((a, b)) => i >= a && i < b,
                    None => false,
                };
                let fade = pod.fade_step(stomped);
                min_fade = min_fade.min(fade);
                let out = ModPod::mix(input, wet, fade);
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
        pedal_shared::param_audit::assert_params_are_honest(&ModPodParams::default());
    }
}
