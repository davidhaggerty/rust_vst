#![cfg(feature = "standalone")]
use modpod::ModPod;
use nice_plug::prelude::*;
fn main() {
    nice_export_standalone::<ModPod>();
}
