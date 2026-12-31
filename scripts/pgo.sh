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
#   PGO_PACKAGE=1      for a package (the Flatpak, the AppImage): only Kite is built with the profile, not `shot`,
#                      and the counting build, some gigabytes, is deleted once the profile is made
#   LLVM_PROFDATA=<program>  LLVM's llvm-profdata, where it is not found by itself
#   CARGO=<program>    another cargo
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/target/pgo; port=${PGO_PORT:-8843}; step=${PGO_STEP:-all}; package=${PGO_PACKAGE:-}; cargo=${CARGO:-cargo}; mkdir -p "$out"
flags=${RUSTFLAGS:-}
speedometer=${SPEEDOMETER:-$out/speedometer}
read -r speedometer_url commit < <(grep -v '^#' scripts/pgo/speedometer.txt)

# Both packages are named in every one of these commands, whatever is built of them: cargo then builds the engine's
# crates with the features of both. With `shot` built of kweb alone and Kite of kite they were not the same crates,
# every function had another name than in the profile, and Kite was built as if there were none (15.6 in Speedometer
# for 15.2).
packages=(-p kite -p kweb)
counted=("${packages[@]}" --example shot) result=("${packages[@]}" --bin kite)
[ -n "$package" ] || result+=(--example shot)

# (The one that comes with rustc first, as it is of the same LLVM.)
profdata=${LLVM_PROFDATA:-$(find "$(rustc --print sysroot)/lib/rustlib" -name llvm-profdata -type f 2>/dev/null | head -1 || true)}
[ -n "$profdata" ] || profdata=$(command -v llvm-profdata || true)
[ -n "$profdata" ] || { echo "pgo.sh: no llvm-profdata (LLVM's tools, or: rustup component add llvm-tools)" >&2; exit 1; }

if [ "$step" = all ] || [ "$step" = gen ]; then
  echo "== The build that counts"
  RUSTFLAGS="$flags -Cprofile-generate=$out/raw" "$cargo" build --release --locked "${counted[@]}" --target-dir "$out/gen"
fi

if [ "$step" = all ] || [ "$step" = train ]; then
  echo "== Training"
  # (Kite's own copy also when speedometer.txt names another commit by now.)
  if [ "$speedometer" != none ] && { [ ! -e "$speedometer/index.html" ] || { [ -z "${SPEEDOMETER:-}" ] && [ "$(git --git-dir="$speedometer/.git" rev-parse HEAD 2>/dev/null)" != "$commit" ]; }; }; then
    git init -q "$speedometer"
    git -C "$speedometer" fetch -q --depth 1 "$speedometer_url" "$commit"
    git -C "$speedometer" checkout -qf FETCH_HEAD
  fi
  rm -rf "$out/raw" "$out/site"; mkdir -p "$out/raw" "$out/site"
  ln -s "$PWD/scripts/pgo/pages" "$out/site/pages"
  [ "$speedometer" = none ] || ln -s "$(realpath "$speedometer")" "$out/site/speedometer"
  (cd "$out/site" && exec python3 -m http.server -b 127.0.0.1 "$port") > "$out/server.log" 2>&1 & server=$!
  trap 'kill $server 2>/dev/null || true' EXIT
  for _ in {1..50}; do (exec 3<> "/dev/tcp/127.0.0.1/$port") 2>/dev/null && break; sleep .2; done
  # (Without a display or sound: `shot` draws into memory. The window is larger than a page's first
  # screen, as Speedometer's frames are. It ends when the page says that it has done, however slow the
  # machine; the counts are written as it ends, each page's to a file of its own. A page that did not end
  # well is drawn again: a build of an hour is not to fail for one crash as the program ends. In one process:
  # from inside the sandbox a page process could not write its counts.)
  draw() { # name, address, when it has done, what it did, at most ms
    local try log=$out/$1.log
    for try in 1 2 3; do
      rm -f "$out/raw/$1.profraw"
      if env -u DISPLAY -u WAYLAND_DISPLAY KWEB_PROCESSES=0 KWEB_AUDIO_SINK="fakesink sync=true" PIPEWIRE_REMOTE=none RUST_LOG=error \
        LLVM_PROFILE_FILE="$out/raw/$1.profraw" KWEB_UNTIL="$3" "$out/gen/release/examples/shot" \
        "http://127.0.0.1:$port/$2" "$out/$1.png" 1280 900 "(($3) ? 'done' : 'not done') + ', ' + ($4)" "$5" > "$log" 2>&1 \
        && grep -aq ' script *"done' "$log" && [ -s "$out/raw/$1.profraw" ]; then
        echo "   $1: $(grep -a ' script ' "$log" | tail -1 | cut -c1-100)"; return 0
      fi
      echo "pgo.sh: $1 did not end well (try $try): $(tail -c 300 "$log" | tr '\n' ' ')" >&2
    done
    echo "pgo.sh: no training with $1, see $log" >&2; return 1
  }
  jobs=(); for page in document dom drawing data; do draw $page "pages/$page.html" 'document.title == "done"' 'window.trained + " rounds"' 240000 & jobs+=($!); done
  bad=; for job in "${jobs[@]}"; do wait "$job" || bad=1; done
  [ -z "$bad" ] || exit 1
  [ "$speedometer" = none ] || draw speedometer "speedometer/?startAutomatically=true&iterationCount=2" \
    'document.getElementById("result-number")?.textContent > 0' '"a score of " + document.getElementById("result-number").textContent + " with counters"' 900000
  "$profdata" merge -sparse -o "$out/kite.profdata" "$out/raw"
  ls -la "$out/kite.profdata"
  [ -z "$package" ] || rm -rf "${out:?}/gen" "${out:?}/raw"
fi

if [ "$step" = all ] || [ "$step" = use ]; then
  echo "== The build"
  # (What the training never ran has no counts, and that is no fault worth a line each. And it is not to be
  # made small for that: with a profile as large as this LLVM optimizes for size whatever is not known to be
  # hot, and AES and WebP, which no training page used then, took twice as long.)
  RUSTFLAGS="$flags -Cprofile-use=$out/kite.profdata -Cllvm-args=-pgo-warn-missing-function=false -Cllvm-args=-pgso-cold-code-only=true" \
    "$cargo" build --release --locked "${result[@]}" --target-dir "$out/use"
  # The engine's crate as the profile and as Kite's symbols name it.
  crate=$("$profdata" show --all-functions "$out/kite.profdata" | grep -aoE 'Cs[A-Za-z0-9]+_6script3dom4node4node' | sort | uniq -c | sort -rn | awk 'NR == 1 { print $2 }' || true)
  if [ -z "$crate" ] || ! grep -aqF "$crate" "$out/use/release/kite"; then
    echo "pgo.sh: Kite's crates are not those of the profile: it was not used" >&2; exit 1
  fi
  ls -la "$out/use/release/kite"
fi
