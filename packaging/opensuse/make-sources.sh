#!/bin/sh
# Makes the crates for the OBS package (kite.spec's Source1) from a release tag:
#
#   packaging/opensuse/make-sources.sh <version> [out dir]
#
# writes kite-<version>-vendor.tar.zst, which holds
#   vendor/        every crate of crates.io that Cargo.lock names (`cargo vendor --locked`),
#                  for an offline build;
#   kweb-sources/  the published .crate files of the Servo crates kweb patches
#                  (crates/kweb/servo-patches/crates.txt), from which the build's prepare.sh
#                  makes third_party/servo with kweb's patches.
# kite.spec unpacks it into the source tree. pdf.js and SpiderMonkey are sources of their
# own there, with their release addresses. Needs git, cargo, curl and zstd, and the network.
set -eu
version=${1:?usage: make-sources.sh <version> [out dir]}
out=$(cd "${2:-.}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# The tag's tree, as the build gets it.
git -C "$root" archive --prefix="Kite-$version/" "v$version" | tar -x -C "$tmp"
src="$tmp/Kite-$version"
export CARGO_HOME="$tmp/cargo-home"

# Servo's crates as published, each checked against crates.txt.
mkdir -p "$src/kweb-sources"
grep -v '^#' "$src/crates/kweb/servo-patches/crates.txt" | while read -r name crate_version sum; do
    [ -n "$name" ] || continue
    file="$src/kweb-sources/$name-$crate_version.crate"
    curl -fsSL "https://static.crates.io/crates/$name/$name-$crate_version.crate" -o "$file"
    echo "$sum  $file" | sha256sum -c --quiet -
done

# third_party/servo, so that cargo can resolve the workspace's [patch.crates-io]; then
# every other crate, vendored.
KITE_SOURCES="$src/kweb-sources" "$src/crates/kweb/servo-patches/prepare.sh" > /dev/null
(cd "$src" && cargo vendor --locked --quiet vendor > /dev/null)

# Packed the same way each time.
tar -C "$src" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    -cf - vendor kweb-sources | zstd -q -19 -T0 -o "$out/kite-$version-vendor.tar.zst"
echo "$out/kite-$version-vendor.tar.zst"
