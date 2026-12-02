#![cfg(feature = "standalone")]
use nice_plug::prelude::*;
use utilstrip::UtilityStrip;
fn main() {
    nice_export_standalone::<UtilityStrip>();
}
