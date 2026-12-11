#!/usr/bin/env python3
"""Writes postlogo.js: Kite's logo in letters for the start-up screen of a crashed tab or a
failed page load (PostScreen.qml), each letter in the colour the logo has at its place.

    crates/kite/qml/postlogo.py [letters.txt [logo.svg]]

The letters are the user's (kite_ascii_logo_uncolored.txt in the repository's root, two
letters to a square); the colours are read off the icon (data/io.github.n4n0gh.kite.svg,
drawn with inkscape): the part of the picture a letter stands for, averaged, on a scale of
sixteen steps a channel so that letters of one colour run together. A colour too dark to
read on black is made lighter in its own hue. Run it again when the logo or the letters
change, and commit what it writes."""
import os, subprocess, sys, tempfile, json
from PIL import Image

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.abspath(os.path.join(here, "..", "..", ".."))
letters = sys.argv[1] if len(sys.argv) > 1 else os.path.join(root, "kite_ascii_logo_uncolored.txt")
svg = sys.argv[2] if len(sys.argv) > 2 else os.path.join(root, "data", "io.github.n4n0gh.kite.svg")

rows = open(letters, encoding="utf-8").read().split("\n")
while rows and rows[-1].strip() == "":
    rows.pop()
width = max(len(r) for r in rows)
rows = [r.ljust(width) for r in rows]
filled = [(x, y) for y, r in enumerate(rows) for x, c in enumerate(r) if c != " "]
left, right = min(x for x, _ in filled), max(x for x, _ in filled) + 1
top, bottom = min(y for _, y in filled), max(y for _, y in filled) + 1

with tempfile.TemporaryDirectory() as tmp:
    png = os.path.join(tmp, "logo.png")
    subprocess.run(["inkscape", svg, "-w", "720", "-o", png], check=True, capture_output=True)
    picture = Image.open(png).convert("RGBA")
# The picture's own extent stands for the letters' extent.
box = picture.getchannel("A").point(lambda a: 255 if a > 40 else 0).getbbox()
pixels = picture.load()

def colour_at(x, y):
    """The picture's colour where the letter at (x, y) stands, or None where it is clear."""
    x0 = box[0] + (x - left) / (right - left) * (box[2] - box[0])
    x1 = box[0] + (x + 1 - left) / (right - left) * (box[2] - box[0])
    y0 = box[1] + (y - top) / (bottom - top) * (box[3] - box[1])
    y1 = box[1] + (y + 1 - top) / (bottom - top) * (box[3] - box[1])
    r = g = b = a = n = 0
    for py in range(int(y0), max(int(y0) + 1, int(y1))):
        for px in range(int(x0), max(int(x0) + 1, int(x1))):
            if 0 <= px < picture.width and 0 <= py < picture.height:
                pr, pg, pb, pa = pixels[px, py]
                r += pr * pa; g += pg * pa; b += pb * pa; a += pa; n += 1
    if n == 0 or a / n < 60:
        return None
    return (r / a, g / a, b / a)

colours = {(x, y): colour_at(x, y) for x, y in filled}
# A letter beside the picture (the letters' outline is a little wider): its nearest
# neighbour's colour.
for (x, y), c in list(colours.items()):
    if c is None:
        near = sorted(((nx - x) ** 2 / 4 + (ny - y) ** 2, nx, ny) for (nx, ny), nc in colours.items() if nc is not None)
        colours[(x, y)] = colours[(near[0][1], near[0][2])]

def readable(c):
    """On black: its brightest channel at least 150 of 255, the hue kept."""
    most = max(c)
    if most < 150:
        c = tuple(min(255, v * 150 / max(most, 1) + (150 - most) * 0.12) for v in c)
    return "#" + "".join("0123456789abcdef"[min(15, round(v / 17))] for v in c)

out = []
for y, row in enumerate(rows):
    runs, x = [], 0
    while x < width:
        tone = readable(colours[(x, y)]) if row[x] != " " else ""
        end = x + 1
        while end < width and (readable(colours[(end, y)]) if row[end] != " " else "") == tone:
            end += 1
        # (Blanks join the run before them: fewer pieces.)
        if tone == "" and runs and end < width:
            runs[-1][0] += row[x:end]
        elif tone != "" or end < width or not runs:
            runs.append([row[x:end], tone])
        x = end
    out.append(runs)
with open(os.path.join(here, "postlogo.js"), "w", encoding="utf-8") as f:
    f.write(".pragma library\n// Kite's logo in letters, each run of them with its colour: for PostScreen.qml.\n"
            "// Written by postlogo.py from the letters the user drew and the icon's colours: change\n// those and run it again, not this.\n")
    f.write(f"const WIDTH = {width}\nconst ROWS = [\n")
    for runs in out:
        f.write("    " + json.dumps(runs, ensure_ascii=True, separators=(",", ":")) + ",\n")
    f.write("]\n")
print(f"{len(rows)} rows of {width}, {sum(len(r) for r in out)} runs, {len(set(t for r in out for _, t in r))} colours")
