//! The agent audio probe — `cargo run -p dsp_audit --bin audio_probe --release`.
//!
//! Renders every box × mode through the real per-sample path (and the real
//! `Plugin::process` path), then writes artifacts under `target/audio_probe/`:
//!
//! ```text
//! target/audio_probe/
//!   report.md                       verdict table + flagged crimes
//!   <box>/<mode>.<stimulus>.wav     the actual audio, for listening
//!   <box>/<mode>.<stimulus>.png     waveform (top) + spectrogram (bottom)
//! ```
//!
//! Options:
//!
//! ```text
//! --box NAME        only one box (e.g. timemachine)
//! --mode KEY        only one mode key (e.g. delay)
//! --out DIR         output root (default: target/audio_probe)
//! ```

use std::path::PathBuf;

use dsp_audit::plot::{stereo_plot, write_png};
use dsp_audit::probe::{analyze, probe_one};
use dsp_audit::targets::all_targets;

fn main() {
    let mut only_box: Option<String> = None;
    let mut only_mode: Option<String> = None;
    let mut out_dir = PathBuf::from("target/audio_probe");
    let mut sweep = false;
    let mut latch = false;
    let mut sample_rate = 48_000.0f32;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--box" => {
                i += 1;
                only_box = args.get(i).cloned();
            }
            "--mode" => {
                i += 1;
                only_mode = args.get(i).cloned();
            }
            "--out" => {
                i += 1;
                if let Some(dir) = args.get(i) {
                    out_dir = PathBuf::from(dir);
                }
            }
            "--rate" => {
                i += 1;
                if let Some(rate) = args.get(i).and_then(|r| r.parse::<f32>().ok()) {
                    sample_rate = rate;
                }
            }
            "--sweep" => sweep = true,
            "--latch" => latch = true,
            other => {
                eprintln!("unknown flag: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let seconds = 3.0f32;
    let stimuli = ["sine220", "pluck", "sweep", "burst", "impulse"];

    // Knob sweep mode: walk every parameter of the selected box/mode and flag
    // the positions that kill (or blow up) the output.
    if sweep {
        let mut flagged = 0usize;
        for target in all_targets() {
            if let Some(filter) = &only_box {
                if target.name != filter {
                    continue;
                }
            }
            for mode in &target.modes {
                if let Some(filter) = &only_mode {
                    if mode != filter {
                        continue;
                    }
                }
                let stepper = (target.build)(sample_rate);
                let ids = dsp_audit::probe::param_ids(&stepper.params());
                for id in ids {
                    if id == "mode" || id == "bypass" {
                        continue;
                    }
                    let rows = dsp_audit::probe::sweep_param(&target.build, mode, &id, sample_rate);
                    let silent: Vec<String> = rows
                        .iter()
                        .filter(|r| r.rms < 1e-4)
                        .map(|r| format!("{:.2}", r.normalized))
                        .collect();
                    let nan = rows.iter().map(|r| r.nonfinite).sum::<usize>();
                    let rms_span = {
                        let min = rows.iter().map(|r| r.rms).fold(f32::MAX, f32::min);
                        let max = rows.iter().map(|r| r.rms).fold(0.0f32, f32::max);
                        (min, max)
                    };
                    let dead = (rms_span.1 - rms_span.0).abs() < 1e-6;
                    if !silent.is_empty() || nan > 0 || dead {
                        flagged += 1;
                        println!(
                            "{}/{mode}/{id}: silent at [{}]  nan={}  dead={}  rms {:.5}..{:.5}",
                            target.name,
                            silent.join(", "),
                            nan,
                            dead,
                            rms_span.0,
                            rms_span.1
                        );
                    }
                }
            }
        }
        if flagged == 0 {
            println!("sweep: nothing flagged");
        }
        return;
    }

    // Latch test: walk one box through the crime scene and report each phase.
    if latch {
        let mut flagged = 0usize;
        for target in all_targets() {
            if let Some(filter) = &only_box {
                if target.name != filter {
                    continue;
                }
            }
            println!("== {} latch test ==", target.name);
            let phases = dsp_audit::probe::latch_test(&target.build, sample_rate, &target.modes);
            let baseline = phases.first().map(|p| p.rms).unwrap_or(0.0);
            for phase in &phases {
                let healed = phase.rms > baseline * 0.1;
                let marker = if phase.nonfinite > 0 {
                    flagged += 1;
                    "!! NONFINITE"
                } else if !healed && phase.label.contains("after") {
                    flagged += 1;
                    "!! MUTED"
                } else {
                    "ok"
                };
                println!(
                    "  {:<40} rms {:.5}  peak {:.3}  nonfinite {}  {}",
                    phase.label, phase.rms, phase.peak, phase.nonfinite, marker
                );
            }
        }
        if flagged == 0 {
            println!("latch: nothing flagged");
        } else {
            std::process::exit(1);
        }
        return;
    }

    let mut report = String::new();
    report.push_str("# audio probe report\n\n");
    report.push_str(&format!(
        "Sample rate {sample_rate:.0} Hz, {seconds:.1} s renders. `path diff` is the worst \
         sample-for-sample disagreement between the golden per-sample path and the real \
         `Plugin::process` path at identical settings — anything above ~1e-5 means the two \
         paths disagree.\n\n"
    ));
    report.push_str(
        "| box | mode | stimulus | rms | peak | dc | clip | nan | pitch Hz | tail s | path diff | verdict |\n",
    );
    report.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|\n");

    let mut flagged = Vec::new();

    for target in all_targets() {
        if let Some(filter) = &only_box {
            if target.name != filter {
                continue;
            }
        }
        for mode in &target.modes {
            if let Some(filter) = &only_mode {
                if mode != filter {
                    continue;
                }
            }
            let box_dir = out_dir.join(target.name);
            std::fs::create_dir_all(&box_dir).expect("create box dir");

            for stimulus_name in stimuli {
                let probe = probe_one(
                    &target.build,
                    target.name,
                    mode,
                    stimulus_name,
                    sample_rate,
                    seconds,
                );

                // Artifacts: WAV for the ears, PNG for the eyes. A fresh
                // instance keeps every stimulus render independent.
                let mut stepper = (target.build)(sample_rate);
                let stem = format!("{mode}.{stimulus_name}");
                let input = dsp_audit::probe::stimulus(stimulus_name, sample_rate, seconds);
                let mut left = Vec::with_capacity(input.len());
                let mut right = Vec::with_capacity(input.len());
                for &x in &input {
                    let (l, r) = stepper.frame(mode, x, x);
                    left.push(l);
                    right.push(r);
                }
                let wav_path = box_dir.join(format!("{stem}.wav"));
                if let Err(error) = write_stereo_wav(&wav_path, &left, &right, sample_rate as u32) {
                    eprintln!("wav {stem}: {error}");
                }

                let plot =
                    stereo_plot(&left, &right, sample_rate, &format!("{} / {stem}", target.name));
                let png_path = box_dir.join(format!("{stem}.png"));
                if let Err(error) = write_png(&png_path, &plot) {
                    eprintln!("png {stem}: {error}");
                }

                let a = &probe.analysis;
                let pitch =
                    a.pitch_hz.map(|hz| format!("{hz:.1}")).unwrap_or_else(|| "-".to_string());
                let diff =
                    probe.path_diff.map(|d| format!("{d:.2e}")).unwrap_or_else(|| "-".to_string());
                let verdict = probe.verdict().unwrap_or_else(|| "ok".to_string());
                if verdict != "ok" {
                    flagged.push(format!(
                        "{}/{mode}/{stimulus_name}: {verdict} (rms {:.4}, peak {:.3}, pitch {})",
                        target.name, a.rms, a.peak, pitch
                    ));
                }
                report.push_str(&format!(
                    "| {} | {} | {} | {:.4} | {:.3} | {:.4} | {} | {} | {} | {:.2} | {} | {} |\n",
                    target.name,
                    mode,
                    stimulus_name,
                    a.rms,
                    a.peak,
                    a.dc,
                    a.clipped,
                    a.nonfinite,
                    pitch,
                    a.tail_seconds,
                    diff,
                    verdict,
                ));
            }
        }
    }

    report.push_str("\n## Flagged\n\n");
    if flagged.is_empty() {
        report.push_str("Nothing flagged.\n");
    } else {
        for line in &flagged {
            report.push_str(&format!("- {line}\n"));
        }
    }

    std::fs::create_dir_all(&out_dir).expect("create out dir");
    let report_path = out_dir.join("report.md");
    std::fs::write(&report_path, &report).expect("write report");
    println!("{}", report);
    println!("report: {}", report_path.display());
    if !flagged.is_empty() {
        std::process::exit(1);
    }
}

/// Minimal 16-bit stereo WAV writer (mirrors `pedal_shared::render::write_wav`).
fn write_stereo_wav(
    path: &std::path::Path,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
) -> std::io::Result<()> {
    use std::io::Write as _;

    let frames = left.len().min(right.len());
    let data_len = (frames * 4) as u32;
    let mut file = std::fs::File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_be_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_be_bytes())?;
    file.write_all(&1u16.to_be_bytes())?; // PCM
    file.write_all(&2u16.to_be_bytes())?; // stereo
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&(sample_rate * 4).to_le_bytes())?;
    file.write_all(&4u16.to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_len.to_le_bytes())?;
    for i in 0..frames {
        for sample in [left[i], right[i]] {
            let pcm = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            file.write_all(&pcm.to_le_bytes())?;
        }
    }
    Ok(())
}

/// Keep `analyze` reachable from the binary's dependency surface even when a
/// future refactor moves probing around.
#[allow(dead_code)]
fn _touch(samples: &[f32]) {
    let _ = analyze(samples, 48_000.0);
}
