#!/bin/sh
# Writes the .patch files beside this script from what third_party/servo holds now:
# the difference of each crate there to the crate as published (and files/, with what
# isn't text and so can't be in a patch). Run it after changing Servo's code in
# third_party/servo, and commit the patches and those files.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"$here/prepare.sh" --pristine "$tmp/a" > /dev/null

grep -v '^#' "$here/crates.txt" | while read -r name version sum; do
    [ -n "$name" ] || continue
    mkdir -p "$tmp/b"
    rm -rf "$tmp/b/$name"
    ln -s "$root/third_party/servo/$name" "$tmp/b/$name"
    # (Without the dates in the headers, which change with every unpacking; and without
    # what a build leaves behind.)
    (cd "$tmp" && diff -ruN -x target -x '*.orig' -x '*.rej' -x '__pycache__' -x '*.pyc' "a/$name" "b/$name" || true) \
        | sed -E 's/^(--- |\+\+\+ )([^\t]+)\t.*$/\1\2/' > "$here/$name.patch"
    # Files that aren't text, new ones or changed, go into files/ as they are.
    rm -rf "${here:?}/files/$name"
    sed -nE 's|^Binary files .* and b/(.+) differ$|\1|p' "$here/$name.patch" | while read -r file; do
        mkdir -p "$here/files/$(dirname "$file")"
        cp "$tmp/b/$file" "$here/files/$file"
        echo "$file: kept as a file"
    done
    sed -i '/^Binary files /d' "$here/$name.patch"
    if [ -s "$here/$name.patch" ]; then
        echo "$name: $(grep -c '^diff ' "$here/$name.patch") files changed"
    else
        rm "$here/$name.patch"
        echo "$name: unchanged"
    fi
done
