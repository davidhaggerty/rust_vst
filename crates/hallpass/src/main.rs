#![cfg(feature = "standalone")]
use hallpass::HallPass;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<HallPass>();
}
