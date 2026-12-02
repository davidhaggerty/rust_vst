#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

LIST_ONLY=0
DRY_RUN=0
ONLY=()
EXCLUDES=()

usage() {
    cat <<EOF
Usage: ./scripts/deploy_all_pedals.sh [OPTIONS]

Builds, bundles, and installs the selected boxes in the registry.
Existing bundles with other names are left in place.

Options:
  --only CRATE       Only deploy the specified crate (can be repeated).
  --exclude CRATE    Skip the specified crate (can be repeated).
  --list             Print pedals that would be deployed and exit.
  --dry-run          Print what would be done without executing.
  --help, -h         Show this help.

Examples:
  ./scripts/deploy_all_pedals.sh
  ./scripts/deploy_all_pedals.sh --only modpod
  ./scripts/deploy_all_pedals.sh --exclude dirtbox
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
        --list)
            LIST_ONLY=1
            shift
            ;;
        --dry-run)
            DRY_RUN=1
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

# bash 3.2 (macOS /bin/bash) reports an empty array expansion as unbound under
# `set -u`, so forwarded flags ride in the positional parameters instead.
set --
for ((i = 0; i < ${#ONLY[@]}; i++)); do
    set -- "$@" --only "${ONLY[i]}"
done
for ((i = 0; i < ${#EXCLUDES[@]}; i++)); do
    set -- "$@" --exclude "${EXCLUDES[i]}"
done

if [[ "$LIST_ONLY" -eq 1 ]]; then
    "${ROOT_DIR}/scripts/bundle.sh" --list "$@"
    exit 0
fi

if [[ "$DRY_RUN" -eq 1 ]]; then
    "${ROOT_DIR}/scripts/bundle.sh" --list "$@"
    echo ""
    echo "=== Would install ==="
    "${ROOT_DIR}/scripts/install.sh" --dry-run "$@"
    exit 0
fi

echo "=== Bundling ==="
"${ROOT_DIR}/scripts/bundle.sh" "$@"

echo ""
echo "=== Installing ==="
"${ROOT_DIR}/scripts/install.sh" "$@"
