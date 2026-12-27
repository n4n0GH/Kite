#!/bin/sh
# Makes third_party/parakeet: parakeet.cpp and ggml (both MIT), with which kweb turns speech
# into text on this computer, as their authors have them, with Firefox's patches (patches/)
# applied. crates/kweb-dictation/build.rs compiles it from there; without it kweb is built
# without speech recognition. The commits named in sources.txt are downloaded from GitHub (or
# taken from the folder KITE_SOURCES names, if they are there: an offline build's) and checked
# against the checksums there. Only what is compiled is unpacked.
#
#   crates/kweb-dictation/parakeet/prepare.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out="$root/third_party/parakeet"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
grep -v '^#' "$here/sources.txt" > "$tmp/sources"
while read -r name repository commit sum; do
    [ -n "$name" ] || continue
    file="$tmp/$name-$commit.tar.gz"
    if [ -n "${KITE_SOURCES:-}" ] && [ -f "$KITE_SOURCES/$name-$commit.tar.gz" ]; then
        cp "$KITE_SOURCES/$name-$commit.tar.gz" "$file"
    else
        curl -fsSL "https://github.com/$repository/archive/$commit.tar.gz" -o "$file"
    fi
    echo "$sum  $file" | sha256sum -c --quiet -
    mkdir -p "$tmp/$name"
    tar -xzf "$file" -C "$tmp/$name" --strip-components=1
    echo "$name $commit" >> "$tmp/VERSION"
done < "$tmp/sources"
for name in fd-loading no-drwav stream-words chunk-samples end-utterance eou-reset-encoder; do
    patch -s -f -p1 -d "$tmp/parakeet.cpp" < "$here/patches/parakeet-$name.patch"
done
rm -rf "${out:?}"
mkdir -p "$out/parakeet.cpp" "$out/ggml/src/ggml-cpu/arch"
cp -R "$tmp/parakeet.cpp/src" "$tmp/parakeet.cpp/include" "$tmp/parakeet.cpp/LICENSE" "$out/parakeet.cpp/"
cp -R "$tmp/ggml/include" "$tmp/ggml/LICENSE" "$out/ggml/"
cp "$tmp"/ggml/src/*.c "$tmp"/ggml/src/*.cpp "$tmp"/ggml/src/*.h "$out/ggml/src/"
cp "$tmp"/ggml/src/ggml-cpu/*.c "$tmp"/ggml/src/ggml-cpu/*.cpp "$tmp"/ggml/src/ggml-cpu/*.h "$out/ggml/src/ggml-cpu/"
cp -R "$tmp/ggml/src/ggml-cpu/amx" "$out/ggml/src/ggml-cpu/"
cp -R "$tmp/ggml/src/ggml-cpu/arch/x86" "$tmp/ggml/src/ggml-cpu/arch/arm" "$out/ggml/src/ggml-cpu/arch/"
find "$out" -name '*.orig' -delete
cp "$tmp/VERSION" "$out/VERSION"
echo "parakeet.cpp and ggml in $out"
