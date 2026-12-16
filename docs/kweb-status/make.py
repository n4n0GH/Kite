#!/usr/bin/env python3
"""Writes docs/kweb-status.md: which CSS properties and which kinds of <input> kweb has.

    python3 docs/kweb-status/make.py

The CSS part is made from what the engines say of themselves: kweb.json and chromium.json
are the property names each knows (target/kite-test/site/csslist.html, run in a tab of
each engine: every property of a computed style and every name of a style declaration).
A property kweb knows is listed as supported unless NOTES says what is missing; one that
only Chromium knows is listed as not supported. NOTES and INPUTS are kept by hand, from
what was tested (docs/kweb.md says how)."""
import json, os, re
here = os.path.dirname(os.path.abspath(__file__))
kweb = set(json.load(open(here + "/kweb.json"))["all"])
chromium = set(json.load(open(here + "/chromium.json"))["all"])

# Names that are not properties of an element: descriptors of @font-face, @counter-style,
# @property and @page, which Chromium's style declarations list too.
DESCRIPTORS = set("""additive-symbols ascent-override base-palette descent-override fallback font-display inherits
initial-value line-gap-override navigation negative override-colors pad page-orientation prefix range result size
size-adjust speak-as src suffix symbols syntax system types unicode-range""".split())

OK, PART, NO = "✅ Supported", "⚠ Partial", "❌ Not supported"
# property (or a prefix ending in *) -> (status, note)
NOTES = {
    "break-after": (PART, "Between columns. kweb does not print, so not between pages."),
    "break-before": (PART, "Between columns. kweb does not print, so not between pages."),
    "break-inside": (PART, "Within columns. kweb does not print, so not within pages."),
    "orphans": (PART, "In columns only: kweb does not print."),
    "widows": (PART, "In columns only: kweb does not print."),
    "page": (PART, "Taken, with nothing to do: kweb does not print."),
    "page-break-after": (PART, "As `break-after`."),
    "page-break-before": (PART, "As `break-before`."),
    "page-break-inside": (PART, "As `break-inside`."),
    "print-color-adjust": (PART, "Taken, with nothing to do: kweb does not print."),
    "appearance": (OK, "`none` leaves a control to the page; `auto` draws it as the desktop does (Kite's style sheet for controls)."),
    "accent-color": (OK, "Check boxes, radio buttons, sliders and progress bars."),
    "touch-action": (PART, "See docs/kweb.md (touch input)."),
}

GROUPS = [
    ("Display and position", r"^(display|position|top|right|bottom|left|inset.*|float|clear|z-index|visibility|box-sizing|overflow.*|contain|contain-.*|content-visibility|container.*|isolation|zoom)$"),
    ("Sizing", r"^((min-|max-)?(width|height|block-size|inline-size)|aspect-ratio|field-sizing|interpolate-size|resize)$"),
    ("Margins, padding, borders and outlines", r"^(margin.*|padding.*|border(?!-collapse|-spacing).*|outline.*|box-shadow|box-decoration-break|corner-.*)$"),
    ("Backgrounds", r"^background.*$"),
    ("Colour, clipping, masks and effects", r"^(color|opacity|filter|backdrop-filter|mix-blend-mode|mask.*|clip.*|color-scheme|accent-color|forced-color-adjust|print-color-adjust|color-adjust)$"),
    ("Fonts", r"^font.*$"),
    ("Text", r"^(text-.*|letter-spacing|word-.*|white-space.*|line-height|line-height-step|hyphen.*|tab-size|direction|unicode-bidi|writing-mode|quotes|hanging-punctuation|overflow-wrap|line-break|line-clamp|ruby-.*|initial-letter|vertical-align|dominant-baseline|alignment-baseline|baseline-.*|lighting-color)$"),
    ("Flexbox", r"^(flex.*|order)$"),
    ("Grid", r"^grid.*$"),
    ("Box alignment", r"^(align-.*|justify-.*|place-.*|gap|row-gap|column-gap)$"),
    ("Multi-column layout", r"^(column-.*|columns|break-.*|orphans|widows)$"),
    ("Tables", r"^(table-layout|border-collapse|border-spacing|caption-side|empty-cells)$"),
    ("Lists and counters", r"^(list-style.*|counter-.*)$"),
    ("Transforms and motion paths", r"^(transform.*|rotate|scale|translate|perspective.*|backface-visibility|offset.*)$"),
    ("Transitions, animations and view transitions", r"^(transition.*|animation.*|view-transition.*|scroll-timeline.*|view-timeline.*|timeline-scope)$"),
    ("Scrolling", r"^(scroll-.*|overscroll-.*|scrollbar-.*|overflow-anchor)$"),
    ("Anchor positioning", r"^(anchor-.*|position-anchor|position-area|position-try.*|position-visibility)$"),
    ("Interaction", r"^(cursor|pointer-events|user-select|touch-action|caret-.*|appearance|will-change|interactivity)$"),
    ("Shapes and images", r"^(shape-.*|object-.*|image-.*)$"),
    ("SVG", r"^(fill.*|stroke.*|marker.*|stop-.*|flood-.*|cx|cy|r|rx|ry|x|y|d|paint-order|vector-effect|color-interpolation.*|color-rendering|mask-type|buffered-rendering)$"),
    ("Printing", r"^(page.*)$"),
]

def note_for(name):
    if name in NOTES: return NOTES[name]
    for key, value in NOTES.items():
        if key.endswith("*") and name.startswith(key[:-1]): return value
    return None

# What a user can do with each kind of <input> in kweb.
INPUTS = [
    ("text, search, tel, url, email, password", OK, "Typing, selection, clipboard, `maxlength`, `pattern`, `placeholder`. A search field has no button to clear it."),
    ("number", OK, "Spin buttons and the arrow keys step by `step`."),
    ("range", OK, "Dragged with the mouse, stepped with the arrow keys."),
    ("checkbox, radio", OK, "With `indeterminate`, groups, `required`."),
    ("color", OK, "The desktop's colour dialog. Colours with alpha or in display-p3 (`alpha`, `colorspace`) are taken as values; the dialog picks sRGB without alpha."),
    ("date, time, datetime-local, month, week", OK, "Shown in the desktop's own date and time formats, in parts that are typed, stepped with the arrow keys and cleared one by one; a calendar or clock opens with the button, with Space, and with `showPicker()`. `min` and `max` limit the calendar."),
    ("file", PART, "Kite's file dialog, one file or several, `accept`. Not a folder (`webkitdirectory`)."),
    ("submit, reset, button", OK, "Enter in a field sends its form."),
    ("image", PART, "Sends the form with the place of the click. Without a picture it shows nothing, where its `alt` text belongs."),
    ("hidden", OK, ""),
]
OTHER = [
    ("`list` with `<datalist>`", PART, "`input.list` is there; suggestions are not shown under the field."),
    ("`popovertarget`, `popovertargetaction`", OK, "Since 2026-12-16, with the popover API. `popover=\"hint\"` is read as \"manual\", as in Firefox."),
    ("`:default` on a form's default button", NO, "Matches boxes that start out ticked only."),
    ("`autocomplete`", PART, "Read as the standard has it; kweb fills nothing in (Kite's own form fill does not reach kweb's pages yet)."),
    ("`showPicker()`", OK, "For colour, file, date and time inputs, after something the user did."),
    ("`<select multiple>`, `<select size>`", PART, "Shown as a drop-down list that takes several, not as a list box in the page."),
]

names = sorted(n for n in (kweb | chromium) if not n.startswith("-") and n not in DESCRIPTORS)
rows = {title: [] for title, _ in GROUPS}
rows["Other"] = []
for name in names:
    title = next((title for title, pattern in GROUPS if re.match(pattern, name)), "Other")
    note = note_for(name)
    if name not in kweb:
        status, text = NO, (note[1] if note else "")
    elif note:
        status, text = note
    else:
        status, text = OK, ""
    rows[title].append((name, status, text))

counted = [status for group in rows.values() for _, status, _ in group]
prefixed_kweb = sorted(n for n in kweb if n.startswith("-"))
prefixed_missing = sorted(n for n in chromium - kweb if n.startswith("-"))

out = []
w = out.append
w("# What kweb supports")
w("")
w("kweb is Kite's own engine (docs/kweb.md). This page lists which CSS properties and which kinds")
w("of `<input>` it has. It is written by `docs/kweb-status/make.py`; change that, not this file.")
w("")
w("- ✅ **Supported**: kweb takes it, and nothing is known to be missing.")
w("- ⚠ **Partial**: part of it works; the note says which.")
w("- ❌ **Not supported**.")
w("")
w("## Form controls")
w("")
w("Where a page does not style them, kweb draws form controls as the desktop does (Breeze), in the")
w("desktop's accent colour: `crates/kite/src/css/kweb-controls.css`, a style sheet of the user agent's,")
w("so whatever a page's own style sheet says of a control wins, a reset's included, and `appearance: none`")
w("takes all of it away. (Settings → Browsing: \"In kweb, draw buttons, fields and check boxes as the desktop does\".)")
w("")
w("### Kinds of `<input>`")
w("")
w("| `type` | Status | |")
w("|---|---|---|")
for kind, status, text in INPUTS: w(f"| {kind} | {status} | {text} |")
w("")
w("### What goes with them")
w("")
w("| | Status | |")
w("|---|---|---|")
for kind, status, text in OTHER: w(f"| {kind} | {status} | {text} |")
w("")
w("By script, the kinds of input do what the HTML Standard says in 359 of 363 checks")
w("(`target/kite-test/site/inputs1.html`: the type, what a value is cleaned to, values as numbers and")
w("dates, steps, validity, selection, what a form sends, the pseudo-classes); the four are the last three")
w("rows above and `webkitdirectory`.")
w("")
w("## CSS properties")
w("")
w(f"{len(counted)} properties: {counted.count(OK)} supported, {counted.count(PART)} partial, {counted.count(NO)} not supported.")
w("")
w("The list is every property that kweb or Chromium (QtWebEngine, Kite's other engine) knows, as the")
w("engines themselves report them. A property kweb knows is listed as supported unless something is")
w("known to be missing: it has not each been tested on its own. Tested, feature by feature, kweb has 69 %")
w("of browserscore.dev (docs/kweb.md). kweb does not print, which the notes on page breaks are about.")
w("You can take it that a shorthand is supported where its longhands are, and the other way round.")
w("")
for title in [t for t, _ in GROUPS] + ["Other"]:
    group = rows[title]
    if not group: continue
    w(f"### {title}")
    w("")
    w("| Property | Status | |")
    w("|---|---|---|")
    for name, status, text in group: w(f"| `{name}` | {status} | {text} |")
    w("")
w("### Prefixed names")
w("")
w(f"kweb takes {len(prefixed_kweb)} names with a prefix (`-webkit-`, `-moz-`) for properties above, among them")
w("`-webkit-appearance`, `-webkit-line-clamp`, `-webkit-mask` and its longhands, `-webkit-text-size-adjust`,")
w("`-webkit-text-security` and the old names of flexbox, transforms, transitions and animations.")
w("")
w(f"Not taken, of the {len(prefixed_missing)} more that Chromium has:")
w("")
w(", ".join(f"`{n}`" for n in prefixed_missing) + ".")
w("")
open(os.path.join(here, "..", "kweb-status.md"), "w").write("\n".join(out))
print(f"{len(counted)} properties: {counted.count(OK)} supported, {counted.count(PART)} partial, {counted.count(NO)} not; other group: {len(rows['Other'])}")
print("other:", " ".join(n for n, _, _ in rows["Other"]))
