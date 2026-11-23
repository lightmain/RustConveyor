#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESTINATION="${1:?Usage: bash godot/package.sh NEW_OUTPUT_DIRECTORY [debug|release]}"
PROFILE="${2:-release}"
if [[ -e "$DESTINATION" ]]; then
  echo "Output directory already exists: $DESTINATION" >&2
  exit 2
fi
python3 "$ROOT/godot/build.py" "$DESTINATION/addons/rust_conveyor" "$PROFILE"
install -m 644 "$ROOT/LICENSE" "$DESTINATION/LICENSE"
install -m 644 "$ROOT/godot/README.md" "$DESTINATION/README.md"
install -m 644 "$ROOT/docs/specs/host-api.md" "$DESTINATION/host-api.md"
echo "Created standalone native-host addon: $DESTINATION"
