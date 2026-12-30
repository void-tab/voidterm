#!/usr/bin/env bash
# Local test helper: bump the workspace patch version, build the release RPM,
# and install it.
#
# Only the patch component changes (0.10.0 -> 0.10.1). The bump runs first so
# the binary, the RPM, and the source tree all carry the same version. The
# install is an upgrade (`rpm -U`), so it also replaces an already-installed
# build of the same version.
#
#   scripts/release-install.sh                 # patch bump (0.10.0 -> 0.10.1)
#   BUMP=none scripts/release-install.sh       # rebuild/reinstall the current version
#   SKIP_INSTALL=1 scripts/release-install.sh  # stop after the RPM is built
#
# The version lives in [workspace.package] in Cargo.toml. Path dependency pins
# (`{ path = "...", version = "..." }`) and the RPM spec's fallback must move
# with it: Cargo checks the requirement against the path's version, and the
# spec uses the fallback when it is built by hand. The two in-tree forks
# (crates/gpui-base and crates/markdown-editor) track their own upstream
# versions: never rewrite them.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUMP="${BUMP:-patch}"
SKIP_INSTALL="${SKIP_INSTALL:-0}"
MANIFEST="$ROOT/Cargo.toml"
SPEC="$ROOT/packaging/rpm/voidterm.spec"

log() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() {
    printf '\033[31merror:\033[0m %s\n' "$*" >&2
    exit 1
}

current_version() {
    sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"/\1/p' "$MANIFEST" |
        head -n 1
}

bumped_version() {
    local version=$1 kind=$2 major minor patch
    IFS=. read -r major minor patch <<<"$version"
    case "$kind" in
        patch) patch=$((patch + 1)) ;;
        none) ;;
        *) die "BUMP must be patch or none (got '$kind')" ;;
    esac
    printf '%s.%s.%s\n' "$major" "$minor" "$patch"
}

OLD="$(current_version)"
[ -n "$OLD" ] || die "no [workspace.package].version in $MANIFEST"
NEW="$(bumped_version "$OLD" "$BUMP")"

if [ "$NEW" != "$OLD" ]; then
    log "bumping $OLD -> $NEW"
    OLD_RE="${OLD//./\\.}"
    # [workspace.package].version; external dependency lines never match exactly.
    sed -i "s/^version = \"$OLD_RE\"$/version = \"$NEW\"/" "$MANIFEST"
    # Path dependency pins on workspace crates, in the root and in the crates.
    # gpui-base is a patched external fork with its own versions: leave it.
    for manifest in "$MANIFEST" "$ROOT"/crates/*/Cargo.toml; do
        case "$manifest" in */gpui-base/Cargo.toml) continue ;; esac
        # The markdown-editor fork keeps the upstream crate version (0.6.0), so
        # its workspace dependency pin must not follow the app version.
        sed -i "/path *=/ { /gpui-kit-markdown-editor *=/! s/version = \"$OLD_RE\"/version = \"$NEW\"/ }" "$manifest"
    done
    # The spec's fallback for a manual rpmbuild without the xtask define.
    sed -i "s/%global voidterm_version $OLD_RE/%global voidterm_version $NEW/" "$SPEC"
fi

command -v rpmbuild >/dev/null || die "rpmbuild is missing; install the rpm-build package"

log "building the release RPM (cargo xtask package-rpm)"
cd "$ROOT"
cargo xtask package-rpm

shopt -s nullglob
rpms=("$ROOT"/target/package/voidterm-"$NEW"-*.rpm)
[ "${#rpms[@]}" -gt 0 ] || die "no RPM for $NEW under target/package"
RPM="$(ls -t "${rpms[@]}" | head -n 1)"
log "built $RPM"

if [ "$SKIP_INSTALL" = "1" ]; then
    log "skipping the install (SKIP_INSTALL=1)"
    exit 0
fi

command -v sudo >/dev/null || die "sudo is missing; install the RPM by hand: rpm -U $RPM"
log "installing $RPM"
sudo rpm -U --replacepkgs "$RPM"
rpm -q voidterm
