#!/usr/bin/env bash
# Verify that HYPRMCSR_VERSION tracks `git describe --dirty`: a clean tree
# builds a clean version, editing a source file makes the next build report
# `-dirty`, and restoring the file returns to the clean version. Rebuilds the
# CLI a few times, so it is not part of `just check`. Requires a clean worktree
# and restores the probe file on exit.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [ -n "$(git status --porcelain)" ]; then
  echo "error: worktree is not clean; commit or stash first" >&2
  git status --short >&2
  exit 1
fi

probe="crates/core/src/version.rs"
restore() { git checkout -- "$probe"; }
trap restore EXIT

version() {
  cargo build --quiet -p hyprmcsr
  "$ROOT/target/debug/hyprmcsr" version | sed -n '1p'
}

clean="$(version)"

printf '\n// dirty probe (removed automatically)\n' >> "$probe"
dirty="$(version)"

restore
trap - EXIT
restored="$(version)"

case "$clean" in
  *-dirty*) echo "error: clean build reported '$clean'" >&2; exit 1 ;;
esac
case "$dirty" in
  *-dirty*) ;;
  *) echo "error: build with an edited source reported '$dirty'" >&2; exit 1 ;;
esac
if [ "$restored" != "$clean" ]; then
  echo "error: restored build reported '$restored', expected '$clean'" >&2
  exit 1
fi

echo "ok: clean='$clean' dirty='$dirty' restored='$restored'"
