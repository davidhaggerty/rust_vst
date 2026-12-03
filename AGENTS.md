# Agent Guide for `rust_vst`

Guide for AI agents (and humans) working in this repo. This project contains Rust VST3/CLAP audio plugins built with [`nice-plug`](https://codeberg.org/RustAudio/nice-plug). Each plugin is a separate crate under `crates/`. The workspace is defined in the root `Cargo.toml`.

## Project overview

This is a personal/experimental Rust workspace that produces pedal-style audio effect plugins. The build, test, and release tooling targets macOS. The nine multifx **boxes** are listed under [Multifx boxes](#multifx-boxes).

Each box groups related effects behind one mode selector:

- `DirtBox` (`crates/dirtbox`): Fuzz · Gated Fuzz · Octave · Metal · Overdrive · Boost · Bass Sat · Tube Screamer.
- `TimeMachine` (`crates/timemachine`): Delay · Dual · Shimmer · Tape · Lo-Fi · Freeze · Cascade · Ducking · Ping-Pong · Reverse · Stutter.
- `HallPass` (`crates/hallpass`): Hall · Spring · Plate · Gated · Swell.
- `ModPod` (`crates/modpod`): Chorus · Flanger · Phaser · Univibe · Vibrato · Tremolo · Sync Trem · Pan · Wow & Flutter.
- `FilterQueen` (`crates/filterqueen`): Auto-Wah · Manual Wah · LFO Filter · Env Filter · Formant · 6-Band · Para-EQ · Tilt.
- `PitchWitch` (`crates/pitchwitch`): Shift · Harmonize · Tape-Stop · Bend · Sub-Octave.
- `DynamicsDesk` (`crates/dynadesk`): Comp · Opto · Limiter · Gate · Swell.
- `GlitchFab` (`crates/glitchfab`): Glitch · BitCrush · Vinyl · Step-Gate · Ring-Mod · Noise · Granular.
- `UtilityStrip` (`crates/utilstrip`): Mono · Widen · M/S · Doubler.

`xtask` provides the standard `nice-plug` packaging helper entry point (`cargo xtask`). The deploy scripts in `scripts/` are the preferred way to build and install bundles.

## Technology stack

- **Language**: Rust, edition 2021.
- **Plugin framework**: [`nice-plug`](https://codeberg.org/RustAudio/nice-plug) (`nice_plug` + `nice_plug_egui`), pinned to crates.io releases `0.4.2` / `0.6.0`. The VST3 backend uses the `vst3` crate.
- **GUI**: immediate-mode `egui` 0.37 via `nice_plug_egui`, re-exported through `pedal_shared::editor::egui`.
- **Target OS**: macOS only. The deploy scripts assemble macOS bundles, the installer uses `~/Library/Audio/Plug-Ins/VST3`, and the workflows run on macOS.
- **Plugin formats**: VST3 and CLAP. Every plugin implements both `ClapPlugin` and `Vst3Plugin` and exports them with `nice_export_clap!`/`nice_export_vst3!`.

## Workspace structure

```
.
├── Cargo.toml                 # Workspace manifest
├── Cargo.lock                 # Pinned dependencies (committed)
├── .cargo/config.toml         # Defines `cargo xtask` alias
├── scripts/
│   ├── pedal_deploy.toml      # Single source of truth for pedal registry
│   ├── bundle.sh              # Build .vst3 bundles (--universal for fat binaries)
│   ├── install.sh             # Install bundles to ~/Library/Audio/Plug-Ins/VST3
│   ├── install_release.sh     # End-user installer (ships in release zips as install.sh)
│   ├── package_release.sh     # Package target/bundled into a release zip + SHA256SUMS
│   ├── sign_release.sh        # Codesign bundles, optionally notarize + staple
│   ├── gen_catalog.sh         # Regenerate README catalog + TESTING.md from the registry
│   └── deploy_all_pedals.sh   # Bundle + install wrapper
├── crates/
│   ├── pedal_shared/          # Shared DSP helpers, egui widgets, and theme palettes
│   ├── dirtbox/               # DirtBox (multifx box)
│   ├── timemachine/           # TimeMachine (multifx box)
│   ├── hallpass/              # HallPass (multifx box)
│   ├── modpod/                # ModPod (multifx box)
│   ├── filterqueen/           # FilterQueen (multifx box)
│   ├── pitchwitch/            # PitchWitch (multifx box)
│   ├── dynadesk/              # DynamicsDesk (multifx box)
│   ├── glitchfab/             # GlitchFab (multifx box)
│   ├── utilstrip/             # UtilityStrip (multifx box)
│   ├── dsp_audit/             # Offline measurement harness
│   └── ui_shots/              # Offscreen editor renderer
├── docs/                      # Measured behaviour + visualization roadmap
└── xtask/                     # nice-plug packaging helper
```

Each pedal crate:

- `Cargo.toml` declares `crate-type = ["cdylib", "lib"]` and depends on `pedal_shared`.
- `src/lib.rs` is the plugin entry point: defines the plugin struct, `Params`, `Plugin` impl, `editor()` UI, `process()` function, and CLAP/VST3 exports.
- `src/stages/` contains per-effect processing stages.
- `src/stages/mod.rs` lists the stage modules.

### Shared crate: `pedal_shared`

`crates/pedal_shared` holds the shared DSP helpers and egui widgets. Pedals depend on it via `pedal_shared = { path = "../pedal_shared" }`.

- `pedal_shared::dsp` (re-exported at the crate root, so `use pedal_shared::{lerp, one_pole_lp, fast_tanh, safety_limit, db_to_gain, CachedOnePoleLP, ...}` works): `one_pole_lp`, `one_pole_hp`, `tone_to_cutoff`, `lerp`, `quantize`, `smoothstep`, `hard_clip`, `foldback_clip`, `read_ring`, `wrap_phase`, `fast_tanh` (clamped Pade), `db_to_gain` (wraps `nice_plug::util::db_to_gain`), `safety_limit`, `dc_alpha_from_sample_rate`, and the `CachedOnePoleLP` struct. All allocation-free and `#[inline]`, safe for the audio thread.
- `pedal_shared::ui`: palettes and shared egui widgets. The `src/ui/`
  directory contains `header.rs` (previews and mode tabs); `ui.rs` holds
  the palettes, knob implementation, and panel helpers.
  Knobs use drag, Shift+drag for fine control, scroll to nudge, and
  double-click to reset. Other shared modules include `sync` (tempo),
  `param_audit` (parameter test helpers), `render` (golden harness), and
  `units` (parameter units).
- `pedal_shared::scenery`: `Scenery::desert_dusk(accent)` / `::synth_grid` / `::cactus_dawn` / `::deep_space` / `::starfall` / `::glitch_static` / `::neon_rift`, each with `.header(points)` and `.paint(ui, rect)`. Procedural egui-shape backgrounds; static by design (detail hashes off the art rect, no repaint clock).
- DSP helpers used by a stage are imported with `use pedal_shared::{...}` at the top of the stage file (not `use crate::{...}`).

When adding a new shared DSP helper or widget, put it in `pedal_shared` rather than re-duplicating it per pedal.

## Pedal registry

`scripts/pedal_deploy.toml` is the single source of truth for build/install scripts. Each entry has:

```toml
[[pedal]]
crate = "crate_name"        # cargo package name
plugin = "PluginName"       # PascalCase display name for the .vst3 bundle
dir = "crate_dir"           # optional: directory under crates/ if it differs from crate name
modes = "A · B · C"         # required on a shipping box: the mode roster, verbatim from the crate's `label()`
status = "untested"         # "untested" (default) or "stable" — see TESTING.md
tested_on = "..."           # optional: where/when a human verified the pedal
```

Every entry carries a `modes` list. When adding a new pedal, add one `[[pedal]]` block here so the scripts pick it up automatically. After changing `modes`, `status`, or `tested_on`, run `./scripts/gen_catalog.sh` to refresh the README catalog and `TESTING.md` (`--check` verifies they are current).

## Build and test commands

Quick workspace check:

```bash
cargo check
```

Build one crate:

```bash
cargo build -p modpod
```

Release build all crates (produces `target/release/lib<crate_name>.dylib`):

```bash
cargo build --release
```

Run the nice-plug xtask helper:

```bash
cargo xtask --help
```

**Tests**: Run `cargo test --locked --workspace --all-targets` for DSP,
parameter-surface, and golden render tests. CI also checks rustfmt and runs
Clippy with all features. See [TESTING.md](TESTING.md) for the release gates.

## Bundle and install scripts

Build and source-install tooling reads the TOML registry. The release installer discovers bundles next to its script or in the zip. The bundle and source-install scripts accept repeatable `--only` and `--exclude` filters. The crate name (not plugin name) is used for filtering.

### `scripts/bundle.sh`

Builds release binaries and creates `.vst3` macOS bundles under `target/bundled/`.

```bash
./scripts/bundle.sh                                    # all
./scripts/bundle.sh --only modpod                      # one
./scripts/bundle.sh --exclude dirtbox --exclude hallpass  # skip
./scripts/bundle.sh --list                             # preview
```

Options: `--only CRATE`, `--exclude CRATE`, `--universal`, `--list`, `--help`

Each bundle contains:

- `Contents/MacOS/<PluginName>` — the renamed `lib<crate>.dylib`.
- `Contents/Info.plist` — generated with `CFBundleIdentifier` set to `com.dhaggerty.<crate>`, bundle executable set to the plugin display name, and version read from the crate's `Cargo.toml`.

### `scripts/install.sh`

Installs `.vst3` bundles to `~/Library/Audio/Plug-Ins/VST3`.

```bash
./scripts/install.sh --build                           # build + install all
./scripts/install.sh --only modpod --build             # one
./scripts/install.sh --build --exclude dirtbox         # skip
./scripts/install.sh --list                            # preview
```

Options: `--only CRATE`, `--exclude CRATE`, `--build`, `--bundle PATH`, `--prune-legacy`, `--dry-run`, `--list`, `--help`

`--build` runs `bundle.sh` for any pedal whose bundle is missing or **older than its sources** — every crate's `src/`, the manifests, or `Cargo.lock`, since each pedal links `pedal_shared` — so a stale bundle is never installed silently. Without `--build` a stale bundle still installs, but with a warning naming the command that would rebuild it. `--bundle` installs one crate straight from an existing bundle path. First-generation VST3 and CLAP bundles are kept unless `--prune-legacy` is passed.

### `scripts/deploy_all_pedals.sh`

Runs `bundle.sh` then `install.sh`.

```bash
./scripts/deploy_all_pedals.sh                         # bundle + install all
./scripts/deploy_all_pedals.sh --exclude hallpass      # skip
./scripts/deploy_all_pedals.sh --dry-run               # preview only
./scripts/deploy_all_pedals.sh --list                  # list pedals
```

Options: `--only CRATE`, `--exclude CRATE`, `--list`, `--dry-run`, `--help`

After installing, restart or rescan your DAW so the new plugins appear.

## CI, releases, and signing

Three workflows live in `.github/workflows/`:

- `ci.yml` — formatting, `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`, `gen_catalog.sh --check`, and the workspace test suite, all in one job. **Manual only** (`workflow_dispatch`, e.g. `gh workflow run ci.yml`); nothing runs on push or on pull requests, because macOS runners cost Actions minutes.
- `validate.yml` — [pluginval](https://github.com/Tracktion/pluginval) at
  strictness 5 over every bundle. Manual only, like `ci.yml`: it downloads a
  third-party binary and is slow.
- `release.yml` — builds universal bundles and publishes the GitHub
  Release. The only workflow that fires on a push, and only for a `v*` tag;
  it also accepts `workflow_dispatch` with a `version` input.

**Released tags are immutable.** Never move or force-push a tag that has a
release behind it — the tag push re-fires `release.yml` against an existing
release. If a release needs refreshing (bad asset, docs-only fix
worth shipping), dispatch the workflow for that version instead:

```bash
gh workflow run release.yml -f version=0.1.0
```

The publish step is idempotent: it replaces the assets with `gh release
upload --clobber` when the release exists and creates it otherwise. A
dispatch checks out `refs/tags/v<version>`, so refreshed assets always come
from the tagged commit, never from the default branch.

### Signing and notarization

The workflow signs bundles when all three `MACOS_*` entries are configured.
With signing enabled, the three `APPLE_*` entries enable notarization; if
none are configured, the workflow packages the signed bundles without
notarization. Without signing configured it packages unsigned bundles:

| Secret | Value |
| --- | --- |
| `MACOS_SIGN_IDENTITY` | `Developer ID Application: Name (TEAMID)` — the exact keychain identity |
| `MACOS_CERTIFICATE_P12` | base64 of the exported `.p12` bundle containing that certificate |
| `MACOS_CERTIFICATE_PASSWORD` | password for that `.p12` |
| `APPLE_ID` | Apple developer account identifier |
| `APPLE_TEAM_ID` | 10-character team ID |
| `APPLE_APP_PASSWORD` | app-specific password for `APPLE_ID` (`appleid.apple.com`) |

`scripts/sign_release.sh` does the work locally too:

```bash
./scripts/bundle.sh --universal
./scripts/sign_release.sh --identity "Developer ID Application: Name (TEAMID)"
./scripts/package_release.sh --version 0.2.0
./scripts/sign_release.sh --identity "..." --notarize   # needs APPLE_* env vars
./scripts/package_release.sh --version 0.2.0            # re-zip the stapled bundles
```

Signing uses hardened runtime and, for a `Developer ID` identity, a
timestamp; a local `Apple Development` certificate signs fine for testing
but is not distributable and does not notarize.

## Code organization and conventions

### Plugin crate layout

Each pedal crate follows the same pattern:

1. A top-level plugin struct (e.g., `DirtBox`) holding:
   - `params: Arc<...Params>`
   - `sample_rate: f32`
   - per-channel state array (`channels: [ChannelState; MAX_CHANNELS]`)
2. A `#[derive(Params)]` parameter struct with one field per automatable parameter.
3. A `ChannelState` struct holding DSP state for each stereo channel.
4. A `process_one(input, channel_idx) -> f32` method that runs the effect chain sample-by-sample.
5. `impl Plugin` with `activate()`, `reset()`, `process()`, `editor()`, `params()`, and plugin metadata (`NAME`, `VENDOR`, `URL`, `VERSION`).
6. `impl ClapPlugin` and `impl Vst3Plugin` with unique IDs and subcategories, then `nice_export_clap!` / `nice_export_vst3!`.

The Tube Screamer gain stage (`crates/dirtbox/src/stages/tube_screamer.rs`) keeps the walkthrough comments from the original `tube-screamer` crate: the 720 Hz input highpass → asymmetric soft clip → tone lowpass → DC-blocking output highpass chain, explained line by line. It is the teaching artifact — keep those comments intact when touching that mode.

### Multifx boxes

The nine box crates (`dirtbox`, `timemachine`, `hallpass`, `modpod`,
`filterqueen`, `pitchwitch`, `dynadesk`, `glitchfab`, `utilstrip`)
each follow one template:

- `src/stages/` is the source of truth for the current DSP.
- `src/lib.rs` holds an `EnumParam` mode selector, a `sync_mode()`
  that resets stage state when the mode changes (a switch always starts
  from silence), and a `wet()` that builds the stage `Params` from the
  box params for the active mode. Stereo-pair stages share pair-state
  slots in one call; mono chains run per channel.
- Every box ships the render harness trio: `src/render.rs` (mode list +
  `render_keyed`, plus `box_at(sample_rate)` and `render_frame(box, mode, left,
  right)` for tools that need other rates), `src/bin/render_goldens.rs`
  (regenerates `tests/golden/features.json`), and `tests/render_harness.rs`
  (`features_match_goldens` + `renders_are_deterministic`).
- `src/lib.rs` exposes `pub fn draw_ui(ui, setter, params)` — the single
  copy of the editor body. `Plugin::editor()` wraps it in the host's closure and
  `crates/ui_shots` renders it offscreen, so a UI change updates the screenshot
  through the same code the plugin draws, with no second implementation to drift.
- Registration is four steps: add the crate to the workspace
  `Cargo.toml` members, add a `[[pedal]]` entry to
  `scripts/pedal_deploy.toml`, add the box to `crates/ui_shots`'s `shots()`
  registry (crate name plus the `EditorState::new(width, height)` size), then
  run `./scripts/gen_catalog.sh`.
- `VST3_CLASS_ID` must be exactly 16 bytes — pad with `1`s.

### Stage conventions

Stages live under `src/stages/` and share a common shape:

- Default-value constants named `DEFAULT_ON`, `DEFAULT_TONE`, etc.
- `pub(crate) struct State` for mutable per-channel DSP state, usually with a `Default` impl.
- `pub(crate) struct Params` for immutable per-sample parameters.
- `pub(crate) fn process(input, state, sample_rate, [side,] params) -> f32`.

Effects that care about stereo width accept a `side` argument (`-1.0` for left, `1.0` for right).

### Common DSP utilities

These helpers live in the `pedal_shared::dsp` module (re-exported at the `pedal_shared` crate root) and are shared by every pedal:

- `one_pole_lp` / `one_pole_hp` — simple one-pole filters.
- `tone_to_cutoff` — map 0..1 tone knob to a cutoff frequency.
- `lerp` — linear interpolation.
- `quantize` — bit-depth quantization.
- `read_ring` / `wrap_phase` — ring-buffer read and phase wrapping.
- `fast_tanh` — clamped Pade-approximant tanh (used by `safety_limit` and the transfer-curve visualizers).
- `db_to_gain` — wraps `nice_plug::util::db_to_gain`.
- `safety_limit` — a final tanh-based limiter used on the master output of most plugins.

### Parameter handling

- Parameters are declared with `#[id = "..."]` string IDs. Keep these stable; changing them breaks host automation and project recall.
- Float parameters typically use `FloatRange::Linear { min: 0.0, max: 1.0 }`, `with_step_size(0.001)`, and a `SmoothingStyle::Linear(...)` or `Logarithmic(...)` smoother.
- Parameter values are read in `process_one` via `self.params.<param>.smoothed.next()` or `.value()` for bool/enum params.
- The `editor_state` parameter uses `#[persist = "editor-state"]` and `Arc<std::sync::RwLock<pedal_shared::editor::EditorState>>`. `nice-plug-egui`'s `EguiEditorState` is not serializable, so `pedal_shared`'s `EditorState` wrapper is what goes into the plugin state; it stores the window size and rebuilds the live editor state on load.

### GUI conventions

- Each plugin applies one of the shared `pedal_shared::ui::Palette` themes (e.g. `Palette::synthwave()`, `::arcade()`, `::forge()`, `::glitch()`) via `palette.apply(egui_ctx)` at the top of its `editor()` closure.
- Background art comes from `pedal_shared::scenery`: `pui::Scenery::desert_dusk(accent).paint(ui, rect)` draws one procedural scene (desert dusk, synthwave grid, cactus dawn, deep space, starfall, glitch static, neon rift) into the editor rect below the header band. It is egui shapes only — no image assets — and it is static, so it never requests a repaint. Paint it before any widget so the controls stay on top.
- Stage panels are opaque plates: `draw_group` hugs its controls, `draw_group_filled` grows a row to a shared minimum height (dirtbox uses `pui::PANEL_HEIGHT`), and spare plate height gets a faint vent grille.
- Editor screenshots come from `cargo run -p ui_shots --release`, which paints each box's `draw_ui` into an offscreen `egui::Context`, rasterizes the tessellated output on the CPU and writes `assets/<crate>.png` — no window, no GPU, no Screen Recording permission, so it keeps working after every rebuild and can run in CI. Standalone builds (`--features standalone`) are still how live interaction gets poked at, but capturing one needs that permission.
- Shared widgets live in `pedal_shared::ui`: the custom arc `draw_knob` (with `KnobSize::compact()`/`medium()`/`large()`), `draw_toggle_button`/`draw_mode_toggle`, `draw_status_chip`, `draw_group`. Plugin-specific visualizers stay in the plugin crate.
- The header uses `pui::draw_header_controls` and `pui::draw_mode_tabs`. Its previews use parameter values, not audio-thread telemetry or an idle repaint timer.
- Parameter changes go through `ParamSetter::begin_set_parameter`, `set_parameter`, `end_set_parameter`.
- Knob interaction: drag to set, **Shift+drag** for fine control, **scroll** to nudge, **double-click** to reset to the parameter default.

### Safety and fault tolerance

- Avoid panics and blocking operations in real-time audio code.
- Check each mode’s output under hot input; audio safety belongs in the DSP,
  not the editor.

## Code style guidelines

- Use the existing crate style: 4-space indentation, snake_case identifiers, PascalCase types.
- Put shared DSP helpers and UI widgets in `crates/pedal_shared` rather than duplicating them per pedal. Keep only pedal-specific logic (the `Plugin` impl, `Params`, `process_one`, and bespoke visualizers) in each pedal crate.
- Match the existing stage pattern (`State`, `Params`, `process`) when adding new effect stages.
- Use `.clamp(0.0, 1.0)` on normalized knob values inside DSP.
- Avoid heap allocation in the audio thread. Buffers are allocated once and reused: a stage whose line holds a *duration* builds it in `State::new(sample_rate)` (via `rate_samples` / `rate_samples_pow2`), while `State::default()` is only the nominal-rate fallback; rate-free stages allocate in `default()`. Some mode switches still rebuild stage state on the audio thread; avoid adding steady-state allocations.
- Prefer `sample_rate.max(1.0)` guards to avoid division by zero.
- Keep `#[id]` parameter IDs short, stable, and unique within each plugin.

## Testing instructions

Automated coverage: `cargo test --all-targets` (all crates) and
`cargo clippy -- -D warnings`. Boxes additionally carry golden feature
files: each `tests/render_harness.rs` re-renders every mode × stimulus
and compares the feature set against `tests/golden/features.json`, plus
a determinism gate (two renders, bit-identical). Regenerate goldens only
for an intentional DSP change: `cargo run -p <box> --bin
<box>_goldens`, then re-run the tests and review the diff — a moved
golden is a behavior change, not noise to re-baseline.
To verify behavior in a host:

1. Run `cargo check` for a quick compile check across the workspace.
2. Run `cargo build --release` to ensure release builds succeed.
3. Run `./scripts/bundle.sh --only <crate>` to produce a `.vst3` bundle for the affected plugin.
4. Run `./scripts/install.sh --only <crate> --build` to install it locally.
5. Load the plugin in a DAW or validator (e.g., the VST3 SDK validator) to test audio and UI behavior.

When adding new DSP code, consider writing `#[cfg(test)]` unit tests for pure functions (e.g., `quantize`, `tone_to_cutoff`, ring-buffer reads) so future refactors can be validated without a DAW.

**Offline measurements**: `crates/dsp_audit` renders every box × mode through
its real per-sample path and measures output gain at the defaults, THD,
sample-rate consistency at 44.1 / 48 / 96 kHz, the step a mode switch produces,
tail length, and subnormal residue. `cargo run -p dsp_audit --release` prints
the measurements; `--md docs/DSP_MEASUREMENTS.md` regenerates the committed one, and
`--response BOX:MODE` measures a band-by-band response. It is a measurement
tool, not a gate: check a suspicion about levels or rate behaviour here before
changing DSP, then let the goldens prove nothing else moved.

## Operational notes

- Do not commit secrets or environment files. `.env` and `.env.*` are gitignored.
- **Archive only by default.** Push changes to the private source of truth (`origin` → `davidhaggerty/rust_vst-archive`). A request to commit, push, or merge is archive-only unless the operator explicitly says to publish publicly. Verify the destination repository, not just the remote name. If the archive is read-only or a push fails, report the blocker; never use the public mirror as a fallback.
- **Public mirror is opt-in.** The public repository (`public` → `davidhaggerty/rust_vst`) is written only through `publish-public`, with explicit operator authorization and outside the blackout window (Mon–Fri 06:00–15:00 `America/Los_Angeles`). Never push directly to the public repository, even if a separate checkout calls it `origin`. See [docs/REPO_SWAP_PLAN.md](docs/REPO_SWAP_PLAN.md#push-policy-standing).
- The install script writes to `~/Library/Audio/Plug-Ins/VST3`, a user-owned directory. It does not require `sudo`.
- Plugins are native dynamic libraries loaded by DAWs. Avoid unsafe code unless necessary; if you add `unsafe`, document the invariants clearly.
- The `Cargo.lock` is committed, so dependency versions are pinned. If you update `nice-plug` to a newer crates.io version, run `cargo update -p nice_plug` and verify all crates still build.
- The bundle script sets bundle identifiers to `com.dhaggerty.<crate>`.
