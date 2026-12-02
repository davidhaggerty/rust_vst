//! `ui_shots` — render each box's editor to `assets/<crate>.png`.
//!
//! Replaces the Screen Recording path (`screencapture` of a live standalone
//! window) with an offscreen render: no permission prompt, no window, no GPU,
//! so it works after every rebuild and inside CI.
//!
//! ```bash
//! cargo run -p ui_shots --release              # every box → assets/<crate>.png
//! cargo run -p ui_shots --release -- --only dirtbox
//! cargo run -p ui_shots --release -- --list
//! ```

mod render;

use std::path::PathBuf;
use std::process::ExitCode;

use nice_plug::context::gui::ParamSetter;
use pedal_shared::editor::egui;
use render::Shot;

/// Default editors and selected alternate modes at their logical editor sizes.
///
/// Each `make` builds a parameter set, then hands the box's own
/// `draw_ui` to the renderer — the same
/// function the live editor runs. Re-render after changing the editor.
fn shots() -> Vec<Shot> {
    vec![
        Shot {
            name: "dirtbox",
            logical_width: 900,
            logical_height: 592,
            make: || {
                let params = dirtbox::DirtBoxParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    dirtbox::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "timemachine",
            logical_width: 980,
            logical_height: 652,
            make: || {
                let params = timemachine::TimeMachineParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    timemachine::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "hallpass",
            logical_width: 940,
            logical_height: 692,
            make: || {
                let params = hallpass::HallPassParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    hallpass::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "modpod",
            logical_width: 980,
            logical_height: 672,
            make: || {
                let params = modpod::ModPodParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    modpod::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "filterqueen",
            logical_width: 980,
            logical_height: 692,
            make: || {
                let params = filterqueen::FilterQueenParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    filterqueen::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "filterqueen-tilt",
            logical_width: 980,
            logical_height: 692,
            make: || {
                let params = filterqueen::FilterQueenParams::tilt_preview_params();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    filterqueen::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "pitchwitch",
            logical_width: 940,
            logical_height: 632,
            make: || {
                let params = pitchwitch::PitchWitchParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    pitchwitch::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "dynadesk",
            logical_width: 940,
            logical_height: 632,
            make: || {
                let params = dynadesk::DynamicsDeskParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    dynadesk::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "glitchfab",
            logical_width: 980,
            logical_height: 692,
            make: || {
                let params = glitchfab::GlitchFabParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    glitchfab::draw_ui(ui, setter, &params);
                })
            },
        },
        Shot {
            name: "utilstrip",
            logical_width: 940,
            logical_height: 612,
            make: || {
                let params = utilstrip::UtilityStripParams::default();
                Box::new(move |ui: &mut egui::Ui, setter: &ParamSetter| {
                    utilstrip::draw_ui(ui, setter, &params);
                })
            },
        },
    ]
}

fn main() -> ExitCode {
    let mut only: Vec<String> = Vec::new();
    let mut out_dir = PathBuf::from("assets");
    let mut pixels_per_point = 2.0f32;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--only" => {
                index += 1;
                match args.get(index) {
                    Some(name) => only.push(name.clone()),
                    None => {
                        eprintln!("--only needs a crate name");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--out-dir" => {
                index += 1;
                match args.get(index) {
                    Some(dir) => out_dir = PathBuf::from(dir),
                    None => {
                        eprintln!("--out-dir needs a path");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--ppp" => {
                index += 1;
                match args.get(index).and_then(|value| value.parse::<f32>().ok()) {
                    Some(ppp) if (0.25..=4.0).contains(&ppp) => pixels_per_point = ppp,
                    _ => {
                        eprintln!("--ppp needs a scale factor from 0.25 to 4.0");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--list" => {
                for shot in shots() {
                    println!(
                        "{:<12} {}x{} logical",
                        shot.name, shot.logical_width, shot.logical_height
                    );
                }
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument: {other}");
                print_help();
                return ExitCode::FAILURE;
            }
        }
        index += 1;
    }

    let all = shots();
    for name in &only {
        if !all.iter().any(|shot| shot.name == name) {
            eprintln!("unknown view {name}; run with --list to see the names");
            return ExitCode::FAILURE;
        }
    }
    let selected: Vec<&Shot> = if only.is_empty() {
        all.iter().collect()
    } else {
        all.iter().filter(|shot| only.iter().any(|name| name == shot.name)).collect()
    };
    let mut failures = 0;
    for shot in selected {
        let path = out_dir.join(format!("{}.png", shot.name));
        match render::render_to_png(shot, &path, pixels_per_point) {
            Ok((width, height)) => {
                println!("{}: {}x{} → {}", shot.name, width, height, path.display());
            }
            Err(error) => {
                failures += 1;
                eprintln!("{}: {}", shot.name, error);
            }
        }
    }

    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn print_help() {
    println!(
        "ui_shots — render box editors to PNG with no window and no permissions\n\
         \n\
         Usage: cargo run -p ui_shots --release -- [options]\n\
         \n\
         Options:\n\
           --only <crate>   Render one named view (repeatable)\n\
           --out-dir <dir>  Output directory (default: assets)\n\
           --ppp <scale>    Pixels per point, 0.25–4.0 (default: 2.0)\n\
           --list           List the boxes and their sizes\n\
           -h, --help       Show this help"
    );
}
