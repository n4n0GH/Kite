#!/bin/sh
# Kite's checks, as CI runs them (.github/workflows/ci.yml): the layout of Kite's Rust
# code (rustfmt.toml; `cargo fmt -p kite -p kite-core -p kite-bus -p kweb -p kweb-mse -p kweb-capture -p kweb-rtc -p kweb-print -p kweb-spelling -p kweb-editing -p kweb-eme -p kweb-gamepad -p kweb-speech -p kweb-bridge -p kweb-sandbox -p kweb-sound -p kweb-files -p kweb-access -p kweb-codecs -p kweb-push -p kweb-dictation` mends it), the
# Rust tests of the whole workspace, that the kite binary starts, the JavaScript tests,
# that the Flatpak's lists of sources are Cargo.lock's (flatpak/update-cargo-sources.py),
# and, where cargo-audit is installed, Cargo.lock against RustSec's advisories. From the repository's root, after
# crates/kweb/servo-patches/prepare.sh:
#
#   scripts/check.sh
set -eu
cd "$(dirname "$0")/.."
rustfmt --check --edition 2021 $(git ls-files 'crates/*.rs')
python3 flatpak/update-cargo-sources.py --check
cargo test --workspace --locked
cargo build -p kite --locked
target/debug/kite --version
node --test crates/kite-core/src/webext/js/*.test.js crates/kite/qml/*.test.js crates/kite/plugins/*/*.test.js
if command -v cargo-audit >/dev/null 2>&1; then
    cargo audit
else
    echo "(cargo-audit isn't installed: advisories not checked)"
fi
