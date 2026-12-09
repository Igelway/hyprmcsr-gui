set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Format, lint and test the workspace ... and guard canonical helpers.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    ./scripts/check-canonical.sh

# Release build of the CLI/daemon, the GUI and the viewer.
build:
    cargo build --release -p hyprmcsr -p hyprmcsr-gui -p hyprmcsr-viewer

# Build the .deb (and an AppImage when appimagetool is available).
package:
    ./packaging/package.sh

# Regenerate CHANGELOG.md from the git tags with git-cliff. Pass the upcoming
# version to label unreleased commits for that release, e.g. `just changelog 1.2.3`.
changelog version="":
    #!/usr/bin/env bash
    set -euo pipefail
    version="{{version}}"
    if [[ -n "$version" && ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo "error: expected a version like 1.2.3, got '$version'" >&2
        exit 1
    fi
    if [ -n "$version" ]; then
        git-cliff --tag "v$version" --output CHANGELOG.md
    else
        git-cliff --output CHANGELOG.md
    fi

# Rebuild after touching a source file and verify the -dirty suffix refreshes.
verify-version:
    ./scripts/check-version-dirty.sh

# Tag and push a release. The git tag is the only version source.
release version:
    #!/usr/bin/env bash
    set -euo pipefail
    version="{{version}}"
    if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo "error: expected a version like 1.2.3, got '$version'" >&2
        exit 1
    fi
    if [ -n "$(git status --porcelain)" ]; then
        echo "error: worktree is not clean; commit or stash first" >&2
        git status --short >&2
        exit 1
    fi
    if git rev-parse --verify "v$version" >/dev/null 2>&1; then
        echo "error: tag v$version already exists" >&2
        exit 1
    fi
    just check
    just changelog "$version"
    if ! git diff --quiet -- CHANGELOG.md; then
        echo "error: CHANGELOG.md was out of date for v$version; review and commit it, then rerun 'just release $version'" >&2
        exit 1
    fi
    git tag -a "v$version" -m "hyprmcsr v$version"
    git push origin "v$version"
