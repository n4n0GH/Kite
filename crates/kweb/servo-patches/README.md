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
which Servo 0.8.0 scores 83 on and kweb 96. The number is Acid3's subtest.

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
| 69, 74, 79 | `<object>` never loaded anything: no nested page, no `load` event, no `contentDocument` | An `<object>` whose `data` names a document shows it, see below | `servo-script`: `dom/html/embedded_content/htmlobjectelement.rs`, `htmliframeelement.rs`, `dom/window/window.rs`, `dom/document/document.rs`, `dom/servoparser/mod.rs`; bindings: `webidls/HTMLObjectElement.webidl` |
| 69 | An SVG file that was navigated to (in a tab, a frame, an `<object>`) became a page with a picture in it, without the file's elements | It is an XML document, as the standard has it | `servo-script`: `event_loop/script_thread.rs`, `dom/servoparser/mod.rs` |
| 74 | `getSVGDocument()` did not exist on `<iframe>` and `<object>` | There on both | `servo-script`: `dom/html/embedded_content/htmliframeelement.rs`, `htmlobjectelement.rs`; bindings: `webidls/HTMLIFrameElement.webidl`, `HTMLObjectElement.webidl` |

### How `<object>` shows a document

All that a nested page needs (a browsing context, a pipeline, its place in the
constellation) Servo has for `<iframe>`, in about twenty files that know only that
element. An `<object>` gets it by having an `<iframe>` of its own: in a shadow tree
that belongs to the engine (as `<details>` and the form controls have one), made when
the element first has a document to load.

- **To pages the object is the container.** `contentDocument`, `contentWindow` and
  `getSVGDocument()` are the inner iframe's. The nested page's `frameElement` is the
  object. The object fires `load`, or `error`. The iframe cannot be found from the page:
  the shadow tree is closed, and `shadowRoot` is null.
- **Fallback content** (the element's children) is in a slot of that tree: assigned to
  it when there is no document to show, left out of it while one is shown or loading.
  An object that never had a document to load has no shadow tree at all and is what it
  was before.
- **What is loaded.** The standard fetches the resource and decides by what arrives.
  Here the iframe does the fetching, so the element decides in two steps. Before:
  only with a `data` attribute; not with a `type` that is not a document's; only
  `http`, `https`, `file`, `blob` and `data` addresses (never `javascript:`); not what
  by its ending is a picture, sound, video or a plugin's file. After the iframe has
  loaded: a failed load or a status from 400 fires `error` and shows the fallback
  content; something that is not a document (HTML, XML, SVG, plain text) shows the
  fallback content.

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
- **`<object>` shows documents only.** A picture as its `data` is not shown: the
  fallback content is, as before. (Acid3's own picture needs that, in its subtest 16's
  markup: the word "FAIL" it draws is this.)
- **An `<object>`'s size** follows its `width` and `height` attributes, else it is 300
  by 150. A size given by a style sheet does not reach the document inside, and the
  element is an inline box around it rather than a box of that size itself.
- **A document of another origin** in an `<object>` cannot be looked at after loading,
  so it is taken as loaded whatever it is.
- **An SVG file as a document** is drawn by the same code as an `<svg>` element in a
  page. Its scripts run now, which they did not while it was a picture.

## What is left of Acid3

| Acid3 | Why it fails | |
|---|---|---|
| 22, 23, 25 | `createElement('di<v')` and the like no longer throw: the DOM standard relaxed which names are valid in 2025 | Not to be fixed. Servo follows the standard of today. |
| 35 | An element without a parent matches `:first-child`: Selectors 4 says so | Not to be fixed |

So 96 is the most a browser following today's standards can score; Chrome scores 97
and Firefox 96 (by Wikipedia's Acid3 article, November 2026). The picture Acid3 draws
is not the reference rendering in kweb: scoring is one half of the test, and the
rendering half still fails (pictures in `<object>`, and more that has not been looked
into).
