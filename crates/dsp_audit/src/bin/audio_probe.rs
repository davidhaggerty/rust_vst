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
use std::path::PathBuf;

use dsp_audit::probe::{probe_one, spectrogram, spectrogram_image, waveform_image, write_png};
use dsp_audit::targets::all_targets;

const USAGE: &str = "audio_probe [--box NAME] [--mode KEY] [--rate HZ] [--out DIR [--report-only] | --sweep [--param ID] [--verbose] | --latch]";

#[derive(Debug)]
struct Options {
    box_name: Option<String>,
    mode: Option<String>,
    out: Option<PathBuf>,
    rate: u32,
    sweep: bool,
    latch: bool,
    param: Option<String>,
    verbose: bool,
    report_only: bool,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let mut o = Options {
        box_name: None,
        mode: None,
        out: None,
        rate: 48_000,
        sweep: false,
        latch: false,
        param: None,
        verbose: false,
        report_only: false,
    };
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag.as_str() {
            "--box" => o.box_name = Some(value()?),
            "--mode" => o.mode = Some(value()?),
            "--out" => o.out = Some(value()?.into()),
            "--param" => o.param = Some(value()?),
            "--rate" => {
                o.rate = value()?
                    .parse()
                    .ok()
                    .filter(|r| (16_000..=384_000).contains(r))
                    .ok_or("--rate must be an integer from 16000 to 384000 Hz")?
            }
            "--sweep" => o.sweep = true,
            "--latch" => o.latch = true,
            "--verbose" => o.verbose = true,
            "--report-only" => o.report_only = true,
            _ => return Err(format!("unknown flag: {flag}")),
        }
    }
    if (o.sweep && o.latch)
        || (o.latch && o.mode.is_some())
        || ((o.sweep || o.latch) && (o.out.is_some() || o.report_only))
        || (!o.sweep && (o.param.is_some() || o.verbose))
    {
        return Err("incompatible options".into());
    }
    Ok(o)
}

fn usage_error(error: &str) -> ! {
    eprintln!("{error}\n{USAGE}");
    std::process::exit(2)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}");
        return;
    }
    let o = parse(args).unwrap_or_else(|e| usage_error(&e));
    let sample_rate = o.rate as f32;
    let out_dir = o.out.unwrap_or_else(|| PathBuf::from("target/audio_probe"));
    let mut targets = all_targets();
    targets.retain(|target| o.box_name.as_deref().is_none_or(|name| target.name == name));
    for target in &mut targets {
        target.modes.retain(|mode| o.mode.as_ref().is_none_or(|key| mode == key));
    }
    targets.retain(|target| !target.modes.is_empty());
    if targets.is_empty() {
        usage_error("no box/mode matches the filters");
    }

    let seconds = 3.0f32;
    let stimuli = ["sine220", "pluck", "sweep", "burst", "impulse", "stereo"];

    if o.sweep {
        let (mut tested, mut unchanged, mut muted, mut hot, mut nonfinite) = (0, 0, 0, 0, 0);
        for target in &targets {
            let ids = dsp_audit::probe::param_ids(&(target.build)(sample_rate).params());
            for mode in &target.modes {
                for id in &ids {
                    if matches!(id.as_str(), "mode" | "bypass")
                        || o.param.as_ref().is_some_and(|filter| filter != id)
                    {
                        continue;
                    }
                    let rows = dsp_audit::probe::sweep_param(&target.build, mode, id, sample_rate)
                        .unwrap_or_else(|e| usage_error(&e));
                    tested += 1;
                    let max_delta = rows.iter().map(|r| r.difference_rms).fold(0.0, f32::max);
                    let invalid = rows.iter().any(|r| r.nonfinite > 0);
                    let silent = rows.iter().any(|r| r.rms < 1e-4);
                    let full_scale = rows.iter().any(|r| r.near_full_scale > 0);
                    let same = !invalid && max_delta <= 1e-6;
                    unchanged += usize::from(same);
                    muted += usize::from(silent);
                    hot += usize::from(full_scale);
                    nonfinite += usize::from(invalid);
                    if o.verbose || o.param.is_some() || silent || full_scale || invalid {
                        println!(
                            "{}/{mode}/{id}: {} (max stereo delta {max_delta:.3e})",
                            target.name,
                            if invalid {
                                "non-finite"
                            } else if same {
                                "no change under probe"
                            } else {
                                "responds"
                            }
                        );
                        for r in rows {
                            println!("  {:.2} rms {:.5} peak {:.3} side {:.5} treble {:.5} delta {:.3e} near-full-scale {} nonfinite {}{}",
                                r.normalized, r.rms, r.peak, r.side_rms, r.treble_proxy, r.difference_rms,
                                r.near_full_scale, r.nonfinite, if r.rms < 1e-4 { " quiet" } else { "" });
                        }
                    }
                }
            }
        }
        if tested == 0 {
            usage_error("no sweepable parameter matches the filters");
        }
        println!("sweep: {tested} parameter/mode pairs, {unchanged} no change under probe, {muted} quiet, {hot} near-full-scale, {nonfinite} non-finite");
        if nonfinite > 0 {
            std::process::exit(1);
        }
        return;
    }

    // Latch test: walk one box through the crime scene and report each phase.
    if o.latch {
        let mut flagged = 0usize;
        for target in &targets {
            println!("== {} latch test ==", target.name);
            let phases = dsp_audit::probe::latch_test(&target.build, sample_rate, &target.modes);
            let baseline = phases.first().map(|p| p.rms).unwrap_or(0.0);
            for phase in &phases {
                let healed = phase.rms > baseline * 0.1;
                let marker = if phase.nonfinite > 0 {
                    flagged += 1;
                    "!! NONFINITE"
                } else if (phase.label == "baseline" && baseline < 1e-4)
                    || (!healed && phase.label.contains("after"))
                {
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
        "| box | mode | stimulus | rms | peak | dc | near-full-scale | nonfinite | pitch Hz | tail s | path diff | verdict |\n",
    );
    report.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|\n");

    let mut flagged = Vec::new();

    for target in &targets {
        for mode in &target.modes {
            let box_dir = out_dir.join(target.name);
            std::fs::create_dir_all(&box_dir).expect("create box dir");

            for stimulus_name in stimuli {
                let (probe, left, right) = probe_one(
                    &target.build,
                    target.name,
                    mode,
                    stimulus_name,
                    sample_rate,
                    seconds,
                );

                if !o.report_only {
                    let stem = format!("{mode}.{stimulus_name}");
                    let wav_path = box_dir.join(format!("{stem}.wav"));
                    if let Err(error) =
                        write_stereo_wav(&wav_path, &left, &right, sample_rate as u32)
                    {
                        eprintln!("wav {stem}: {error}");
                        std::process::exit(1);
                    }

                    let width = 1100usize;
                    let wave_h = 180usize;
                    let spec_h = 320usize;
                    let wave = waveform_image(&left, width, wave_h);
                    let spec = spectrogram_image(
                        &spectrogram(&left, 2048, 512),
                        sample_rate,
                        width,
                        spec_h,
                    );
                    // Stack waveform over spectrogram in one PNG.
                    let mut stacked = wave.clone();
                    stacked.height = wave_h + spec_h;
                    stacked.pixels.resize(width * (wave_h + spec_h) * 4, 0);
                    for y in 0..spec_h {
                        for x in 0..width {
                            let src = (y * width + x) * 4;
                            let dst = ((y + wave_h) * width + x) * 4;
                            stacked.pixels[dst..dst + 4]
                                .copy_from_slice(&spec.pixels[src..src + 4]);
                        }
                    }
                    let png_path = box_dir.join(format!("{stem}.png"));
                    if let Err(error) = write_png(&png_path, &stacked) {
                        eprintln!("png {stem}: {error}");
                        std::process::exit(1);
                    }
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
                    "| {} | {} | {} | {:.4} | {:.3} | {:.4} | {} | {} | {} | {} | {} | {} |\n",
                    target.name,
                    mode,
                    stimulus_name,
                    a.rms,
                    a.peak,
                    a.dc,
                    a.clipped,
                    a.nonfinite,
                    pitch,
                    probe.tail_seconds.map_or_else(|| "-".into(), |t| format!("{t:.2}")),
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
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?; // PCM
    file.write_all(&2u16.to_le_bytes())?; // stereo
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
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_options() {
        for args in [
            vec!["--rate", "NaN"],
            vec!["--box", "--latch"],
            vec!["--param", "tone"],
            vec!["--latch", "--mode", "delay"],
        ] {
            assert!(parse(args.into_iter().map(str::to_owned)).is_err());
        }
    }

    #[test]
    fn writes_little_endian_stereo_pcm() {
        let path = std::env::temp_dir().join(format!("audio-probe-{}.wav", std::process::id()));
        write_stereo_wav(&path, &[1.0], &[-1.0], 48_000).unwrap();
        let wav = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(&wav[..44], b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data\x04\0\0\0");
        assert_eq!(&wav[44..], &[0xff, 0x7f, 0x01, 0x80]);
    }
}
