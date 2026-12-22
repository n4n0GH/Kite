#!/bin/bash
# A release build of Kite that knows what its engine does most ("profile-guided optimization"):
# scripts/pgo.sh
#
# kweb is built once with counters in it, draws the training pages (scripts/pgo/pages, and Speedometer
# 3.1, which is fetched from its repository once), and then everything is built with what was counted:
# the compiler puts together what runs together and makes what runs often fast. About a seventh faster in
# Speedometer than the plain release build, for two builds instead of one and some two minutes of training.
# See scripts/pgo/README.md.
#
# The profile is for the compiler, the crates and the features it was made with, so it is made anew for each
# build and not kept in the repository. In target/pgo: gen/ (the counting build), kite.profdata, and the
# result, use/release/kite.
#   SPEEDOMETER=<dir>  a copy of https://github.com/WebKit/Speedometer to train with ("none": without it)
#   PGO_STEP=gen|train|use  only this step
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/target/pgo; port=${PGO_PORT:-8843}; step=${PGO_STEP:-all}; mkdir -p "$out"
flags=${RUSTFLAGS:-}
speedometer=${SPEEDOMETER:-$out/speedometer}
commit=1386415be8fef2f6b6bbdbe1828872471c5d802a # Release/3.1

# Kite and `shot`, which draws the training pages, always in one command: cargo then builds the engine's crates
# with the features of both. Built each by itself they were not the same crates, every function had another
# name than in the profile, and Kite was built as if there were none (15.6 in Speedometer for 15.2).
what=(-p kite -p kweb --bin kite --example shot)

profdata=$(command -v llvm-profdata || true)
[ -n "$profdata" ] || profdata=$(find "$(rustc --print sysroot)" -name llvm-profdata -type f | head -1)
[ -n "$profdata" ] || { echo "pgo.sh: no llvm-profdata (LLVM's tools, or: rustup component add llvm-tools)" >&2; exit 1; }

if [ "$step" = all ] || [ "$step" = gen ]; then
  echo "== The build that counts"
  RUSTFLAGS="$flags -Cprofile-generate=$out/raw" cargo build --release --locked "${what[@]}" --target-dir "$out/gen"
fi

if [ "$step" = all ] || [ "$step" = train ]; then
  echo "== Training"
  if [ "$speedometer" != none ] && [ ! -e "$speedometer/index.html" ]; then
    git init -q "$speedometer"
    git -C "$speedometer" fetch -q --depth 1 https://github.com/WebKit/Speedometer "$commit"
    git -C "$speedometer" checkout -q FETCH_HEAD
  fi
  rm -rf "$out/raw" "$out/site"; mkdir -p "$out/raw" "$out/site"
  ln -s "$PWD/scripts/pgo/pages" "$out/site/pages"
  [ "$speedometer" = none ] || ln -s "$(realpath "$speedometer")" "$out/site/speedometer"
  (cd "$out/site" && exec python3 -m http.server -b 127.0.0.1 "$port") > "$out/server.log" 2>&1 & server=$!
  trap 'kill $server 2>/dev/null || true' EXIT
  sleep 1
  # (Without a display or sound: `shot` draws into memory. The window is larger than a page's first
  # screen, as Speedometer's frames are.)
  draw() { # name, address, ms
    if ! env -u DISPLAY -u WAYLAND_DISPLAY KWEB_AUDIO_SINK="fakesink sync=true" PIPEWIRE_REMOTE=none RUST_LOG=error \
      "$out/gen/release/examples/shot" "http://127.0.0.1:$port/$2" "$out/$1.png" 1280 900 \
      'document.title + " " + (window.trained ?? "")' "$3" > "$out/$1.log" 2>&1; then echo "pgo.sh: $1 failed, see $out/$1.log" >&2; return 1; fi
    echo "   $1: $(grep -a ' script ' "$out/$1.log" | tail -1 | cut -c1-100)"
  }
  jobs=(); for page in document dom drawing data; do draw $page "pages/$page.html" 14000 & jobs+=($!); done
  for job in "${jobs[@]}"; do wait "$job"; done
  [ "$speedometer" = none ] || draw speedometer "speedometer/?startAutomatically=true&iterationCount=2" 75000
  "$profdata" merge -sparse -o "$out/kite.profdata" "$out/raw"
  ls -la "$out/kite.profdata"
fi

if [ "$step" = all ] || [ "$step" = use ]; then
  echo "== The build"
  # (What the training never ran has no counts, and that is no fault worth a line each. And it is not to be
  # made small for that: with a profile as large as this LLVM optimizes for size whatever is not known to be
  # hot, and AES and WebP, which no training page used then, took twice as long.)
  RUSTFLAGS="$flags -Cprofile-use=$out/kite.profdata -Cllvm-args=-pgo-warn-missing-function=false -Cllvm-args=-pgso-cold-code-only=true" \
    cargo build --release --locked "${what[@]}" --target-dir "$out/use"
  # The engine's crate as the profile and as Kite's symbols name it.
  crate=$("$profdata" show --all-functions "$out/kite.profdata" | grep -aoE 'Cs[A-Za-z0-9]+_6script3dom4node4node' | sort | uniq -c | sort -rn | awk 'NR == 1 { print $2 }')
  if [ -z "$crate" ] || ! grep -aqF "$crate" "$out/use/release/kite"; then
    echo "pgo.sh: Kite's crates are not those of the profile: it was not used" >&2; exit 1
  fi
  ls -la "$out/use/release/kite"
fi
