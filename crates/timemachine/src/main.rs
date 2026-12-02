#![cfg(feature = "standalone")]
use nice_plug::prelude::*;
use timemachine::TimeMachine;
fn main() {
    nice_export_standalone::<TimeMachine>();
}
