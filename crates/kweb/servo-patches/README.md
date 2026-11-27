# kweb's changes to Servo

kweb is built on Servo's published crates. Where Servo itself has to change, the change
lives here as a patch against the published crate, one `.patch` file for each crate.
Every one of these is a fix Servo should have too: they are written to be sent upstream.

Cargo takes the patched crates from `third_party/servo` (see `[patch.crates-io]` in the
workspace's `Cargo.toml`). That folder is not in git:

```sh
crates/kweb/servo-patches/prepare.sh          # make third_party/servo; needed before the first build
crates/kweb/servo-patches/update-patches.sh   # after changing code in third_party/servo: rewrite the patches
```

`prepare.sh` takes each crate from Cargo's download cache or from crates.io, checks it
against the checksum in `crates.txt`, unpacks it and applies its patch. Without
`third_party/servo` Cargo cannot resolve the workspace at all, with or without kweb.

When Servo is updated: change the versions and checksums in `crates.txt` (the
checksums are in `Cargo.lock` before the crates are patched), run `prepare.sh`, and
mend the patches that no longer apply. A fix that has landed upstream goes from here.

## What is changed

Most of it came from working through the [Acid3](http://acid3.acidtests.org/) test,
which Servo 0.8.0 scores 83 on and kweb 100 (96 by today's standards, see "The four
older rules" below). The number is Acid3's subtest. Three more came from what pages
looked like: icons drawn with CSS masks, visited links, and shapes cut out with
`clip-path: polygon()`.

| What was wrong | The fix | Where |
|---|---|---|
| `mask-image` was not there: an element with a colour and a picture as its mask, which is how sites draw icons, was a block of that colour | The mask properties are switched on, and the case of a plain colour with pictures as mask is painted, see below | `servo-layout`: `display_list/mod.rs`, `background.rs`; the switch is set by kweb (`crates/kweb/src/engine.rs`) |
| `clip-path: polygon()` clipped nothing: a pointer made of a turned square with half of it cut away (Wikipedia's popovers) showed the whole square | Convex polygons clip, see below | `servo-layout`: `display_list/stacking_context.rs`, `clip.rs` |
| A line in a font of size zero (`font: 0/0`, used to keep fonts out of a layout) was a third of a pixel off: the font libraries hand out a font of about a pixel when asked for one of no size, and its ascent and descent moved the line | A font of size zero has no extent | `servo-layout`: `flow/inline/mod.rs` (`InlineContainerState::new`) |
| `:visited` never matched, and nothing recorded what was visited | Visited links are painted with their `:visited` colours, without pages being able to tell, see below | `servo-script`: `dom/html/links/visited.rs` (new), `layout_dom/servo_dangerous_style_element.rs`, `event_loop/script_thread.rs`, the `a` and `area` elements, `lib.rs`; `servo-layout`: `layout_impl.rs`, `display_list/mod.rs`, `paint_traversal.rs` |

And by Acid3's subtests:

| Acid3 | What was wrong | The fix | Where |
|---|---|---|---|
| 02 | A `NodeIterator` lost its place when a node it stood on was removed, by a filter of its own for one | The DOM standard's "candidate reference" and "NodeIterator pre-remove steps": a document tells its iterators before a node goes | `servo-script`: `dom/node/nodeiterator.rs`, `node.rs`, `dom/document/document.rs`; `servo-script-bindings`: `codegen/Bindings.conf` |
| 40, 42 | After a child was added, removed or moved, selectors that look at siblings (`:nth-last-of-type()`, `~`, `+`, `:first-child`) were matched anew for the elements they name but not for what is below those | The whole subtree is matched anew | `servo-script`: `dom/element/element.rs` (`children_changed`) |
| 46 | `@media (color)`, `(monochrome)` and `(color-index)`, and their `min-`/`max-` forms, were unknown and so never matched | The three media features | `stylo`: `servo/media_features.rs`; `stylo_atoms`: `static_atoms.txt` |
| 59 | Removing a `<button>`'s `type` attribute left the type it had | It falls back to `submit` | `servo-script`: `dom/html/form_controls/htmlbuttonelement.rs` |
| 64 | `HTMLObjectElement.data` did not exist | Reflects the `data` attribute as an address | `servo-script`: `dom/html/embedded_content/htmlobjectelement.rs`; bindings: `webidls/HTMLObjectElement.webidl` |
| 70 | Bytes that are not valid in an XML document's encoding became replacement characters | They are a fatal error: the document ends before them | `servo-script`: `dom/servoparser/encoding.rs`, `mod.rs`, `xml.rs` |
| 75 | `SVGRectElement` had none of its lengths (`x`, `y`, `width`, `height`, `rx`, `ry`) | They are there, as `SVGAnimatedLength` with `SVGLength` values that reflect the attributes | `servo-script`: `dom/svg/svglength.rs`, `svganimatedlength.rs` (new), `svgrectelement.rs`; bindings: two new `.webidl` files and `SVGRectElement.webidl` |
| 77 | `SVGTextContentElement.getNumberOfChars()` did not exist | Counts the element's text | `servo-script`: `dom/svg/svgtextcontentelement.rs`; bindings: `webidls/SVGTextContentElement.webidl` |
| 80 | An end tag that did not match the open element was passed over in XML, and scripts after it ran | A fatal error: nothing after it is added to the document or run | `servo-script`: `dom/servoparser/mod.rs`, `xml.rs`, `html.rs` |
| 69, 74, 79, and 16's picture | `<object>` never loaded anything: no nested page, no picture, no `load` event, no `contentDocument` | An `<object>` shows the document or picture its `data` names, see below | `servo-script`: `dom/html/embedded_content/htmlobjectelement.rs`, `htmliframeelement.rs`, `dom/window/window.rs`, `dom/document/document.rs`, `dom/servoparser/mod.rs`; bindings: `webidls/HTMLObjectElement.webidl` |
| 69 | An SVG file that was navigated to (in a tab, a frame, an `<object>`) became a page with a picture in it, without the file's elements | It is an XML document, as the standard has it | `servo-script`: `event_loop/script_thread.rs`, `dom/servoparser/mod.rs` |
| 74 | `getSVGDocument()` did not exist on `<iframe>` and `<object>` | There on both | `servo-script`: `dom/html/embedded_content/htmliframeelement.rs`, `htmlobjectelement.rs`; bindings: `webidls/HTMLIFrameElement.webidl`, `HTMLObjectElement.webidl` |

### How `<object>` shows a document or a picture

All that a nested page needs (a browsing context, a pipeline, its place in the
constellation) Servo has for `<iframe>`, in about twenty files that know only that
element. An `<object>` gets it by having an `<iframe>` of its own: in a shadow tree
that belongs to the engine (as `<details>` and the form controls have one), made when
the element first has something to load. An `<img>` in the same tree shows a picture.

- **What it is, is decided by what arrives**, as the standard has it, not by the
  address: Acid3's `support-b.png` is an HTML page. The iframe does the fetching, out
  of sight (`display: none`). When it has loaded, `frame_loaded` looks at the result:
  a failed load or a status from 400 fires `error` and shows the fallback content; a
  document (HTML, XML, SVG, plain text) stays in the iframe, which is then shown; a
  picture is handed to the `<img>` and the iframe is dropped; anything else shows the
  fallback content.
- **What is not fetched at all:** an element without a `data` attribute, with a `type`
  that is neither a document's nor a picture's, or with an address that is not `http`,
  `https`, `file`, `blob` or `data` (never `javascript:`).
- **To pages the object is the container.** `contentDocument`, `contentWindow` and
  `getSVGDocument()` are the inner iframe's. The nested page's `frameElement` is the
  object. The object fires `load`, or `error`; for a picture the `<img>` fires them at
  it, as the one inside `<input type=image>` does. Neither inner element can be found
  from the page: the shadow tree is closed, and `shadowRoot` is null.
- **Fallback content** (the element's children) is in a slot of that tree: assigned to
  it when there is nothing to show, left out of it while something is shown or
  loading. An object that never had anything to load has no shadow tree at all and is
  what it was before.

### How masks are painted

A mask shows an element where the mask's picture is opaque. Painting that in general
needs the element drawn into a layer of its own and that layer combined with the
picture. For an element that paints nothing but one colour there is a shorter way
that gives the same: the picture itself, drawn in that colour. `build_masked_background`
does that, with a colour filter that keeps the picture's alpha and replaces its colour.
Size, position and repeating of the mask go through the same code as a background's
(`background::place_layer`).

### How polygons clip

The clips Servo's layout has are rectangles, with or without round corners. A convex
polygon is what lies on the inner side of each of its sides, and the inner side of a
side is a rectangle in a coordinate space turned so that the side lies along its x
axis. `add_clips_for_convex_polygon` makes such a space for each side, with one clip
in it.

WebRender clips rightly by a clip in a space around what is clipped, and wrongly by
one in a space beside it (the first attempt, which put the lines in the wrong places).
So the turned spaces are nested around the element, each followed by one that turns
back, and the element is painted in the innermost: its coordinates mean what they
did, and every clip is in a space around it.

A polygon that is not convex clips nothing, as before.

### How visited links are kept from pages

A page that could ask whether a link is visited could ask where the user has been. So
the style engine (as in Firefox, whose engine this is) styles a link twice: once as
everything gets to see it, with `:link` matching and `:visited` not; and once more as
a visited link, into a second style of colours only
(`ComputedValues::visited_style`). Servo had this switched off and its matching said
"never visited". Now:

- `:link` and `:visited` match by the pass that asks (`VisitedHandlingMode`), not by the
  link. Computed styles, `matches()` and `querySelector()` use the ordinary pass.
- Whether a link is visited is a state of the element (`ElementState::VISITED`), set
  from the record in `visited.rs` when its `href` changes and when an address is newly
  recorded. It decides only which of the two styles layout paints with
  (`display_list::style_for_colors`): text, background, border, outline and
  text decoration colours.
- The record is every address a document was loaded from in this process, plus what
  the embedder adds (`script::add_visited_link`, which kweb hands on as
  `kweb::add_visited`). Kite gives it its history when the engine starts, adds each
  visit, and hands it over anew when history is removed (`crates/kite/src/kwebview.rs`).

Known limits of these fixes:

- **Polygon clips:** convex polygons only. `path()` and `shape()` clip nothing.
- **Masks:** only on elements with a plain background colour and pictures as masks. A
  masked element with a background picture, or a gradient as mask, is painted without
  the mask, as before. What else a masked element paints (a border, its children) is
  not masked. `mask-clip`, `mask-origin`, `mask-mode` and `mask-composite` are not in
  Servo's style engine.
- **Visited links:** of the colours that may differ, `fill`, `stroke`, `caret-color`,
  `column-rule-color` and text emphasis are not painted from the visited style yet.
  Timing differences between painting a visited and an unvisited link are not hidden.
  An address added by the embedder shows on pages already open only when they are
  next styled anew.

- **SVG lengths** convert between absolute units and user units. A length in `%`, `em`
  or `ex` gives its number and unit, but its `value` in user units throws
  `NotSupportedError`: that needs the viewport and the font, which are layout's to know.
  `animVal` always equals `baseVal`, as Servo animates no attributes.
- **`getNumberOfChars()`** counts all of the text, also where white space collapses or
  part of it is not displayed.
- **A broken XML document** is cut off at the error. Other browsers show an error
  message in its place.
- Of what xml5ever reports, only the mismatched end tag is taken as fatal. Its other
  messages are not all well-formedness errors.
- **A picture in an `<object>` is fetched twice**: once by the iframe that finds out
  what it is, then by the `<img>`, which as a rule gets it from the cache.
- **An `<object>`'s size** follows its `width` and `height` attributes; without them a
  document is 300 by 150 and a picture its own size. A size given by a style sheet
  does not reach what is inside, and the element is an inline box around it rather
  than a box of that size itself (its `offsetHeight` is a line's).
- **A resource of another origin** in an `<object>` cannot be looked at after loading.
  It is taken as loaded, and as a document unless its address ends like a picture's.
- **An SVG file as a document** is drawn by the same code as an `<svg>` element in a
  page. Its scripts run now, which they did not while it was a picture.

## The four older rules

Four of Acid3's subtests check what the standards have changed since the test was
written in 2008. A browser that follows today's standards fails them: Chrome scores 97
and Firefox 96 (by Wikipedia's Acid3 article, November 2026), and so does kweb, 96,
with nothing but the fixes above.

| Acid3 | What the test wants | What the standard says today |
|---|---|---|
| 22 | `createElement('di<v')` throws: an element's name has to be an XML name | Nearly any name the HTML parser would make an element of is let through (DOM, 2025) |
| 23 | `createElementNS(null, ':div')` throws a `NamespaceError`, and `'di<v'` an `InvalidCharacterError`: a qualified name has to be an XML qualified name | `'di<v'` is let through; a bad prefix is an `InvalidCharacterError` |
| 25 | `createDocumentType('a:', '', '')` throws a `NamespaceError` | A doctype's name is only checked for white space, NUL and `>` |
| 35 | A document's root element does not match `:first-child` | An element without a parent matches `:first-child` and its like (Selectors 4) |

kweb can follow the older rules instead, all four together, by one switch:
`script::set_acid3_rules`, which kweb sets from `Config::acid3_rules` and Kite from
the setting `engine.kwebAcid3Rules` (Settings → Browsing; on unless switched off).
With it Acid3 scores 100. Where they are:

- **Names** (22, 23, 25): `servo-script`, `dom/bindings/domname.rs`: the XML name and
  qualified name checks, applied before today's in `validate_and_extract`,
  `Document.createElement` and `DOMImplementation.createDocumentType`.
- **The root element** (35): `servo-script`,
  `layout_dom/servo_dangerous_style_element.rs`, `ignores_nth_child_selectors`: an
  element with no parent element, unless it is the top of a shadow tree, matches none
  of `:first-child`, `:last-child`, `:only-child`, `:nth-child()` and the `-of-type`
  ones.

This is what all browsers did until a few years ago, so pages are not known to
depend on the newer behaviour. It is still a departure from the standards of today,
which is why it is a switch.

### The picture

Scoring is one half of Acid3; the other is that the page looks like its reference
rendering. With the older rules on, kweb's picture of the test and its picture of the
reference page are the same but for two pixels on the page's left edge, which differ
by a shade of dark blue that is not to be seen (34 and 46 of 255 in one channel).

### What the older rules cost

Measured with the rules off and on (three runs each, the middle one given; a debug
build with optimised dependencies, 22 000 elements in the page):

| | Off | On | |
|---|---|---|---|
| `createElement('div')`, 300 000 times | 191 ms | 199 ms | 25 ns more a call |
| `createElement` with a long name, 300 000 times | 292 ms | 315 ms | 77 ns more a call |
| `setAttributeNS`, 200 000 times | 130 ms | 147 ms | 85 ns more a call |
| `createDocumentType`, 100 000 times | 72 ms | 74 ms | 25 ns more a call |
| `querySelectorAll` with four `:nth-child` kinds, 50 times | 259 ms | 303 ms | 17 % more |
| `matches(':first-child')`, 200 000 times | 93 ms | 97 ms | 22 ns more a call |
| Building the page, laying it out, restyling it 20 times | | | no difference beyond what runs differ by |

The names are checked twice with the rules on (the XML check, then today's), and each
match of a child-position selector looks for the element's parent once more. Neither
shows outside a loop made to show it: Wikipedia, GitHub, MDN and DuckDuckGo render
the same pixels with the rules on and off, in the same time.
