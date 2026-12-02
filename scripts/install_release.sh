#!/usr/bin/env bash
# End-user installer for rust_vst release zips.
# Standalone on purpose: this file ships inside the release zip as install.sh,
# so it must not depend on scripts/lib.sh or anything else in the repo.

set -euo pipefail

DEST_DIR="${HOME}/Library/Audio/Plug-Ins/VST3"
ZIP_PATH=""
SHA_PATH=""
LIST_ONLY=0
WORK_DIR=""
SOURCE_DIR=""

usage() {
    cat <<EOF
Usage: ./scripts/install_release.sh [OPTIONS]

Installs .vst3 bundles from a rust_vst release zip into:
  ${DEST_DIR}

No sudo needed: bundles land in your user plug-in folder.

Options:
  --zip PATH     Install from this release zip. Default: auto-detect the
                 bundles (or a zip) sitting next to this script.
  --dest DIR     Install into DIR (default: ~/Library/Audio/Plug-Ins/VST3).
  --sha FILE     Verify the zip against this SHA256SUMS.txt before unpacking.
  --list         Print the bundles the zip would install, install nothing.
  --help, -h     Show this help.

Examples:
  ./install.sh                                    # extracted zip: just run it
  ./scripts/install_release.sh --zip rust_vst-0.1.0-macos-universal.zip
  ./scripts/install_release.sh --zip rust_vst-0.1.0-macos-universal.zip --sha SHA256SUMS.txt
  ./scripts/install_release.sh --zip rust_vst-0.1.0-macos-universal.zip --list
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --zip)
            if [[ -z "${2:-}" ]]; then
                echo "error: --zip requires a path" >&2
                exit 1
            fi
            ZIP_PATH="$2"
            shift 2
            ;;
        --dest)
            if [[ -z "${2:-}" ]]; then
                echo "error: --dest requires a directory" >&2
                exit 1
            fi
            DEST_DIR="$2"
            shift 2
            ;;
        --sha)
            if [[ -z "${2:-}" ]]; then
                echo "error: --sha requires a file path" >&2
                exit 1
            fi
            SHA_PATH="$2"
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

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ -z "$ZIP_PATH" ]]; then
    # No --zip: the extracted-release-zip case — install the bundles sitting
    # next to this script (it ships inside the zip as install.sh).
    if [[ -n "$(find "$SCRIPT_DIR" -maxdepth 1 -type d -name '*.vst3' -prune | head -n 1)" ]]; then
        SOURCE_DIR="$SCRIPT_DIR"
    else
        ZIP_PATH="$(find "$SCRIPT_DIR" -maxdepth 1 -type f -name '*.zip' | head -n 1)"
        if [[ -z "$ZIP_PATH" ]]; then
            echo "error: no .vst3 bundles or release zip found next to this script" >&2
            echo "Pass --zip PATH to install from a downloaded zip." >&2
            exit 1
        fi
    fi
fi

if [[ -n "$ZIP_PATH" && ! -f "$ZIP_PATH" ]]; then
    echo "error: zip not found: ${ZIP_PATH}" >&2
    exit 1
fi

if [[ -n "$SHA_PATH" && -z "$ZIP_PATH" ]]; then
    echo "error: --sha only applies with --zip" >&2
    exit 1
fi

cleanup() {
    if [[ -n "$WORK_DIR" && -d "$WORK_DIR" ]]; then
        rm -rf "$WORK_DIR"
    fi
}
trap cleanup EXIT

# Compare the zip against shasum -a 256 output (SHA256SUMS.txt).
# Aborts the whole script with exit 1 on mismatch.
verify_zip_sha() {
    local zip_path="$1"
    local sha_file="$2"
    local zip_name line hash filename
    local matched_hash="" first_hash="" entry_count=0

    zip_name="$(basename "$zip_path")"

    while IFS= read -r line || [[ -n "$line" ]]; do
        [[ -z "${line//[[:space:]]/}" ]] && continue
        hash="${line%%[[:space:]]*}"
        filename="${line#"$hash"}"
        filename="${filename#"${filename%%[![:space:]]*}"}"
        filename="${filename#\*}"
        entry_count=$((entry_count + 1))
        [[ -z "$first_hash" ]] && first_hash="$hash"
        if [[ "$filename" == "$zip_name" ]]; then
            matched_hash="$hash"
        fi
    done < "$sha_file"

    local expected=""
    if [[ -n "$matched_hash" ]]; then
        expected="$matched_hash"
    elif [[ "$entry_count" -eq 0 ]]; then
        echo "error: no checksums found in ${sha_file}" >&2
        exit 1
    elif [[ "$entry_count" -eq 1 ]]; then
        # Single-entry sums file: accept it even if the zip was renamed.
        expected="$first_hash"
    else
        echo "error: ${sha_file} has no entry for ${zip_name}" >&2
        exit 1
    fi

    local actual
    actual="$(shasum -a 256 "$zip_path" | awk '{print $1}')"
    if [[ "$actual" != "$expected" ]]; then
        echo "error: checksum mismatch for ${zip_name}" >&2
        echo "  expected: ${expected}" >&2
        echo "  actual:   ${actual}" >&2
        echo "The zip is corrupt or was tampered with; aborting." >&2
        exit 1
    fi
    echo "✓ Checksum OK: ${zip_name}"
}

if [[ -n "$SHA_PATH" ]]; then
    if [[ ! -f "$SHA_PATH" ]]; then
        echo "error: sha file not found: ${SHA_PATH}" >&2
        exit 1
    fi
    verify_zip_sha "$ZIP_PATH" "$SHA_PATH"
fi

if [[ -z "$SOURCE_DIR" ]]; then
    WORK_DIR="$(mktemp -d)"
    unzip -q "$ZIP_PATH" -d "$WORK_DIR"
    SOURCE_DIR="$WORK_DIR"
fi

# -prune stops the walk inside bundles, so nested dirs never match.
BUNDLE_LIST="$(find "$SOURCE_DIR" -type d -name '*.vst3' -prune | sort)"
if [[ -z "$BUNDLE_LIST" ]]; then
    echo "error: no .vst3 bundles found in ${SOURCE_DIR}" >&2
    exit 1
fi
bundle_count="$(printf '%s\n' "$BUNDLE_LIST" | wc -l | tr -d '[:space:]')"

if [[ "$LIST_ONLY" -eq 1 ]]; then
    echo "→ Bundles in $(basename "${ZIP_PATH:-$SCRIPT_DIR}") (${bundle_count}):"
    while IFS= read -r bundle; do
        echo "  → $(basename "$bundle") -> ${DEST_DIR}/$(basename "$bundle")"
    done <<< "$BUNDLE_LIST"
    echo ""
    echo "${bundle_count} bundles would be installed into ${DEST_DIR}."
    exit 0
fi

mkdir -p "$DEST_DIR"

installed=0
while IFS= read -r bundle; do
    name="$(basename "$bundle")"
    dest_bundle="${DEST_DIR}/${name}"
    echo "→ Installing ${name}..."
    rm -rf "$dest_bundle"
    cp -R "$bundle" "$dest_bundle"
    # Gatekeeper reads quarantine on the bundle; drop it so the DAW can load
    # the plugin. Failures are notes, never fatal.
    if ! xattr -dr com.apple.quarantine "$dest_bundle" 2>/dev/null; then
        echo "  ⊙ note: could not clear com.apple.quarantine on ${name} (continuing)"
    fi
    echo "  ✓ ${name}"
    installed=$((installed + 1))
done <<< "$BUNDLE_LIST"

echo ""
echo "Done: ${installed} bundles installed into ${DEST_DIR}."
echo "Restart your DAW (Reason: quit and reopen) to rescan plugins."
