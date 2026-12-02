#![cfg(feature = "standalone")]
use glitchfab::GlitchFab;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<GlitchFab>();
}
