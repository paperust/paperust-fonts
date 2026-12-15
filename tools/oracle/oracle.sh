#!/usr/bin/env bash
# Builds and runs the C++ oracle of paperust-fonts from papyrix-reader, in the oracle container:
# `just oracle [command]`.
#
#   oracle.sh fonts   export the built-in fonts of the C++ firmware to assets/
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CPP="${PAPYRIX_CPP:-$ROOT/../papyrix-reader}"
BUILD="$ROOT/target/oracle"
JOBS="$(getconf _NPROCESSORS_ONLN)"

[ -f "$CPP/platformio.ini" ] || { echo "papyrix-reader not found at $CPP (set PAPYRIX_CPP)" >&2; exit 1; }

case "${1:-}" in
  fonts)
    cmake -S "$ROOT/tools/oracle/fonts" -B "$BUILD/fonts" -DROOT="$CPP" -DCMAKE_BUILD_TYPE=Release >/dev/null
    cmake --build "$BUILD/fonts" --parallel "$JOBS" | tail -2
    mkdir -p "$ROOT/assets"
    "$BUILD/fonts/fonts_oracle" "$ROOT/assets"
    ;;
  *)
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "${BASH_SOURCE[0]}"
    exit 2
    ;;
esac
