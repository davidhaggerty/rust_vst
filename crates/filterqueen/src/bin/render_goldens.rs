//! Regenerate `tests/golden/features.json` — the committed feature goldens
//! every mode × signal is compared against in `tests/render_harness.rs`.
//!
//! Run in the debug profile (that is what the tests use):
//! `cargo run -p filterqueen --bin filterqueen_goldens`
//! Optionally dump the rendered WAVs somewhere inspectable:
//! `cargo run -p filterqueen --bin filterqueen_goldens -- --wavs target/render_wavs`

use std::io;

use filterqueen::render::{golden_path, mode_keys, render_keyed};
use pedal_shared::render as harness;

fn main() -> io::Result<()> {
    let entries = harness::render_all(&mode_keys(), render_keyed);
    let golden = harness::golden_file(entries);
    harness::save_golden(&golden_path(), &golden)?;
    println!("wrote {} ({} entries)", golden_path().display(), golden.entries.len());

    if let Some(dir) = harness::wavs_dir_from_args() {
        harness::write_wavs(&dir, &mode_keys(), render_keyed)?;
        println!("wrote WAVs to {}", dir.display());
    }
    Ok(())
}
