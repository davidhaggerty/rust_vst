//! Editor adapter that keeps the pedal crates on one closure-shaped UI.
//!
//! Every pedal draws its window as
//!
//! ```ignore
//! move |ui, setter| { /* panels, knobs, scopes */ }
//! ```
//!
//! `nice-plug-egui` 0.6 drives editors through the [`NiceEguiApp`] trait: a
//! build/close hook pair plus a `ui()` method that receives own `Ui`. This
//! module wraps a single draw closure into that trait, so the window plumbing
//! — repaint notifier, settings, parameter setter — lives here once instead of
//! in all 74 pedals.
//!
//! Call sites use [`pedal_editor`] in `Plugin::editor()`, [`EditorState`] for
//! the persisted `#[persist = "editor-state"]` field, and [`PedalEguiEditor`]
//! as their `Plugin::Editor`.

use std::sync::Arc;
use std::time::Instant;

use nice_plug::context::gui::{GuiContext, ParamSetter};
use nice_plug::editor::dpi::{LogicalSize, Size};
use nice_plug_egui::{
    create_egui_editor, EguiEditor, EguiEditorState, EguiNiceSettings, Frame, NiceEguiApp,
    RepaintNotifier,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Re-export of the egui version nice-plug draws with, so pedals never pin a
/// second copy.
pub use egui;

/// The draw closure: egui's `Ui` plus a parameter setter.
pub type DrawFn = Box<dyn FnMut(&mut egui::Ui, &ParamSetter) + Send>;

/// The editor type every pedal names in `impl Plugin { type Editor = ... }`.
pub type PedalEguiEditor = EguiEditor<PedalEditor>;

/// Build the editor state for a window of the given size.
pub fn editor_state(width: u32, height: u32) -> Arc<EguiEditorState> {
    EguiEditorState::from_size(Size::Logical(LogicalSize::new(width as f64, height as f64)), 1.0)
}

/// A persisted editor window size.
///
/// `nice-plug-egui`'s [`EguiEditorState`] is not serializable, so the pedals
/// persist this wrapper instead: it writes the window size into the plugin
/// state and rebuilds the live editor state from it on load.
#[derive(Clone, Debug)]
pub struct EditorState(Arc<EguiEditorState>);

impl EditorState {
    /// Create a state for a window of `width` × `height` logical points.
    pub fn new(width: u32, height: u32) -> Self {
        Self(editor_state(width, height))
    }

    /// The live editor state to hand to [`pedal_editor`].
    pub fn state(&self) -> Arc<EguiEditorState> {
        self.0.clone()
    }
}

impl Serialize for EditorState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let size = self.0.size().to_logical::<f32>(1.0);

        (size.width, size.height).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EditorState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (width, height) = <(f32, f32)>::deserialize(deserializer)?;

        Ok(Self(editor_state(width.max(1.0) as u32, height.max(1.0) as u32)))
    }
}

/// A nice-plug egui app that delegates drawing to a pedal's closure.
pub struct PedalEditor {
    draw: DrawFn,
    gui_context: Option<GuiContext>,
}

impl NiceEguiApp for PedalEditor {
    fn build(
        &mut self,
        _egui_ctx: egui::Context,
        gui_context: GuiContext,
        _frame: &mut Frame,
    ) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        self.gui_context = Some(gui_context);

        Ok(())
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        // Host-input diagnostic; no-op unless `PEDAL_INPUT_LOG` is set.
        diag_pointer(ui);

        let Some(gui_context) = self.gui_context.as_ref() else {
            return;
        };

        // The pedals own the root `CentralPanel`, and egui 0.37 panels are
        // `Ui`-based, so the window's `Ui` is handed straight through.
        let setter = gui_context.param_setter();
        (self.draw)(ui, &setter);
    }

    fn editor_closed(&mut self) {
        // Release the GUI context so a reopened window gets a fresh one.
        self.gui_context = None;
    }
}

/// Per-frame bookkeeping for [`diag_pointer`].
struct PointerDiag {
    last: String,
    frames: u64,
    first: Instant,
    last_beat: Instant,
}

/// Optional host diagnostic, enabled by setting `PEDAL_INPUT_LOG` in the
/// environment the DAW inherits (`launchctl setenv PEDAL_INPUT_LOG 1`, then
/// relaunch the host).
///
/// Appends to `/tmp/pedal_input.log` whenever the pointer state changes, plus
/// a one-second heartbeat, so a run inside a host answers three questions at
/// once: are passes running at all, do pointer events arrive, and do their
/// coordinates fall inside the layout rect. An embedded editor that draws one
/// frame and then never runs another pass looks exactly like a dead UI, and
/// this tells the two apart.
fn diag_pointer(ui: &egui::Ui) {
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    static ENABLED: OnceLock<bool> = OnceLock::new();
    static DIAG: OnceLock<Mutex<PointerDiag>> = OnceLock::new();

    if !*ENABLED.get_or_init(|| std::env::var_os("PEDAL_INPUT_LOG").is_some()) {
        return;
    }

    let now = Instant::now();
    let snapshot = ui.ctx().input(|i| {
        format!(
            "hover={:?} interact={:?} down={} pressed={} ppp={}",
            i.pointer.hover_pos(),
            i.pointer.interact_pos(),
            i.pointer.any_down(),
            i.pointer.any_pressed(),
            i.pixels_per_point,
        )
    });

    let diag = DIAG.get_or_init(|| {
        Mutex::new(PointerDiag { last: String::new(), frames: 0, first: now, last_beat: now })
    });
    let Ok(mut d) = diag.lock() else {
        return;
    };
    d.frames += 1;

    let heartbeat = now.duration_since(d.last_beat).as_millis() >= 1_000;
    if snapshot == d.last && !heartbeat {
        return;
    }
    d.last.clone_from(&snapshot);
    if heartbeat {
        d.last_beat = now;
    }
    let elapsed = now.duration_since(d.first).as_millis();
    let frames = d.frames;
    drop(d);

    let line = format!("t={elapsed}ms frames={frames} {snapshot} ui={:?}\n", ui.max_rect());
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open("/tmp/pedal_input.log")
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Wrap a pedal's draw closure into a nice-plug editor.
pub fn pedal_editor(
    state: Arc<EguiEditorState>,
    draw: impl FnMut(&mut egui::Ui, &ParamSetter) + Send + 'static,
) -> Option<PedalEguiEditor> {
    create_egui_editor(
        state,
        RepaintNotifier::new(),
        EguiNiceSettings::new(),
        PedalEditor { draw: Box::new(draw), gui_context: None },
    )
}
