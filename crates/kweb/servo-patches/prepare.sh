#!/bin/sh
# Makes third_party/servo: the Servo crates kweb changes, as published, with kweb's
# patches (the .patch files beside this script, and files/ for what isn't text) applied.
# Cargo takes these crates from there (see [patch.crates-io] in the workspace's
# Cargo.toml), so this has to run once before the first build, and again whenever a patch
# changes. It also fetches pdf.js (crates/kweb/pdfjs/prepare.sh), which kweb shows PDF
# documents with.
#
#   crates/kweb/servo-patches/prepare.sh            make third_party/servo
#   crates/kweb/servo-patches/prepare.sh --pristine <dir>
#                                                    only unpack the published crates into <dir>
#
# A crate is taken from the folder KITE_SOURCES names if it is there (an offline build's:
# the Flatpak's, flatpak/kweb-sources.json), else from Cargo's download cache, else from
# crates.io, and checked against the checksum in crates.txt each way.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out="$root/third_party/servo"
patches=yes
if [ "${1:-}" = "--pristine" ]; then
    out=$2
    patches=no
fi
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

grep -v '^#' "$here/crates.txt" | while read -r name version sum; do
    [ -n "$name" ] || continue
    file=
    if [ -n "${KITE_SOURCES:-}" ] && [ -f "$KITE_SOURCES/$name-$version.crate" ]; then
        file="$KITE_SOURCES/$name-$version.crate"
    fi
    [ -n "$file" ] || for cached in "${CARGO_HOME:-$HOME/.cargo}"/registry/cache/*/"$name-$version.crate"; do
        [ -f "$cached" ] && file=$cached
    done
    if [ -z "$file" ]; then
        file="$tmp/$name-$version.crate"
        curl -fsSL "https://static.crates.io/crates/$name/$name-$version.crate" -o "$file"
    fi
    echo "$sum  $file" | sha256sum -c --quiet -
    rm -rf "${out:?}/$name"
    mkdir -p "$out/$name"
    tar -xzf "$file" -C "$out/$name" --strip-components=1
    if [ "$patches" = yes ] && [ -f "$here/$name.patch" ]; then
        # (-E: a file that the patch empties was taken out.)
        patch -s -f -E -p2 -d "$out/$name" < "$here/$name.patch"
        # What a patch can't hold: files that aren't text.
        if [ -d "$here/files/$name" ]; then
            cp -R "$here/files/$name/." "$out/$name/"
        fi
        echo "$name $version: patched"
    else
        echo "$name $version: as published"
    fi
done

# And pdf.js, for kweb's PDF documents (third_party/pdfjs; see crates/kweb/pdfjs), and
# parakeet.cpp with ggml, for speech to text (third_party/parakeet; crates/kweb-dictation).
if [ "$patches" = yes ]; then
    "$here/../pdfjs/prepare.sh"
    "$here/../../kweb-dictation/parakeet/prepare.sh"
fi
