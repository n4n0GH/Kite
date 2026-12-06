#!/bin/sh
# Makes third_party/pdfjs: Mozilla's pdf.js viewer (Apache-2.0), as released, for kweb's
# PDF documents. kweb's build embeds it from there (crates/kweb/build.rs); without it kweb
# is built without its PDF viewer. The release named in pdfjs.txt is downloaded from
# GitHub (or taken from the folder KITE_SOURCES names, if it is there: an offline build's)
# and checked against the checksum there; source maps, the debugger and the sample
# document are left out.
#
#   crates/kweb/pdfjs/prepare.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out="$root/third_party/pdfjs"
read -r version sum <<END
$(grep -v '^#' "$here/pdfjs.txt" | head -n 1)
END
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
zip="$tmp/pdfjs-$version-dist.zip"
if [ -n "${KITE_SOURCES:-}" ] && [ -f "$KITE_SOURCES/pdfjs-$version-dist.zip" ]; then
    cp "$KITE_SOURCES/pdfjs-$version-dist.zip" "$zip"
else
    curl -fsSL "https://github.com/mozilla/pdf.js/releases/download/v$version/pdfjs-$version-dist.zip" -o "$zip"
fi
echo "$sum  $zip" | sha256sum -c --quiet -
rm -rf "${out:?}"
mkdir -p "$out"
(cd "$out" && unzip -q "$zip")
find "$out" -name '*.map' -delete
rm -f "$out"/web/*.pdf "$out"/web/debugger.*
echo "$version" > "$out/VERSION"
echo "pdf.js $version in $out"
