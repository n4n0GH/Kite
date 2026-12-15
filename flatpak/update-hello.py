#!/usr/bin/env python3
# Pins the Flatpak's Hello style (the "hello" module in io.github.n4n0gh.kite.yml)
# to Hello's latest release on GitHub: the release marked Latest, not a draft or
# a pre-release. Writes its tag and commit into the manifest; run it when Hello
# has a new release, before building the Flatpak:
#
#   flatpak/update-hello.py
#
# (The module's x-checker-data does the same for flatpak-external-data-checker,
# which goes by the newest v* tag instead.)

import json
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

REPO = "n4n0GH/hello"
manifest = Path(__file__).resolve().parent / "io.github.n4n0gh.kite.yml"

with urllib.request.urlopen(f"https://api.github.com/repos/{REPO}/releases/latest", timeout=30) as r:
    tag = json.load(r)["tag_name"]

# The commit the tag names; an annotated tag's own object is peeled ("^{}").
refs = subprocess.run(["git", "ls-remote", f"https://github.com/{REPO}.git", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
                      check=True, capture_output=True, text=True).stdout.split("\n")
commits = dict(line.split("\t")[::-1] for line in refs if line)
commit = commits.get(f"refs/tags/{tag}^{{}}") or commits.get(f"refs/tags/{tag}")
if not commit:
    sys.exit(f"{tag}: no such tag in {REPO}")

text = manifest.read_text()
pinned = re.compile(r"(url: https://github\.com/n4n0GH/hello\.git\n(\s+)tag: )\S+(\n\2commit: )[0-9a-f]+")
if not pinned.search(text):
    sys.exit(f"{manifest.name}: the hello module's git source (url, tag, commit) wasn't found")
updated = pinned.sub(lambda m: f"{m[1]}{tag}{m[3]}{commit}", text, count=1)
if updated == text:
    print(f"Hello {tag} is already pinned ({commit[:12]})")
else:
    manifest.write_text(updated)
    print(f"Hello pinned to {tag} ({commit[:12]})")

# A release from before the Qt 6 style builds nothing; say so rather than ship no style.
url = f"https://raw.githubusercontent.com/{REPO}/{commit}/CMakeLists.txt"
with urllib.request.urlopen(url, timeout=30) as r:
    if "WITH_APPLICATION_STYLE" not in r.read().decode():
        print(f"Note: Hello {tag} has no application style to build; the Flatpak gets none from it.")
