#![cfg(feature = "standalone")]
use dirtbox::DirtBox;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<DirtBox>();
}
