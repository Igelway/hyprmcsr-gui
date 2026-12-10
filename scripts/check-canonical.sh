#!/usr/bin/env bash
# Guard against re-introducing copies of canonical helpers outside crates/core.
# See docs/ARCHITECTURE.md ("Duplication traps"). Runs as part of `just check`.
set -euo pipefail

root=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
cd "$root"

status=0
note() { echo "check-canonical: $*" >&2; status=1; }

grep_rs() { grep -rInE --include='*.rs' "$1" crates | grep -v '^crates/core/' || true; }

helpers=(eye_zoom_rect scaled_offset anchored_dst reserved_game_rect effective_virtual_output map_reference_region mode_to_reference_region)
for name in "${helpers[@]}"; do
    hits=$(grep_rs "fn ${name}\b")
    if [[ -n "$hits" ]]; then
        note "duplicate definition of '${name}' outside crates/core (call the core helper)"
        printf '%s\n' "$hits" >&2
    fi
done

hits=$(grep_rs '\bmin\(1300')
if [[ -n "$hits" ]]; then
    note "EyeZoom strip recomputed outside crates/core; call projector::eye_zoom_rect"
    printf '%s\n' "$hits" >&2
fi

if [[ "$status" -eq 0 ]]; then echo "check-canonical: ok"; fi
exit "$status"
