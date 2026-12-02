#![cfg(feature = "standalone")]
use nice_plug::prelude::*;
use pitchwitch::PitchWitch;
fn main() {
    nice_export_standalone::<PitchWitch>();
}
