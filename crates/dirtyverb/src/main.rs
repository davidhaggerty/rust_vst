#![cfg(feature = "standalone")]
use dirtyverb::DirtyVerb;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<DirtyVerb>();
}
