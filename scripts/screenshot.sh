#!/usr/bin/env bash
# Capture a screenshot of a plugin's UI window into assets/<name>.png.
#
# Each pedal ships a feature-gated standalone binary (see the `standalone` cargo
# feature in each crate) that opens the real editor GUI. This script launches
# one, waits for its window to appear, finds the window id, and uses
# `screencapture -l<wid>` to grab it.
#
# NOTE on macOS 26+: two things have to be true before a capture can land.
#   1. The standalone window must open. It is created by the `baseview` crate
#      via `nice_plug_egui`, which dereferences a null WindowState and
#      messages a nil window during setup on recent macOS.
#      With those two cases guarded, the window opens normally.
#   2. `screencapture` needs Screen Recording permission for the calling
#      process; without it every capture fails ("could not create image").
#      Only a human can grant that, in System Settings → Privacy & Security.
# When titles are redacted (same missing grant) match on the owner name
# instead — CGWindowOwnerName stays visible — or open the .vst3 in a host and
# pass --title:
#
#   ./scripts/screenshot.sh --title "HallPass" --out assets/hallpass.png
#
# Usage:
#   ./scripts/screenshot.sh                          # capture every box (standalone)
#   ./scripts/screenshot.sh --only timemachine        # one box
#   ./scripts/screenshot.sh --build                  # build standalone bins first
#   ./scripts/screenshot.sh --title "HallPass" --out assets/hallpass.png
#   ./scripts/screenshot.sh --list                   # list the registry
#
# Options: --only CRATE, --exclude CRATE, --build, --title STR, --out PATH,
#          --wait SEC (default 3.0), --list, --help

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib.sh
source "${ROOT_DIR}/scripts/lib.sh"

ASSETS_DIR="${ROOT_DIR}/assets"
WAIT_SEC="3.0"
BUILD=0
ONLY=()
EXCLUDES=()
TITLE_OVERRIDE=""
OUT_OVERRIDE=""

usage() {
    cat <<'EOF'
Capture a screenshot of a plugin's UI window into assets/<name>.png.

Every crate ships a feature-gated standalone binary (see the `standalone` cargo
feature in each crate) that opens the real editor GUI. This script launches one,
waits for its window, finds the window id, and captures it with
`screencapture -l<wid>`. See the header of this file for the two macOS
constraints (baseview window setup, Screen Recording permission).

Usage:
  ./scripts/screenshot.sh                          # capture every box (standalone)
  ./scripts/screenshot.sh --only timemachine        # one box
  ./scripts/screenshot.sh --build                  # build standalone bins first
  ./scripts/screenshot.sh --title "HallPass" --out assets/hallpass.png
  ./scripts/screenshot.sh --list                   # list the registry

Options: --only CRATE, --exclude CRATE, --build, --title STR, --out PATH,
         --wait SEC (default 3.0), --list, --help
EOF
    exit "${1:-0}"
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --only) ONLY+=("$2"); shift 2 ;;
        --exclude) EXCLUDES+=("$2"); shift 2 ;;
        --build) BUILD=1; shift ;;
        --title) TITLE_OVERRIDE="$2"; shift 2 ;;
        --out) OUT_OVERRIDE="$2"; shift 2 ;;
        --wait) WAIT_SEC="$2"; shift 2 ;;
        --list) parse_pedal_registry; for i in "${!PEDAL_CRATES[@]}"; do printf '%-12s %s\n' "${PEDAL_CRATES[i]}" "${PEDAL_PLUGINS[i]}"; done; exit 0 ;;
        --help|-h) usage 0 ;;
        *) echo "unknown option: $1" >&2; usage 1 ;;
    esac
done

mkdir -p "$ASSETS_DIR"

# --- title-override mode: capture one arbitrary window ---------------------
if [[ -n "$TITLE_OVERRIDE" ]]; then
    out="${OUT_OVERRIDE:-${ASSETS_DIR}/$(echo "$TITLE_OVERRIDE" | tr '[:upper:]' '[:lower:]').png}"
    wid=$(swift "${ROOT_DIR}/scripts/find_window.swift" "$TITLE_OVERRIDE" 2>/dev/null || true)
    if [[ -z "$wid" ]]; then
        echo "error: no on-screen window titled '${TITLE_OVERRIDE}' was found" >&2
        echo "       open the plugin (standalone or in a host) and retry" >&2
        exit 1
    fi
    screencapture -o -l"$wid" "$out"
    echo "  ✓ captured: ${out}"
    exit 0
fi

# --- standalone mode: launch + capture each pedal -------------------------
parse_pedal_registry

find_wid() {
    # Poll for the window to appear for up to WAIT_SEC seconds.
    local title="$1" deadline wid
    deadline=$(( $(date +%s) + ${WAIT_SEC%.*} + 1 ))
    while [[ $(date +%s) -lt $deadline ]]; do
        wid=$(swift "${ROOT_DIR}/scripts/find_window.swift" "$title" 2>/dev/null || true)
        [[ -n "$wid" ]] && { echo "$wid"; return 0; }
        sleep 0.25
    done
    return 1
}

captured=0
failed=0
for i in "${!PEDAL_CRATES[@]}"; do
    crate="${PEDAL_CRATES[i]}"
    plugin="${PEDAL_PLUGINS[i]}"

    if ! is_only "$crate" || is_excluded "$crate"; then
        continue
    fi

    if [[ "$BUILD" -eq 1 ]]; then
        echo "→ Building standalone for ${plugin} (${crate})..."
        cargo build -p "$crate" --features standalone --bin "${crate}_standalone"
    fi

    bin="${ROOT_DIR}/target/debug/${crate}_standalone"
    if [[ ! -x "$bin" ]]; then
        echo "  ⚠ skipping ${plugin}: ${bin} not found (run with --build)" >&2
        failed=$((failed + 1))
        continue
    fi

    echo "→ Launching ${plugin}..."
    out="${ASSETS_DIR}/${crate}.png"
    "$bin" --backend dummy >/tmp/"${crate}"_screenshot.log 2>&1 &
    pid=$!

    if wid=$(find_wid "$plugin"); then
        screencapture -o -l"$wid" "$out"
        echo "  ✓ captured: ${out}"
        captured=$((captured + 1))
    else
        echo "  ✗ failed: ${plugin} window never appeared (see /tmp/${crate}_screenshot.log)" >&2
        echo "    tip: on macOS the baseview standalone may crash; use a host + --title instead" >&2
        failed=$((failed + 1))
    fi

    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    sleep 0.5
done

echo "Done: ${captured} captured, ${failed} failed."
