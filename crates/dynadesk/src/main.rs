#![cfg(feature = "standalone")]
use dynadesk::DynamicsDesk;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<DynamicsDesk>();
}
