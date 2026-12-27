#!/usr/bin/env python3
# Writes flatpak/cargo-sources.json from Cargo.lock: every crate the build
# needs, as a source flatpak-builder downloads and checks, so that cargo can
# build offline in the sandbox. And flatpak/kweb-sources.json: what kweb's build
# takes from outside Cargo.lock, into kweb-sources/ (KITE_SOURCES for the prepare
# scripts): the published Servo crates kweb patches (crates/kweb/servo-patches/
# crates.txt; Cargo.lock has them as path crates), pdf.js (crates/kweb/pdfjs/
# pdfjs.txt), parakeet.cpp and ggml (crates/kweb-dictation/parakeet/sources.txt) and SpiderMonkey as Servo builds it (MOZJS_ARCHIVE), which mozjs_sys
# would download; and Speedometer, which the build trains with (scripts/pgo.sh,
# scripts/pgo/speedometer.txt). Run it after Cargo.lock or one of those files change:
#
#   flatpak/update-cargo-sources.py
#
# With --check it writes nothing and fails if the files are not what it would write
# (scripts/check.sh: a Cargo.lock change without them broke the Flatpak's build).
#
# The same thing flatpak-builder-tools' flatpak-cargo-generator does for
# crates from crates.io, without its dependencies: the checksums are in
# Cargo.lock already. Crates from git repositories aren't handled; Kite has none.

import json
import sys

CHECK = "--check" in sys.argv[1:]
stale = []


def write(path, text):
    """Writes `text` to `path`, or with --check notes that it differs."""
    if CHECK:
        if not path.exists() or path.read_text() != text:
            stale.append(path.name)
        return
    path.write_text(text)
import tomllib
from pathlib import Path

root = Path(__file__).resolve().parent.parent
lock = tomllib.loads((root / "Cargo.lock").read_text())
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"

sources = []
for package in lock["package"]:
    source = package.get("source")
    if source is None:
        continue  # Kite's own crates, in the tree
    if source != CRATES_IO:
        sys.exit(f"{package['name']} {package['version']} comes from {source}: only crates.io is handled")
    name, version, checksum = package["name"], package["version"], package["checksum"]
    dest = f"cargo/vendor/{name}-{version}"
    sources.append({
        "type": "archive",
        "archive-type": "tar-gzip",
        "url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
        "sha256": checksum,
        "dest": dest,
    })
    # What cargo checks a vendored crate against.
    sources.append({
        "type": "inline",
        "contents": json.dumps({"package": checksum, "files": {}}),
        "dest": dest,
        "dest-filename": ".cargo-checksum.json",
    })

# Points cargo at the vendored crates: CARGO_HOME is set to this folder.
sources.append({
    "type": "inline",
    "contents": '[source.crates-io]\nreplace-with = "vendored-sources"\n\n[source.vendored-sources]\ndirectory = "cargo/vendor"\n',
    "dest": "cargo",
    "dest-filename": "config.toml",
})

out = root / "flatpak" / "cargo-sources.json"
write(out, json.dumps(sources, indent=2) + "\n")
print(f"{out}: {len(sources) // 2} crates")

# kweb's.
kweb = []
for line in (root / "crates/kweb/servo-patches/crates.txt").read_text().splitlines():
    if not line.strip() or line.startswith("#"):
        continue
    name, version, checksum = line.split()
    kweb.append({
        "type": "file",
        "url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
        "sha256": checksum,
        "dest": "kweb-sources",
    })
version, checksum = next(l for l in (root / "crates/kweb/pdfjs/pdfjs.txt").read_text().splitlines()
                         if l.strip() and not l.startswith("#")).split()
kweb.append({
    "type": "file",
    "url": f"https://github.com/mozilla/pdf.js/releases/download/v{version}/pdfjs-{version}-dist.zip",
    "sha256": checksum,
    "dest": "kweb-sources",
})
for line in (root / "crates/kweb-dictation/parakeet/sources.txt").read_text().splitlines():
    if not line.strip() or line.startswith("#"):
        continue
    name, repository, commit, checksum = line.split()
    kweb.append({
        "type": "file",
        "url": f"https://github.com/{repository}/archive/{commit}.tar.gz",
        "sha256": checksum,
        "dest": "kweb-sources",
        "dest-filename": f"{name}-{commit}.tar.gz",
    })
# The prebuilt SpiderMonkey of the mozjs_sys in Cargo.lock. Its checksum is not
# published: when mozjs_sys changes, build kweb once (it downloads the archive into
# target/*/build/mozjs_sys-*/out/), have GitHub say that Servo's own workflow built it
# (gh attestation verify <archive> -R servo/mozjs), take sha256sum of it, and put both here.
MOZJS = {"153.9.0-1": "51dc1fe626d0233304cac65e098b24785fb628ccce69470e9ee85e7180574e88"}
mozjs = [p["version"] for p in lock["package"] if p["name"] == "mozjs_sys"]
if len(mozjs) != 1 or mozjs[0] not in MOZJS:
    sys.exit(f"mozjs_sys {mozjs} in Cargo.lock: put the checksum of its prebuilt archive in MOZJS here")
for arch, target in (("x86_64", "x86_64-unknown-linux-gnu"), ("aarch64", "aarch64-unknown-linux-gnu")):
    if arch != "x86_64":
        continue  # (Kite's Flatpak is built for x86_64 only.)
    kweb.append({
        "type": "file",
        "url": f"https://github.com/servo/mozjs/releases/download/mozjs-sys-v{mozjs[0]}/libmozjs-{target}.tar.gz",
        "sha256": MOZJS[mozjs[0]],
        "dest": "kweb-sources",
        "only-arches": [arch],
    })
# (By its commit, which is a checksum of all it holds.)
url, commit = next(l for l in (root / "scripts/pgo/speedometer.txt").read_text().splitlines()
                   if l.strip() and not l.startswith("#")).split()
kweb.append({"type": "git", "url": url, "commit": commit, "dest": "kweb-sources/speedometer"})
out = root / "flatpak" / "kweb-sources.json"
write(out, json.dumps(kweb, indent=2) + "\n")
print(f"{out}: {len(kweb)} files")
if stale:
    sys.exit(f"not as Cargo.lock has it: {', '.join(stale)}; run flatpak/update-cargo-sources.py")
