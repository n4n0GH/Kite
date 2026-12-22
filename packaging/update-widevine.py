#!/usr/bin/env python3
"""Moves the Widevine release that Kite offers to download (crates/kite-core/src/widevine.rs)
to the one Firefox's release branch lists:

    packaging/update-widevine.py [Firefox's widevinecdm.json, if it is on the disk]

Firefox ships a list of its own for each version of the module (toolkit/content/gmp-sources/
widevinecdm.json): Google's addresses, the size, the SHA-512. They go into widevine.json. The
file itself is then downloaded once, into memory, and checked, and Google's licence in it goes
into widevine-license.txt, which Kite shows before it downloads anything. Nothing of the module
is kept: it may not come with Kite. Run it before a release: Google's servers stop
knowing old versions, and sites stop taking them.
"""
import hashlib
import io
import json
import sys
import urllib.request
import zipfile
from pathlib import Path

LIST = "https://raw.githubusercontent.com/mozilla-firefox/firefox/release/toolkit/content/gmp-sources/widevinecdm.json"
# Firefox's names for the processors, and Rust's (std::env::consts::ARCH), with the folder in the file.
PLATFORMS = {"Linux_x86_64-gcc3": ("x86_64", "linux_x64"), "Linux_aarch64-gcc3": ("aarch64", "linux_arm64")}
source = Path(__file__).resolve().parent.parent / "crates/kite-core/src"

if len(sys.argv) > 1:
    listed = json.loads(Path(sys.argv[1]).read_text())
else:
    with urllib.request.urlopen(LIST, timeout=30) as r:
        listed = json.load(r)
if listed["hashFunction"] != "sha512":
    sys.exit(f"the list's hashes are {listed['hashFunction']}: widevine.rs knows sha512")
module = listed["vendors"]["gmp-widevinecdm"]
release = {"version": module["version"]}
licence = None
for name, (arch, folder) in PLATFORMS.items():
    platform = module["platforms"].get(name)
    if platform is None:
        print(f"{arch}: Firefox lists none")
        continue
    entry = {"urls": [platform["fileUrl"], *platform.get("mirrorUrls", [])], "size": platform["filesize"], "sha512": platform["hashValue"]}
    for url in entry["urls"]:
        if not url.startswith("https://"):
            sys.exit(f"{arch}: {url} is not https")
        with urllib.request.urlopen(url, timeout=60) as r:
            data = r.read(entry["size"] + 1)
        if len(data) != entry["size"] or hashlib.sha512(data).hexdigest() != entry["sha512"]:
            sys.exit(f"{arch}: {url} is not the file the list says")
        print(f"{arch}: {url.split('/')[2]} has it, {len(data)} bytes, as listed")
    archive = zipfile.ZipFile(io.BytesIO(data))
    archive.getinfo(f"_platform_specific/{folder}/libwidevinecdm.so")
    licence = archive.read("LICENSE").decode()
    release[arch] = entry
if licence is None:
    sys.exit("no platform of Kite's in the list")

for path, text in ((source / "widevine.json", json.dumps(release, indent=2) + "\n"), (source / "widevine-license.txt", licence)):
    if path.exists() and path.read_text() == text:
        print(f"{path.name}: as it was")
    else:
        path.write_text(text)
        print(f"{path.name}: written")
print(f"Widevine {release['version']}")
