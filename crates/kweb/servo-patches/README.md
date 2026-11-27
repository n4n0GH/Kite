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

All of it came from working through the [Acid3](http://acid3.acidtests.org/) test,
which Servo 0.8.0 scores 83 on and kweb 93. The number is Acid3's subtest.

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
| (74) | `HTMLIFrameElement.getSVGDocument()` did not exist | There now. The subtest still fails on `<object>`, see below | `servo-script`: `dom/html/embedded_content/htmliframeelement.rs`; bindings: `webidls/HTMLIFrameElement.webidl` |

Known limits of these fixes:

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

## What is left of Acid3

| Acid3 | Why it fails | |
|---|---|---|
| 22, 23, 25 | `createElement('di<v')` and the like no longer throw: the DOM standard relaxed which names are valid in 2025 | Not to be fixed. Servo follows the standard of today. |
| 35 | An element without a parent matches `:first-child`: Selectors 4 says so | Not to be fixed |
| 69, 74, 79 | `<object>` never loads a document: no nested page, no `load` event, no `contentDocument` | Servo's `<object>` is a stub. Loading documents into it needs what `<iframe>` has (a nested browsing context), which is tied to `HTMLIFrameElement` across about twenty files. The largest piece of work on this list. |

So 96 is the most a browser following today's standards can score; Chrome scores 97
and Firefox 96 (by Wikipedia's Acid3 article, November 2026). The picture Acid3 draws
is not the reference rendering in kweb either: scoring is one half of the test.
