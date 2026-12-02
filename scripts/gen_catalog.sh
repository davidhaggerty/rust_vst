#!/usr/bin/env bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

CHECK_ONLY=0

TESTING_PATH="${ROOT_DIR}/TESTING.md"
README_PATH="${ROOT_DIR}/README.md"
BEGIN_MARKER="<!-- BEGIN GENERATED CATALOG -->"
END_MARKER="<!-- END GENERATED CATALOG -->"

usage() {
    cat <<EOF
Usage: ./scripts/gen_catalog.sh [OPTIONS]

Regenerates TESTING.md and the GENERATED CATALOG section of README.md from
scripts/pedal_deploy.toml.

Options:
  --check     Report stale output instead of writing; exit 1 if stale.
  --help, -h  Show this help.

Examples:
  ./scripts/gen_catalog.sh
  ./scripts/gen_catalog.sh --check
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --check)
            CHECK_ONLY=1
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

# Print the public effect catalog or the testing catalog with listening notes.
build_catalog_table() {
    local include_listening="$1"
    local i plugin crate modes tested

    if [[ "$include_listening" -eq 1 ]]; then
        echo "| Plugin | Crate | Modes | Documented listening |"
        echo "| --- | --- | --- | --- |"
    else
        echo "| Plugin | Modes |"
        echo "| --- | --- |"
    fi
    for i in "${!PEDAL_CRATES[@]}"; do
        plugin="${PEDAL_PLUGINS[i]}"
        crate="${PEDAL_CRATES[i]}"
        modes="${PEDAL_MODES[i]}"
        tested="${PEDAL_TESTED_ON[i]:-—}"
        if [[ "$include_listening" -eq 1 ]]; then
            echo "| ${plugin} | \`${crate}\` | ${modes} | ${tested} |"
        else
            echo "| **${plugin}** | ${modes} |"
        fi
    done
}

# Print the full generated TESTING.md content.
build_testing_doc() {
    cat <<'EOF'
# Testing status

## Automated coverage

Run `cargo test --locked --workspace --all-targets` for DSP, parameter, and
render tests. The golden render harness runs every mode on fixed stimuli at
48 kHz and compares selected output features with committed baselines.
Each of the nine plugins has two render tests: a baseline comparison and
a repeatability check. These tests do not exercise a DAW. Regenerate
goldens only for intentional DSP changes, for
example with `cargo run --locked -p dirtbox --bin dirtbox_goldens`.

[Pluginval](https://github.com/Tracktion/pluginval) at strictness 5 is a
separate, manually dispatched workflow. A CI run is not a pluginval
result. A dash in the catalog means no listening check is recorded for
that plugin.

## Before publishing

1. Run [CI](.github/workflows/ci.yml) and the
   [manual validation workflow](.github/workflows/validate.yml) on the release
   commit. Both are manual: `gh workflow run ci.yml` and
   `gh workflow run validate.yml`.
2. Regenerate and review [screenshots](README.md#screenshots).
3. Review and include applicable third-party license notices for the binary
   distribution, including embedded egui fonts. Build and package the
   universal VST3 bundles; verify the checksum, both architectures in every
   bundle, and signing and stapling if applicable.
4. Install the candidate in a test location and check it in a DAW. Scan all
   nine plugins; check audio, the editor, bypass, automation, and session
   save/reload. Record the macOS version, architecture, DAW version, and
   sample rates tested. A fat binary is not evidence of Intel runtime testing.

## Offline measurements

[DSP measurements](docs/DSP_MEASUREMENTS.md) records levels, distortion,
sample-rate differences, mode-switch steps, and tails for fixed inputs.
These measurements are not a release gate or a host benchmark.

```bash
cargo run --locked -p dsp_audit --release
cargo run --locked -p dsp_audit --release -- --response hallpass:hall
```

## Catalog

EOF
    build_catalog_table 1
}

# Print README.md with everything strictly between the catalog markers
# replaced by a blank line, the table (from $1), and a blank line.
render_readme() {
    local table_file="$1"
    awk -v begin="$BEGIN_MARKER" -v end="$END_MARKER" -v table="$table_file" '
        skipping == 1 {
            if (index($0, end) > 0) {
                skipping = 0
                print
            }
            next
        }
        index($0, begin) > 0 {
            print
            print ""
            while ((getline line < table) > 0) {
                print line
            }
            close(table)
            print ""
            skipping = 1
            next
        }
        { print }
    ' "$README_PATH"
}

readme_has_markers() {
    grep -qF "$BEGIN_MARKER" "$README_PATH" && grep -qF "$END_MARKER" "$README_PATH"
}

tmp_dir=$(mktemp -d)
trap 'rm -rf "$tmp_dir"' EXIT

build_testing_doc > "${tmp_dir}/TESTING.md"

has_readme_markers=0
if readme_has_markers; then
    has_readme_markers=1
    build_catalog_table 0 > "${tmp_dir}/catalog_table.md"
    render_readme "${tmp_dir}/catalog_table.md" > "${tmp_dir}/README.md"
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
    stale=0
    if [[ ! -f "$TESTING_PATH" ]] || ! cmp -s "${tmp_dir}/TESTING.md" "$TESTING_PATH"; then
        echo "stale: TESTING.md"
        stale=1
    fi
    if [[ "$has_readme_markers" -eq 1 ]]; then
        if [[ ! -f "$README_PATH" ]] || ! cmp -s "${tmp_dir}/README.md" "$README_PATH"; then
            echo "stale: README.md generated catalog section"
            stale=1
        fi
    fi
    if [[ "$stale" -eq 0 ]]; then
        echo "gen_catalog: everything is up to date"
    fi
    exit "$stale"
fi

cp "${tmp_dir}/TESTING.md" "$TESTING_PATH"
echo "→ Wrote TESTING.md"
if [[ "$has_readme_markers" -eq 1 ]]; then
    cp "${tmp_dir}/README.md" "$README_PATH"
    echo "→ Updated README.md catalog"
else
    echo "README.md has no GENERATED CATALOG markers; skipped"
fi
