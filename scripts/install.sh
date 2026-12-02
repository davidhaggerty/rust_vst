#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

INSTALL_DIR="${INSTALL_DIR:-${HOME}/Library/Audio/Plug-Ins/VST3}"
CLAP_DIR="${CLAP_DIR:-${HOME}/Library/Audio/Plug-Ins/CLAP}"

LIST_ONLY=0
BUILD_IF_MISSING=0
DRY_RUN=0
BUNDLE_PATH=""
PRUNE_LEGACY=0
EXCLUDES=()
ONLY=()

usage() {
    cat <<EOF
Usage: ./scripts/install.sh [OPTIONS]

Installs .vst3 bundles into:
  ${INSTALL_DIR}

Options:
  --only CRATE       Only install the specified crate (can be repeated).
  --exclude CRATE    Skip the specified crate (can be repeated).
  --build            Build and bundle when missing or stale.
  --bundle PATH      Use a specific .vst3 bundle dir (requires exactly one --only).
  --prune-legacy     Remove first-generation VST3 and CLAP bundles. This can
                     break recall in older projects; keep a backup.
  --dry-run          Print planned changes without making them.
  --list             Print pedals that would be installed and exit.
  --help, -h         Show this help.

The install and CLAP directories can be overridden with the INSTALL_DIR and
CLAP_DIR environment variables.

Examples:
  ./scripts/install.sh --build
  ./scripts/install.sh --only modpod --build
  ./scripts/install.sh --exclude dirtbox
  ./scripts/install.sh --dry-run
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --only)
            if [[ -z "${2:-}" ]]; then
                echo "error: --only requires a crate name" >&2
                exit 1
            fi
            ONLY+=("$2")
            shift 2
            ;;
        --exclude)
            if [[ -z "${2:-}" ]]; then
                echo "error: --exclude requires a crate name" >&2
                exit 1
            fi
            EXCLUDES+=("$2")
            shift 2
            ;;
        --build)
            BUILD_IF_MISSING=1
            shift
            ;;
        --prune-legacy)
            PRUNE_LEGACY=1
            shift
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        --bundle)
            BUNDLE_PATH="${2:-}"
            if [[ -z "$BUNDLE_PATH" ]]; then
                echo "error: --bundle requires a path" >&2
                exit 1
            fi
            shift 2
            ;;
        --list)
            LIST_ONLY=1
            shift
            ;;
        --help|-h)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

if [[ -n "$BUNDLE_PATH" && "$BUILD_IF_MISSING" -eq 1 ]]; then
    echo "error: --bundle cannot be combined with --build" >&2
    exit 1
fi

if [[ -n "$BUNDLE_PATH" && ${#ONLY[@]} -ne 1 ]]; then
    echo "error: --bundle requires exactly one --only crate" >&2
    exit 1
fi

parse_pedal_registry

# A bundle is stale when any Rust source, manifest, or the lockfile is newer
# than the bundle's binary. Every pedal links `pedal_shared`, so the check
# spans the whole `crates/` tree: over-rebuilding a dev script is cheap,
# installing a bundle older than the source is how a pulled fix goes missing.
bundle_is_stale() {
    local bundle="$1"
    local binary="${bundle}/Contents/MacOS/$(basename "${bundle}" .vst3)"
    [[ -e "$binary" ]] || return 0

    local newer
    newer=$(find "${ROOT_DIR}/crates" "${ROOT_DIR}/Cargo.toml" "${ROOT_DIR}/Cargo.lock" \
        -type f \( -name '*.rs' -o -name 'Cargo.toml' -o -name 'Cargo.lock' \) \
        -newer "$binary" -print -quit 2>/dev/null)
    [[ -n "$newer" ]]
}

install_pedal() {
    local crate="$1"
    local plugin="$2"
    local source_bundle

    if [[ -n "$BUNDLE_PATH" ]]; then
        source_bundle="$BUNDLE_PATH"
    else
        source_bundle="${ROOT_DIR}/target/bundled/${plugin}.vst3"
    fi

    local dest_bundle="${INSTALL_DIR}/${plugin}.vst3"

    if [[ "$DRY_RUN" -eq 1 ]]; then
        echo "  ✓ Would install: ${dest_bundle}"
        return 0
    fi

    local missing=0 stale=0
    if [[ ! -d "$source_bundle" ]]; then
        missing=1
    elif bundle_is_stale "$source_bundle"; then
        stale=1
    fi

    if [[ "$missing" -eq 1 ]]; then
        if [[ "$BUILD_IF_MISSING" -eq 1 ]]; then
            "${ROOT_DIR}/scripts/bundle.sh" --only "$crate"
        else
            cat >&2 <<EOF
error: bundle not found at:
  ${source_bundle}

Use --build to build first, or run:
  ./scripts/install.sh --only ${crate} --build
EOF
            return 1
        fi
    elif [[ "$stale" -eq 1 ]]; then
        # With --build, refresh an out-of-date bundle before replacing it.
        if [[ "$BUILD_IF_MISSING" -eq 1 ]]; then
            echo "  ⟳ Source is newer than the bundle; rebuilding ${plugin}."
            "${ROOT_DIR}/scripts/bundle.sh" --only "$crate"
        else
            cat >&2 <<EOF
warning: ${plugin} bundle is older than the source tree; installing as-is.
  Rebuild it with: ./scripts/install.sh --only ${crate} --build
EOF
        fi
    fi

    if [[ ! -x "${source_bundle}/Contents/MacOS/${plugin}" ||
          ! -f "${source_bundle}/Contents/Info.plist" ]]; then
        echo "error: incomplete or unexpected bundle: ${source_bundle}" >&2
        return 1
    fi
    if [[ -e "$dest_bundle" && "$source_bundle" -ef "$dest_bundle" ]]; then
        echo "error: source and destination refer to the same bundle" >&2
        return 1
    fi

    mkdir -p "$INSTALL_DIR"
    rm -rf "$dest_bundle"
    cp -R "$source_bundle" "$dest_bundle"

    echo "  ✓ Installed: ${dest_bundle}"
}

# Remove bundles of the first-generation pedals that an older install left
# behind, so the plugin folders only contain the current boxes. The list is
# static: those crates are gone from the tree, so there is no registry entry
# left to read them from.
prune_legacy() {
    local name target removed=0
    for name in "${LEGACY_BUNDLES[@]}"; do
        for target in "${INSTALL_DIR}/${name}.vst3" "${CLAP_DIR}/${name}.clap"; do
            [[ -e "$target" ]] || continue
            if [[ "$DRY_RUN" -eq 1 ]]; then
                echo "  ✗ Would remove: ${target}"
            else
                rm -rf "$target"
                echo "  ✗ Removed: ${target}"
            fi
            removed=$((removed + 1))
        done
    done
    echo "Removed ${removed} first-generation bundle(s)."
}

installed=0
skipped=0

for i in "${!PEDAL_CRATES[@]}"; do
    crate="${PEDAL_CRATES[$i]}"
    plugin="${PEDAL_PLUGINS[$i]}"

    if ! is_only "$crate"; then
        skipped=$((skipped + 1))
        continue
    fi

    if is_excluded "$crate"; then
        if [[ "$LIST_ONLY" -eq 0 ]]; then
            echo "⊙ Skipping ${plugin} (excluded)"
        fi
        skipped=$((skipped + 1))
        continue
    fi

    if [[ "$LIST_ONLY" -eq 1 ]]; then
        echo "${plugin} (${crate}) -> ${INSTALL_DIR}/${plugin}.vst3"
        continue
    fi

    echo "→ Installing ${plugin}..."
    install_pedal "$crate" "$plugin"
    installed=$((installed + 1))
done

if [[ "$LIST_ONLY" -eq 1 ]]; then
    exit 0
fi

if [[ "$installed" -eq 0 ]]; then
    echo "error: no plugins selected" >&2
    exit 1
fi

if [[ "$PRUNE_LEGACY" -eq 1 ]]; then
    echo ""
    echo "=== Removing first-generation bundles ==="
    prune_legacy
fi

echo ""
echo "Done: ${installed} installed, ${skipped} skipped."
