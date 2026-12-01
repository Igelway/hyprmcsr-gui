#!/usr/bin/env bash
# Release helper for hyprmcsr.
#
# - optionally bumps Cargo.toml / CHANGELOG.md (the version itself comes from git tags)
# - runs fmt, clippy and the test suite
# - builds the release binaries and packages them via packaging/package.sh
# - optionally commits the version files, tags the release and pushes it
#
# Nothing is committed, tagged or pushed unless the matching flag is given.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CARGO_FILE="$ROOT/Cargo.toml"
CHANGELOG_FILE="$ROOT/CHANGELOG.md"

BUMP=""
EXPLICIT_VERSION=""
TAG=false
COMMIT=false
PUSH=false
YES=false
SKIP_CHECKS=false
SKIP_PACKAGE=false
DRY_RUN=false
REMOTE="origin"

usage() {
    cat <<'EOF'
Usage: scripts/release.sh [options]

Options:
  --version X.Y.Z     Release this version (updates Cargo.toml and CHANGELOG.md)
  --bump patch|minor|major
                      Bump the current version (latest git tag) and update the files
  --tag               Create an annotated git tag vX.Y.Z after packaging
  --commit            Commit Cargo.toml, Cargo.lock and CHANGELOG.md
  --push              Push the current branch and (with --tag) the tag
  --remote NAME       Remote for --push (default: origin)
  --skip-checks       Skip fmt, clippy and cargo test
  --skip-package      Do not run packaging/package.sh
  --dry-run           Print the plan and exit without changing anything
  -y, --yes           Do not ask for confirmation
  -h, --help          Show this help

Examples:
  scripts/release.sh --bump patch --commit --tag
  scripts/release.sh --version 0.2.0 --commit --tag --push
  scripts/release.sh --skip-checks --skip-package --tag
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

info() {
    echo "==> $*"
}

run() {
    "$@"
}

current_version() {
    local tag
    tag="$(git -C "$ROOT" describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || true)"
    if [ -n "$tag" ]; then
        printf '%s\n' "${tag#v}"
        return
    fi
    cargo_workspace_version
}

cargo_workspace_version() {
    awk -F'"' '
        /^\[workspace\.package\]/ { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=/ { print $2; exit }
    ' "$CARGO_FILE"
}

validate_version() {
    [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "invalid version '$1' (expected X.Y.Z)"
}

write_version_files() {
    local version="$1"
    local today
    today="$(date +%F)"

    local tmp
    tmp="$(mktemp)"
    awk -v version="$version" '
        /^\[workspace\.package\]/ { in_section = 1; print; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=/ {
            print "version = \"" version "\""
            next
        }
        { print }
    ' "$CARGO_FILE" > "$tmp"
    mv "$tmp" "$CARGO_FILE"

    tmp="$(mktemp)"
    if grep -q '^## \[Unreleased\]' "$CHANGELOG_FILE"; then
        awk -v version="$version" -v today="$today" '
            !done && /^## \[Unreleased\]/ {
                print "## [Unreleased]"
                print ""
                print "## [" version "] - " today
                done = 1
                next
            }
            { print }
        ' "$CHANGELOG_FILE" > "$tmp"
    else
        awk -v version="$version" -v today="$today" '
            NR == 1 {
                print
                print ""
                print "## [Unreleased]"
                print ""
                print "## [" version "] - " today
                next
            }
            { print }
        ' "$CHANGELOG_FILE" > "$tmp"
    fi
    mv "$tmp" "$CHANGELOG_FILE"
}

confirm() {
    if $YES; then
        return 0
    fi
    [ -t 0 ] || die "non-interactive run: pass --yes"
    printf 'Release v%s from %s? [y/N] ' "$TARGET_VERSION" "$ROOT"
    read -r answer
    case "$answer" in
        y | Y | yes | YES) ;;
        *) die "aborted" ;;
    esac
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version)
            [ $# -ge 2 ] || die "--version needs a value"
            EXPLICIT_VERSION="$2"
            shift 2
            ;;
        --version=*)
            EXPLICIT_VERSION="${1#*=}"
            shift
            ;;
        --bump)
            [ $# -ge 2 ] || die "--bump needs patch, minor or major"
            BUMP="$2"
            shift 2
            ;;
        --bump=*)
            BUMP="${1#*=}"
            shift
            ;;
        --tag)
            TAG=true
            shift
            ;;
        --commit)
            COMMIT=true
            shift
            ;;
        --push)
            PUSH=true
            shift
            ;;
        --remote)
            [ $# -ge 2 ] || die "--remote needs a name"
            REMOTE="$2"
            shift 2
            ;;
        --skip-checks)
            SKIP_CHECKS=true
            shift
            ;;
        --skip-package)
            SKIP_PACKAGE=true
            shift
            ;;
        --dry-run)
            DRY_RUN=true
            shift
            ;;
        -y | --yes)
            YES=true
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            die "unknown argument '$1' (see --help)"
            ;;
    esac
done

[ -n "$BUMP" ] && [ -n "$EXPLICIT_VERSION" ] && die "use either --bump or --version, not both"
if [ -n "$BUMP" ]; then
    case "$BUMP" in
        patch | minor | major) ;;
        *) die "--bump must be patch, minor or major" ;;
    esac
fi

CURRENT_VERSION="$(current_version)"
validate_version "$CURRENT_VERSION"

if [ -n "$EXPLICIT_VERSION" ]; then
    validate_version "$EXPLICIT_VERSION"
    TARGET_VERSION="$EXPLICIT_VERSION"
elif [ -n "$BUMP" ]; then
    IFS=. read -r v_major v_minor v_patch <<< "$CURRENT_VERSION"
    case "$BUMP" in
        major)
            v_major=$((v_major + 1))
            v_minor=0
            v_patch=0
            ;;
        minor)
            v_minor=$((v_minor + 1))
            v_patch=0
            ;;
        patch)
            v_patch=$((v_patch + 1))
            ;;
    esac
    TARGET_VERSION="$v_major.$v_minor.$v_patch"
else
    TARGET_VERSION="$CURRENT_VERSION"
fi

CARGO_VERSION="$(cargo_workspace_version)"
[ -n "$CARGO_VERSION" ] || die "could not read [workspace.package] version from Cargo.toml"
if [ -z "$EXPLICIT_VERSION" ] && [ -z "$BUMP" ] && [ "$CARGO_VERSION" != "$CURRENT_VERSION" ]; then
    die "latest git tag ($CURRENT_VERSION) and Cargo.toml ($CARGO_VERSION) differ; use --version or --bump"
fi

VERSION_CHANGED=false
if [ "$TARGET_VERSION" != "$CURRENT_VERSION" ]; then
    VERSION_CHANGED=true
fi

if $DRY_RUN; then
    echo "dry run:"
    echo "  root:          $ROOT"
    echo "  current:       $CURRENT_VERSION"
    echo "  target:        $TARGET_VERSION"
    echo "  bump files:    $VERSION_CHANGED"
    echo "  run checks:    $($SKIP_CHECKS && echo no || echo yes)"
    echo "  run packaging: $($SKIP_PACKAGE && echo no || echo yes)"
    echo "  commit:        $($COMMIT && echo yes || echo no)"
    echo "  tag:           $($TAG && echo "v$TARGET_VERSION" || echo no)"
    echo "  push:          $($PUSH && echo "$REMOTE" || echo no)"
    exit 0
fi

confirm

if $VERSION_CHANGED; then
    info "setting version $CURRENT_VERSION -> $TARGET_VERSION"
    write_version_files "$TARGET_VERSION"
    info "refreshing Cargo.lock"
    if ! cargo metadata --format-version 1 --offline >/dev/null 2>&1; then
        run cargo metadata --format-version 1 >/dev/null
    fi
else
    info "version unchanged: $TARGET_VERSION"
fi

if ! $SKIP_CHECKS; then
    info "cargo fmt --all --check"
    run cargo fmt --all --check
    info "cargo clippy --workspace --all-targets -- -D warnings"
    run cargo clippy --workspace --all-targets -- -D warnings
    info "cargo test --workspace"
    run cargo test --workspace
fi

if ! $SKIP_PACKAGE; then
    info "packaging"
    run "$ROOT/packaging/package.sh"
fi

if $COMMIT; then
    git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1 || die "not a git repository"
    if [ -n "$(git -C "$ROOT" status --porcelain -- Cargo.toml Cargo.lock CHANGELOG.md)" ]; then
        info "committing release files"
        git -C "$ROOT" commit -m "chore(release): v$TARGET_VERSION" -- \
            Cargo.toml Cargo.lock CHANGELOG.md
    else
        info "no release file changes to commit"
    fi
fi

if $TAG; then
    git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1 || die "not a git repository"
    if ! git -C "$ROOT" diff --quiet || ! git -C "$ROOT" diff --cached --quiet; then
        die "worktree has tracked changes; commit or stash them before --tag"
    fi
    untracked="$(git -C "$ROOT" ls-files --others --exclude-standard)"
    if [ -n "$untracked" ]; then
        echo "warning: untracked files are not part of the tag:" >&2
        printf '%s\n' "$untracked" >&2
    fi
    if git -C "$ROOT" rev-parse "v$TARGET_VERSION" >/dev/null 2>&1; then
        die "tag v$TARGET_VERSION already exists"
    fi
    info "tagging v$TARGET_VERSION"
    git -C "$ROOT" tag -a "v$TARGET_VERSION" -m "hyprmcsr v$TARGET_VERSION"
fi

if $PUSH; then
    git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1 || die "not a git repository"
    info "pushing to $REMOTE"
    git -C "$ROOT" push "$REMOTE" HEAD
    if $TAG; then
        git -C "$ROOT" push "$REMOTE" "v$TARGET_VERSION"
    fi
fi

info "release v$TARGET_VERSION prepared"
if [ -d "$ROOT/packaging/dist" ]; then
    ls -la "$ROOT/packaging/dist"
fi
