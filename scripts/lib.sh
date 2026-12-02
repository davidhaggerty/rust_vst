#!/usr/bin/env bash
# Common helpers for the pedal build/install scripts.
# This file is sourced by the other scripts in this directory; do not run it directly.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG_PATH="${ROOT_DIR}/scripts/pedal_deploy.toml"

# Parse scripts/pedal_deploy.toml into parallel arrays.
# Globals set: PEDAL_CRATES, PEDAL_PLUGINS, PEDAL_DIRS, PEDAL_MODES,
# PEDAL_STATUSES, PEDAL_TESTED_ON
parse_pedal_registry() {
    PEDAL_CRATES=()
    PEDAL_PLUGINS=()
    PEDAL_DIRS=()
    PEDAL_MODES=()
    PEDAL_STATUSES=()
    PEDAL_TESTED_ON=()

    local index=-1
    local in_entry=0
    local raw_line line

    while IFS= read -r raw_line || [[ -n "$raw_line" ]]; do
        # Strip comments and surrounding whitespace.
        line="${raw_line%%#*}"
        line="${line#"${line%%[![:space:]]*}"}"
        line="${line%"${line##*[![:space:]]}"}"
        [[ -z "$line" ]] && continue

        if [[ "$line" == "[[pedal]]" ]]; then
            index=$((index + 1))
            in_entry=1
            continue
        fi

        [[ "$in_entry" -eq 0 ]] && continue

        if [[ "$line" =~ ^crate[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_CRATES[index]="${BASH_REMATCH[1]}"
            PEDAL_DIRS[index]="${BASH_REMATCH[1]}"
        elif [[ "$line" =~ ^plugin[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_PLUGINS[index]="${BASH_REMATCH[1]}"
        elif [[ "$line" =~ ^dir[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_DIRS[index]="${BASH_REMATCH[1]}"
        elif [[ "$line" =~ ^modes[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_MODES[index]="${BASH_REMATCH[1]}"
        elif [[ "$line" =~ ^status[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_STATUSES[index]="${BASH_REMATCH[1]}"
        elif [[ "$line" =~ ^tested_on[[:space:]]*=[[:space:]]*\"([^\"]+)\" ]]; then
            PEDAL_TESTED_ON[index]="${BASH_REMATCH[1]}"
        fi
    done < "$CONFIG_PATH"

    if [[ ${#PEDAL_CRATES[@]} -eq 0 ]]; then
        echo "error: no pedals found in ${CONFIG_PATH}" >&2
        exit 1
    fi

    local i
    for i in "${!PEDAL_CRATES[@]}"; do
        if [[ -z "${PEDAL_CRATES[i]:-}" ]]; then
            echo "error: pedal entry $((i + 1)) is missing a crate name" >&2
            exit 1
        fi
        if [[ -z "${PEDAL_PLUGINS[i]:-}" ]]; then
            echo "error: pedal '${PEDAL_CRATES[i]}' is missing a plugin name" >&2
            exit 1
        fi
        PEDAL_MODES[i]="${PEDAL_MODES[i]:-}"
        PEDAL_STATUSES[i]="${PEDAL_STATUSES[i]:-untested}"
        PEDAL_TESTED_ON[i]="${PEDAL_TESTED_ON[i]:-}"
        # Every registered crate ships, so every entry advertises its modes.
        if [[ -z "${PEDAL_MODES[i]}" ]]; then
            echo "error: pedal '${PEDAL_CRATES[i]}' is missing a modes list" >&2
            exit 1
        fi
    done

    for i in "${!PEDAL_CRATES[@]}"; do
        case "${PEDAL_STATUSES[i]}" in
            stable)
                if [[ -z "${PEDAL_TESTED_ON[i]}" ]]; then
                    echo "error: stable pedal '${PEDAL_CRATES[i]}' needs a tested_on note" >&2
                    exit 1
                fi
                ;;
            untested) ;;
            *)
                echo "error: pedal '${PEDAL_CRATES[i]}' has invalid status '${PEDAL_STATUSES[i]}' (expected 'stable' or 'untested')" >&2
                exit 1
                ;;
        esac
    done
}

# Return 0 if the given crate is in the EXCLUDES array.
is_excluded() {
    local crate="$1" i
    # Index loop, not "${EXCLUDES[@]}": bash 3.2 errors on an empty array
    # expansion under `set -u`.
    for ((i = 0; i < ${#EXCLUDES[@]}; i++)); do
        [[ "$crate" == "${EXCLUDES[i]}" ]] && return 0
    done
    return 1
}

# Return 0 if the given crate matches the ONLY filter (or no ONLY filter is set).
is_only() {
    [[ ${#ONLY[@]} -eq 0 ]] && return 0
    local crate="$1" i
    for ((i = 0; i < ${#ONLY[@]}; i++)); do
        [[ "$crate" == "${ONLY[i]}" ]] && return 0
    done
    return 1
}

# Legacy bundle names retained solely for install.sh --prune-legacy.
LEGACY_BUNDLES=(
    "AquaChorus"
    "AstroPhase"
    "BassForge"
    "BendUp"
    "BouncePong"
    "BrickWall"
    "ChoirGrain"
    "CoilReverb"
    "Cutwire"
    "DelayDuck"
    "DualEcho"
    "DustDelay"
    "EbbTide"
    "EchoCascade"
    "EchoHold"
    "EchoWave"
    "FilterDrift"
    "FilterFusion"
    "Flutter"
    "FunkySweep"
    "FuzzWave"
    "GateVerb"
    "GoldPlate"
    "HaloDelay"
    "HaloSpin"
    "HarmoDuo"
    "IronDrive"
    "JetFlange"
    "MonoCore"
    "NeoGlitch"
    "NoiseField"
    "OctoFuzz"
    "OptoGlow"
    "OverTone"
    "PixelCrush"
    "PulseSync"
    "PulseWave"
    "PureBoost"
    "ReelEcho"
    "Rewind"
    "Seesaw"
    "SideWalk"
    "SixPack"
    "SpaceReign"
    "Sparkle"
    "SpectraQ"
    "SpiritBox"
    "SqueezeBox"
    "StepGate"
    "StutterBug"
    "SubWave"
    "SunDrive"
    "SwayPan"
    "SwellVerb"
    "TailSpin"
    "TapeLoop"
    "Treadle"
    "TubeScreamer"
    "TuneUp"
    "TwinTrack"
    "Velcro"
    "VibeWheel"
    "VinylPop"
    "VoxShape"
    "WarpVibe"
    "WideMono"
)

# Print the version field from a crate's Cargo.toml.
crate_version() {
    local crate_dir="$1"
    local cargo_toml="${ROOT_DIR}/crates/${crate_dir}/Cargo.toml"
    if [[ ! -f "$cargo_toml" ]]; then
        echo "0.1.0"
        return
    fi
    grep -m1 '^version' "$cargo_toml" | sed 's/^version[[:space:]]*=[[:space:]]*"\(.*\)"/\1/'
}
