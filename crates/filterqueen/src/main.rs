#![cfg(feature = "standalone")]
use filterqueen::FilterQueen;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<FilterQueen>();
}
