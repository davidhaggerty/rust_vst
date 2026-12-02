#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

VERSION=""
OUTDIR="dist"

usage() {
    cat <<EOF
Usage: ./scripts/package_release.sh [OPTIONS]

Zips every bundled .vst3 plugin plus install.sh, LICENSE, and bundled font
notices into a distributable release archive under <outdir>/.

Options:
  --version X     Release version string (required, e.g. 0.1.0).
  --outdir DIR    Output directory (default: dist).
  --help, -h      Show this help.

Examples:
  ./scripts/package_release.sh --version 0.1.0
  ./scripts/package_release.sh --version 0.1.0 --outdir /tmp/release
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version)
            if [[ -z "${2:-}" ]]; then
                echo "error: --version requires a version string" >&2
                exit 1
            fi
            VERSION="$2"
            shift 2
            ;;
        --outdir)
            if [[ -z "${2:-}" ]]; then
                echo "error: --outdir requires a directory" >&2
                exit 1
            fi
            OUTDIR="$2"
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

if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
    echo "error: --version must be X.Y.Z or X.Y.Z-prerelease" >&2
    exit 1
fi

parse_pedal_registry
BUNDLED_DIR="${ROOT_DIR}/target/bundled"
bundles=()
for plugin in "${PEDAL_PLUGINS[@]}"; do
    bundle="${BUNDLED_DIR}/${plugin}.vst3"
    executable="${bundle}/Contents/MacOS/${plugin}"
    if [[ ! -x "$executable" || ! -f "${bundle}/Contents/Info.plist" ]]; then
        echo "error: incomplete or missing bundle: ${plugin}.vst3" >&2
        exit 1
    fi
    archs="$(lipo -archs "$executable")"
    if [[ " $archs " != *" arm64 "* || " $archs " != *" x86_64 "* ]]; then
        echo "error: ${plugin}.vst3 is not universal; run ./scripts/bundle.sh --universal" >&2
        exit 1
    fi
    bundles+=("$bundle")
done
bundle_count="${#bundles[@]}"

case "$OUTDIR" in
    /*) ;;
    *) OUTDIR="${PWD}/${OUTDIR}" ;;
esac
mkdir -p "$OUTDIR"

STAGE_DIR="$(mktemp -d)"
cleanup() {
    rm -rf "$STAGE_DIR"
}
trap cleanup EXIT

for bundle in "${bundles[@]}"; do
    cp -R "$bundle" "${STAGE_DIR}/"
done
cp "${ROOT_DIR}/scripts/install_release.sh" "${STAGE_DIR}/install.sh"
cp "${ROOT_DIR}/LICENSE" "${STAGE_DIR}/LICENSE"
cp -R "${ROOT_DIR}/third_party" "${STAGE_DIR}/third_party"

ZIP_NAME="rust_vst-${VERSION}-macos-universal.zip"
ZIP_PATH="${OUTDIR}/${ZIP_NAME}"

# Rebuild from scratch: zip would otherwise merge into a stale archive.
rm -f "$ZIP_PATH"
(
    cd "$STAGE_DIR"
    zip -qry "$ZIP_PATH" *
)
(
    cd "$OUTDIR"
    shasum -a 256 "$ZIP_NAME" > SHA256SUMS.txt
)

echo ""
echo "→ Bundles packaged: ${bundle_count}"
echo "→ Zip: ${ZIP_PATH}"
echo "→ Size: $(du -h "$ZIP_PATH" | awk '{print $1}')"
echo "→ Checksums: ${OUTDIR}/SHA256SUMS.txt"
echo ""
echo "Done: ${ZIP_NAME}"
