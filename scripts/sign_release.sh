#!/usr/bin/env bash
# Codesign the bundled .vst3 plugins and, optionally, notarize them.
#
# An unsigned plugin makes macOS refuse to load it in a DAW ("damaged" /
# "cannot be opened"), so a distributable release is signed with a
# Developer ID Application certificate and notarized by Apple.
#
# Signing uses the keychain, so locally the certificate only has to be
# installed; in CI the workflow imports it from repository secrets.
#
# Notarization credentials come from the environment:
#   APPLE_ID             Apple ID email registered with the developer program
#   APPLE_TEAM_ID        Developer Team ID (10 characters)
#   APPLE_APP_PASSWORD   app-specific password for APPLE_ID
#
# Usage:
#   ./scripts/sign_release.sh --identity "Developer ID Application: Name (TEAMID)"
#   ./scripts/sign_release.sh --identity "..." --notarize --zip dist/foo.zip

set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

IDENTITY=""
NOTARIZE=0
ZIP_PATH=""

usage() {
    cat <<EOF
Usage: ./scripts/sign_release.sh --identity NAME [OPTIONS]

Signs the registered bundles, or notarizes an archive of already signed bundles.

Options:
  --identity NAME   Codesigning identity, e.g.
                    "Developer ID Application: David Haggerty (TEAMID)".
                    Required. Run \`security find-identity -v -p codesigning\`
                    to list what this machine can sign with.
  --notarize        Do not re-sign. Submit the already signed release zip, then
                    staple the ticket to every bundle. Needs APPLE_ID,
                    APPLE_TEAM_ID and APPLE_APP_PASSWORD in the environment.
  --zip PATH        Zip to notarize. Default: the newest
                    dist/rust_vst-*-macos-universal.zip.
  --help, -h        Show this help.

Examples:
  ./scripts/sign_release.sh --identity "Developer ID Application: Name (TEAMID)"
  ./scripts/sign_release.sh --identity "Developer ID Application: Name (TEAMID)" \\
      --notarize --zip dist/rust_vst-0.1.0-macos-universal.zip

Chain it with the rest of the release steps:

  ./scripts/bundle.sh --universal
  ./scripts/sign_release.sh --identity "\$IDENTITY"
  ./scripts/package_release.sh --version 0.1.0
  ./scripts/sign_release.sh --identity "\$IDENTITY" --notarize
  ./scripts/package_release.sh --version 0.1.0   # re-zip the stapled bundles
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --identity)
            if [[ -z "${2:-}" ]]; then
                echo "error: --identity requires a keychain identity" >&2
                exit 1
            fi
            IDENTITY="$2"
            shift 2
            ;;
        --notarize)
            NOTARIZE=1
            shift
            ;;
        --zip)
            if [[ -z "${2:-}" ]]; then
                echo "error: --zip requires a path" >&2
                exit 1
            fi
            ZIP_PATH="$2"
            shift 2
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

if [[ -z "$IDENTITY" ]]; then
    echo "error: --identity is required" >&2
    echo "List installed identities with:" >&2
    echo "  security find-identity -v -p codesigning" >&2
    exit 1
fi

BUNDLED_DIR="${ROOT_DIR}/target/bundled"

parse_pedal_registry
bundles=()
for plugin in "${PEDAL_PLUGINS[@]}"; do
    bundle="${BUNDLED_DIR}/${plugin}.vst3"
    if [[ ! -x "${bundle}/Contents/MacOS/${plugin}" ]]; then
        echo "error: incomplete or missing bundle: ${plugin}.vst3" >&2
        exit 1
    fi
    bundles+=("$bundle")
done

# Notarization must use the exact signed bundles already inside the archive.
# In particular, signing again could change the timestamp and signature.
if [[ "$NOTARIZE" -eq 0 ]]; then
    codesign_args=(--force --options runtime --sign "$IDENTITY")
    if [[ "$IDENTITY" == Developer\ ID* ]]; then
        codesign_args+=(--timestamp)
    fi
    echo "=== Signing ${#bundles[@]} bundle(s) ==="
    for bundle in "${bundles[@]}"; do
        codesign "${codesign_args[@]}" "$bundle"
        codesign --verify --strict "$bundle"
        echo "  ✓ $(basename "$bundle")"
    done
    exit 0
fi

if [[ "$NOTARIZE" -eq 1 ]]; then
    missing=()
    for var in APPLE_ID APPLE_TEAM_ID APPLE_APP_PASSWORD; do
        [[ -n "${!var:-}" ]] || missing+=("$var")
    done
    if [[ "${#missing[@]}" -gt 0 ]]; then
        echo "error: --notarize needs ${missing[*]} in the environment" >&2
        exit 1
    fi

    if [[ -z "$ZIP_PATH" ]]; then
        ZIP_PATH="$(find "${ROOT_DIR}/dist" -maxdepth 1 -type f \
            -name 'rust_vst-*-macos-universal.zip' -print 2>/dev/null \
            | sort | tail -n 1)"
        if [[ -z "$ZIP_PATH" ]]; then
            echo "error: no release zip in ${ROOT_DIR}/dist" >&2
            echo "Run ./scripts/package_release.sh first, or pass --zip." >&2
            exit 1
        fi
    fi
    if [[ ! -f "$ZIP_PATH" ]]; then
        echo "error: zip not found: ${ZIP_PATH}" >&2
        exit 1
    fi

    echo ""
    # Reject stale archives before submitting. Compare signed executables;
    # the notarization ticket is tied to their code-directory hashes.
    for bundle in "${bundles[@]}"; do
        name="$(basename "$bundle")"
        plugin="${name%.vst3}"
        entry="${name}/Contents/MacOS/${plugin}"
        codesign --verify --strict "$bundle"
        if ! unzip -p "$ZIP_PATH" "$entry" | cmp -s "${BUNDLED_DIR}/${entry}" -; then
            echo "error: ${entry} differs from the signed bundle; repackage first" >&2
            exit 1
        fi
    done

    echo "=== Notarizing $(basename "$ZIP_PATH") ==="
    echo "This is usually a few minutes; Apple's service does the waiting."
    xcrun notarytool submit "$ZIP_PATH" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" \
        --wait

    echo ""
    echo "=== Stapling the ticket to each bundle ==="
    for bundle in "${bundles[@]}"; do
        name="$(basename "$bundle")"
        xcrun stapler staple "$bundle"
        xcrun stapler validate "$bundle"
        echo "  ✓ ${name}"
    done

    echo ""
    echo "Re-zip the stapled bundles so the archive carries the tickets:"
    echo "  ./scripts/package_release.sh --version X"
fi

echo ""
echo "Done: notarized and stapled ${#bundles[@]} bundle(s)"
