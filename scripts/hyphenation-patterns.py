#!/usr/bin/env python3
"""Hyphenation patterns as kweb has them built in (third_party/servo/servo-layout/flow/inline/hyphenation/):

  hyphenation-patterns.py <patterns> <head> <out>

<patterns> is a file of TeX's hyph-utf8 (hyph-de-1996.tex, from github.com/hyphenation/tex-hyphen) or one
as LibreOffice has them (hyph_en_US.dic). <head> is the text that says whose they are and under which licence:
the .tex file itself, whose first lines are that, or the README that comes with a .dic file.

What is written is the same patterns in the order of their letters, one to a line, after that text:
kweb searches them as they are, and doesn't sort them each time a page is opened."""
import re
import sys

source, head, out = sys.argv[1:4]
text = open(source, encoding="utf-8").read()
least = {}
if source.endswith(".tex"):
    comments = text[: text.index("\\message")] if "\\message" in text else text[: text.index("\\patterns")]
    comments = comments.split("% =====")[0].rstrip().split("\n")
    found = re.search(r"typesetting:\n%\s+left:\s+(\d+)\n%\s+right:\s+(\d+)", text)
    least = {"LEFTHYPHENMIN": found[1], "RIGHTHYPHENMIN": found[2]}
    body = re.search(r"\\patterns\{(.*?)\n\}", text, re.S)[1]
    patterns = re.sub(r"%.*", "", body).split()
    if "\\hyphenation{" in text:
        sys.exit("this file has exceptions, which are not looked after here")
else:
    comments = [f"% {line}".rstrip() for line in open(head, encoding="utf-8").read().rstrip().split("\n")]
    patterns = []
    for line in text.split("\n")[1:]:
        line = line.strip()
        if setting := re.fullmatch(r"((?:LEFT|RIGHT)HYPHENMIN) (\d+)", line):
            least[setting[1]] = setting[2]
        elif line and line[0] not in "%#" and not line[0].isupper():
            patterns.append(line)

by_letters = {}
for pattern in patterns:
    letters = re.sub(r"\d", "", pattern)
    if letters in by_letters or "/" in pattern:
        sys.exit(f"not expected: {pattern}")
    by_letters[letters] = pattern
with open(out, "w", encoding="utf-8") as file:
    print(*comments, "%", "% (Kite: sorted by their letters with scripts/hyphenation-patterns.py.)", sep="\n", file=file)
    for setting, number in least.items():
        print(setting, number, file=file)
    for letters in sorted(by_letters, key=lambda letters: letters.encode()):
        print(by_letters[letters], file=file)
print(out, len(by_letters), "patterns", least)
