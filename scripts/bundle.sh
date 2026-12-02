#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

LIST_ONLY=0
UNIVERSAL=0
EXCLUDES=()
ONLY=()

usage() {
    cat <<EOF
Usage: ./scripts/bundle.sh [OPTIONS]

Builds release binaries and creates .vst3 macOS bundles under target/bundled/.

Options:
  --only CRATE       Only bundle the specified crate (can be repeated).
  --exclude CRATE    Skip the specified crate (can be repeated).
  --universal        Build fat arm64 + x86_64 binaries (for distribution).
  --list             Print pedals that would be bundled and exit.
  --help, -h         Show this help.

Examples:
  ./scripts/bundle.sh
  ./scripts/bundle.sh --universal
  ./scripts/bundle.sh --only modpod --only hallpass
  ./scripts/bundle.sh --exclude dirtbox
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
        --universal)
            UNIVERSAL=1
            shift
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

parse_pedal_registry

bundle_pedal() {
    local crate="$1"
    local plugin="$2"
    local crate_dir="$3"
    local version

    version=$(crate_version "$crate_dir")

    local bundle_dir="${ROOT_DIR}/target/bundled/${plugin}.vst3"
    local bin_dir="${bundle_dir}/Contents/MacOS"
    local bin_path="${bin_dir}/${plugin}"
    local release_dir="${ROOT_DIR}/target/release"
    local lib_path="${release_dir}/lib${crate}.dylib"

    echo "→ Building ${plugin} (${crate}) v${version}..."
    if [[ "$UNIVERSAL" -eq 1 ]]; then
        cargo build --locked -p "$crate" --release --target aarch64-apple-darwin
        cargo build --locked -p "$crate" --release --target x86_64-apple-darwin
    else
        cargo build --locked -p "$crate" --release
    fi

    rm -rf "$bundle_dir"
    mkdir -p "$bin_dir"
    if [[ "$UNIVERSAL" -eq 1 ]]; then
        # Keep the fat binary separate from Cargo's native build output.
        lipo -create -output "$bin_path" \
            "${ROOT_DIR}/target/aarch64-apple-darwin/release/lib${crate}.dylib" \
            "${ROOT_DIR}/target/x86_64-apple-darwin/release/lib${crate}.dylib"
    else
        cp "$lib_path" "$bin_path"
    fi
    chmod +x "$bin_path"

    cat > "${bundle_dir}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>${plugin}</string>
  <key>CFBundleIdentifier</key>
  <string>com.dhaggerty.${crate}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${plugin}</string>
  <key>CFBundlePackageType</key>
  <string>BNDL</string>
  <key>CFBundleShortVersionString</key>
  <string>${version}</string>
  <key>CFBundleVersion</key>
  <string>${version}</string>
</dict>
</plist>
PLIST

    echo "  ✓ Bundled: ${bundle_dir}"
}

built=0
skipped=0

for i in "${!PEDAL_CRATES[@]}"; do
    crate="${PEDAL_CRATES[$i]}"
    plugin="${PEDAL_PLUGINS[$i]}"
    crate_dir="${PEDAL_DIRS[$i]}"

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
        version=$(crate_version "$crate_dir")
        echo "${plugin} (${crate}) v${version}"
        continue
    fi

    bundle_pedal "$crate" "$plugin" "$crate_dir"
    built=$((built + 1))
done

if [[ "$LIST_ONLY" -eq 1 ]]; then
    exit 0
fi

echo ""
echo "Done: ${built} bundled, ${skipped} skipped."
