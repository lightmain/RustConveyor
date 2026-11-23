#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESTINATION="${1:?Usage: bash godot/install.sh /path/to/godot/project [debug|release]}"
PROFILE="${2:-release}"
test -f "$DESTINATION/project.godot"
python3 "$ROOT/godot/build.py" "$DESTINATION/addons/rust_conveyor" "$PROFILE"
