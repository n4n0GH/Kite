# kweb

kweb is Kite's own web engine. It lives in `crates/kweb`, is written in Rust, and is
built on [Servo](https://servo.org). Since Kite 1.0.0 it ships beside QtWebEngine, off
by default (Settings → Web Engine): a tab is shown by one of the two, and can be switched.

This page says what kweb is, how it is put together, what it can and cannot do today,
and what has to happen before it can take QtWebEngine's place. It is an experiment:
QtWebEngine is still what Kite shows pages with by default.

## Why it is built on Servo

The aim is a page experience that holds up against today's browsers. An engine written
from nothing cannot reach that: the engines that do are each the work of hundreds of
people over a decade and more. So kweb starts from the one Rust engine that already
runs scripts and can be embedded, and owns everything around it.

| | What it would mean for kweb |
|---|---|
| **Servo** (Rust; release 0.9.0, December 2026) | A library on crates.io with an embedding interface: views, input, request interception, custom address schemes, user scripts. Monthly releases that change that interface. Passes about two thirds of the web platform tests. Calls itself a prototype. |
| **Ladybird** (C++, moving parts to Rust; first alpha November 2026) | No embedding interface for other browsers, no hooks for content blocking or extensions. Its view is a Qt widget, Kite's window is Qt Quick. Looked at before and put off until its beta. |
| **Blitz** (Rust; Servo's style engine with its own layout) | No JavaScript. Not a browser engine. |
| **From nothing** | Years before a login form works. |

What kweb takes from each:

- **From Servo:** the engine itself. Parsing (html5ever), styles (Stylo), layout, scripts
  (SpiderMonkey), painting (WebRender), networking.
- **From Ladybird:** the shape of the boundary. The browser never touches the engine's
  types; it talks to a small interface of its own, and the engine runs apart from the
  user interface so neither waits for the other. And, since 2026-12-25, a process per site:
  see "A process for each site" below.

Nothing ties Kite to Servo beyond the files of `crates/kweb/src`. A part of Servo that
has to be replaced can be, behind the same interface.

Where Servo itself is wrong or lacks something, kweb changes Servo: as patches against
the published crates, in `crates/kweb/servo-patches` (its README lists each one). They
are fixes Servo should have too, but Servo takes no code written by a language model,
which these are: what can go upstream is a report of each fault with a test page.

## How it is put together

```
  Kite's window (Qt Quick, the user interface's thread)
  ┌───────────────────────────────────────────────────────────┐
  │ WebTab.qml ── view ──► KwebPage.qml   or   WebEngineView  │
  │                           │ (a KwebView item)             │
  └───────────────────────────┼───────────────────────────────┘
        cpp/kwebview.cpp      │  pictures, events ▲   │ input, commands ▼
        src/kwebview.rs       │  (a C interface over kweb's)
  ┌───────────────────────────┼───────────────────────────────┐
  │ crates/kweb   lib.rs: Engine, View, Event, Frame          │
  │               engine.rs: the "kweb" thread, owns Servo    │
  └───────────────────────────────────────────────────────────┘
        Servo: its own threads for scripts, layout, network
```

| File | What it is |
|---|---|
| `crates/kweb/src/lib.rs` | kweb's interface: `Engine`, `View`, `Event`, `Frame`, `Config`. No Servo type appears in it except the key names of a key press. |
| `crates/kweb/src/engine.rs` | The engine's thread, and most of what uses Servo. (The other files beside it that do: `access`, `clock`, `downloads`, `gpu`, `locating`, `page_process`, `page_sandbox`, `push`.) |
| `crates/kweb/examples/shot.rs` | Renders an address to a PNG without Kite, and can run a script in the page and print what it gives: `cargo run -p kweb --example shot -- <url> <file.png> [width height [script [wait-ms]]]` |
| `crates/kweb/servo-patches/` | kweb's changes to Servo's own crates, and the scripts that apply them |
| `crates/kweb-mse/` | Media Source Extensions' machinery: GStreamer's Media Source library with kweb's fixes, built in (see "Sound and video" below) |
| `crates/kweb-rtc/` | Calls and data between browsers (WebRTC): what two sides agree on (JSEP), the connection (by `str0m`), names in place of addresses, sound and pictures packed and unpacked by GStreamer, a page's worker in between if it wants (`transform.rs`) |
| `crates/kweb-codecs/` | WebCodecs without the script side: pictures and sound in every pixel and sample format, decoders and encoders worked one step at a time through GStreamer, codec names ("WebCodecs" below) |
| `crates/kweb-capture/` | The camera and the microphone: which there are, opening one, and what it gives for all who want it at once, by GStreamer |
| `crates/kweb-dictation/` | Speech to text (`SpeechRecognition`): who may be listened to, the process that turns sound into words, and the engine in it, parakeet.cpp ("Speech to text" below) |
| `crates/kweb-print/` | A page's drawing list as a PDF file, for printing, with the krilla library ("Printing" below) |
| `crates/kweb-bridge/` | What Kite's process and the page processes tell each other ("A process for each site" below) |
| `crates/kweb-sandbox/` | The sandbox a page process goes into, with Linux's Landlock and seccomp; can also only say what it would refuse |
| `crates/kweb-sound/` | Sound out of a sandbox: a GStreamer sink in the page process, a pipeline to the sound server in Kite's |
| `crates/kweb-files/` | Files a page process works on through Kite's: `std::fs`'s functions, for what sites store |
| `crates/kweb-access/` | What screen readers are told of pages: the list a page sends, the tree made of it, the events that follow from a change and the answers to AT-SPI's questions ("Screen readers" below) |
| `crates/kweb-push/` | Push messages: the subscriptions with their keys, the desktop's push service (UnifiedPush) over D-Bus, what waits while Kite is closed ("Push messages" below) |
| `crates/kweb-editing/` | The history of a text field, for undo and redo ("Undo and redo" below) |
| `crates/kweb-eme/` | Protected video: the Clear Key key system, Widevine's module, init data, decryption |
| `crates/kweb-gamepad/` | Game controllers, from the kernel's input devices |
| `crates/kweb-speech/` | Text to speech, by speech-dispatcher |
| `crates/kweb-spelling/` | Which words of a text no dictionary knows, and what they might have been: the system's Hunspell dictionaries, read with the `spellbook` library ("Spelling" below) |
| `crates/kite/src/kwebview.rs` | kweb for C++: one engine for the process, views as handles, events as JSON, Qt's keys turned into the web's. Hooks up Kite's content blocker and the clipboard. |
| `crates/kite/cpp/kwebview.h`, `.cpp` | `KwebView`, the Qt Quick item: shows the newest picture, sends pointer, wheel and keys. Its properties and methods carry `WebEngineView`'s names. |
| `crates/kite/qml/KwebPage.qml` | A tab's page while kweb shows it: tells the tab what the page does, and answers "not yet" for what kweb lacks. |
| `crates/kite/qml/WebTab.qml`, section "kweb" | Which engine shows the tab: `wantsKweb`, `showWithKweb`, `leaveKweb`, `switchEngine`. `view` is the page of whichever engine it is. |

How a page gets to the screen:

1. `WebTab.load(url)` sees that the tab is to be shown by kweb and the address is a web
   page's, and makes a `KwebPage`.
2. `KwebView` asks kweb for a view (`kweb_view_new`). The command goes to the "kweb"
   thread, which makes a Servo view with a surface to paint on.
3. Servo loads and lays out the page on its own threads. When a picture is ready the
   kweb thread reads it into memory and puts it on the view, replacing one that wasn't
   taken yet.
4. kweb calls the view's notify function. That only queues `KwebView::pump()` on the
   user interface's thread.
5. `pump()` takes the events (address, title, load state, hovered link, cursor, …) and
   the picture, and the scene graph draws it as a texture.

Input goes the other way: a click, a turn of the wheel or a key becomes a command on
the kweb thread's queue. The user interface never waits for the engine.

## Using it

- **One tab:** the command palette (Ctrl+Shift+P) → "Switch this tab's engine". A green
  "kweb" in the address bar marks a tab kweb shows; a click on it switches back.
- **All new tabs:** Settings → Web Engine (`engine.kweb`, off by default).

kweb shows web pages (http and https), and Kite's start page, new tab page and Reader View
(a start page of the user's own too). Kite's other pages, extensions' pages and files always
use QtWebEngine.

A child's profile (parental controls) starts out with kweb (2026-12-20; `show_with_kweb_at_first` in `state.rs` sets it once, so it can
be changed). It is held to the same limits there: every request, a worker's, a frame's or a
redirect's, goes through the site filter (`kweb_requests.rs`), a blocked page shows the notice,
and the search engines' names lead to their addresses for safe search
(`kweb::set_connect_names`). Test `kwebt/childkweb.py`, with `live` for the search engines.

Each engine has its own history. Where QtWebEngine takes a tab over for a page of Kite's or
an extension's (a warning, the notice of a blocked page), Back from there leads to the page
kweb showed before, which is loaded again (`WebTab.goBack`, `cameFromKweb`; 2026-12-20). That
is the toolbar's, the keyboard's and the menus' Back, and "Go back" on Kite's warning pages,
which closes the tab if it was opened for the page they warn of. Otherwise Back does not
cross from one engine's pages to the other's.

## What works

Checked with the drivers in `target/kite-test/kwebt` (Xvfb) and with `shot`:

- Pages load and show in a Kite tab, also at a screen scale of 150 %.
- File inputs (`<input type=file>`, 2026-12-08): Kite's dialog for a page's files
  (`PageFileDialog.qml`, as for QtWebEngine's pages: the folder used last, the input's
  kinds of file, one or several files). A cancelled dialog leaves the input as it was.
  `savedoc/upload.py`, through a stand-in desktop portal. Colour inputs open
  the desktop's colour dialog.
- A tooltip goes when the page or a box in it scrolls, or a key is pressed, as in
  Firefox (2026-12-08: scrolled from the keyboard with the pointer still, it stayed over
  whatever came under it). `kwebt/tipscroll.py`.
- Copy Image (2026-12-08: it said kweb couldn't yet): Kite fetches the picture with the
  page as referrer (`Browser.copyImage`, as Save As fetches; a `data:` picture from its
  address), decodes it with kweb's own decoders (`kweb::decode_picture`: AVIF too; Qt's
  for the rest, SVG say) and puts it on the clipboard. Without the page's cookies: a
  picture only a signed-in visitor gets isn't copied, and a `blob:` one can't be.
  `kwebt/copyimage.py`.
- `navigator.clipboard` (2026-12-08: it was undefined), its `readText` and `writeText`,
  as Firefox has them: refused without a user action (a click, a key), `writeText` after
  one, and `readText` only once the user clicks the "Paste" entry Kite shows at the
  pointer (Escape or a click elsewhere: `NotAllowedError`). Ctrl+V into a field asks
  nothing. `kwebt/clipboard.py`.
- The clipboard's other kinds (2026-12-21): text, HTML and pictures (PNG), as
  Firefox has them. A copied selection goes there with its HTML (without its scripts); a
  page's own copy data (`clipboardData.setData`) all at once; a paste gives the page all
  three, a picture as a file named `image.png` (a screenshot can be pasted into a page);
  `navigator.clipboard.read()` (after the "Paste" entry, as `readText`) gives an item of the
  kinds there, and `write()` (after a user action) puts text, HTML and a PNG there, other
  kinds refused (`NotAllowedError`), as `ClipboardItem.supports` says. Kite reads Qt's
  clipboard on its own thread, waiting at most 3 seconds (`kite_cpp_kweb_clipboard_read`).
  Pasted HTML goes into editable content as its text, as before. `kwebt/richclip.py`
  (`shot`: `KWEB_CLIPBOARD=<folder>`, the input steps `copy`, `cut`, `paste`, `KWEB_PASTE=no`),
  `kwebt/richclipkite.py` (Qt's clipboard on the test display, with xclip).
- `document.execCommand("copy")` and `"cut"` (2026-12-16: they returned false, so copy
  buttons built on them copied nothing): as Ctrl+C and Ctrl+X where the focus is, the
  page's `copy`/`cut` event included, only after a user action. `"paste"` is refused, as
  in Firefox. The Vim keys' `yy` copies a kweb page's address as it does a QtWebEngine
  one. `kwebt/clipcmd.py`.
- A text area keeps the caret in view while one types or moves it (2026-12-08: the text
  went on below its edge, out of sight), a one-line field scrolls sideways to it, and
  Ctrl+Home and Ctrl+End go to the start and the end of the text (Shift: selecting).
  `kwebt/textscroll.py`.
- A click on a picture in a link leaves no tint over it (2026-12-08: the caret was left
  in the picture, and Servo painted it as selected; where the page enlarged the picture
  the tint stayed), and a clicked link has no dotted ring: as in Firefox, that is for
  a link reached from the keyboard (`:focus-visible`). `kwebt/imglink.py`.
- Drop-down lists are as wide as their widest option, their rows end beside the
  scrollbar, and typing finds an option as in Firefox (`kwebt/select2.py`).
- Pictures in PNG, JPEG, GIF, WebP, BMP, ICO, SVG and AVIF (2026-12-08: mobile.de sends
  every picture as AVIF, whatever the browser asks for). AVIF is read with Mozilla's
  mp4parse and decoded with rav1d (the Rust port of dav1d, Firefox's decoder, without
  its assembly: about 0.4 s for a 1600×900 picture, fetch included): 8 to 12 bits,
  4:0:0 to 4:4:4, both ranges, an alpha picture, and the container's rotation and
  mirroring. Not yet: animated AVIF (the first picture shows), clean-aperture cropping,
  ICC profiles. Pictures are asked for with Firefox's `Accept`. `site/avif1.html`.
- Links, Back and Forward, Reload.
- Title, address, load state and the page's icon in the tab and the address bar.
- Typing into fields, key events with their `key` and `code`, the mouse wheel.
- `window.open` and links with a target open a tab shown by kweb.
- Zoom with Ctrl and plus or minus, and Kite's other shortcuts while the page has the
  keyboard.
- A picture that isn't there shows its alternative text (2026-12-25: it was a broken icon
  whatever the page said), as in Firefox: a picture that couldn't be loaded or read, or
  that has no address, is an ordinary element whose `::before` holds the `alt` text. The
  text wraps and is styled as any other, and the size the page gives counts only where it
  would for a `<span>` (a block, a flex item). In quirks mode a picture with a width and
  height keeps its box, with the text beside the icon. Without an `alt` there is the icon
  in a box of 24 pixels; with `alt=""` nothing, or an empty box of the size given. A
  picture button says its text, else its value, else "Submit Query". The state behind it
  is `:-moz-broken`, for the engine's own sheets only. `site/alttext1.html`.
- The frame of a picture: the `border` attribute of `<img>`, `<object>` and picture buttons
  (2026-12-25; it was known on tables only), solid and in the colour of the text, so blue
  around a picture in a link. As in Firefox and Chromium what is no number gives a width of 0.
  `site/imgborder1.html`.
- Dragging a selection (2026-12-25) goes by all there is on a line, not by its text alone.
  Over a picture, a video, a canvas or a drawing the selection stood still until the pointer
  was on text again; now it takes the picture in once the pointer is past its middle. Beside a
  tall picture, where the pointer is far above the text, it jumped to the beginning of that
  text. Below the last line it stood still, and goes to the end now. Dragged onto a field it
  goes as far as the field. The search is `PlaceSearch` in `display_list/hit_test.rs`; what is
  dragged within a text field goes by the text alone, as before.
  `document.caretPositionFromPoint()` tells the picture itself, as Firefox does, and for a
  place in a field the field: it gave pages the text node inside it, which is the browser's
  own. Alternative text counts as its picture; it isn't drawn as selected.
  `document.caretRangeFromPoint()` (2026-12-25) gives the same place as a range. Both tell
  what holds a shadow tree and not what is in it, unless `caretPositionFromPoint()` is given
  that very root; an empty line is a place of its own; in a frame that isn't shown there is
  none. `site/caretrange1.html`, which passes in Firefox too.
- Preferences: "Don't let pages block selecting and copying text" (`web.unblockSelection`)
  works in kweb pages too (2026-12-25; `js/text_unblock.js`, which needed
  `caretRangeFromPoint()`). With it, text of a page with `user-select: none`, or one that
  cancels the press, the drag, the copying or the keys, can be selected and copied; buttons,
  sliders and what can be dragged stay as they are. On one point kweb needs no help: it has no
  `selectstart` event, so that a page can't refuse a selection that way (nor hear of one).
  What a page copies itself, right after a click or a key, it hears of (`copy`) and can make
  up: the script kept that from it, so that a page's "Copy" button copied the bare selection.
  A quick drag selected one letter and then moved that, in QtWebEngine too; it selects now.
  `kwebt/noselect.py [kweb|qt]`.
- Text from right to left (2026-12-25; Hebrew, Arabic). It was drawn right and reckoned
  with from the wrong side: a click, a dragged selection and `caretPositionFromPoint()`
  found the mirrored letter, and the highlight, the caret, the marks of a search and of the
  spelling, and `Range.getClientRects()` were at the mirrored place. The glyphs of such a text
  are kept from left to right, as they are seen, so its letters are counted from the end
  (`TextFragment::for_each_letter` in `fragment_tree/fragment.rs`, which all of these use).
  A letter with its accents is one place for the caret, also where the font draws the accents
  as glyphs of their own, and the letters of a ligature ("ffi") share its width, as in
  Firefox (`note_letters` in `servo-fonts/glyph.rs`). Where the direction changes in a line
  there is one caret, at the end of the text before it; a field showed two. A word too long
  for its line is broken in such text too (`overflow-wrap`; it ran out of its box), and never
  between a letter and its accent. The hyphen of a broken word is on the left.
  Left and Right (with Ctrl and Shift too) went the wrong way. They go by the base direction
  of the text (`dir`), as in Chromium, in fields and in editable content; Firefox goes by the
  letters next to the caret. From selected text the caret goes to the side the key names.
  `kwebt/bidi.py` in Kite, with real keys, against the answers of Firefox and Chromium (what
  is as in one of the two is right); `bg/bidi1.html`, `bg/bidikeys.py`; dragged in `bg/imgdrag.py`.
  Left, and not only in such text: a place at the end of a wrapped line is also the start of
  the next, and kweb doesn't keep which of the two is meant. A text area shows a caret at
  both, `getClientRects()` tells the second, and End in editable content stops before the
  space. End and Home in a text area go to the ends of the paragraph, not of the line shown.
  `kwebt/imgsel.py` in Kite; `bg/imgdrag.py` drags 129 selections in Firefox, Chromium and
  kweb: 120 come out as in one of the two (31 before).
- `<object>` (2026-12-25) loads what it names when it comes into a page, however it does: by
  `innerHTML`, from a `<template>` (nothing was loaded for a copy of one), out of another
  document, or moved within the page (it loads again then, as in Firefox and Chromium). What
  came is told by the document itself with its load (`LoadedContent`, in `LoadFinished` and
  `IFrameLoadFinished`), so it is known for a `data:` address and for another site too, whose
  page is in another process: a picture is a picture (it was shown as a page is, 300 by 150,
  and the page heard nothing of the mouse on it), an SVG file has its own size, and for a
  file that isn't there, or a damaged picture, the fallback content shows and not the other
  server's error page. The same where the answer is a file that no browser shows
  (`application/octet-stream`), or none at all (204); it isn't downloaded.
  An `<object>` or `<embed>` that shows something is itself the box of it, as Firefox has it
  (`shown_resource.rs`; before, an iframe or a picture in a tree of its own was laid out in
  it): its `display`, its sizes and an SVG file with a `viewBox` alone come out as in Firefox.
  The page in it knows its size while it loads (it found a window of 0 by 0), its
  `frameElement` is the `<object>` or `<embed>`, `focus()` on either goes into the page, and
  sound is shown with a player. A screen reader hears of a frame, or of a picture, with the
  `title` as its name. What they name is asked for with Firefox's headers (a file of any
  kind, `Accept: */*`), and by the rules of the page's Content Security Policy that are
  meant for them: `object-src` wasn't applied, so that `object-src 'none'` let them all in,
  and `frame-src`, `child-src` and `img-src` were.
  Left: `error` is told for a few answers where Firefox tells nothing; a picture is asked
  for three times if its server doesn't let it be kept (once if it does), as before.
  `kwebt/objects.py`, against Firefox's answers, and in Kite with mouse, keys and full screen.
- `getComputedStyle` of a float (2026-12-25) gives the width, height, margins and paddings it
  has; it said "auto" and percentages. `site/floatcss1.html`.
- Style sheets in shadow trees that moved to another document (2026-12-25; whatever comes in by
  `innerHTML` or from a `<template>` has moved). A `ShadowRoot` kept the document it was made
  in: a sheet changed after the move wasn't applied, `adoptedStyleSheets` threw a
  `NotAllowedError`, and out of another frame its `activeElement` and `elementFromPoint()`
  told nothing. It asks for its document now (`ShadowRoot::owner_doc`). This is what gave
  pictures in an `<object>` that came by `innerHTML` a wrong size.
- The context menu: Kite's own page menu, on a link, a picture, a video or sound,
  selected text, a field and the page. Opening a link in a new tab from it; Play / Pause,
  Loop and Show Controls on a video or sound.
- Drop-down lists (`<select>`), also with groups, options that are switched off, and
  several choices: by mouse and by keyboard.
- Visited links look visited (`:visited`), by Kite's history: also for pages visited
  in a QtWebEngine tab. Pages cannot find out which links are.
- Visits are recorded in the history.
- Switching a tab between the engines.
- Kite's scripts in pages, in worlds of their own (see "Script worlds" below):
  - plugins' page scripts: Vim keys (scrolling, hints), Reader View (the article is
    taken from the kweb page and shown by kweb too; leaving it is the page again), mouse gestures, and the plugins' entries in the context menu;
  - extensions' content scripts, in the page and its frames, at the three moments a
    manifest can name: the extension API in them (`runtime.sendMessage`, `storage`,
    `runtime.onMessage` with `tabs.sendMessage` from the background page),
    `tabs.executeScript`, `tabs.get`, the extension's own files loaded into a page
    (`runtime.getURL`), and the extensions' context menu entries;
  - the content blocker's hiding of things in a page, for the rules of a site.
- Sound and video (see "Sound and video" below): files a page names, and what a page
  hands over itself through Media Source Extensions. YouTube plays, with its own
  player: it starts, pauses and goes on, seeks forwards to where nothing was loaded
  yet and back to what was, changes the quality and keeps its place, shows captions,
  and ends (tried with a 19 second and a 10 minute video, AV1 with Opus, at 240p,
  480p and 720p; in `shot` and in a tab of Kite, `kwebt/yt.py`). A video started in
  30 of 30 tries in a Kite tab; before a fault in the Media Source library was found
  (a push that was refused once ended a stream for good, see `crates/kweb-mse`), one
  start in six stayed at 0:00 with the waiting sign.
- `:has()`, `:nth-child(… of …)` and unknown `::-webkit-…` pseudo-elements in style
  sheets. Without them whole rules were lost (a rule with one selector the engine does
  not know is dropped with all its others): on YouTube the space between the suggested
  videos. `target/kite-test/site/has.html` tests `:has()`, also after the page changes.
- More of CSS that pages of today lean on, each checked with a page of its own in
  `target/kite-test/site`:
  - `text-overflow: ellipsis`, `-webkit-line-clamp` and `line-clamp`: a line or a
    block that is cut short ends with "…" (`ellipsis.html`); the lines counted are also those
    of the blocks in the box (`bg/text/clampdeep.html`, see "Text round" below);
  - container queries: `@container` by size and by name, the `container` properties,
    the `cqw` family of units, also when a container changes size (`container.html`);
  - container queries of the scroll state (`scrollstate1.html`, and
    `kwebt/scrollstate.py` for the mouse wheel in a Kite tab): with
    `container-type: scroll-state` a style can ask whether a sticky box is held at an
    edge (`@container scroll-state(stuck: top)`), where a box can still be scrolled to
    (`scrollable: bottom`), whether a box is the one its scroller snaps to
    (`snapped: x`), and which way a box was last scrolled (`scrolled: top`). A header
    that gets a shadow once it sticks, a "back to top" button that shows once the
    page is scrolled, need no script. browserscore.dev turns its own logo into a tab
    at the edge with it when the page is scrolled;
  - `@scope`, and `@starting-style` (an element that appears has a style to make its
    transition from; `starting.html`);
  - `:dir()`, `:-webkit-any-link`, `:-webkit-autofill` (`dir.html`), and the form
    selectors that Servo reads but never matches: `:required`, `:optional`,
    `:in-range`, `:out-of-range`, `:default` (`formsel.html`);
  - `backdrop-filter`, vertical `writing-mode`, `zoom` (`misc.html`, `zoom.html`).
- 68 properties the HTML standard has elements reflect from their attributes
  (`ol.start`, `cell.align`, `table.border` and the like; `reflect.html`), and
  `OffscreenCanvas`.
- An `<svg>` in a page takes the page's CSS (`svgcss.html`): fills and strokes given
  by rules, `currentColor`, custom properties, `display: none`, also when a class or a
  state changes them. Servo draws only what is written as attributes: GitHub's icons
  and logo were black or missing.
- A `<style>` inside an `<svg>` in a page is followed (`svgstyle2.html`), a
  `transform` that CSS gives a shape in an `<svg>` turns it (`svgtransform.html`), and
  an SVG picture keeps its shape in a box of another shape, as its
  `preserveAspectRatio` says (`svgfit.html`): Servo stretched it. browserscore.dev's
  rings are round and start at the top.
- `@counter-style` (`counterstyle.html`): a page's own ways of numbering, for list
  markers and `counter()`, with every system, `range`, `pad`, `negative`, `prefix`,
  `suffix`, `fallback`, and `CSSCounterStyleRule`.
- Multi-column layout (`multicol1.html` to `multicol3.html`, `kwebt/multicol.py`):
  text and boxes flow from one column into the next (`columns`, `column-count`,
  `column-width`, `column-gap`), balanced or filled one after the other
  (`column-fill`), with rules between them (`column-rule`), headings across all
  columns (`column-span: all`), and breaks where a page asks for them or forbids
  them (`break-before: column`, `break-inside: avoid`, `orphans`, `widows`).
  Wikipedia's reference lists are in columns. A box with columns that goes by its
  content (a float, a flex item, `max-content`) has room for all of them (`colwidth.html`
  in `kwebt/sitepages.py`).
- Text (`text1.html`, `text2.html`): emphasis marks over or under each character
  (`text-emphasis`: dots, circles, triangles, sesames or a letter, not over spaces
  and punctuation); headings whose lines come out alike (`text-wrap: balance`) and
  paragraphs whose last line is not left with one word (`text-wrap: pretty`); the
  baselines of css-inline-3 (`dominant-baseline`, and `alignment-baseline` with
  `central`, `ideographic`, `mathematical`, `hanging`); and `text-box-trim` with
  `text-box-edge`, which takes away what is above the first line's letters and below
  the last line's, so that text is where its letters are whatever the line height.
- `overscroll-behavior` (`overscroll.html` with `kwebt/overscroll.py`): a box that
  keeps its scrolls does not hand a scroll it cannot take on to the page behind it,
  by the wheel and by the keyboard. `sibling-index()` and `sibling-count()`
  (`sibling1.html`), also when siblings come and go. `document.caretPositionFromPoint()`
  with `CaretPosition`, and `document.caretRangeFromPoint()`.
- Hyphenation (`hyphens1.html`): a line that ends at a soft hyphen shows a hyphen
  (the one `hyphenate-character` names), `hyphens: none` does not break there, and
  `hyphens: auto` breaks the words of English and German, whose hyphenation patterns are
  built in, and of any other language the system has patterns for
  (`/usr/share/hyphen/hyph_*.dic`, as LibreOffice installs them), as
  `hyphenate-limit-chars` allows. See "Text round" below.
- Snap events (`snapevent.html`): `scrollsnapchange` when a box that snaps rests at
  another element than before, `scrollsnapchanging` while a scroll is on its way
  there, both as a `SnapEvent`; and `scroll-initial-target`, by which a box begins
  scrolled to an element in it.
- `accent-color` (`accent1.html`): checked checkboxes and radio buttons, sliders and
  progress bars are of the colour the page names. Masks in the box that `mask-clip`
  and `mask-origin` name (`mask2.html`).
- Masks of anything: an element with all that is in it is masked by pictures and by
  gradients that fade, also several of them (`maskgroup1.html` with
  `kwebt/maskgroup.py`).
- `caret-animation` (`caret2.html` with `kwebt/caret.py`, in a window that has the
  focus): the text cursor blinks, and with `manual` it does not. `text-size-adjust`
  and `dynamic-range-limit` are read (`small1.html`).
- `text-autospace` (`autospace1.html`; it needs a font with ideographs, Noto Sans CJK
  here): with `normal` an ideograph is set an eighth of its width apart from a
  letter or digit of other writing beside it, also across elements and fonts.
- `object-view-box` (`viewbox1.html` with `kwebt/viewbox.py`): a part of a picture
  shown as if it were all of it: the element is as large as the part, and
  `object-fit` fits the part.
- `background-attachment: local` (`bglocal.html` with `kwebt/bglocal.py`): a
  background layer that scrolls with what is in its box, as the "scroll shadows" of
  many pages are made.
- `resize` (`resize1.html` with `kwebt/resize.py`): a text area, and any box that
  scrolls what is in it and has the property, has a grip in its corner by which the
  user drags it larger and smaller.
- The CSS Custom Highlight API (`highlight1.html` with `kwebt/highlightshot.py`,
  which reads the colours out of the picture): `CSS.highlights`, `Highlight` and
  `::highlight(name)`: text marked by ranges is drawn with the background and the
  text colour its highlight has, across elements, by priority, and anew when a range
  moves or a highlight goes.
- `reading-flow` and `reading-order` (`readflow.html` with `kwebt/readflow.py`): the
  Tab key goes through what is in a flex or grid container in the order that is seen,
  or the one the page gives.
- Ruby (`ruby1.html`): `<ruby>` with its `<rt>` annotations over or under their
  bases, pair by pair, also as a block and when a page makes one of other elements.
- `if()` in values (`if1.html`): one of several values by conditions on the media
  (`media()`), on what is read (`supports()`) and on the element's custom properties
  (`style()`), in any property and in custom properties.
- Dropped capitals (`initial1.html` with `kwebt/initial.py`): `p::first-letter {
  initial-letter: 3 }` makes the first letter as tall as three lines, its top at the
  tops of the first line's capitals and its foot on the third line's baseline, with
  the lines beside it; `initial-letter: 3 1` (or `raise`) stands it on the first
  line.
- First lines (`firstline1.html`, `firstline2.html`, `firstline3.html` with
  `kwebt/firstline.py`): `p::first-line { font-size: 28px; color: … }` sets the first
  line of a block in its own font, colour, spacing, case, background and text
  decoration; fewer or more words are on that line then, and the text goes on in the
  block's style on the next. Also beside a dropped capital and floats, with
  `text-align`, `line-clamp`, columns and `text-wrap: balance`, for list items,
  table cells and inline blocks, and after changes by scripts.
- Scroll markers and scroll buttons (`scrollmarker1.html`, `scrollmarker3.html`, and
  `kwebt/scrollmarker.py` with `scrollmarker2.html` for clicks and keys): a scroll
  container with `scroll-marker-group: after` gets a group of markers after it, one
  for each element in it that has a `::scroll-marker` with content; the marker of
  the element the box is scrolled to is `:target-current`; a click on a marker, or
  Enter with the focus on it, scrolls to its element. `::scroll-button(right) {
  content: "→" }` gives the box a button that scrolls it by a page, disabled at the
  end. So a carousel with dots and arrows needs no script. With
  `scroll-target-group: auto` the links of a table of contents are markers.
- Font palettes (`palette1.html` with `kwebt/palette.py`, and `kwebt/mkcolr.py`,
  which makes the test font): the glyphs of a font of coloured layers are drawn in
  their colours, those of the palette that `font-palette` names: the font's first,
  its `light` or `dark` one, one that an `@font-palette-values` rule makes with
  `base-palette` and `override-colors`, or two mixed by `palette-mix()`.
- Animations and transitions of a style sheet as objects (`cssanim1.html`):
  `element.getAnimations()` and `document.getAnimations()` list them as
  `CSSAnimation` and `CSSTransition`, so that a script can wait for them
  (`await Promise.all(el.getAnimations().map(a => a.finished))`), cancel them, put
  them at their end, or pause and play an animation.
- Filters of SVG (`svgfilter1.html` with `kwebt/svgfilter.py`): `filter: url(#id)`
  and `backdrop-filter: url(#id)` draw a box through a `<filter>` element of the
  document: blurs, offsets, floods, colour matrices, blends, composites, merges,
  drop shadows and morphology, each from the pictures it names (`in`, `result`,
  `SourceGraphic`, `SourceAlpha`), in linear light unless the filter says sRGB, also
  with filter functions of CSS before and after it, and anew when a script changes
  the filter.
- `calc-size()` and `interpolate-size` (`calcsize1.html`, `calcsize2.html`): a size
  worked out from another that only the layout knows (`width: calc-size(auto, size -
  100px)`, `height: calc-size(max-content, size / 2)`), in the size properties and
  `flex-basis`; and with `interpolate-size: allow-keywords` a size is animated to
  and from `auto` and the sizes of the content, by transitions, keyframes and
  animations made by script (a box that opens to the height of what is in it).
- `appearance` (`appearance1.html`): with `none` (also as `-webkit-appearance`) a
  check box or radio button is an empty box of its size, with no border, tick or
  bullet, for the page to draw, with `::before` and `::after` of its own.
- Motion along a shape of SVG (`motion2.html`): `offset-path: url(#shape)` moves a
  box along a `<path>`, `<circle>`, `<rect>` or another shape of the document, and
  follows when the shape changes.
- `field-sizing: content` (`fieldsize1.html`): a text field or text area is as large
  as what is in it, and grows and shrinks with it; `size`, `cols` and `rows` do
  not count then, a width or height of the page's style still does.
- Functions of a page's own (`function1.html`): `@function --name(--a <length>: 5px)
  returns <length> { --local: …; result: …; }`, called as `--name(…)` wherever a
  value is written. Parameters with kinds and defaults, local variables, the result,
  `@media` and `@supports` in the function, calls within calls; a function sees the
  custom properties of the element and of a function that calls it. The rules are
  objects to scripts (`CSSFunctionRule`, `CSSFunctionDeclarations`).
- Shapes (`shapes1.html`, `shapes2.html` for a picture that comes late, both over
  HTTP; `shapes3.html` for `path()`): the lines beside a float follow
  its `shape-outside` (a circle, an ellipse, a polygon, an inset box, one of its
  boxes with its round corners, or what is not transparent of a picture, by
  `shape-image-threshold`), widened by `shape-margin`.
- Formulas (`mathml1.html`): MathML is laid out. Fractions, roots, sub- and
  superscripts, limits under and over a sum, scripts before a base, matrices, spaces
  and padded boxes; fences, braces and root signs grow with what they are around, in
  the larger forms and from the pieces that the math font has for it. The distances
  are the math font's own (its OpenType MATH table). In Servo a formula was a line of
  text: a fraction was its numerator followed by its denominator.
- Motion path (`motion1.html`): a box is put on a point of its `offset-path` (a
  `path()`, a `ray()`, a circle, an ellipse, a rectangle, a polygon, or the edge of
  a box) by `offset-distance`, turned with the path by `offset-rotate`, about its
  `offset-anchor`; an animation of the distance moves it along.
- Font properties (`fonts1.html`, served over HTTP by `kwebt/shotpage.py`, since web
  fonts do not load from `file:`; `kwebt/motionfonts.py` shows both pages in a Kite
  tab): the values of `font-variant-caps` with a font's own small capitals or made-up
  ones, `font-synthesis`, a slanted face made of an upright one, `font-size-adjust`,
  `size-adjust` of `@font-face`, `font-variant-emoji`, and the events of
  `document.fonts`.
- Anchor positioning (`anchor1.html` to `anchor4.html`, and `kwebt/anchor.py` for the
  mouse wheel in a Kite tab): a positioned box that is placed and sized by another
  box, with no script. A menu under its button (`position-area: bottom`), a tooltip
  that goes above when there is no room below (`position-try-fallbacks: flip-block`),
  a note beside the paragraph it belongs to (`top: anchor(--p top)`). The box
  follows its anchor when either scrolls, and is hidden while the anchor is
  scrolled out of sight.
- View transitions within a page (`vt.html`, `vt2.html`, `vt3.html`; `vt4.html` and
  `vt5.html` for a page's own styling; `kwebt/vt.py` for one in a Kite tab): a page
  that changes what it shows through `document.startViewTransition()` has the change
  drawn as a going-over. By default the old page fades into the new one, and what
  has the same `view-transition-name` before and after moves and grows from where
  it was to where it is. A page gives it another look with rules for the
  transition's pseudo-elements (`::view-transition-old(root) { animation: … }`,
  `::view-transition-group(*.card) { animation-duration: … }`), with
  `:active-view-transition-type()`, or from a script
  (`root.animate(…, { pseudoElement: "::view-transition-new(root)" })`, the way a
  new theme opens from a point as a circle). Groups can be within groups
  (`view-transition-group`; `vtnest.html` with `kwebt/vtnest.py`): the group of a
  named element in a card moves with the card's, and can be cut off at its edge
  (`::view-transition-group-children(card) { overflow: clip }`).
  (`KWEB_VIEW_TRANSITION_MS` in the environment gives the default animation another
  length than its 250 ms, for a test that looks at one half way.)
- Scroll-driven animations (`scrolldriven.html`): an animation that goes with how far
  a box is scrolled, or with an element's way through the view, and back when
  scrolled back (a reading progress bar, things that fade in as they come into
  view), with no script. Nothing runs while nothing scrolls.
- The CSS Typed Object Model (`typedom.html`): values as objects one can reckon with
  (`CSS.px(5).add(CSS.em(1))`, `el.attributeStyleMap.set("width", CSS.px(10))`,
  `el.computedStyleMap().get("transform").toMatrix()`).
- `1lh` is the height of a line also where no `line-height` is set (`lh2.html`; it
  was 0), `Animation.commitStyles()`, the `pagereveal` event, `window.viewport`.
- `viewBox` of an `<svg>`, a `<symbol>` and a `<pattern>` as an object
  (`viewbox.html`): `svg.viewBox.baseVal` is a rectangle that is read from the
  attribute and writes it. browserscore.dev makes its tab icon with it.
- A flex container's own width is worked out as Chrome and Firefox do it (the
  standard's "Web-compatible" algorithm; `flexmin.html`), and a `console.log` of a
  large object is cut short: the two things that kept browserscore.dev from working.
- Numbered lists are numbered (`ol.html`): `start`, `reversed`, an item's `value`, and
  the list's `type` or `list-style-type` (decimal, letters, Roman numerals and more),
  also after a script changes the list. Servo gives every item the number 0.
- Scroll bars for the page: a handle of Kite's own over the page, as the overlay scroll
  bars of QtWebEngine's pages (shows on scrolling or at the edge, widens under the
  pointer, can be dragged, goes when idle; stays with "Overlay scrollbars" off). The
  page says where it is scrolled to through a script in Kite's world
  (`js/kweb_scroll.js`). What scrolls inside a page has one of its own, drawn by Kite as well.
- The mouse wheel moves the page in an eased glide, a notch over about a fifth of a
  second ("Smooth scrolling" in Settings, as for QtWebEngine). `kwebt/scroll.py`.
  A notch moves it as far as with QtWebEngine: the system's three lines of 20 px, or
  the distance set under "Mouse wheel" in Settings. (Since Qt 6.12 a wheel's event
  on Wayland also says a distance in pixels, of one line a notch; a touchpad is told
  from a wheel by other signs, see `kiteWheelIsNotches` in `bootstrap.cpp`.)
- A touchpad moves the page as far as with QtWebEngine, too, times what "Touchpad" in
  Settings says. Until 2026-12-27 kweb took the event's distance in pixels, and QtWebEngine
  its angle, which Qt makes twelve times as large on Wayland: the same fingers scrolled
  kweb a sixth as far (issue #10; `kiteTouchpadPixels` in `bootstrap.cpp`,
  `wl/padscroll.sh`).
- A touch screen: Kite's view hands the fingers to the engine as they are
  (`KwebView::touchEvent`), where before Qt made a mouse of them and a finger drawn
  over a page selected text. A finger pans the page or the box under it and two
  zoom it, as far as `touch-action` lets them; the page is told (touch events); a
  tap is a click. A finger that has come to rest before it is lifted throws
  nothing (Servo kept the speed of the last moves, however long ago they were).
  `touch1.html` with `kwebt/touch.py`, on the headless Wayland compositor, where
  fingers can be injected; no real touch screen was tried.
- Finding what is under the pointer no longer goes through every box of a page
  (`hittest1.html`; `kwebt/scrollcpu.py` shows which threads work while a page is
  scrolled). Servo asks this for every move of the pointer and every notch of the
  wheel, and scrolls only once it has the answer, so a long page with many boxes
  (browserscore.dev) scrolled in jerks: the script thread was at 70 % of a core while
  it was scrolled, and is at about 10 % now.
- The wheel scrolls a page at once (`wheelcancel.html` with `kwebt/wheelcancel.py`).
  Servo held every turn of the wheel until the page's script had seen the event, in
  case it cancels the scroll, so a page whose script is at work scrolled late. Only a
  listener that is not passive can cancel, and it is waited for over the element that
  has it (a map, a terminal, a scroller of its own) or, if the window or the document
  has it, over all of that document. Anywhere else the renderer scrolls right away and
  the page is told of the event as before. `wheelboxes1.html` with
  `kwebt/wheelboxes.py` turns the wheel over fifteen kinds of boxes.
- A scroll a page asks to be smooth is (`scroll-behavior`, `scrollTo({behavior:
  "smooth"})`; the same setting switches it), and scrolls come to rest where a page's
  scroll snap says, by the wheel too (`kwebt/snap.py`). Kite's scroll handle takes the
  page's `scrollbar-width` and `scrollbar-color`.
- `element.animate()` animates. In Servo it is there and does nothing.
- `Range.getClientRects()` on text, which editors measure characters with (CodeMirror
  in Speedometer's editor test failed without).
- Where a context menu or the list of a `<select>` is: the engine tells the place in
  pixels of the device from the corner of the view, as the type of the value says.
  Servo told it in CSS pixels from the corner of the element's frame, so that on a
  scaled screen, or with the page zoomed, or in a frame, the place was another than
  where the click was: "Inspect Element" looked up the element at the wrong place
  (often a neighbour or what is around it), and a list opened beside its field.
  Frames of the same site are passed through; what is in a frame of another site is
  still placed from that frame's corner. `kwebt/inspect2.py` (several inspections in
  one go, with `SCALE=1.25`), `kwebt/selectat.py`, `site/inspect1.html` and
  `site/inspect3.html`; `kwebt/scaled.py` shows any page in either engine with Kite
  really scaled (`QT_SCALE_FACTOR`; the Wayland harness's `KW_SCALE` does not scale
  Kite).
- On a screen that is scaled (one and a quarter of its pixels to one of the page's),
  everything is put on whole pixels of the screen. Servo gives the renderer a view's
  transform (the screen's scale, the page zoom, a pinch zoom) as a value that may
  change, and the renderer takes such a transform for none when it puts things on
  whole pixels: boxes were put on whole pixels of the page and then moved to the
  next pixel of the screen, a clip with round corners was not moved, and a round
  picture lost a sliver to a straight edge at a side (Reddit's avatars, at the left
  and top). The transform is given as the fixed thing it is (kweb's pinch zoom, which came
  later, moves the picture as a whole). The screenshot tool takes the scale as `KWEB_SCALE`.
- Inline SVG, where the drawing is made by a renderer that is handed the element as
  text:
  - An `<svg>` cuts its drawing at its box (the rule of the UA style sheet that
    Servo lacked), and with `overflow: visible` it does not: the picture is made as
    much larger as the drawing reaches.
  - Where a shape is and how large can be said in CSS (`circle { r: calc(...) }`,
    `cx`, `cy`, `rx`, `ry`, `x`, `y`, `width`, `height`): browserscore.dev sizes the
    rings of its scores so, and without it they were larger than their boxes.
  - Text: a font weight between the hundreds (650) is the nearest hundred, where the
    renderer took it for no weight; `dominant-baseline`, `letter-spacing` and
    `word-spacing` are carried.
  - An `<image>` shows a picture from the network (the head in an avatar of
    Reddit's): it is asked of the page's image cache and written into the copy.
  - A `style` attribute with `var()` or `calc()` no longer has the renderer give up
    on the whole attribute.
- A character that none of Servo's listed fallback fonts has is looked for with
  fontconfig: "﹪" (U+FE6A, in the CJK fonts) was an empty box.
  `kwebt/svgink.py` checks all of this, with `site/svgink1.html` and
  `site/round3.html`.
- **Buttons that flickered while one typed** (2026-12-26, GitHub's text
  boxes for one). Many pages make a button,
  or the icon in it, anew with each letter. Five things of kweb's own showed then:
  - *An icon made anew was gone for 17 to 60 ms.* An inline `<svg>` is drawn from a copy:
    layout meets the element, script writes the copy, the image cache parses and draws it on
    another thread, and the next frame has it. Until then a new element's place was empty.
    Now a display list waits for the copy of an `<svg>` nothing was drawn of yet, the picture
    of a small one (up to 128 pixels and 16 KB, without text, pictures or filters) is made
    on the spot, for 3 ms at a time at most and an eighth of the time in the long run, and the
    page is laid out again within the same frame. The pictures given up last (64, 2 MB)
    are kept for the next element like them, and keys for pictures are asked of the renderer
    before the last one is used up. An icon that changes its colour with its button does so
    in the same frame too.
  - *A scroll by script drew the page in the middle of the script.* Setting `scrollTop` (a
    field that grows, a chat that stays at its end) made a display list and asked for a frame
    at once, with what the script had changed so far: an icon taken out and not yet back, or
    what its `requestAnimationFrame` was still to do. The scroll now goes with the next update
    of the rendering (`scrolled_by_script`), as the specification has it; a script that asks gets
    the new place at once, as before.
  - *The caret blinked on through typing:* a letter that came in its dark half showed no
    caret. It is seen when it moves, and its blinking begins anew, as in Firefox.
  - *What is in a `display: -webkit-box` without `-webkit-line-clamp` stayed as it was laid
    out first:* the box around its text (`inline_content_of_old_box`) is no element's, and was
    passed over when something in it changed. An `<svg>` or `<img>` whose picture came
    later was never seen (the icon of a pinned issue in GitHub's list). `site/oldboxpic1.html`.
  - *A drawing whose script put a part into it, or took one out, was gone until the picture of
    the new copy was made,* for 14 to 37 ms each time ("Triad consensus" on
    ff.bio/ui/evangelion, three times a second). It shows the picture it has until then, as it
    did already when something deeper in it changed. `site/typeflick/drawing.html`.

  Also, the copy of an `<svg>` with a `var()` left in it was styled a second time, without the
  page's variables. What flashes in Firefox as well does here: a button that is disabled in
  `input` and enabled again in `requestAnimationFrame` fades in with each letter
  (`site/typeflick/between.html`).
  `kwebt/typeflick.py`: 52 things a page may do with each letter, none of which may show in
  any frame, and the caret. `shot` says which boxes of the picture look other than in the
  frame before (`KWEB_WATCH`). `target/kite-test/flicker` records every frame of the real
  Kite, or of Firefox, on a virtual screen of 144 Hz (`rec.sh`), and says what changed in
  each (`framerec.py`); `cost.py` counts what a letter costs.
- Form controls are sized and set as in Chromium (looked at on krautchan.org/b, whose
  posting form looked unlike QtWebEngine's):
  - Their text is Arial (fontconfig's stand-in for it) at 13.33px, whatever the
    page's font size; a text area's is monospace. Servo had 0.8333em of the parent's
    (11px on a page set in 10pt) and sans-serif everywhere.
  - A text field of `size` characters is as wide as Chromium makes it, by the
    font's own average character width and bounding box; a text area of `cols` has
    room for a scroll bar and `rows` lines of its own line height. Servo took half
    the font size for a character: fields were two thirds as wide.
  - `size` is only for text, search, URL, telephone, e-mail and password fields. A
    number field is as wide as its `min` and `max` need (with room for spin
    buttons), else as a field of 20; Servo made `<input type=number size=1>` one
    character wide.
  - A field's width is that of its content also with `box-sizing: border-box` (a
    search field's).
  - A text field's baseline is that of its text and a check box's is the bottom of
    its border box: a field sat on the line with its bottom edge (a button beside it
    was 5px lower) and a line with a check box was 3px too high, because the UA
    style sheet's `overflow: hidden` made them scroll containers.
  - A `<select>` is as wide as its widest option, not as the chosen one.
  - Buttons have Chromium's padding (1px 6px) and colours (`ButtonFace` #efefef,
    `ButtonBorder` #767676); check boxes and radio buttons are 13px with Chromium's
    margins.
  - A number field has spin buttons: an arrow up and an arrow down at its end, 15px
    wide as Chromium's. A press on one, or ArrowUp and ArrowDown in the field, steps
    the value as `stepUp()` and `stepDown()` do (by `step`, within `min` and `max`;
    an empty field starts from 0), with `input` and `change` events; not in a field
    that is disabled or read-only. They are always shown, as in Firefox (Chromium
    shows them while the pointer is over the field), and do not repeat while held.
    `appearance: textfield` takes them away, also as `-moz-appearance`, which is read as
    another name for `appearance` as in Firefox; no other value does, nor does `none`.
    `kwebt/spin.py` clicks them on `site/spin1.html`.
  What is left: Chromium lays text fields and buttons out with 2px borders that it
  paints as 1px; kweb's are 1px, so an unstyled field is 2px smaller each way. A
  `<select size=3>` is still a drop-down, not a list. `kwebt/fields.py` checks this
  against QtWebEngine's numbers (`site/fields1.html`, `fields3.html`,
  `fields4.html`).
- Three faults of Servo's that Reddit showed, put right. A line that is cut with
  an ellipsis (`text-overflow: ellipsis`) took the white space at its end for content
  that was too long: a box that just fitted, with a space or the markup's line break
  after it, was taken away for an ellipsis that had no text to stand in, so the names
  of those who comment were not there. And an empty flex container with a `gap` was
  one gap narrower than nothing, which took that much from the row it stood in and
  cut the last letter of the text beside it ("11h ag"). `site/linefix1.html`.
  The third is in what is drawn as selected: a selection that is one place inside an
  element, where the child at that place is in no slot of the element's shadow tree
  (the white space between a shadow host's children), marked all that is in the
  element as selected. A click on a post leaves such a place behind, in the element
  that holds the whole page, when Reddit puts the post's page into it: the whole
  page was drawn as selected. `kwebt/selinside.py`.
- Text is set as in other browsers on Linux. A font family that the system does not
  have is drawn in the family that the system's fontconfig has stand for it: Arial
  in Liberation Sans, Helvetica in Nimbus Sans, Times New Roman in Liberation Serif
  on most systems (Servo went on to the page's next family, which for a page that
  asks for "arial, helvetica, sans-serif" was the font for everything: other letter
  shapes, other widths). And glyphs keep the widths their outlines have and are
  drawn where they fall, to a quarter of a pixel: Servo rounded every advance to a
  whole pixel and drew every glyph at a whole pixel, which on a screen scaled by
  1.25 made text 3 % narrower than in Chromium, with uneven gaps. Looked at with
  `site/crisp1.html` on the headless KWin at a scale of 1.25 (`wl/go-scale.sh`),
  beside QtWebEngine; `kwebt/fontsub.py` checks the families against `fc-match`.
  Letters are drawn whole, with accents that are higher than the font says it is
  (`kwebt/textbounds.py`).
- `focus()` on the element that has the focus already does nothing, as in other
  browsers. In Servo it laid the whole page out and scrolled to the element each
  time, which an app that calls it after every change it draws paid for at every
  change. And a check box or radio button is no longer given an inner tree with an
  empty text in it (`inputtree1.html`). Both were found with Speedometer 3.1's jQuery
  test, which takes half the time with them: see "Speed" below.
- The Navigation API (`window.navigation`): `entries()`, `currentEntry`,
  `canGoBack`/`canGoForward`, `navigate()`, `reload()`, `back()`, `forward()`,
  `traverseTo()`, `updateCurrentEntry()`, `transition`; the `navigate` event with
  `intercept()` and `scroll()`, and `navigatesuccess`, `navigateerror`,
  `currententrychange` and an entry's `dispose`. `navigate` is fired for links,
  forms, `location`, `pushState()`/`replaceState()`, fragment navigations and
  traversals within the document; a listener that intercepts one carries it out in
  the document (the URL and history change as with `pushState()`), and its handlers'
  promises settle `finished`. Single-page sites route with it where it is there: Reddit
  went back to the previous address without showing the page, because without it
  Reddit loads a polyfill, and a race in its loader applies that twice, which makes
  the polyfill ignore every `popstate`. As other browsers do it in what the page can
  see: `kwebt/navapi.py` runs `site/navapi1.html`, 29 checks that QtWebEngine passes
  with the same order of events. What differs: the entries are those of the document
  (the one it was loaded into and those it made), not earlier same-origin documents of
  the tab; `navigation.activation` is not there; `focusReset` and `scroll` options
  are taken as their defaults (a push or replace scrolls to the top or to the fragment
  when its handlers are done; a traversal does not restore the scroll position).
  A document loaded again for one of the entries an earlier document made with
  `pushState()` (it had been let go of from the pages kept for Back, or was
  reloaded) has those entries too, as in the spec where they share the document
  state, and gets back its entry's `history.state` (2026-12-13: on GitHub,
  logged in, and now and then on Reddit, Back changed the address and not the page).
  Before, Back from there to another of those entries fired nothing in the document:
  the app's router, listening for `navigate`, never heard of it. The document asks the
  constellation for them (`SameDocumentEntries`). `popstate` is now fired whenever a
  traversal changes the entry, as the spec says, not only when the state differs.
  `kwebt/spaback.py` (an app routed with the Navigation API: in-page step, two full
  loads, Back three times; `qt` for QtWebEngine, which does the same).
- Navigation Timing (2026-12-04): `performance.measure()` from a mark named after a
  time of `performance.timing` threw "fetchStart hasn't been implemented" for
  `fetchStart`, `domainLookupStart`/`End`, `connectStart`/`End`, `requestStart`,
  `responseStart` and `domLoading` (Reddit does that, and its promise failed). Those are
  read now, and `performance.timing` gives them too: its network times and
  `navigationStart` were all 0, kept in fields nothing set. Two faults behind it in
  Servo's network code: `responseStart` was never set for any fetch (a TODO), and a
  navigation that the browser began (with no page that asked for it) failed the
  `Timing-Allow-Origin` check, which blanked the document's request, connection and
  response times; Fetch keeps a navigation's full timing whatever that check gives. A
  step that did not happen (a connection kept open) takes the time of the step before.
  `kwebt/perftiming.py` serves `site/perftiming1.html` over HTTP and wants
  QtWebEngine's report: which names `measure()` takes, and the times non-zero and in
  order.
- Tiled pictures have no seams on a scaled screen (2026-12-04, krautchan.org/b at
  125 %: a 1700 px picture tiled at 850 px showed a line where the tiles met).
  WebRender gives a picture over 512 px mipmaps, and its repeat shader wraps the
  picture's coordinate with `fract()`. Where the wrap fell inside a 2×2 block of
  pixels, the GPU took the jump for a huge change of scale and sampled the smallest
  level: two rows or columns of the picture's average colour. At scale 1 the tile
  edges fell between blocks. The shader now samples with the gradients of the
  coordinate before it wraps (`textureGrad`), the first change kweb makes to WebRender.
  `kwebt/tileseam.py` renders `site/tileseam1.html` at 125 % and 150 % and looks for
  pixel lines without any change in the tiled areas. Border images use another shader
  and showed no seam.
- The media controls (2026-12-04) are made anew, and their sliders work. Servo's
  tracker had no listener at all, so dragging it did nothing. The volume slider was a
  range element in the `<video>`'s shadow tree, and Servo gave an event's built-in
  handling to its target after retargeting, the outermost shadow host. So a range or
  text field in any shadow tree (also a page's web component) never got its pointer
  events. That handling now goes to the element the event was fired at, moved out only
  of a form control's own inner tree. The new controls: a bar that fades in over the
  bottom of a video, with the tracker across its width (time under the pointer, seeks
  while dragged) above the buttons; a volume slider that opens beside its button; SVG
  icons; a large play button while paused; a spinner when the wait lasts; a click on
  the picture plays or pauses, a double click goes full screen; the bar and the pointer
  hide while it plays. An `<audio>` is one rounded bar. A video or a sound opened by
  itself gets a dark page with the player in its middle. On the way: playing again
  after the end waited for ever. The player was paused at its end, and GStreamer's
  player, paused after the end of a stream, goes back to the start, so the element was
  no longer ended and nothing fed the restarted pipeline. The player now counts as paused
  at its end, a seek from there pauses GStreamer first, and the ready state rises again
  once it plays. `kwebt/mediactl.py` drags and clicks it all in Kite, with Replay, the
  `<audio>`, a range in a page's shadow tree and a `.webm` opened by itself. A seek
  sets the player going again if the element plays, or a looping video stood still at
  its start.
- A video keeps its controls wherever a page puts it (2026-12-29: the videos in READMEs on
  GitHub had none, so nothing could start them). The controls are a script in the element's shadow
  tree. It was handed that tree under a name that was forgotten whenever the element was taken out
  of anything, even of the fragment the page had built it in: put into the page after that, its
  script failed. One that was moved while it showed them, or taken out and put back, lost them for
  good, and one from a `DOMParser`'s document never had any, as the script counted as started
  there. Now the name stays until the script has run, and the element tells its controls when it
  leaves a page and when it is in one again (`tell_controls_where_they_are`). On the way: a video
  copied from a `<template>` did not load at all, as its address was read against the template's
  own document, "about:blank". `kwebt/videomoved.py` puts a video into a page in 26 ways and looks
  at each picture; what loads and what doesn't is as in Firefox.
- Closing a tab stops its sound (2026-12-04: a YouTube tab's sound played on after it
  was closed). A page's pipeline exit runs no unloading steps, and the players play on
  threads of their own; they stopped only when the element was collected with the
  page's script runtime, which a tab opened from another page of the same site shares
  with its opener. The exit now stops the document's media elements: those that play
  (also sounds a script made) and those in its tree. `kwebt/mediaclose.py` sends the
  sound to a file and closes such a tab, for a plain video and one through Media Source
  Extensions.
- A closed tab's memory goes back to the system (2026-12-05). A page opened from
  another page of the same site shares its script thread, and its window stayed until
  the garbage collector next ran, which waits for script to allocate enough: an idle
  opener never let that happen, and a closed page holding 300 MB of script data kept
  about 440 MB. Five seconds after the last page on a thread exits (not a frame: ads
  come and go), the thread now collects and has glibc give back the free memory of its
  heap; a thread that ends with its last page does the same, or the memory the page
  freed stayed in the process. Servo kept 20 pages back and forward per tab alive for
  Back, each with all its memory; Kite keeps 3 ("engine.kwebBackForwardPages", Settings
  → Web Engine, read when Kite starts), and going further back loads the page again.
  `kwebt/closemem.py`: a tab of the same site closed, one of another site closed, and
  the page left with none kept, each back to within a few MB of before.
- An image opened by itself is centred on a dark page and shrunk to fit the window when
  larger, with the zoom-in cursor; a click shows it at full size with the point clicked
  kept under the pointer, another fits it again, and the title gives its size
  ("name.png (3000×2000)"), as in other browsers (2026-12-05; it was shown at full size
  from the top left). The page is the user agent's (`resources/image-document.html` in
  `servo-script`), so neither its style and script nor the image itself are held to the
  image's Content-Security-Policy, which image hosts often send as `default-src
  'none'`; neither are the style and script of a widget's tree, such as a media
  element's controls. `kwebt/imagedoc.py` serves its pictures with such a policy.
- CSS cursors Qt has no shape for (`zoom-in`, `zoom-out`, `context-menu`, `cell`,
  `vertical-text`) come from the cursor theme (2026-12-05: krautchan.org's thumbnails,
  `cursor: zoom-in`, showed the arrow): Kite reads the theme's Xcursor file (theme and
  size from XCURSOR_THEME and XCURSOR_SIZE, else Plasma's settings, else
  breeze_cursors), following the themes it inherits from, at the screen's scale. With
  no theme to have one, a zoom cursor is the pointing hand. `kwebt/imagedoc.py` reads
  the cursor shown.
- A short transition starts with its first frame (2026-12-05: DuckDuckGo's image results
  grow by 5 % in 100 ms on hover, and in kweb jumped from the start to the end). The
  frame in which the hover restyle made the transition took 70 ms, and a transition
  started at the time of the style change was mostly over by the next frame. A
  transition or a style sheet's animation that runs by time is pending until the next
  animation frame and starts a frame before it, as in other browsers (which start one
  when its first frame is shown). `kwebt/hovertrans.py [slow]` samples the transform at
  every frame; `slow` makes the hover's frame 70 ms longer. Left: the first hover on a
  page that draws a shadow for the first time in the harness's software GL, where the
  painter takes 200 ms for that frame (its shader is made then).
- Pictures a page shows no more let go of their pixels (2026-12-05). A page kept every
  picture it had shown decoded until it closed, and WebRender shares those pixels:
  scrolling through 300 photos of 800×600 (`site/imgmem1.html`) grew Kite by about
  800 MB, QtWebEngine by 390 MB. Now a still picture of 256 KB or more, decoded, keeps
  the file it came from; the painter reports which pictures each page's display list
  draws (what is on the screen or near it, with culling), and while the pictures that
  nothing draws come to more than 96 MB the oldest are let go of and taken out of
  WebRender; the heap is trimmed after. A picture drawn again is decoded again in the
  background and shows a moment later; a canvas drawing one decodes it at once. The same
  scroll grows Kite by about 330 MB; DuckDuckGo's image results, scrolled through, by
  430 MB (QtWebEngine 570 MB). `kwebt/imgmem.py [lazy] [qt]` prints the memory and
  checks that a picture let go of draws the same into a canvas. Not done: pictures are
  still decoded as soon as they load, though a page may never show them.
- A tab in the background gives memory back (2026-12-07). After 30 s hidden, the
  pictures only hidden tabs draw are let go of whatever the budget (shown again, they are
  decoded and the painter builds a new scene, so they show a moment later: a frame drawn
  while they were missing had left them out), and a script thread whose pages are all in
  the background (hidden tabs, pages kept for Back) has a shrinking collection, which
  drops compiled code and the parser's and compilers' kept memory, as Firefox does for
  inactive tabs; the heap is trimmed twice after. `kwebset/hiddenpics.py`: 36 photos of
  800×600, malloc's memory in use falls by about 55 MB while hidden.
- The HTTP cache keeps 128 responses in memory (Servo: 5000; kweb had 512, about 20 MB
  with five sites) and the rest on disk, in the profile's `http-cache.sqlite3` (a
  container's in its own folder; none for private windows). Servo kept a cache on disk
  only where a preference named a file, which kweb never did: what left the memory
  cache was fetched again.
- A tab in the background runs its timers as Chromium does (2026-12-07): they wake at
  whole seconds, so many timers make one wake-up a second, and after five minutes hidden
  chains of timers (nested five deep, or intervals) wake once a minute. Not a page
  playing sound; not workers. Timers held back run at once when the tab is shown again.
  Servo's own throttling made each timer wait at least a second, apart.
  `kwebset/bgtimers.py`.
- A kweb tab keeps no QtWebEngine view (2026-12-07). Each tab had one, hidden, and
  QtWebEngine kept a renderer process for them (about 60 MB). The view is made when the
  tab shows a page QtWebEngine has to (Kite's own pages, extensions' pages, files) and
  let go of a few seconds after kweb takes the tab, once its page is quiet: let go of at
  once, a reply to a script call still on its way to it crashed Kite (QtWebEngine 6.10).
  `kwebset/lazyqt.py`.
- Saving works in kweb (2026-12-07). Save Page As: "HTML only" is the page's file as the
  site sent it (a download of kweb's); "complete" and a single MHTML file are the page as
  it is now, its DOM copied by a script in Kite's world with each resource's address
  marked, and its pictures, style sheets (with their own pictures and imports), scripts
  and icons fetched by Kite (`pagesave.rs`: through Kite's proxy, the page as referrer,
  kweb's user agent, no cookies; what can't be fetched keeps its web address) into a
  `<name>_files` folder or the MHTML file, shown in Downloads as QtWebEngine's are
  (`KwebPageSave.qml`). Save Link/Picture/Video As and Ctrl+S on a file shown in the
  tab save the address as a download of kweb's: the window goes there with the response
  marked to save (`__kwebAskToSave`, a function of the isolated world), as a link with
  `download` does, and the page stays; a `data:` picture Kite writes itself.
  `kwebset/saveas.py`, `site/saveas1.html`.
- In kweb mode QtWebEngine isn't started until something of its is wanted (2026-12-07):
  a tab showing a page only QtWebEngine shows (Kite's welcome page, extensions' pages,
  files), an extension's background page, popup or sidebar panel, an extension's
  options, saving a page's media, copying its cookies to kweb. Its profiles are made then
  (Main.qml `ensureQt`; their prototypes too: making one started its engine) and hooked
  up (bootstrap.cpp `kite_cpp_hook_main_profiles`). Until then there are none of its
  processes: about 60 MB. Clearing its cookies or cache meanwhile deletes its files. Kite's
  start page, the new tab page and an empty tab are kweb's there too (`kwebview.rs`
  `kite_page`; in private windows since 2026-12-29: the handlers are told which kind of window
  asks, `SchemeRequest::private`, so the private page has no sites of the history on it, and an
  extension that isn't allowed there serves nothing); kweb gives Kite's pages no origin of their own, so
  the start page takes an edit only with a secret of the run that its own links carry
  (`startpage::render_for_kweb`), shows the sites' icons in the page, and links by its
  full address (`kite:start` has an opaque path, and `?add=` relative to it is no
  address). A page refused by kweb's handlers (Kite's, an extension's) is a 403 page:
  as a network error Servo's parser panicked. Without kweb, QtWebEngine starts with Kite
  as before. `kwebset/lateqt.py`, `site/startedit1.html`.
- A start page of the user's own is kweb's too (GitHub issue #13, 2026-12-29), in private
  windows as well. One used where it is, is a `file:` page: what lies next to it is
  loaded, but no other file can be read and nothing stored. The copy Kite keeps is
  `kite:startpage/home/` to Kite and QtWebEngine, but `kite://startpage/home/` in kweb
  (WebTab.qml `asKiteSays`): with an opaque path nothing next to the page could be
  named from it. It is the only page of Kite's with an origin (`servo-url`'s origin.rs), so
  it has storage, modules and its own files as in QtWebEngine; no site shares that origin
  or a process with it (`theirs::site_of_origin`, `registered_domain_name`), and nobody
  else is served its files (`kwebview.rs` `start_page_file`). Neither kind is kept from what
  is on plain http, a router's page say (`prohibits_mixed_content`). Other files stay with
  QtWebEngine. An address in Settings without a scheme ("kde.org") was handed to
  QtWebEngine as it was; it is completed as the address bar does it (Main.qml
  `addressSet`). `kwebt/homekweb.py`, `kwebt/homefiles.py`.
- An IntersectionObserver in a frame that loses its box (`display: none`, as ad frames
  on mobile.de) no longer takes the page's script down, and a page whose script fails
  no longer takes Kite with it: its layout removed its fonts from WebRender while its
  last picture was still on the screen, and WebRender's next frame failed
  (`has_font`). `site/iohidden1.html`.
- `location.ancestorOrigins` no longer takes a page's script down (reCAPTCHA, 2026-12-07).
  Servo made the list only for documents a navigation's parser set up, and panicked when
  a page asked for it in any other (one whose parser was stopped before that, for one);
  the list is now made when it's first asked for. `site/ancestors1.html`.
- DuckDuckGo's image results are drawn at once (2026-12-05: only after a scroll). Its
  filter bar had a box of `height: 100%` as high as the window, and the results were
  below it: the page was laid out in quirks mode, set by a document that `DOMParser` made
  from markup without a doctype, which shares the window. Only the window's own document
  sets the mode now. `site/quirksleak1.html`.
- A page from a file or a `data:` page, or a sandboxed frame, with a frame in it no longer
  takes its script down: the frame's check of `frame-ancestors` panicked on the opaque
  origin.
- A video plays smoothly while its page's script is busy (2026-12-05: a YouTube video
  stuttered for its first seconds, while the page loaded). Each frame was drawn only
  after the page's next layout; now a frame of the size of the one before goes to the
  painter, which draws it at once, and no layout is needed for it at all.
  `kwebt/busyvideo.py` plays a video while the script is busy 900 ms of every second.
- Moving the pointer over DuckDuckGo's image results is light (2026-12-05: much of a
  processor, and lagging). Every change of `:hover` restyled the whole page, 2083
  elements: kweb's `:has()` restyled every element a `:has()` hangs on when any state
  changed, and the page has `body:has(.anomaly-modal__mask) …`. Only an element whose
  `:has()` has a pseudo-class in it is restyled for a change of state now (the
  `selectors` crate, patched, marks them). The resize observers no longer measure a target
  again while no reflow has laid boxes out since it was last of its size, and the
  intersection observers work out the containers that their targets share once per
  update. The longest frame of a fast sweep over the results went from 29 ms to 8 ms, the
  style work from 540 to 70 ms in two seconds (a debug build).
- browserscore.dev's rings are drawn as in other browsers (2026-12-05: filled black, and
  no red cross for a feature that fails). An inline SVG is drawn from a copy given to
  the SVG renderer as text: a custom property in the inline style of the `<svg>`
  (`--progress: 69.21`) made the renderer's CSS drop the whole attribute, with the
  `fill: none` after it, and it loads no other file for a `<use href="x.svg#x">`. Custom
  properties are left out of the copy now; the file of such a `<use>` is fetched once
  for the document (same origin only), and the element is copied into the drawing.
  `kwebt/svgring.py` (over HTTP: a page from a file fetches nothing for a `<use>`).
- Text in an inline SVG drawn after another one's keeps its fonts (2026-12-05:
  browserscore.dev's "67 ﹪" showed a box for the percent sign, and the rings further
  down no percentage at all). The renderer starts each picture with a font database of
  its own, and the font IDs looked up for one picture were kept and handed to the
  next, where they were no font or another one. The pictures of a page now share one
  database that only grows. `kwebt/svgpct.py`.
- An SVG picture whose style sheet the SVG renderer cannot read is styled by the
  engine first (2026-12-05: browserscore.dev's favicon, a ring, was a black disc, and
  SVG favicons did not show at all). The renderer's CSS reads no nested rules, `var()`,
  `calc()`, `color-mix()` or `@media`. Such a file (as an `<img>`, a CSS background or a
  favicon) is parsed as a document of its own, styled with its own sheets in a viewport
  of its own size (16 px for a favicon, as other browsers draw a tab's icon), and given
  to the renderer with the computed styles written in. Other files are not touched. The
  page's icon is handed to Kite with plain colours now (Servo's are multiplied by
  alpha, and what was half see-through came out darker, PNG icons too).
  `kwebt/svgicon.py`; `shot` writes the page's icon to the file in `KWEB_FAVICON`.
- Cloudflare Turnstile's "Verify you are human" box is drawn (2026-12-05: on Ecosia
  nothing was there to click). The widget lives in a shadow root and writes its style
  sheet anew after the first styling; a changed `<style>` in a shadow root never reached
  layout, so the widget was drawn without its style. Now a sheet coming into or leaving
  a shadow root restyles it. `site/shadowstyle1.html`; for a look at the widget itself,
  `site/ts/turnstile1.html` over HTTP (Cloudflare's test keys).
- CSS animations and transitions of what is inside an inline `<svg>` run (2026-12-05:
  Turnstile's check mark never showed). They were cancelled after each layout, as the
  elements of an `<svg>` have no boxes of their own. Each step makes a new picture of
  the `<svg>`; the last one is drawn until the new one is done, and no newer one is
  started before then, so a spinner turns without blank frames and one off the screen
  costs little. `kwebt/svganim.py` (computed values and pixels), `kwebt/svgspin.py`
  (screenshots of a spinner, and the processor time).
- A `<g>`, `<path>`, `<polygon>` or `<use>` in an inline `<svg>` turns about its own box
  (`transform-box: fill-box`) (2026-12-05: such a transform was not drawn at all, only
  those of circles, ellipses, rects and lines, whose box is in their attributes). The
  copy is measured by the SVG renderer once for them. Text is not measured yet.
  `kwebt/svgbox.py`; `kwebt/svgspin.py` turns a `<g>`.
- Names in an `onclick="…"` attribute (2026-12-29, seen when Apple Pay's code is closed): looked
  up in the element, then its form, then the document. They were looked up the other way round,
  and as the JavaScript engine keeps one scope for each innermost object, which was the document
  then, every such handler of a page had the scope of the one that ran first: `onclick="showTab()"`,
  a method the page gave all elements, was called on another button, and `id`, `closest(…)` and
  `value` were another element's. `kwebt/onscope.py`, 59 answers as Firefox gives them.
- What a shape in an `<svg>` is turned about (2026-12-29: Apple Pay's code for a
  phone was garbled). `transform-origin` is an attribute too, and the drawing library reads it:
  where the style had an origin as well, which framer-motion writes beside it, the shape was
  moved by it twice, and the code's rings lay beside their place. The attribute now stands for
  the property as others do, the copy an `<svg>` is drawn from carries the finished transform
  and no origin, and the origin counts for the attribute `transform` as well, for what is drawn
  and for `getBoundingClientRect()`, `getCTM()` and the pointer. `kwebt/svgorigin.py`, 24
  drawings compared with Firefox's. For every element, `getComputedStyle` gives
  `transform-origin` and `perspective-origin` in pixels, as Firefox and Chromium do (it said
  `50% 50% 0px`): `kwebt/originvalue.py`. Not as there: the attribute `transform` of a shape
  isn't in its computed `transform`, and a `<use>` has no box for scripts.
- Icons drawn from a sprite, `<svg class="icon"><use href="#icon-heart-24"></svg>` sized
  by CSS and without a `viewBox` (2026-12-06, eBay: a corner of each icon showed, in a box
  of the right size, and its checkboxes were quarter circles). Such an `<svg>` is not
  scaled: its viewport is its content box, which is now written into the copy the
  renderer reads (the renderer made it 100 × 100). `<use xlink:href>` draws too, and an
  `<svg>` whose `<use>` refers to an id not yet in the document is drawn again when it
  comes (a sprite at the end of the page). `kwebt/sprite.py`.
- `clip-path: polygon()` with no area (`polygon(0 0, 0 0)`) hides the element (2026-12-06:
  eBay's buttons for screen readers, hidden so, were shown in its header). Part of
  `kwebt/sprite.py`.
- `text-overflow: ellipsis` counts the padding, border and margin of the inline boxes on
  the line (2026-12-06: eBay's related searches, links 15 px apart, were cut without
  "…"). `kwebt/ellipsispbm.py`.
- Page Down, Page Up and the space bar glide a page along instead of jumping (2026-12-06),
  with the smooth scroll that `scroll-behavior: smooth` has; another press while one is
  under way goes on from where it is going. Not with Kite's "Smooth scrolling" off.
  `kwebt/pagekeys.py`.
- Pages see the screen and the window: `screen.width`, `screen.availHeight`,
  `outerWidth`, `screenX` (2026-12-06: all were 0, as in a browser without a screen, which
  bot checks hold against a visitor). Kite tells kweb the screen the view is on and its
  window with the frame (`View::set_screen`) when the view starts and is resized; a view
  without them (`shot`) has a screen of its own size. And `navigator.webdriver` is there,
  `false`; `navigator.permissions`, `navigator.storage` and `crypto.subtle` too (Servo has
  them and left them off; `crypto.subtle` needs Servo's `subtlecrypto` feature).
- kweb names itself Firefox (2026-12-06; since 2026-12-17 it is "Kite's own" user agent in
  kweb, Settings → Web Engine, with "kweb, naming Servo" for Servo's own, in place of the
  "identify as Firefox" switch): a
  current Firefox's user agent (`kite_core::util::firefox_user_agent_now`: 161 in
  December 2026, one more every four weeks), `navigator` values that follow the user agent
  as each browser's do (`appVersion` "5.0 (X11)", `platform` "Linux x86_64", `productSub`,
  `vendor`; Chrome's for a Chrome user agent), Firefox's `oscpu` and `buildID`, and its
  requests' headers in Firefox's order with its `Priority` and
  `Upgrade-Insecure-Requests`. kweb runs Firefox's JavaScript engine, so this is the one
  name its behaviour agrees with; Servo's own ("Servo/0.9.0 Firefox/153.0") is a browser
  no site knows. Over HTTP/2 the `Cookie` header goes as one field per cookie, as
  Firefox's does (2026-12-08: sent whole, a Google login's cookies were more than
  Google's servers take in one field, and they closed the connection). The TLS
  handshake and the opening of HTTP/2 are Firefox 161's too (2026-12-08; sites' bot
  checks, Akamai's on mobile.de among them, compare them with the user agent): the same
  ClientHello field for field (JA3 and JA4 alike, `t13d1517h2_8daaf6152771_3cbfd9057e0d`
  to a named host), recorded side by side with `target/kite-test/tls/hello.py`, and the
  same SETTINGS, connection window, first stream (3), request priority, pseudo-header
  order and `te: trailers`. One thing differs on purpose: Firefox asks for delegated
  credentials with four schemes, kweb with only one no server makes them for, since
  rustls can't check one (a server that sent one would fail the handshake). Since
  2026-12-17 this follows each request's own user agent: servo-net keeps two HTTP
  clients, one written as Firefox's and one plain, each with its own connections, and
  takes the one that agrees with the request's `User-Agent` (a site's own included);
  h2 decides a connection's SETTINGS for the request that makes it
  (`kweb_firefox_scope`) and a request's priority, pseudo-header order and `te` by its
  own `User-Agent`; Firefox's header order is used only for Firefox. With Servo's own
  or another browser's user agent, rustls's and hyper's own handshake are used
  (`target/kite-test/tls/match.sh`; with a Chrome user agent nothing matches Firefox). Not alike yet: on HTTP/1.1 `Host` comes last (hyper adds it). Also from this work:
  `measureText` gives the font's box in whole pixels, client rectangles come in single
  precision as Firefox's do (`right - left` is `width` to the bit), and an element with a
  3D transform that puts part of it behind the viewer has client rectangles (it had none).
  Checked with BotD and CreepJS served locally, `target/kite-test/fpcheck` (`run.py
  <kweb|qt|firefox>`): BotD finds no bot; CreepJS headless 0 %, stealth 0 %, two "lies"
  left (a rotated box one bit off Firefox's, and the set of Window features of an older
  Firefox). Amazon.de still refuses a search after its homepage in kweb, and not in
  QtWebEngine.
- Found on Amazon (2026-12-06): a favicon's resource timing entry named the document, so
  every page with an icon seemed to fetch itself again (Amazon's metrics reported "Ajax
  request to same page detected"); a reload's navigation entry said "navigate"; and typing
  in a field fired `input` after `keyup`, and `keypress` without the character, so
  Amazon's search suggestions took no notice of what was typed. All fixed: the icon's
  entry names the icon, the type is "reload" or "back_forward", `input` comes before
  `keyup`, and `keypress` carries the character as Firefox's does. `kwebt/perfself.py`,
  `kwebt/keyevents.py`.
- `PublicKeyCredential` and `navigator.credentials` (2026-12-06), without an authenticator:
  the interface answers "no" (`isUserVerifyingPlatformAuthenticatorAvailable`,
  `isConditionalMediationAvailable`, every capability of `getClientCapabilities`), and
  `create()`/`get()` with `publicKey` are refused with `NotAllowedError`, as a browser does
  when the user turns the request down. `PasswordCredential`, Chrome's, is there only when
  the user agent doesn't name Firefox. Amazon's sign-in script failed without it. With it,
  one search of three on Amazon.de went through in kweb (Amazon's own script made the
  address); in the others Amazon's search script did not take over, the form was sent as
  it is and refused, after Amazon had answered some of the suggestions with 503 while the
  test typed (30 ms a key). `kwebt/webauthn.py`. Left: the TLS and HTTP/2 fingerprints.
- PDF documents (2026-12-06), with Mozilla's pdf.js viewer, as Firefox shows them. A
  response that is a PDF becomes a page of the user agent's in the PDF's own origin
  (Servo's `ServoParser::load_pdf_document`): pdf.js's viewer, whose files kweb serves at
  `kweb-pdfjs://<token>/` (`crates/kweb/src/pdf.rs`; the token is new each run, so a page
  cannot load them or find out it is in kweb by trying), and the response's body is given
  to it as a `blob:` address when it has all come (not fetched again, which a form's
  answer, a one-time link or a file could not give). The PDF response's
  Content-Security-Policy does not apply to the viewer's page; pdf.js's own does, with
  kweb's address allowed. pdf.js is fetched by `crates/kweb/pdfjs/prepare.sh` (the release
  and its checksum in `pdfjs.txt`; `servo-patches/prepare.sh` runs it) into
  third_party/pdfjs and embedded compressed by `crates/kweb/build.rs` (about 3 MB in the
  binary), which also patches the viewer, each change checked to apply: its storage
  (preferences, the place last read, signatures) is kept in memory, not in the site's
  `localStorage`; a `file` parameter in the PDF's address is not followed; kweb's options
  are set before it starts (its files, no PDF scripting, no printing of its own: Kite
  prints the PDF itself, no model download).
  Without third_party/pdfjs kweb builds without a viewer. Kite's "PDF documents: Show in
  the tab" turns it off (read when the engine starts). `navigator.pdfViewerEnabled` is
  then true and `navigator.plugins` and `mimeTypes` are the HTML standard's PDF viewer
  objects (CreepJS now finds kweb no more "like headless" than Firefox). Fixed on the way:
  a module script with a top-level `await` reported an uncaught `undefined` (pdf.js's
  worker ran on the page's thread), `measureText`'s font box and the text's own were
  swapped, and a `blob:` address of a document without an origin (a file) was blocked as
  mixed content. `kwebt/pdf.py` (in Kite, and a file in `shot`), `kwebt/plugins.py`.
- A PDF, a page or a picture in an `<embed>` (2026-12-06: an `<embed>` showed nothing):
  an iframe in its shadow tree shows its `src`, at the size of its `width` and `height`,
  and it fires `load`; a `type` that names something no frame shows (a plugin's) shows
  nothing. An `<object>` shows a PDF too (it counted as a type it does not show).
  `kwebt/pdfembed.py`. An `OffscreenCanvas`'s `font` is followed in a window, and since
  2026-12-23 in a worker (it was left at 10px; see "Fonts in workers").
  `kwebt/canvasmeasure.py`. `import()` of a `blob:` address works in pages and module
  workers (`kwebt/blobimport.py`; one that failed inside the PDF viewer was its policy).
- Tooltips (2026-12-06; kweb showed none, so a video title cut with an ellipsis could
  not be read whole). When the element under the pointer changes, Servo's script finds
  its advisory information (`crate::tooltips`): its `title`, or its nearest ancestor's,
  across shadow trees, an empty one meaning none; for SVG, a `<title>` child. Over a
  frame its own document tells it. kweb tells the view when the text changes
  (`Event::Tooltip`), and Kite shows it after 600 ms below the pointer, until the pointer
  moves to something else or leaves, or for ten seconds (`KwebPage.qml`). Since
  2026-12-23 a shape's own `<title>` in an `<svg>` counts too.
  `kwebt/tooltip.py` (in Kite), the texts in `shot` with `site/tooltip1.html`.
- IndexedDB's indexes (2026-12-29). Servo had the interface and nothing behind it: no index had
  anything in it, `IDBIndex` had no `get`, `getKey`, `getAll`, `getAllKeys` or `count`, its
  cursors went through the store by the store's own keys, and `unique` held nothing back. The
  database now works out the keys of a value itself, from the value as it is on disk
  (`structured_data/index_keys.rs` in `servo-constellation-traits`): where the value is put, for
  an index made when there are values already, and once for the databases of older profiles
  (`PRAGMA user_version`). What it reads there a page has written, and it reads it in Kite's own
  process, so it takes no length and no place for granted, has a limit to what it looks at, and
  goes through nothing by recursion but arrays in arrays, 64 deep. Searches are in
  `servo-storage`'s `indexeddb/engines/sqlite/indexes.rs`; a cursor gets one record a step (it
  got all of its range, with their values, at each). `kwebt/idbindex.py` compares 284 answers with
  Firefox's; where Firefox and the standard differ (`advance()` of a cursor that skips the same
  key) kweb does as the standard and Chromium. `crates/kweb/tests/index_keys.rs`.
  Missing: `getAllRecords()`, and options for `getAll()` and `getAllKeys()`.
- IndexedDB's transactions (2026-12-30). Each request was kept as it was answered: what a
  transaction had done stayed when it was aborted, and an upgrade that failed gave deleted stores
  back empty. A page's transaction that writes is now one of SQLite's
  (`indexeddb/engines/sqlite/writing.rs` in `servo-storage`), on a connection that is kept for it:
  `complete` comes once it is committed, and `abort`, with the reason, once it is undone; a single
  request that fails is undone alone (a savepoint). An upgrade's version is part of it. SQLite
  lets one write at a time, so a second transaction that writes waits, also if it has other stores;
  Firefox does the same. With that, what the standard says of connections: one closes when its
  transactions have ended, and what waits for that (another version, deleting the database) waits.
  - *Pages that go.* A page that is closed, or whose process crashes, loses what it had not
    committed, as in Firefox and Chromium, but not what it had called `commit()` for: that is
    done to its end. (The gate of a page process says when it has ended.) Before, such a
    transaction stood in the way of all others until Kite was started again.
  - *Pages kept for Back.* What they do with databases goes on, so that something written as a page
    is left is kept. One that others wait for (another version of a database it has open), or that
    goes on for a thousand requests, is given up, and Back loads it anew. That holds for its
    workers too, as in Chromium (`idbrestw`; in Firefox the others wait).
  - *On the disk.* A transaction is written without waiting for the disk, as in the other two
    browsers; with `durability: "strict"` it waits. On a full disk all of it fails with
    `QuotaExceededError`, and what it had taken of the disk is given back at once (SQLite's log
    keeps its size otherwise, until the database is closed). Sites can't write into the last
    32 MB of a disk: SQLite needs some of it to tidy up.
  - *Renamed stores.* A store's new name (`store.name = …` in an upgrade) was known to the page
    alone: the next request asked the database for a store that it didn't have.

  `kwebt/idbindex.py idbabort`, `idbmore`, `idbleave` and `idbrest` (held against Firefox's answers),
  `kwebt/idbcrash.py`, `kwebt/idbfull.py`.
- IndexedDB stores with a list of key paths (`keyPath: ["key", "clientName"]`, as
  YouTube's `ResponseStore`): every `put()` threw `DataError`, as the key was made a
  plain object, not the Array the standard asks for (`dom/indexeddb/key.rs`).
- YouTube stopped after about a minute in kweb (2026-12-06). It streams
  to kweb only through SABR and asks for a proof-of-origin token minted by BotGuard,
  which it refuses ("attestation required" in the stream protection status from about
  28 s on; "Something went wrong" once the buffered minute is played). BotGuard reads
  every global name and holds them against the engine the user agent names. Found and
  fixed on the way, each a real difference from the Firefox kweb names itself: Servo's
  `webdriver*` functions were on `window` (gone); some twenty names only Chromium has
  (`fetchLater`, `PageRevealEvent`, `Viewport`, `SnapEvent`, `TouchEvent`…) are hidden
  while kweb says it is Firefox (the features stay); `Atomics` is there (no
  `SharedArrayBuffer` constructor, as in Firefox for a page that is not cross-origin
  isolated); `performance.timeOrigin` is Unix time (it was the machine's uptime) and the
  clocks give whole milliseconds under the Firefox identity; `navigator.doNotTrack` and
  `navigator.globalPrivacyControl` are built in, with the `DNT` and `Sec-GPC` headers
  (Kite had defined them by page script; `kweb::set_privacy_signals`). One run played
  100 s after the first of these fixes, but the same run failed again an hour later: a
  single live run is not a measure. Still missing against Firefox: about 300 of its
  names (WebGL, WebRTC, SVG animation, speech, Firefox's own such as `InstallTrigger`).
  `target/kite-test/bg` runs a BotGuard challenge captured once on a local page in kweb
  and in Firefox and compares what it reads (`bgtrace.js`, `bgfirefox.py`).
  Settled 2026-12-08: it was the visitor, not the engine. The profile it was tested in
  had been refused so often that YouTube went on refusing it, in QtWebEngine as well;
  with the cookies of a profile YouTube trusts (converted to kweb's jar), kweb played a
  whole video, as did QtWebEngine. Automated test loads of YouTube from a profile are
  what wore its trust down: test with a profile of its own, and few loads.
  **For users (2026-12-16):** in kweb, YouTube plays videos only to a visitor signed in to
  a Google account. Signed out, a video stops with an error 20 to 60 seconds in, when
  YouTube's check of the browser refuses its token and sends no more of the stream.
  Signing in (in the kweb tab, or with "Copy QtWebEngine's cookies to kweb" when
  QtWebEngine is signed in) is what makes YouTube trust the visitor. (Overtaken since: with "Use kweb's own name on
  YouTube", Settings → Web Engine, videos play for visitors who are signed out too.)
- YouTube's subtitles stayed empty in kweb (2026-12-17): the player's `timedtext`
  request carries a proof-of-origin token minted by BotGuard, and YouTube answered it
  with nothing (status 200, 0 bytes), in Kite, in a fresh profile, without Kite's page
  scripts and blocker, and in `shot`; Firefox, the same minute, got the text. Today's
  BotGuard program, run locally (`target/kite-test/bg/bg1217.html`, `bgdiff.py`), read
  the same from kweb and Firefox except the set of global names, which it tests one by
  one. Added: names every browser has and kweb lacked (`requestIdleCallback`, which
  works, `print`, `external`, the window's bars, `find`, `CompositionEvent`, four event
  handlers), Firefox's own under its identity (`InstallTrigger` as null, `netscape`,
  `scrollMaxX`, `KeyEvent` and seven more interfaces), `WebGLObject` left off the
  global as in Firefox, and callback interface objects are functions (`typeof
  NodeFilter` was "object" in kweb, "function" in every browser). kweb now has no
  global name that Firefox lacks; Firefox has 235 that kweb lacks, all features kweb
  doesn't have (WebRTC, WebCodecs, the SVG DOM's interfaces, speech, MIDI, gamepads,
  service workers). Whether YouTube then accepts the token is for a live check to tell
  (`site/idlecb1.html` checks the names).
- opencode.ai (2026-12-17): its product cards' pictures were 21 px tall and its first
  script stopped. A box of `aspect-ratio` with `overflow: hidden` and only absolutely
  positioned children counted as 0 tall in a column flex container of `auto` height
  (the container's size came from its items' content), and a ratio box with taller
  content didn't grow to it; both now as in Firefox (`site/cardratio1.html`).
  `<meta>` has its `media`, a CSS font face that fails is no unhandled rejection, and
  its descriptors left out read as their initial values (`site/fontdefaults1.html`).
  (kweb loaded every `@font-face` of a page at once, 14 font files there against
  Firefox's 3; since 2026-12-26 only those the text needs, see "Text round" below.)
- anoma.ly ended the whole browser in the Flatpak (2026-12-17): an MP3 with an ID3 tag
  made GStreamer 1.26's `decodebin3` fail an assertion and abort the process (the host's
  GStreamer 1.28 plays it). kweb mends the stream collection that confused it
  (`mend_stream_collections` in servo-media-gstreamer). An `abort()` in
  GStreamer ended Kite then: GLib's assertions can't be caught. Since 2026-12-25 a page's
  media elements run in its page process, and only that ends.
- An AV1 video ended Kite in the Flatpak (2026-12-17, a crash report of 1.1.2): GStreamer's
  `av1parse`, cutting a temporal unit into frames for the graphics card's decoder
  (vaav1dec), told its parser base both that it had sent part of a buffer on and that it
  skipped the whole of it when a later part was damaged; the base asserts that never
  happens (GStreamer 1.26, 1.28 and its development branch alike). kweb has its own copy
  of the parser, `kwebav1parse` (crates/kweb-mse), which drops what is left instead, and
  players pick it in place of GStreamer's (`tests/av1parse.rs`; `site/av1damaged.html` on
  the Wayland harness with the Flatpak).
- kaa.lt's player showed 0:00 while the video played (2026-12-17): in a frame of another
  site, IntersectionObserver said "not intersecting" of everything, and the player
  (Vidstack) took its time display for hidden. Such a frame's document is in another
  script thread and could not reach the top-level viewport. Its parent document now tells
  it what of it shows, after each rendering update (`site/ioframe/`, 8 checks; Firefox
  passes all but one, keeping an old answer for a frame scrolled out of view).
- YouTube's Shorts (2026-12-17): `scrollend` was fired at each step of a scroll, and the
  Shorts carousel takes it for the end of the user's scroll, scrolling back to the short
  it has as current when the box is not there. It is fired once a scroll is at rest now,
  after the snapping, and at the document for the page's own (`site/scrollend1.html`,
  `kwebt/snap.py` counts them per wheel gesture). Whether that was what kept the first
  short playing is open: the harness did not show it.
- WebGL 1 and 2 (2026-12-06): kweb builds Servo with its "webgl" feature (ANGLE's
  shader translator, `mozangle`, comes with it) and turns on `dom_webgl2_enabled`. Both
  draw, painted on the graphics card or in software (`site/webgl1.html`). Under the
  Firefox identity the context answers as Firefox does on the same card: vendor
  "Mozilla", renderer "Radeon R9 200 Series, or similar" also in
  `WEBGL_debug_renderer_info` (the exact card, driver and kernel are not given), and
  `powerPreference` among its attributes. The extensions are Firefox's: the same list in
  WebGL 1 and 2 as Firefox 161 on the same card, each doing what it says, compared line by
  line with `target/kite-test/bg/webglext1.html` and `extdiff.py` (95 checks; the
  compressed formats, depth and sRGB textures, float and 16-bit colour buffers, draw
  buffers, clip control, depth clamp, context loss and the rest; see the patch README).
  Not done: `OVR_multiview2`, which this card's driver lacks and Firefox does not offer
  here either.
- Sanitizing containers (2026-12-07), in both engines: Settings has a button per
  container clearing its cookies, site data and cache; removing a container clears those
  at once and its folders go at the next start (QtWebEngine's `webengine-containers/<id>`
  and cache, kweb's `kweb/containers/<id>`), as do those of containers no longer listed;
  "Clear Recent History" and "clear on exit" clear the containers too. A container in
  use is cleared through its engine (QtWebEngine: cookies and cache only, it has no call
  for stored site data), one that isn't by deleting its files. Checked with
  `target/kite-test/kwebset/containerclear.py`.
- Scroll bars for pages that scroll a box instead of themselves (2026-12-07): pdf.js's
  viewer had no handle in kweb. Kite's bars follow the page, or where it doesn't scroll,
  a scrolling box covering much of the window, and are drawn along it
  (`js/kweb_scroll.js`, `KwebPage.qml`). Checked with `target/kite-test/kwebset/pdfbar.py`.
  A smaller box that scrolls (a text area, a box with `overflow: auto`) has bars too
  (2026-12-08): the one under the pointer, or else the one with the focus, drawn inside
  its edges, thin until the pointer is on them, and dragged to scroll it; with its own
  `scrollbar-width` and `scrollbar-color` (`kite-scrollbox`). `kwebt/textscroll.py`.
- Reader view in kweb (2026-12-07): its page (`kite:reader`, static and without scripts)
  is served by kweb too (`kwebview.rs` `reader_page`, only as a page Kite goes to), so a
  tab kweb shows stays in kweb, back included; Kite's own page scripts run in `kite:`
  documents (the scroll bars). Checked with `target/kite-test/kwebset/reader.py`.
- Private windows in kweb (2026-12-07): their pages use Servo's private set of cookies,
  storage and cache (in memory only, never in the profile), as do the pages they open; it
  is forgotten when the last private kweb page closes. History, titles and downloads are
  kept out as in QtWebEngine's private windows, and extensions' scripts run there only if
  allowed in private windows. Servo had no way to make a webview private
  (`WebViewBuilder::private`, patched). Checked with `target/kite-test/kwebset/private.py`
  (cookies kept apart, a second private window starting empty, no history, nothing on
  disk). Servo's private set of storage threads had been given the public set's folder,
  so private local storage was written to disk; now it is kept in memory.
- Container tabs in kweb (2026-12-07): each container has its own cookies, storage and
  cache in kweb too, kept in the profile's `kweb/containers/<id>` (Servo got a set of
  network and storage threads per container, made when first used); pages a container's
  page opens stay in it. Checked with `target/kite-test/kwebset/containers.py` (three
  tabs, each seeing only its own cookies, and its own after a restart).
- Kite's settings in kweb's pages (2026-12-07): an audit found many that kweb ignored.
  Now they apply as for QtWebEngine's pages:
  - the proxy (HTTP, and SOCKS5, which Servo lacked);
  - clearing cookies, site data and the cache (Settings, on quitting, a site's own, "until
    Kite closes");
  - HTTPS-only, with Kite's page offering http when the upgrade fails (local names and
    addresses, and the names routers give themselves and their network, `fritz.box`, are left on
    http, and go there when typed: `is_local_host` in kite-core's `privacy.rs`);
  - removing tracking parameters, and Safe Browsing's warning;
  - the content blocker's stand-ins;
  - the cookie policy and sites' cookie rules (third parties judged by the tab's
    top-level site, `document.cookie` included);
  - the `Referer` switch, and the page languages (`Accept-Language`, `navigator.languages`);
  - the JavaScript and images switches;
  - the user agent chosen for all sites (from the next start) and a site's own: requests,
    frames, workers and `navigator` all say the same, and a page from the back/forward
    cache gets its own back.
  What kweb lacks is named in Settings under the kweb switch. Checked with
  `target/kite-test/kwebset/` (`serve.py`, a CONNECT/SOCKS5 `proxy.py`, `check.py`) and
  `target/kite-test/ua/`. Not checked end to end: Safe Browsing's warning (the code path is
  the same as for HTTPS-only's). In a brand-new profile the first page can load before
  the content blocker is built, in either engine (pages wait only for the extension
  runtime).
- Cloudflare's check spinning on "Verifying…" for ever (4chan's captcha, 2026-12-07): a
  dedicated worker's message events carried the page's origin instead of `""` (HTML standard,
  Firefox, Chromium), and Cloudflare's challenge worker only runs what it's sent when the
  origin is `""`. Fixed in Servo; the check now gets to "Verify you are human" as in Firefox.
  Checked with `target/kite-test/site/workermsg1.html`.
- WebGL context loss as the WebGL spec has it (2026-12-07): while a context is lost
  (`WEBGL_lose_context`) its methods do nothing and give their defaults (null, false, 0;
  -1 from `getAttribLocation`, `FRAMEBUFFER_UNSUPPORTED`, `INVALID_INDEX`,
  `WAIT_FAILED`), no errors are recorded, `getError` gives `CONTEXT_LOST_WEBGL` once,
  and every extension but `WEBGL_lose_context` is disabled. As in Firefox, `create*`
  still gives objects (invalid from the start) and the drawing buffer reads 0 × 0. The
  GL context goes at the loss, so the canvas shows nothing; a restoration makes a new one
  with a new context's state, and objects from before it are invalid (`is*` false,
  INVALID_OPERATION when used), as are extension objects from before it. One deliberate
  difference from Firefox: `restoreContext()` before the "webglcontextlost" event is over
  is refused, as the spec and Chromium have it; Firefox lets it through. Checked against
  Firefox 161 line by line with `target/kite-test/bg/webgllost1.html` (50 checks, both
  painting modes), `site/webgllost2.html` (what the canvases show) and
  `site/webgllost3.html` (15 rounds of losing and restoring with objects left to the
  collector). Found on the way: `getExtension` in WebGL 2 gave WebGL 1's own extensions
  (`OES_texture_float`); now only those `getSupportedExtensions` lists.
- The desktop's media controls (Plasma Integration) in kweb's pages without changing
  the page (2026-12-06): the plugin's script in the page's world wrapped `play`,
  `setActionHandler` and `MediaMetadata`, which the page and bot checks can see. In kweb
  its world script reads the page's own `navigator.mediaSession.metadata` (Servo now
  gives back the object the page set, with `artwork`, as the standard and Firefox have
  it) and the actions from `__kwebMediaActions()`, and does them with
  `__kwebMediaAction(name)`. Plugins' page scripts can be meant for one engine
  (`"engines"` in plugin.json); Plasma's page-world scripts and its share script are
  QtWebEngine's only (Firefox on Linux has no `navigator.share` either).
  `kwebt/plasmamedia1.sh`.
  What the script can't hear of as a listener on the document, the engine tells it
  (2026-12-30): what an `Audio` never put in the page plays, or a video in a web
  component, and that the page has given itself another title or other actions
  (`__kwebMediaHeard`, `worlds::media_heard`). Listeners on such an element would have
  handed the world's functions to a page that replaced `addEventListener`. What the
  desktop asks for goes to the document that plays, so a player in a frame of another
  site, such as an embedded YouTube video, can be paused from the panel, too: it was
  shown there and didn't react. `kwebt/mediabus.py`, also for QtWebEngine, which still
  doesn't show an `Audio` that starts by itself, nor videos in web components.
- Downloads (2026-12-06; kweb had none, a response to save showed as content of an
  unknown type). A navigation whose response is to be saved (`Content-Disposition:
  attachment`, a type no document is made of, a PDF with the viewer off, or one a link
  with `download` asked for, same-origin or `blob:`/`data:`, which is how pdf.js's save
  button works; `<a>` and `<area>` reflect `download` now) is given up as for a 204: the
  page stays, and the response goes on, its body handed to kweb as it comes (Servo's
  `crate::downloads`, `ScriptThread::handle_page_headers_available`). A script thread
  asked to exit while a download comes waits for it (the page that went was the only
  one there: a tab's first navigation, a link to another site). kweb writes it to
  `downloads-on-their-way/` in its profile and tells the view (`Event::Download`,
  `crates/kweb/src/downloads.rs`); Kite takes it as any download (`KwebDownload.qml`
  answers as QtWebEngine's `WebEngineDownloadRequest`: where it goes, asking, the
  panel, the notification), and when it names the place the file is moved there and
  written on there. Called off, the fetch stops and the file goes. Not paused (the
  panel shows no pause button for it). `kwebt/downloads.py` (in Kite, with
  `dlserver.py`), `kwebt/dlcancel.py`.
  Until it has all come the file is there with `.part` after its name (2026-12-10; it
  was written under the name asked for from the start, so what a download that broke
  off or a Kite that closed left looked like a whole file). One that breaks off keeps
  its part and can be fetched again (`downloads::retry`, Servo's
  `script::downloads::resume_download`): the navigation's request is kept (`remember`:
  GET over HTTP only, a form is not sent twice), and asked again from the fetch thread
  with no page needed, as a navigation of its page's (cookies, referrer), redirects
  followed, not through the cache. With something to know the file by (a strong `ETag`,
  else `Last-Modified`) and a body that came as the server has it (not compressed for
  the way), the rest alone is asked for (`Range` with `If-Range`; Servo then asks for
  no compression, as the standard has it); a `206` from where the file breaks off is
  written after the part, a `200` (no ranges, or the file has changed) empties the part
  first (`DownloadEvent::Restart`). The part goes when Kite is done with the download
  (off the list, called off), when the engine shuts down, and, after a crash, as the
  next run starts (Kite's `Downloads::remove_parts`, and `downloads-on-their-way/` is
  emptied). Kite's side is in `Main.startDownload` for both engines: tried again by
  itself ("downloads.autoRetry", waits of "downloads.autoRetryDelays", counted anew
  whenever a try brought more), then failed and kept for "Try again" in the panel and
  the Library; of an earlier run, the address is downloaded anew. Kite's downloads go
  by their number (`Browser.kwebDownload`), not through the page: one whose tab closed
  was no longer followed and stayed "under way" in the list. A new tab whose address
  turned out to be a file has no address afterwards (`KwebView`'s "download" event; it
  kept the file's, and a session restored with the tab fetched the file again).
  `kwebt/dlretry.py` for both engines, with `dlcut.py`, a server whose downloads break
  off (once with ranges, the file changed meanwhile, three times, always; a slow one
  for closing Kite and the tab; one that stalls for a kill and a new start).
- A video or an animated picture out of sight no longer has the page painted for its
  frames (2026-12-05: thelibre.news's page turn stuttered). The issue keeps a 1080p loop
  and GIFs on hidden sheets; each of their frames had the whole page painted anew, in
  software, and sent to the window, some 60 times a second while nothing moved. Now only
  a picture that is drawn asks for a new one. A turn measured in Kite: 28 frames with gaps
  up to 49 ms before, 35 frames 16 ms apart after. Still costly: each frame is painted on
  the CPU and copied to the window (stage 3 below), and a video out of sight is still
  decoded. `kwebt/idleframes.py`; `shot` prints each frame's time with `KWEB_FRAMES`.
- kweb paints on the graphics card, and on Wayland hands Kite's window the pictures
  without a copy (2026-12-05). `crates/kweb/src/gpu.rs` is a rendering context of kweb's
  own: WebRender draws into framebuffers of its own, a texture each, taken in turn.
  Where Kite's window draws with OpenGL on EGL (Wayland), the context is made on Kite's
  EGL display, and the view draws the texture itself (`KwebView::updateGpuNode`), handed
  over as an EGL image: after the engine's fence, and it gives the one before back with a
  fence of its own. The two contexts share nothing else. They were in one share group
  until a crash of 2026-12-19 (Kite 1.1.7, a second window opened while a page drew): Mesa
  puts a new context on its group's list before it is complete, and a thread that
  replaces a buffer in the group meanwhile, as WebRender does with every picture, reads a
  null pointer (Mesa issue 16006, open then). Windows opened over a busy page ended Kite
  after 7 to 24 of them; now 60 do not, at the same speed and memory
  (`wl/steps-newwin.sh`, `site/gpubusy1.html`). Elsewhere (X11, a failure to share) the context is on a
  display of its own and each picture is read back as before; where no graphics card
  can be had (it would be llvmpipe), kweb paints in software. Settings → Web Engine:
  "Paint pages with the graphics card" (`engine.kwebGpu`, on). A spinner at 2560×1440
  took 16 % of a processor this way against 25 % with the copy (debug build). The test
  tools paint in software unless `KWEB_GPU=1` (`shot`).
  Found on the way: surfman, under Servo's software context, sets
  `LIBGL_ALWAYS_SOFTWARE` for the whole process (the GPU context puts it back as it was).
  By its code, on Wayland the first view's software context drew on the graphics card
  after all (its display was set up before the variable was set), and later views on
  the CPU; measured: one view in the Wayland harness painted as fast either way.
- The blocker's "Block Element…" is in the context menu of kweb pages too (2026-12-05).
  It had been left out with kweb's first context menu; the picker only runs its script
  in a world of its own (`runJavaScript(code, 1, …)`), which kweb's views have, and the
  rule it adds reaches kweb's pages with the blocker's other site rules.
  `kwebt/kwebblock.py`.
- A link opened with a middle click or a Ctrl+click goes in a tab behind the current
  one, and with Shift as well in front, unless "tabs.switchToNewTabFromLink" says to
  switch to it, as with QtWebEngine (2026-12-04). Servo's request for a new web view
  doesn't say whether the user or the page asked, and kweb put every new tab in front;
  a Ctrl+click Servo took for a plain click. Servo's "open a link in a new web view" now
  marks its request (`script::take_user_opened_link`, with whether it is to come in
  front), links and image map areas open in a new tab on Ctrl+click, the engine passes
  the mark on with the opened view, and the tab takes it. A page's `window.open` still
  comes in front. A Shift+click on a link opens a new window, as "Open Link in New
  Window" does (a tab in front with "tabs.openPopupsInTabs"). `kwebt/midclick.py`.
- Long Tasks, Long Animation Frames and Event Timing (2026-12-04; Reddit observed all
  three, and the console said "No valid entry type provided to observe()" for each,
  which now names the types it doesn't know). A task of the event loop longer than 50
  ms is a "longtask" entry for the document it ran for, named "self", with one
  attribution ("unknown", a window); a frame longer than 50 ms from its first task to
  the end of its rendering update (or its last task, when none follows) is a
  "long-animation-frame" entry, with its render start and blocking duration (each
  task's time over 50 ms, the rendering's counted with the longest), but no scripts.
  A trusted input event to a node is timed from just before its first listener to
  just after its last; the next rendering update ends its duration (in steps of 8 ms),
  and it is an "event" entry from 16 ms on (each observer's `durationThreshold`,
  default 104), with an `interactionId` shared by a key's down, press and up and by a
  pointer's down, up and click; the first input is also a "first-input" entry. The
  buffer keeps at most 150, 1, 200 and 200 of them; long tasks and events are for
  observers only, long animation frames also in the timeline (as in Chromium). Under
  the Firefox name there are neither long tasks nor long animation frames nor their
  interfaces since 2026-12-26: Firefox has none. Not
  there: `performance.eventCounts`, `interactionCount`, the frames' scripts.
  `kwebt/perfentries.py` (kweb under its own name; a task of 120 ms, a click whose handler takes 150 ms) gives
  the same with kweb and QtWebEngine.
- The link preview at the bottom left moves to the bottom right when the pointer is
  where it would be (2026-12-04). Kite watched the pointer over the QtWebEngine view only,
  which is hidden while kweb shows the tab, so with kweb the preview never moved; the
  kweb page has a pointer watch of its own now. `kwebt/linkbubble.py` (both engines).
- The mouse's back and forward buttons go back and forward in the tab's history when
  they are let go, unless the page cancels that `mouseup` (as in Chromium and
  Firefox). Servo only told the page of them. `kwebt/mouseback.py kweb|qt` presses
  them in a tab (`site/mouseback1.html`).
- YouTube's previews play when the pointer rests on a video, and its search results
  are shown. Three faults stood in the way:
  - There was no `document.all`. Browsers have it as an object that is falsy, that
    `typeof` calls "undefined" and that equals `undefined` with `==` but not with
    `===`. YouTube's binding sanitizer (polymer-resin) passes a value through
    untouched with `if (v || v === document.all)` false, and with `document.all`
    missing that test held for every undefined value. So a binding such as
    `hidden="[[data.hideContents]]"` got the sanitizer's stand-in, a true value,
    and the search results, the side menu's icons and the preview's player were
    hidden. kweb has `HTMLAllCollection` now (lookups by index, id and name as the
    HTML standard has them; calling it as a function is not there), given a proxy
    class that SpiderMonkey makes behave as `undefined`. `kwebt/docall.py`
    (`site/docall1.html`).
  - `aspect-ratio` worked on replaced elements only, and on grid items. A box of a
    preview is `position: absolute; height: calc(100% + 2px); width: auto;
    aspect-ratio: 16 / 9`: it was 0 wide, and the video, sized from it, was put
    above the black box that clips it, so the preview was black with the player's
    red progress bar. Now an `auto` size comes from the other one through the ratio
    in every kind of layout: in flow, floats and inline blocks, flex items, boxes
    positioned absolutely, and in the width that a shrink-to-fit parent works out
    from its children. As in Chromium: the width comes from a definite height
    (given, stretched between `top` and `bottom`, or stretched as a flex item),
    else the height from the width; a box still grows to hold its content unless it
    scrolls or has a minimum of its own; stretching in a flex line wins over the
    ratio. `kwebt/aspect.py` checks 40 cases against QtWebEngine's numbers
    (`site/aspect1.html`).
  - `mouseenter` came to no element when the pointer entered the page from outside
    it (no related target): YouTube listens for it on each video.
  Signed out, YouTube shows a moving thumbnail in place of the preview on a channel's
  videos; its server leaves those out for kweb's user agent string, which has no
  "Gecko/20100101" in it as Firefox's has (the user agent is not changed).

- The content blocker refuses requests, by the user's own rules as by the lists
  (`kwebt/block.py`: the same requests are left out as in a QtWebEngine tab).
- Developer tools of Kite's own (see "Developer tools" below).
- A video file's own subtitle track is not drawn into the picture (2026-12-16: a
  Reddit video flickered green). Reddit serves a video either through hls.js or whole, as an
  MP4 that carries a WebVTT track; GStreamer's playbin drew that track over the video, the
  page's own captions showing as well, and in the Flatpak (GStreamer 1.26) the overlay turned
  the frames from the graphics card's decoder into green noise. The same file without its
  track played cleanly there; with hardware decoding off it did too. In-band subtitles are
  now left to the page, as in Firefox. `kwebt/inbandsubs.py` (`site/rvplain1.html`);
  `kwebt/rvswitch.py` with `site/rvswitch1.html`/`rvhls1.html` and `kwebt/rangeserve.py`
  measure green in screen captures (rendition switches, hls.js).
- WebGL 2 texture levels (2026-12-16: threejs.org's keyframes example drew its
  model without light, black): `texSubImage2D` into `RG`, `RED`, integer and depth
  textures (refused before), drawing into a level of a texture whose `TEXTURE_MAX_LEVEL`
  ends its chain, or after `generateMipmap`, or of a `texStorage` texture with fewer
  levels than down to 1×1. The example now looks as in Chromium. `site/webglmips1.html`
  (10 checks, Chromium's answers).
- WebGL objects left to the collector (2026-12-16: a test window panicked as Kite
  closed): a vertex array's finalizer no longer touches its buffers, which could be
  freed already in the same sweep, and a buffer's finalizer frees its own GL name.
  `kwebt/webgldrop.py` (with `MALLOC_PERTURB_`; the old code panicked or crashed in about
  one run in three).
- WebGL 2 3D textures and the rest of the texture uploads (2026-12-16: many three.js
  examples drew without textures). `texSubImage3D`, `copyTexSubImage3D`, compressed 2D
  arrays and the other forms of `texImage3D` and `texSubImage2D` (a pixel unpack buffer, a
  block of a picture, `srcOffset`) were missing: three.js keeps 2D array and 3D textures
  (morph targets too) and a texture's own mip levels with them, and its WebGPU renderer,
  which falls back to WebGL 2, uploads every picture so. That renderer also drew nothing
  for blits from a renderbuffer to a texture (formats compared for renderbuffers only),
  uniform blocks checked against other blocks' buffers, `gl_VertexID` taken for a missing
  attribute, and `framebufferTextureLayer` refusing 2D arrays. Pictures uploaded as floats
  are 0–1 (they were 0–255), and a picture into a `RED`/`RG`/integer texture no longer
  ends the WebGL thread. `uniform1i` takes shadow and integer samplers
  (`sampler2DArrayShadow`: three.js's shadow map arrays), and `RED_INTEGER` into an
  integer texture no longer ends the page's script in a debug build. Of 189 texture
  examples on threejs.org, 42 failed before; all draw now, as in Chromium and Firefox
  (those left need WebGPU itself, `VideoDecoder` or a camera). `site/webgl3d1.html` (53
  checks, Firefox passes them all; run with the Firefox identity).
- …and in Kite (2026-12-16), where that alone changed nothing: under the Firefox
  identity, which Kite always uses, WebGL 2 had no `RGBA8` constant. It is not WebGL 1's
  in Firefox and was hidden from the WebGL 1 base that WebGL 2 shares, so three.js made
  every picture texture with an undefined format (`texStorage2D` failed, the texture
  stayed empty), while `shot`, without that identity, drew them. WebGL 2 now has its own
  `RGBA8`; the constants match Firefox's under both identities (553 and 296). With it:
  instanced draws with a matrix attribute (three.js's `instanceMatrix`) no longer fail,
  `generateMipmap` and the upload of a texture's own mip levels take any size in WebGL 2
  (only WebGL 1 needs powers of two), and `readPixels` reads float buffers as RGBA/FLOAT
  and integer ones as RGBA_INTEGER (only RGBA/UNSIGNED_BYTE was taken). All 538 WebGL and
  WebGPU examples were swept again with the Firefox identity, as Kite loads them: no
  WebGL error is left but in the WebGPU renderer's compute examples (transform feedback,
  not done). `clientWaitSync` right after `fenceSync` answers TIMEOUT_EXPIRED (it said
  WAIT_FAILED, on which three.js's asynchronous reads reject: the 3D Tiles example, Google's
  tiles through Cesium Ion, stopped before loading any).
- Memory of the graphics card's comes to a page empty (2026-12-26). `texStorage2D` and
  `texStorage3D` of a compressed format gave it as it was (Servo's own code said "TODO"
  there), with what was in it before; and one driver, in Kite's process, draws the WebGL of all
  pages: a page of one site found what one of another had let go of.
  `zero_initialize_compressed` in `webgl_thread.rs`. `bg/glunclean.html` leaves
  patterns behind and looks for them in everything a page can have made without writing to
  it: textures of all formats, renderbuffers, buffers, canvases, and behind a buffer's end.
  Renderbuffers are emptied where they are given their memory, too
  (`zero_initialize_renderbuffer`). Servo cleared them when a framebuffer was first used, and
  only what that framebuffer draws to, but took all of them for cleared: a page could read
  the others (`drawBuffers([NONE])`, a second colour, RASTERIZER_DISCARD), and what it had
  drawn into one was lost when it added another. `glunclean` does each 25 times: memory is
  empty often enough by chance for one time to say nothing.
- A file with a checksum (`integrity`) that is answered without a body (2026-12-26, a crash
  report of 1.1.10). A 204, or an answer to `HEAD`: Servo took it for impossible, the
  network's task panicked, and the load never ended. It counts as nothing at all, of
  which the checksum can be right, as in Firefox and Chromium (`subresource_integrity.rs`).
  Found with it: a style sheet that broke off was used and "loaded", one answered with a 204
  an error. `kwebt/srinobody.py`, 75 cases, beside Firefox and Chromium.
- SVG pictures on canvases, and their `<foreignObject>` (2026-12-16: the three.js
  HTML texture example). `drawImage`, `texImage2D` and `createImageBitmap` of an SVG
  picture drew nothing (Servo had no such source); the picture is now drawn at once at
  its natural size (`ImageCache::rasterize_vector_image_now`, the last few kept). And an
  SVG picture's `<foreignObject>`, which resvg leaves out, is painted as a page: when the
  picture is decoded (before its `load` event) each object placed in the root's user space
  has its content made an XHTML document (the picture's sheets, then the content rebuilt
  without scripts, event attributes, frames, plug-ins, media, `<base>`/`<meta>`,
  `javascript:`, and with links pointing nowhere, so no `:visited` style shows), which kweb
  shows in two views of its own, on black and on white, to get the pixels and their
  transparency (`crates/kweb/src/foreign.rs`): served at `kweb-svgobject://<token>/` with a
  policy that runs no script and loads only `data:`, nothing else loaded, no focus taken,
  no user scripts. The pixels are drawn over resvg's drawing at any size. About 180 ms a
  painting; the same document asked again is answered from the last eight; three at once.
  That is how browsers draw them (no scripts, only what the picture holds), and what
  libraries that turn part of a page into a picture rely on (html-to-image, dom-to-image,
  the three.js polyfill for HTML-in-Canvas). Not for an `<svg>` in a page, whose
  `<foreignObject>` would need the page's sheets (and is drawn anew with each change):
  still empty. `site/svgfo1.html` (7 checks, Firefox passes them all);
  `KWEB_FOREIGN_DUMP=<folder>` keeps each painted document and its picture's source.
- Tables (2026-12-16): a cell with `width: auto` and `max-width: 100%` claimed the
  whole table (Servo took the larger of the two percentages where the spec takes the smaller,
  and none without a percentage width): de.wikipedia's "Dieser Artikel" hatnote gave its
  icon the line and its text a column one word wide (`site/tablecell1.html`). A
  `position: relative` cell is the containing block of the absolutes in it (they were
  placed against the row or the table): GitHub's contribution calendar had its month labels
  spread too wide and its day labels out of sight (`site/cellabs1.html`). Both as Firefox.
- The Navigation API's `intercept({ scroll: "manual" })` (2026-12-16: Reddit,
  notification → post, the top of the page flickering): the option was not read, so a page
  that scrolled itself after an intercepted navigation was scrolled to the top again when
  its handler settled. Now left to the page; `event.scroll()` scrolls at once
  (`site/navscroll1.html`, as Chromium).
- Editors (2026-12-16, Reddit's): a click in a text area inside a shadow
  root places the caret (it moved none: the markdown editor); typing or moving the caret
  in editable content keeps it in view through the boxes that scroll around it and the
  page, and a text area that the page grows as one types takes the page along; text
  typed into an empty line replaces its `<br>` (they piled up at the end); an empty
  editable box has a line's height. Reddit's rich text editor (Lexical) scrolls to its
  caret by itself, which works (`kwebt/lexscroll.py`). `kwebt/editscroll.py` with
  `site/editscroll1.html`, both the same as QtWebEngine.
- A shadow root's adopted style sheets cascade in their order, after its `<style>`
  elements, and a document's after its own sheets (2026-12-16: they came in reverse,
  and first; Reddit's search chip in a subreddit had its label 4 px low).
  `getComputedStyle()`'s `width` and `height` of a `border-box` element are its border
  box's, as in Chromium. `site/adoptorder1.html`.
- A style sheet loaded late with `<link rel=preload as=style onload="this.rel='stylesheet'">`
  is in place as soon as `rel` changes, from the preload's file, as in Chromium and
  Firefox (2026-12-16: it came a moment later, and AccuWeather's script measured its day
  list unstyled in between, so the weather phrases were squeezed out). Its `load` event
  still comes later. `site/preloadstyle1.html` (over HTTP).
- Popovers (2026-12-16: kweb had none, so GitHub's "sort by" and "group by" menus on
  its notifications page stood in the page, below the table): the `popover` attribute
  ("auto" and "manual"; "hint" is read as "manual", as Firefox does), `showPopover()`,
  `hidePopover()`, `togglePopover()`, `:popover-open`, `beforetoggle` and `toggle`
  (coalesced, a dialog's too since 2026-12-24), buttons with `popovertarget`/`popovertargetaction` and the
  `toggle-popover`, `show-popover`, `hide-popover` commands, `popoverTargetElement`.
  Auto popovers stack: showing one hides those that are not its ancestors (by the tree
  or by the button that opened it); a click outside hides them, and Escape hides the
  topmost. Escape is a close request for all close watchers now, so it also closes a
  modal dialog and asks a `CloseWatcher`. A shown popover is in the top layer, and a box
  in the top layer (a popover, a modal dialog, an element in full screen) is now placed,
  clipped and hit as the root's child, whatever transforms, positions and clips are
  around it, with no `offsetParent` (as in Chromium). Since Servo 0.9 (2026-12-24) these
  are Servo's own popovers and top layer, in place of kweb's;
  `kwebt/popover.py` (27 checks by script and 10 by clicks and keys, the same as
  QtWebEngine) and `site/toplayerabs1.html`. Not there: `popover="hint"`, a popover's
  button as its anchor for anchor positioning when no anchor is named, `::backdrop`.

- **Drag and drop.** Servo had the data of a drag (`DataTransfer`) and no drags:
  `dragstart`, `drag`, `dragenter`, `dragover`, `dragleave`, `drop` and `dragend` never
  fired, so nothing sorted by dragging could be sorted (GitHub's pinned repositories,
  which its Sortable drags with these events wherever elements have `draggable`), and
  nothing could be dragged out of a page or dropped on one. Now, as in Chromium and
  Firefox, a drag is the desktop's:
  - *From a page.* A press of the left button on an element with `draggable="true"`,
    a picture, a link or selected text becomes a drag when the pointer has moved 5
    pixels: `dragstart` (a link's or picture's address as `text/uri-list`, `text/plain`
    and a piece of `text/html`; selected text as `text/plain`, and its `dragstart` is
    at the text node), then `pointercancel`, and Kite carries the drag (`KwebView`
    starts Qt's, with a picture of what is dragged cut from the page as it is shown).
    It can be dropped on the tab bar (a link or picture is opened in a new tab,
    selected text is searched for: `TabStrip.qml`'s drop area, which is what takes
    drops from other programs too), on a page, or in another program. The page gets
    `dragend` with what was done, and no `mouseup` or `click`. A press on selected text
    no longer begins a new selection: it is a drag of the text, or a click that
    unselects when the button is let go.
  - *Onto a page.* Whatever is dragged over the view, from the page itself, another
    tab or another program, is the page's `dragenter`, `dragover` (with each move),
    `dragleave` and `drop`. `effectAllowed` and `dropEffect` work as the standard has
    them; Control, Shift and both ask for a copy, a move and a link. What a drop would
    do is told back to the desktop with each move (the pointer's shape); the page is
    waited for, 25 ms at most, since a pointer that comes to rest gets no later answer.
    A file from another program is a `File` to the page at the drop (through Servo's
    file manager, as a picked file: read from disk when the page reads it), and only
    its kind and type before; its path never. Another program's drag is never
    answered with a move, which would have that program delete what it gave.
    Which files were dropped where is Kite's own to know, not a page process's to say
    (`theirs.rs`): the paths are told only to the process of the page dropped on, a
    process gets a file only if it was dropped on a page of its (within a minute
    before), and what a drop opens in the page's place Kite reads from the drag itself.
    `kwebt/forged.py` asks for a file nobody dropped.
  - *What the browser does itself.* Text dropped on a text field or text area that
    can be written goes in where it was dropped (`drop` first, which a page can
    cancel; then `beforeinput` and `input` of type `insertFromDrop`). Addresses and
    files from another program or tab, dropped on a page that takes no drops, are
    opened in the page's place (`KwebPage.qml`, `onDropOpenRequested`); what a page
    drags of itself is not, and of another page's drag only web addresses are.
  - A page's own types of data stay in the engine and reach the page dropped on as
    they were set; other programs get the text, addresses and HTML. Kite marks its
    pages' drags as Chromium does (`chromium/x-renderer-taint`) and reads Chromium's
    and Firefox's marks: a file's address that a page wrote into a drag is never a
    file to read.
  - As the browsers and not the standard: `dragover` and `drop` go to the element
    under the pointer whether or not it cancelled `dragenter`; a drag begins whether
    or not `dragstart` put data into it. No drag begins in a text field, a list or
    text being edited.
  `drag/dnd.rs` and `drags.rs` in `servo-script`; `kweb::View::drag_enter` and the
  calls after it, `kweb::Event::DragStart`; `cpp/kwebview.cpp` ("drags"). Without
  `kweb::set_desktop_drags` (the `shot` example), kweb plays a page's drag within its
  view. Tests: `kwebt/dnd1.sh` (18 checks with `shot`: the plain API, SortableJS
  1.15.6, GitHub's own build of Sortable 1.7.3 with its options), `kwebt/dnd2.sh` (18:
  selected text, text fields, and another program's text, address and file, played
  with `shot`'s `dragtext`, `dragurl`, `dragfile` steps), `kwebt/dndtab.py` (11, in
  Kite on X11 with a second program, `kwebt/dndhelper.py`), `kwebt/dndwl.sh` (8, in
  Kite on a headless KWin; no file there, the test bus has no file-transfer portal),
  `kwebt/dndkite.py`. Not there: the page's own drag image (`setDragImage`), drags of
  text selected in a text field, HTML among what selected text is dragged as, `drag`
  events while the pointer is outside of the source's document, and text dropped
  into text that is edited in the page (`contenteditable`) without the page's doing.
- **`element.animate()` no longer ends Kite when the collector runs in it.** The bindings
  hand an `object` argument to its method as a bare pointer (Servo's own TODO,
  servo/servo#6382), and before the keyframes were read the options were converted
  (their getters run script) and the effect and its timeline were made. Each may have
  SpiderMonkey collect its nursery, which moves a young object, and the keyframes of
  `el.animate([…], {…})` are as young as can be: the pointer was left behind and the
  next read of it was a segmentation fault (Kite 1.1.5 on Reddit, whose loading
  shimmer animates all the time; found from the crash's core). The bindings now root
  every `object` argument until the call (`rooted_object_argument` in `codegen.py`:
  eleven methods, the streams' constructors and `Permissions` among them), and
  `Element::Animate` and the `KeyframeEffect` constructor root the keyframes while
  they make their objects. `site/animategc1.html` fills the nursery from the options'
  getters and crashed every time before.
- **`getComputedTiming()` computes.** `endTime`, `activeDuration`, `localTime`,
  `progress` and `currentIteration` were left out ("placeholder values"), so a page
  read `undefined`: Reddit's shimmer starts each new one in step with the first by
  its `progress`, got NaN for the delay, and `animate()` threw "this argument is not a
  finite floating-point value" for every shimmer but the first. They follow the Web
  Animations timing model now (phases, fill, iteration start and count, direction,
  the effect's easing); an effect knows its animation for its local time.
  `site/comptiming1.html` (12 checks).
- **The content blocker works in frames.** Its scriptlets and hiding rules were made for the
  sites tabs went to, so an embedded YouTube player showed its ads (they come from where
  the videos do: nothing to block by address) unless YouTube had been opened in a tab
  before. kweb now asks Kite for a document's scripts as each one starts, a frame's too
  (`kweb::set_site_scripts`, `site_scripts` in `kwebview.rs`; 0.05 to 0.14 ms with five
  large lists). They are there before the page's first script, also on the first page of a
  site a link led to, where scriptlets came too late before. Turning blocking off for a
  site turns it off in what it embeds, and what is blocked in a frame is counted on the
  page. `kwebt/frameblock.py`. Not done: generic hiding rules (those for no site in
  particular) in frames from another site. And an embedded player stopped after some
  45 s for a visitor YouTube does not know (a fresh Firefox plays on; solved since, see
  below): its attestation refused kweb, as it did on YouTube's own pages. What its check asks was
  looked at with `KWEB_DOM_TRACE` (below): besides the usual marks of automated
  browsers, a few names picked at random from a window, a `div`'s style and an `img`,
  of which kweb lacks some that Firefox has, and `IntersectionObserverEntry.isVisible`,
  which Firefox has not (hidden now). With all the interface names there it was refused
  all the same: what the refusal turns on is not known.
  Allowing cookies does not help on sites that embed from `www.youtube-nocookie.com`
  (Know Your Meme does): that host has none of the visitor's.
- **Sites that close themselves to who blocks advertisements** (2026-12-26:
  gutefrage.net noticed the content blocker and could not be used). Its question
  pages bring two scripts of a service for this (Ad-Shield): one loads advertisements past the
  blockers, the other puts up a wall when the first didn't come. uBlock Origin takes both out
  of the page's text (`##^script[…]`, an *HTML filter*), which it can only in Firefox. The
  engine Kite's blocker is built on drops such rules, and what the lists say instead for other
  browsers fits nothing on that page any more. Kite now reads HTML filters itself
  (`kite_core::html_filters`; 2,850 sites have some) and `adblock_content.js` applies them
  in both engines while a page is read: an observer in Kite's own world sees each element as
  the parser gets to it, and a script gone before its end tag was dealt with is not run. Only
  pages of sites with such rules get the observer. Not as in uBO: the script may have been
  asked for already (the look ahead for things to load), so that is for the network rules to
  stop, which on gutefrage.net they do; a rule that asks for something *not* to be in the
  page is left out, as while a page is read that is true of nearly everything; so are the
  seven that are about response headers; and QtWebEngine still follows a
  `<meta http-equiv=refresh>` that was taken out.

  Of the default lists' rules some 4,400 came to nothing, 3,600 do now: read are also
  `denyallow=`, addresses that are one regular expression, exceptions for all pages
  (`#@#.ad-slot`: mostly baits, hidden so far) and scriptlets' arguments with quotes in them
  (`kite_core::filter_syntax`). Of those left 2,900 are about pop-ups, which Kite does not
  block by rule; the rest are options the engine has not (`urlskip`, `ipaddress`, `header`,
  `cname`, `uritransform`, `replace`). `adblock-check <folder> lost` counts them. The cost:
  about 1 µs more a request (6.4), 2 ms at Kite's start, 2 MiB; pages of sites with HTML
  filters are read a little slower (0.1 s for one of 16,000 elements with 4,000 scripts, in a
  debug build), others as before (`kwebt/filtercost.py`). `kwebt/htmlfilter.py` (a page
  with a wall of this kind), `bg/scriptlets1.html` (each of uBO's scriptlets called with
  arguments from the lists: all run, and pages go on as in Firefox and Chromium).
- **Errors tell a page what Firefox's do.** A `DOMException` has its `stack` (it was
  empty), and its file, line and column; a stack ends where the running task began, with
  no `async*` frames; `onerror` gets the kind of error with the message; a frame that
  reaches for its parent on another site is told which property it was refused; and the
  commonest texts are Firefox's. Found while looking for what YouTube's check sees (it
  sends messages and stacks of the errors it meets); the refusal stayed. Not done: thirty
  or so rarer texts of the 53 compared, and the stack of a failed `fetch()`. `site/domerr1.html`.
- **Every request is sent as Firefox sends it, not just the first.** kweb's TLS opening
  and the first request of a connection were Firefox's; the ones after it had one HTTP/2
  weight for everything, scrambled fields where there were cookies, and the `Priority` of
  Firefox 161. Read off Firefox 162 for 55 kinds of request and made the same but for a
  few rare ones; the user agent says 162 from now on. `tls/requests.py` (kweb and
  Firefox) and `tls/reqdiff.py`. YouTube's refusal of kweb (above) is not down to the
  names: a Firefox without 105 of the names kweb lacks, and without HTTP/3, gets captions
  (`fftest.sh less`), and kweb none also when every name asked for was there.
  It is down to the name kweb gives itself: as "kweb, naming Servo" on www.youtube.com
  (Site Settings) the captions are there (2026-12-19).
- **What a page's tags name is asked for once.** "Visiting zeit.de simply results in an http
  403" (2026-12-25): the site answers a first visit with a 403 whose page is empty but for a
  script that looks at the browser and then loads the real page. The script comes with
  `no-store`, and kweb asked for it twice at once: for the scanner that reads ahead of the
  parser, and for the element, which found nothing in the cache to use. The server refused
  the second request (`REFUSED_STREAM`), and that was the element's: nothing ran, the page
  stayed blank. Every script, sheet and picture with `no-store` was fetched twice like that,
  and one with `no-cache` checked again, where a script came before it in the page. Now the
  element takes the scanner's answer, as it takes a `<link rel=preload>`'s; an answer no
  element comes for is dropped after a minute, and after a failed one the element asks for
  itself. The scanner also reads `referrerpolicy`, `<meta name=referrer>` and a bare
  `crossorigin` as the element does. And a request that an HTTP/2 server refuses unread
  (`REFUSED_STREAM`, `GOAWAY`) is sent again, up to four times within a second, unless its
  body is a stream. `tls/once.py` (`once.py firefox` asks Firefox the same; it fetches a
  `no-store` sheet twice where kweb does not).
- **Six connections for a server, as in Firefox** (2026-12-26). kweb opened one for every
  request that found none free: 140 pictures, 140 connections at once, which servers answer
  with an error or by closing them, and the scripts at the end of a page came last. Now an
  HTTP/1.1 server gets six at a time, for the whole of Kite (`servo-net/src/places.rs`), and
  who waits comes in Firefox's order: the page, what it cannot be shown without, other scripts
  and requests, pictures, and what is only fetched ahead. Counted apart, as in Firefox, are the
  site in the address bar, containers, private windows, and requests without cookies.
  A page and what script waits for (`XMLHttpRequest` with `async` off) wait behind nothing: up
  to three of those go beyond the six. WebSockets are not counted. A request that is given up
  leaves the row, or its connection, at once; the next one goes 10 ms later, so that a page
  that gives up sixty does not send them all on the way. An `<img>` that is given another
  address, or none, gives up the picture before if nothing else in the page waits for it
  (it was loaded to its end). HTTP/2 stays as it was: one connection for everything, and only one is opened until a server has said which it speaks.
  Six answers that never end (long polls, films paused in the middle) keep a server's others
  waiting, as in Firefox and Chromium. 140 pictures of 20 to 60 ms take 0.98 s instead of 0.88
  (Firefox 1.28, Chromium 1.02), with 6 connections instead of 138. Not done: that the tab in
  front goes before others, and `fetchpriority`. `kwebt/hostlimit.py` (also `firefox`, `chromium`).
- **Servers with old cipher suites** (2026-12-26). kweb's hello names the suites that Firefox's
  names, and rustls has not all of them: a server that picked one of the others was a page that
  could not be loaded ("SelectedUnofferedCipherSuite"). Two are there now, ECDHE with AES-CBC
  and SHA-1, which are the best a Windows Server 2012 with an RSA certificate has
  (`servo-net/src/cbc.rs`). Their records are made and opened by AWS-LC's code for them, the
  same that Chromium uses: how long it takes says nothing about what was wrong with a record
  (Lucky 13), which is why none of it is kweb's own. They come after all others in what
  kweb prefers. *Not there, on purpose,* are the four with RSA key exchange. Whoever records
  such a connection and gets the server's key years later reads all of it, and servers have had
  holes there time and again (Bleichenbacher's attack, ROBOT). A server that only prefers one
  of them is asked a second time, with a hello that leaves the four out, and is remembered
  until Kite ends; one that has nothing else cannot be opened, and Kite says why. (Firefox
  opens it.) `tls/suites.py` (also `firefox`), with records damaged on their way.
- **A cookie with an attribute of more than 1024 bytes** is kept without that attribute, as in
  Firefox and Chromium. `bg/cookieattr.html`.
- **On YouTube kweb goes by its engine's own name.** YouTube's check (BotGuard) refuses a
  browser that says it is Firefox and is not quite: captions came back empty, and videos
  ended after some 45 seconds for visitors it did not know. Every step towards Firefox
  left that as it was; saying "Servo" ended it, on youtube.com and in players on other
  sites, signed out in a private window with cookies refused as well (tried
  2026-12-19). So YouTube's pages, and its players in other sites' pages, are told Servo
  while the page around them is told Firefox (`util::is_youtube`; not
  `accounts.youtube.com`, a step of Google's sign-in). A user agent chosen for the site,
  the page around it or all sites goes before it. `engine.kwebOwnNameOnYouTube`, Settings →
  Web Engine → Identity. `kwebt/ytname.py`, against a stand-in for YouTube.
- **Names Firefox has and kweb had not.** Compared name by name (`bg/names.html` in
  `target/kite-test`), and added where there is something behind them: what every element
  has (`inputMode`, `enterKeyHint`, `ariaControlsElements` …), storage access for
  documents in frames, `display: -webkit-box` as older sites use it, Gecko's older
  property names, classes for SVG's other elements, the device motion events. An `img`
  lacks none now, a style 26 of 1192, a window 186 of 996. Left out on purpose are names
  with nothing behind them, which would send a site down a path that fails: WebRTC,
  service workers (there since 2026-12-26, "Service workers" below), media keys, WebCodecs, speech, WebTransport, notifications, locks.
  (WebCodecs came on 2026-12-26.)
  (`-webkit-text-fill-color` was left out too, with which headings in a gradient would
  have vanished; it came with `background-clip: text` on 2026-12-23, as did text to
  speech.) Found on the way
  and fixed:
  `justify-content: flex-start` and `start` were swapped in `row-reverse`.
  `bg/members.html`, `bg/oldbox.html`, `bg/flexalign.html` against Firefox.
- **Names kweb had and Firefox has not** (2026-12-21) came in with the camera, notifications
  and link handlers, though a page can tell by them that this is no Firefox. Gone:
  `navigator.unregisterProtocolHandler`, `badge`, `image`, `renotify`, `timestamp` and
  `vibrate` of a `Notification` (still read from its options), and `OverconstrainedError`: a
  camera that isn't as asked for is refused with Firefox's `MediaStreamError`, which has the
  same `name` and `constraint`, no name on the window and is no `DOMException`.
  `kwebt/ffnames.py`; `kwebt/fxprobe.py` compares all names and belongs to every change
  that gives pages something new.
- **An hour-long video** (2026-12-21: hovering one on YouTube, to see the controls,
  made the processor busy). Whoever asked what a Media Source video has buffered had it
  counted from all its frames, 40 ms with an hour of it there, and a player asks at each
  picture while its controls show; and the thread that feeds the decoder went through all
  frames four times a second. Now the ranges are kept as frames come and the feeding looks
  only when something came (`crates/kweb-mse/README.md`). An hour buffered, playing, release
  build: 129 % of a core asked at each picture and 35 % not asked, now 5 % either way.
  `kwebt/buffered.py`; `site/cpu/longbar.html` is a player's bar of 40 chapters, which was
  not it.
- **Videos reach their end** (2026-12-21). At the end the position is the length, whatever the
  player said last (`stand_at_the_end` in `htmlmediaelement.rs`): it was a little short of it
  for most, so "ended" came while `video.ended` stayed false and the video not paused, for
  files too. Some media sources whose sound and picture don't end together never ended, nor
  did a video sent to its very end. `play()` after the end of a sound now and then went on
  "seeking" for ever (GstPlay says "done" with the place it remembers when the pipeline can't
  tell; `connect_seek_done` in servo-media-gstreamer asks again). `kwebt/mseend.py`: 54
  answers of Firefox's.
- **The live edge** (2026-12-21). A live stream with `autoplay` and less than 8 seconds in
  reserve never began (3 now, as in Firefox); with a second in reserve playing began late and
  stood a second before the edge (now what the decoder keeps back and a little: it is asked);
  a jump to the edge, "go to live", had no picture and no "seeked" until the next piece came
  (at once now; Firefox waits at the very edge as well). Pieces that come unevenly make it
  stand less than before, and nothing is skipped. `kwebt/liveedge.py`.
- **The pointer in a frame** (2026-12-21: Twitch's controls could be called up only
  from one row of pixels at the bottom of the video, and went away at once). When it goes
  into a frame, the documents around that are now told that it is over the frame's element:
  what holds the frame stays hovered and hears no `mouseleave`. They were told that it had
  left them altogether. Many Twitch channels lay an extension's frame over the whole video.
  `kwebt/framehover.py`: a frame in a frame, of the same site and another, 33 answers of
  Chromium's.
- **What lies over a frame can be clicked** (2026-12-21, the same: the buttons showed and
  none could be clicked). The document an event goes to is found by WebRender, which knew
  one area for each document, below all it has: a button, menu or dialog over a frame was
  not there for it, and the frame got the click and the wheel; `pointer-events: none` on a
  frame counted for nothing. It is told now of each box and text painted over a frame
  (`frames_painted` in servo-layout's `display_list/mod.rs`; a page without frames has
  nothing more than before). `kwebt/frameover.py`, 23 answers of Chromium's.
- **`KWEB_DOM_TRACE=<part of a script's address>`** writes to the standard error stream
  what a script with such an address asks of the DOM (getters, setters, methods, with
  what they gave or threw, and names the window does not have). The page is not changed and
  cannot tell. Not seen: JavaScript's own objects, and properties DOM objects lack.
- **A drag keeps up with the pointer.** Kite waited for the page's answer at every move of
  a drag, up to a frame each, while a mouse tells hundreds of moves a second: it was
  seconds behind, and the page showed nothing of a list being sorted until after the
  drop. It waits now only where the answer counts (`KwebView::dragMoved`).
  `kwebt/dragrate.sh`: 1750 moves in 4.2 s, the last one handled 4.6 s late before, at
  once now.
- **Where the user is, and notifications** (2026-12-20). Both are asked about in the bar over
  the page, and the answer is kept with the site's settings, for both engines
  (`siteanswers.rs`; in private windows until the last of them is closed). The engine looks
  there itself (`kweb::Config::permissions`), so `Notification.permission` and
  `navigator.permissions.query()` are right from the start.
  - *Geolocation*: places come from GeoClue over D-Bus (`kite-core/src/location.rs`), not from
    Qt Positioning, whose GeoClue plugin many systems don't have installed. It runs only
    while a page that is seen waits or follows; not for a hidden tab or a page kept for Back.
    If GeoClue refuses, or there is none, the page hears "unavailable" and Kite says why.
  - *Notifications* (`notices.rs` in servo-script): shown by the desktop with the site's name
    and their picture (not in the Flatpak, whose files the desktop doesn't see); `click`,
    `close`, `close()`, tags. A click brings the page to the front unless it prevents that.
    They go with their page. One without a picture never showed, and the page stood still
    while the user was asked.
  - *Buttons, and options that go against each other* (2026-12-21): `new Notification()` threw,
    as the standard has it, for `actions`, for `renotify` without a tag and for `silent`
    together with `vibrate`. Firefox takes all three, so kweb does: up to two buttons are
    shown, and pressing one is a `click` which doesn't say which it was, as there.
  - *Frames*: one of another site never shows notifications, and asks for the place only if
    its element says so (`allow="geolocation"`). What the user allows a page was any frame's.
  - *Of a service worker* (2026-12-26; `kept_notices.rs` in servo-script, `site_notices.rs` in
    `crates/kweb`): `registration.showNotification()` and `getNotifications()`. Kite keeps
    these, not a page: they stay when the site's last tab is closed, and end with the
    registration or with Kite. A click starts the worker if need be (`notificationclick`, with
    the button's `action`), which may then open a page or bring one to the front
    (`clients.openWindow()`, `client.focus()`; Kite's window too, if it is minimised).
    `notificationclose` when the user puts one away. At most 50 of a site at a time, the oldest
    make room. One that was clicked is gone from the desktop, and from `getNotifications()`.
    Kite takes them all away as it closes. If it crashed, one may be left on the desktop: a
    click on that does nothing.
  - *Tags and `navigate`*: one takes the place of another with its tag, whether a page or a
    worker showed them. With `navigate` (in the options, or a button's) a click opens that
    address and no event is fired. Both as in Firefox 162.

  A page that asked in its first script, as the first of its tab or loaded again, was never
  answered: Kite heard that the page had begun only after its question, and took that for the
  page before's.

  `kwebt/asks.py` (and `asks.py private`), with `mock_desk.py` in the desktop's place;
  `kwebt/askonload.py`.
- **Push messages** (2026-12-26; `crates/kweb-push`, `push.rs` and `dom/push/` in servo-script,
  `push.rs` in `crates/kweb` and `crates/kite`): a site's server reaches its service worker
  while the site isn't open, mostly to show a notification.
  - *The way of a message*: the site's server sends it to an address at a push service on the
    internet; from there it comes to the desktop's distributor (a D-Bus service, KDE's is
    `kunifiedpush`), which hands it to Kite. That is UnifiedPush. Kite has no connection of its
    own to a push service. Which one it is, the user chooses in System Settings → Push
    Notifications. A site's server sees that service's address, and only what is encrypted for
    this subscription (RFC 8291, `aes128gcm`) goes through it.
  - *Who may*: the answer about notifications holds for push messages too, as in Firefox. If it
    is taken back, the subscription ends. A subscription belongs to a registration and ends
    with it, so also when the site's data is deleted or its container. It is kept in the
    profile (`push/`), sealed with the cookies' key. A start without that key (the wallet stays
    closed) has no push messages and leaves all as it is; taken for none, every subscription
    would be given back. A site may have 50, and ask for 16 at once. In a private window a
    subscription is only kept in memory, ends with the last such window, and the push service
    isn't told the site's name; a Kite that is private as a whole has none. A page of another
    site's in a frame gets none.
  - *To the worker*: a message is an event of the keeper's ("Service workers" below), which
    starts the worker for it. If kweb's engine isn't running yet, Kite starts it, without a
    page. A worker has 60 seconds for a message at most, as in Firefox, may open no window for
    it, and has at most 50 of them waiting.
  - *Quiet ones*: a site that sends messages without showing anything loses its subscription
    after at most 16 of them, fewer the longer the user hasn't been there, and can have a new
    one after the next visit. Firefox's rule, and its numbers.
  - *While Kite is closed*: the bus starts Kite with `--keep-push-messages`, for which Kite
    writes a service file (`~/.local/share/dbus-1/services/io.github.n4n0gh.kite.push….service`)
    while there are subscriptions. That shows no window and starts no engine. It puts the
    message, still encrypted, into the profile and ends after ten seconds; Kite reads it at its
    next start. At most 20 wait for a subscription, for at most 28 days. (While they come so fast
    that nobody takes them, up to 100 for a moment: whoever knows the address can send without
    end.) If Kite is in a folder with a backslash or a new line in its name there is no service
    file: the two buses read those differently.
  - *Unlike Firefox*: `pushsubscriptionchange` names the new subscription if only the address
    has changed (the standard; in Firefox the site has to subscribe anew each time).
  - *Setting*: Settings → Privacy → "Let sites send push messages", on; off at the welcome
    page's highest level. Turned off, all sites are unsubscribed and find no `PushManager`.

  `kwebt/pushservice.py` (the crate; with `kde` against the real `kunifiedpush-distributor`),
  `kwebt/pushpage.py` (from a page to the site's server and back), `kwebt/pushkite.py`
  (Settings, permissions, deleting, a message while Kite is closed), `kwebt/pushsealed.py` (a
  start without the wallet's key), `kwebt/pushclicks.py` (in Kite from the server to the page a
  click opens), `kwebt/pushwayland.py` (a click brings Kite to the front, on a KWin of the
  test's own), `kwebt/pushforged.py` (a page process after another site's). All on private
  buses, with `mock_push.py` for the distributor, `pushserver.py` for the push service and the
  site's server and `mock_desk.py` for the desktop. What Firefox does: `bg/pushshape1`,
  `pushflow1`, `pushwhere1`, `pushnav1`.
- **Camera and microphone** (2026-12-20; `crates/kweb-capture`, `capture.rs` and
  `dom/media/mediadevices.rs` in servo-script). `getUserMedia()`, `enumerateDevices()` and all
  a track has: its name, `enabled`, `stop()`, `clone()`, settings, `ended`. Servo's own opened
  the first device there was without a word to the user, and was off here.
  - *The question* is in the bar over the page, one for both if a page asks for both. The
    answer holds for that page only, until it is left or loaded anew: nothing is kept, as with
    QtWebEngine's. Until then a page hears that there is a camera or a microphone, not which.
    Its names for them (`deviceId`) are its site's own (a hash with `device-salt` of the
    profile's kweb folder; another one in private windows).
  - *In use*: a red sign at the tab, and one in the address bar with "Stop Using …", which the
    page hears as `ended`, and which takes the answer back: the page has to ask again, as in
    Firefox. Leaving the page, closing the tab, or its crash lets go of them; a
    page kept for Back doesn't have them any more.
  - *One device, one opening*: all tracks of it get the same pictures and sound, each in its
    own time (`Ear`). It is closed with the last one. (So a page that asks for another size of a
    camera that is open, even an `exact` one, gets it as it is; `getSettings()` says how.) A video that is paused gets one picture,
    so `loadedmetadata` comes for pages that wait for it before they call `play()`.
  - *Pulled out*: the track ends. (A sound server would go on with another microphone.)
    `devicechange` comes while something is open.
  - *Frames* of another site need `allow="camera; microphone"`. `iframe.allow` set by a script
    did nothing before: Servo had no such property; that was so for the place, too.
  - *Where from*: the sound server (Pulse, which PipeWire answers for), Video4Linux; PipeWire
    for cameras only it knows. In the Flatpak cameras come by the desktop's portal
    (`kite-core/src/camera.rs`), which asks once itself. **Not tried yet**: a real camera, and
    the portal.
  - Not there: `applyConstraints()` takes note only; choosing among several devices in the
    question (the system's choice is used, unless the page names one). Echo cancelling, noise
    suppression and gain, sharing the screen and calls came later (below).

  `kwebt/capture.py` with made-up devices (`KWEB_TEST_CAPTURE=1`, also `none`, `busy`), and a
  microphone on a sound server of its own (`ownsound.sh`): it never opens the real ones.
- **Calls and data between browsers (WebRTC)** (2026-12-20; `crates/kweb-rtc`,
  `dom/webrtc` in servo-script). `RTCPeerConnection` with what Firefox has of it but identity
  providers: offers and answers, transceivers, `addTrack`, `replaceTrack`, `setParameters`
  (sizes, rates, several layers), data channels, `getStats()`, `restartIce()`, rollback,
  `RTCRtpSender/Receiver.getCapabilities()`, certificates, ICE errors. Servo's had a beginning
  of it (one server, no senders) on GStreamer's `webrtcbin`, and was off.
  - *What both sides say* is made here (`jsep.rs`), word for word as Firefox does
    (`tests/negotiation.rs` against what Firefox said), with its numbers for codecs: sites
    take kweb for Firefox. Only what is agreed goes to `str0m`, which does the connection (ICE,
    DTLS, SRTP, SCTP), resends what is lost, and finds how much the line takes.
  - *Codecs*: Opus, G.722, G.711; VP8, VP9, H.264 (if there is an encoder, openh264 or x264)
    and AV1 (libaom; since 2026-12-26), offered in Firefox 162's order and with its numbers.
    Sent at the rate the line allows, as large as asked. Pictures are cut into packets and
    put together again here (`packets.rs`, by RFC 7741, 9628, 6184 and AV1's own rules), so that a
    page can have them in between. What comes goes through a jitter buffer; a decoder that has
    lost its way asks for a whole picture. `red` and `ulpfec` are agreed on as Firefox does,
    and what is wrapped in them is taken out; but losses are mended by asking again, not from
    the packets for that (they go over the header as it was sent, which `str0m` doesn't show).
  - *Bad lines* (2026-12-26). What is late is waited for as long as the late ones of the last
    seconds took, 80 to 800 ms (`Patience` in `media.rs`): what is asked for again needs the way
    there and back, and with 80 ms for all, 5 % loss over 120 ms cost a quarter of the pictures.
    Sound and pictures wait the same, so that lips and words stay together.
    A packet missing from a picture is waited for longer still, up to 2 s: with one given up, nothing
    can be shown until a whole picture has come, which is larger than what is missing.
    But not what mends others (`ulpfec`, which Chromium sends once something is lost): it isn't sent
    again, and none of the pictures misses it. Their own numbers tell that, or, as Chromium's VP8 has
    none, the time from one to the next, in which there is no room for another (`Between` in
    `packets.rs`). Packets go into
    GStreamer's jitter buffer with the time they were due (`Arrivals`), not the one they came at:
    a queue that filled up on the way was a new beginning to it, and later pictures were shown a
    second too late. What goes out fits the line (`Fitting`): an encoder can't put a picture in
    which much moves into any number of bits, so what was too much went out all the same, and
    then all of it was lost. Pictures are left out now while there is no room, made smaller in five
    steps where that is not enough (not below 320 × 180, and never a shared screen, which is to
    be read), and larger again after a while with room, as Firefox and Chromium do it. The
    estimate of the line's room is taken as it comes, not as the mean of three seconds. What is
    sent again is taken off it, up to half: it needs its part of the line too. (`str0m` drops
    all that is to be sent again once that is over 15 %, which 5 % loss with packets out of order comes
    to: half is allowed.)
    `packetsLost` is counted (it was guessed from the last report). `kwebt/rtcloss.py` has calls
    with Firefox, Chromium and kweb over a line that loses 5 %, gets narrow, is cut for three
    seconds and is good again (`hard`: 1280 × 720, all of it moving, over 1.5 Mbit/s for both
    ways). Right after a sudden loss of most of the line, pictures can stand still for some seconds.
    `kwebt/callparts.py` is a call within one page, for quick checks: from a canvas and from Web Audio,
    through workers, with a telephone's keys. `RUST_LOG=kweb_rtc=debug` says what a call does.
  - *Encoded transforms* (2026-12-26): what goes and what comes passes through a worker of the page
    (`RTCRtpScriptTransform`, `rtctransform`, `RTCEncodedVideoFrame`/`AudioFrame`,
    `generateKeyFrame()`, `sendKeyFrameRequest()`), which is how calls are encrypted from end to
    end. `transform.rs` holds the frames, `dom/webrtc/rtcrtpscripttransformer.rs` is the two
    streams of the worker. A worker that is slow holds up only its own frames; one that is gone
    lets nothing through. Compared with Firefox 162 answer by answer (`bg/rtctransform1.html`),
    and in calls with Firefox and Chromium that both encrypt with AES-GCM
    (`kwebt/rtccrypt.py`). Where Firefox leaves a promise open for ever once the transform is taken
    away, kweb rejects it (InvalidStateError); a worker that is gone is an InvalidStateError
    and not Firefox's own `NS_ERROR_FAILURE`.
  - *A telephone's keys* (2026-12-26): `RTCRtpSender.dtmf`, sent as RFC 4733 events in place
    of the sound, and played when the other side presses them, as Firefox and Chromium do.
  - *Addresses*: with "Hide local network addresses from WebRTC" (on by default) the other
    side gets a name (`<random>.local`, answered by multicast DNS as in Firefox and Chromium)
    and only the address the system goes out by is used. Names need multicast DNS let in by
    the firewall; this computer's isn't (Firefox's names don't work here either).
  - *Servers*: STUN, and TURN over UDP, TCP and TLS (`turn-client-proto`).
  - *Kite*: Settings → Privacy → "Let pages connect to other browsers directly (WebRTC)", on.
    Connections end with their page.
  - Tried with Firefox and Chromium, both ways, sound, pictures and data (`kwebt/rtcpair.py`
    in a network of the test's own: `target/kite-test/ownnet.sh`).
  - *A microphone's sound* goes through GStreamer's `webrtcdsp` (Google's audio processing):
    echoes of what calls play are taken out (one probe for the program, `kweb-capture/src/
    echo.rs`), noise too, and the loudness is kept even, as the page asks
    (`echoCancellation`, `noiseSuppression`, `autoGainControl`, all on unless it says no, as
    in Firefox). Made-up devices are not worked on. `kwebt/rtc.py` measures it on a sound server
    of the test's own: an echo at −17 dB is gone with the canceller (under −90 dB).
  - Several layers are sent, and one is received, as in Firefox: its answer to an offer with
    layers says nothing of them (no `a=rid`, no `a=simulcast:recv`), so nobody sends it more.
  - Not there: identity providers, `RTCDataChannel` in workers.

  `kwebt/rtc.py` and `rtc.py kite`.
- **Sharing the screen** (2026-12-21; `kweb-capture/src/screen.rs`).
  `navigator.mediaDevices.getDisplayMedia()` as Firefox has it on Wayland: after a click or a key
  (else `InvalidStateError`), the desktop's ScreenCast portal shows its own picker (screens and
  windows, the pointer drawn in), which is the question: nothing is remembered, and nothing is
  shared without it. The pictures come by PipeWire (`pipewiresrc`, the last picture again each
  second while the screen stands still), as a track like a camera's: shown, recorded, sent in a
  call. `getSettings().displaySurface` says "monitor" or "window". `stop()` ends the portal's
  session; the user stopping it from the desktop ends the track (`ended`). A size the page asks for makes
  the picture smaller in its own shape, never larger; a rate it asks for as most is kept to. Kite's camera sign
  stays off (the desktop shows its own). No sound (Firefox shares none on Linux); the picker is
  not placed over Kite's window. Test `kwebt/screen.py`: made-up screens (`KWEB_TEST_SCREEN`), then
  a stand-in portal (`screenportal.py`) on a private bus with a screen of a private PipeWire
  (`ownsound.sh`, `screenreal.sh`).
- **Recording** (2026-12-20; `kweb-capture/src/record.rs`, `dom/media/mediarecorder.rs`).
  `MediaRecorder` as Firefox has it: WebM (VP8, Opus) and Ogg (Opus), its defaults (Ogg for
  sound alone), `start(timeslice)`, `pause()`, `resume()`, `requestData()`, `isTypeSupported()`
  (VP9 and MP4 refused, as there), and its errors. Canvases give their pictures as they change
  (`captureStream()`, at most at the rate asked for), and Web Audio's
  `createMediaStreamDestination()` its sound: both are tracks like a camera's, to be shown,
  recorded or sent in a call, and heard by Web Audio again (`createMediaStreamSource`; its reader
  started without waiting for a first block, which Web Audio's small buffers never made).
  `kwebt/record.py`, against what Firefox did. Since 2026-12-26 a canvas's track is Firefox's
  `CanvasCaptureMediaStream` too, with `requestFrame()` (the next change is taken, for
  `captureStream(0)`), and a change that comes sooner than the rate allows is taken when its time
  has come (the last one before a pause was lost). A canvas that has another site's pictures on
  it gives none any more: `captureStream()` is a SecurityError, and a stream that is running
  stays at its last picture. Before that such pictures went out through the stream, for the page
  to read. `bg/canvascapture1.html`, against Firefox.
- **One page's fault is one tab's.** On pokebonk.com (2026-12-20) WebRender gave up on a box
  that clips a layer turned in space, where the layer holds shapes it draws in tiles: the
  clip is asked for relative to the layer, which lies in it and not the other way around.
  Its thread ended, the next move of the mouse over the page ended kweb's own thread, on
  which all tabs hang, and nothing was done any more: closed tabs played on, new ones
  stayed empty. Now:
  - the transform is worked out by way of the root (`get_relative_transform_by_root`);
    `kwebt/clip3d.py` draws 64 pages made at random of such boxes;
  - a view whose painting ends says so (`Event::PaintingLost`): its tab shows the crash, its
    page ends with its sound, and a reload makes another view (without the old one's
    history and session storage);
  - a fault (a panic) in a piece of the engine's work ends that piece (`guarded` in
    `engine.rs`); more than twelve in ten seconds end the engine;
  - an engine that ends says so too (`Event::EngineEnded`): its players are silenced, and
    Kite goes on with QtWebEngine until it is started again, after a notice.

  `kwebt/lostpaint.py` (Xvfb) and `wl/steps-lostpaint.sh` (graphics card) bring it about with
  `KWEB_TEST_PAINT_PANIC` and `KWEB_TEST_PANIC`.
- **Canvases painted by WebGL, drawn elsewhere.** `drawImage` of one was an
  InvalidStateError (the same game's medals, on every frame), and `toDataURL`,
  `createPattern`, `createImageBitmap` and textures made of one were upside down, and of
  whichever framebuffer the page had bound. `kwebt/gltocanvas.py`, as in Firefox.
- **Web Audio that games can lean on** (pokebonk.com again, 2026-12-20):
  - A closed `AudioContext` has no thread any more, and was still asked: `currentTime` and
    the `value` of a parameter ended the tab. It answers what it was last.
  - The audio thread ended over a reverb (`ConvolverNode`) whose input fell silent and over
    a loop whose end lies past its sound, and spun for ever on `setTargetAtTime()` with a
    ramp after it: no sound, or a page that stands still.
  - The values of parameters over time are computed anew (`param.rs`). An event did
    something only on its very tick: what a script asked for "now" came too late and was
    lost, and steps of parameters computed once for a block (`playbackRate`, a
    compressor's) with it. 34 of 55 cases were not as in Firefox or Chromium.
  - `suspend()` and `resume()` in a row ended as the first had it.
  - All that a page has sent is done before the next 128 samples, not one thing for each.

  - What has been played goes (`graph.rs`). Every node a page had ever made was kept and
    computed for each 128 samples, with a search of them all for cycles: after four
    minutes of the game the thread used a whole core, the sound was gone and the page
    waited for it. Now a source that has ended leaves the graph, and so does a node the
    page has let go of (`NodeHold`) once it has faded out; only what sounds is computed,
    in an order that is kept until something changes. 40 sounds a second: 7 % of a core
    after 5 seconds and after 55.
  - The waves of oscillators are worked out once and shared. Each had its own, and one
    whose pitch went down had it made again for nearly every sample.
  - The page waits for the thread neither for the time nor for a new node.
  - Analysers hear what is connected to them also when they lead nowhere, show silence when
    there is some, and have a fast transform for their spectrum.
  - A sample that is no number (a filter swept too far) is not kept in filters and
    compressors for good. A muted context goes on, so that its sounds end.

  - A node that hears something, is heard by nobody and has been let go of (the analyser of a
    level meter that a page makes anew again and again) was dropped while the order still had
    it: the thread ended, and the page was silent from then on (2026-12-26, `bg/analysergone1.html`).
    Kite 1.1.10 fell over it in use ("called `Option::unwrap()` on a `None`
    value", graph.rs:768). A place that is empty by now is no reason to fall over any more,
    whichever list names it, and the graph has tests of its own: 600 graphs built, played and
    taken apart at random, beside a model that keeps every node (`cargo test -p
    servo-media-audio --lib`; `kwebt/audiogone.py` for a page with five kinds of nodes).
  - `WaveShaperNode` (2026-12-21): the node servo-media had, now with its page side, as Firefox
    has it: a curve may be set again, its copy reads back as the same array, `oversample` can
    change (an unknown value ignored); rendered values Firefox's to the fourth place, oversampled
    too. `kwebt/shaper.py` against Firefox.
  - `getFrequencyResponse` (2026-12-21): the biquad filter's, which was missing (by the
    coefficients its sound is filtered with, for the parameters' values as they are), and the IIR
    filter's, which took Hz for fractions of the Nyquist frequency (NaN from 1 Hz on) and had its
    phase the wrong way round. Both Firefox's to the fourth place (its arithmetic: single
    precision over Nyquist, Horner's rule from the highest power). In `kwebt/shaper.py`.

  `kwebt/audioclosed.py`, `audioparam.py`, `audiograph.py`, `audioload.py`, `audiofuzz.py` (graphs made at random).
- **No crashed tab from where a box was in an older tree.** A tab ended at the end of a
  YouTube video (Kite 1.1.7, "index out of bounds: the len is 303 but the index is 306").
  Each box keeps the number of its node of the scroll tree from the last stacking context
  tree that had the box in it. A tree that leaves it out because it is far away, or does
  not go into a box with `content-visibility: hidden`, has other nodes and maybe fewer.
  Two ways to read such an old number were found: `offsetTop` and the like looked whether
  the tree had the box asked about, not whether it had its `offsetParent`, and nothing
  looked at boxes in hidden contents. The number is now only given for the tree that set
  it (`BoxFragment::spatial_tree_node_in`). Which of the two YouTube's page met is not
  known (the report's backtrace has no names). `site/staleid1.html` ended its tab both
  ways before.
- **A frame found by name through a parent of another site.** `parent.frames["name"]`
  threw "SecurityError: The operation is insecure." when the parent was another site's
  page, since that page is on another thread and Servo asked only it for its frames'
  names. reCAPTCHA's challenge frame finds its checkbox frame so, and never answered
  (KDE Identity's sign-up). The frames this thread has pages in are known here by name
  and are found now; others stay refused, as in Firefox. `site/namedframe`,
  `kwebt/namedframe.sh`.

- **What a survey of 114 popular sites turned up** (2026-12-26; Kite, Firefox and Chromium side
  by side). The pages for it are in `target/kite-test/bg/sites/`, the tools in
  `target/kite-test/survey/`. By part of the engine:
  - *Tabs that ended:* text with a vertical `writing-mode` in a flex row whose width is asked
    for (a float, a table cell; `vertrow`), `MediaRecorder.isTypeSupported()` before
    anything else (`recsup`), a page that closes, opens or drops its document while the
    parser is at work (`dw/`), a `<link>` changed while its sheet loads, and restyles lost
    when a sheet came together with other changes (`sheetdirty`).
  - *Fonts:* variable web fonts have their weights again (the painter had found the system's
    FreeType: `wr_glyph_rasterizer` is patched), fonts with faults in tables that other
    browsers let pass are taken (`fontsan` is patched), a sheet that comes twice keeps its
    fonts (`fontagain`), `local()` takes the face of that name and not any of the family
    (`localfont`), a width the family lacks no longer upsets the weight (`fontwidthmatch`),
    icon fonts on emoji code points aren't coloured (`emojifont`), U+2011 falls back to a
    hyphen (`hy2`).
  - *Lines:* `text-wrap: balance` with a clamp or a long word (`balanceclamp`,
    `balanceword`), `-webkit-line-clamp` only on `-webkit-box` (`clampdisplay`), U+2028 and
    U+2029 end a line (`trailspace`), `::first-letter { float: left }` is a dropped capital
    (`dropfloat`).
  - *Flex, grid, tables:* sizes of items with padding or with pictures in per cent
    (`flexborderbox`, `compress`, `flexmin`, `gridmin`, `aspectmin`, `ratiofit`), baselines
    of items without text, and of an inline-block the first baseline of the flex or grid
    container in it (`flexbaseline`, `lastbaseline`), a subgrid's own gap (`subrowgap`),
    fixed tables and cells with per cent (`fixpct`, `cellpercent`). Percentages are worked
    out in sixtieths of a pixel, so that three thirds fit (`uvp`, `calcrow`).
  - *Pages that move:* `position: sticky` in inline elements and with a transform
    (`stickyinline`, `sb6` to `sb8`), the height of the page after a box placed absolutely
    has changed (`shrinkover`), `focus()` on a frame doesn't scroll to it (`framefocus`),
    hovering follows a page that moves under the pointer (`scrollhover`). Kite's own scroll
    handles go away with their box (`barstays`).
  - *SVG:* sprites, `<symbol>`, `var()`, gradients and markers of another drawing (`useuse`,
    `svgsprite`, `svgvaruse`, `svgmarkers`), `<view>` and `#svgView()` (`svgview`), sizes
    without a viewBox or in per cent (`svgext`, `svgpct`, `svgresize`, `flexsvg`),
    clip-path, mask and filter from sheets (`svgcss`), files in UTF-16 or Latin-1 (`svgenc`).
  - *Network and time:* pictures don't wait behind all else a page has to do (`busyicons`),
    cookies over 4096 bytes are ignored as in other browsers (flickr.com answered "400 Bad
    request" from the second page on; `bigcookie`), `document.open()` leaves the window's
    clock alone (`opentimeline`), and video frames no longer pile up when painting is slow
    (12 GB on openai.com; `bigvid`).
- **Back that did nothing, and windows of other sites** (2026-12-26, from the same survey: on
  heise.de, amazon.de and others Back led nowhere after a search). The tools are again in
  `target/kite-test/survey/`; what is expected was measured with Firefox and Chromium.
  - *What makes a history entry.* A navigation a script begins, or a form it sends, replaces
    the page's entry only while the page is still loading *and* the user has not just done
    something in it. Servo replaced it whenever the page was not done loading, so a search on
    a page with a slow advertisement took the place of the page it was typed in
    (`backloading.py`).
  - *Entries nobody asked for.* What a page or a frame of it adds without the user having done
    anything there in the five seconds before (advertisements that load their frames twice,
    `pushState()` at the start) is passed over by Kite's Back and Forward and is not in the
    button's list, as in Firefox. `history.back()` and `history.length` count them
    (`backframes.py`). A frame sent to the address it has replaces its entry.
  - *`load` that came late or never.* It no longer waits for pictures with `loading="lazy"`
    that are far away, for frames that turn out to be downloads or empty answers (204), and a
    document made with `DOMParser` no longer says to Kite that the page has loaded
    (`loadblock.py`).
  - *`loading="lazy"`* on pictures and frames is there: they are fetched when they come within
    600 pixels of what is seen, in boxes that scroll and in frames, too, and before printing.
    As in Firefox a frame of another site cannot tell from it where it is on the page
    (`lazyload.py`).
  - *A picture whose address changes* stays until the new one is there; its box had shrunk to
    nothing in between, and the page jumped (`imgswap.py`).
  - *Windows of other sites.* A link with `target="_top"` in another site's frame, a form sent
    into such a frame (payment and sign-in pages do that), `window.open(address, name)` and
    `parent.location = …` did nothing: Servo gave up when the page there was in another script
    thread. Now the constellation is asked (`KwebNavigateOther`), and it says who may:
    a page may send the frames in it elsewhere, frames of its own origin, and tabs it opened;
    a frame may send the page around it elsewhere only just after the user has done something
    in it, and not if its sandbox forbids that. `javascript:` never goes from one site to
    another. The page that is sent away learns the site it goes to, for `beforeunload`, but
    not the address nor what a form holds (`told_to_page_that_goes`). Windows are found by
    name across sites, as far as the one that looks may send them elsewhere (`crossnav.py`,
    `framename.py`).
  - A frame's `name` attribute counted only when the frame was put in the page: named later, a
    form or link sent to it opened a tab. Now it names the frame's window whenever it changes
    (`KwebNameFrame`), as in Firefox; Chromium does as Servo did. And a frame keeps the name
    that its page gave itself (`window.name`) when another page comes in it, of another site
    too, as in both: the constellation has it and tells each new page (`window_names`;
    `bg/latename.html`, 36 cases, `framename.py`).
- **What that survey had left in SVG, forms and layout** (2026-12-26). As Firefox has it, and
  where the two differ, noted. `usvg` is patched from here on (`servo-patches/`). Pages in
  `target/kite-test/bg/sites/`, held against the other browsers' pictures and numbers by
  `kwebt/surveyrest.py`:
  - *`vector-effect: non-scaling-stroke`* (`nonscaling`, `nonscaling2`; hamburg.de's icons were
    blots, small charts drawn to fit their box had lines as thick as fingers). The renderer
    knew nothing of it. The parser notes which strokes are such, and before the picture is
    drawn at a size, `Tree::with_strokes_as_drawn` (`usvg/src/tree/non_scaling.rs`) writes
    those paths anew: in the pixels they are drawn in, with the width, the dashes and the
    offset as they were said, in a group that undoes the scaling. It is not done when the copy
    of the `<svg>` is written, as that doesn't know a picture file's or a background's size,
    nor what a `viewBox`, a `<use>` and transforms make of it together. Drawings that have no
    such stroke are left alone and cost nothing; in one whose outlines
    would have more than eight million points, the strokes after those are drawn as ordinary
    ones of the right width (a small file of fine dashes took 50 GB). Not honoured within `<pattern>`, `<mask>` and
    `<marker>`, as in the other browsers, and dashes for a `pathLength` are as long as they
    would be without scaling, as there. `isPointInStroke()` and the pointer allow for it.
  - *Markers* point as they do in both others: along the bisector at the start and end of a
    closed path, to the right on a segment of no length (`svgmarkers2`). Left: an arc that is
    drawn as several curves has a `marker-mid` between them.
  - *What a `<use>` shows* (`svgvaruse`, `usematch`) is a shadow tree of the `<use>`, with the
    element it names on top: a page's rules count in it, but not for what is around the
    element in the page (`svg path { fill: red }` says nothing of the paths in a `<symbol>`),
    and `var()` counts where the `<use>` is. Kite wrote the styles that the parts have where
    they are. Now the rules are matched as in such a tree (`matching_in_a_use`), once for each
    element that a `<use>` names, and where others match or a `var()` may mean something
    else, the styles are cascaded anew under the `<use>` (`query_styles_under_use`). What
    no rule sets for a part it has from the `<use>`. (The pointer still finds a stroke in a
    `<use>` as wide as it is where the element stands.)
  - *`currentColor` in a `<use>`* (`usecolor`): an icon in a colour that lets something through
    (`color: rgba(0,0,0,.5)`) was drawn opaque, and a symbol in the same `<svg>` as its `<use>`
    didn't take the colour of the `<use>`. Percentages in a symbol go by the symbol's
    `viewBox`. A marker of another `<svg>` keeps the fill it has there; in an
    `<svg fill="none">` it was empty.
  - *A `style` with a transform or an opacity on the `<svg>` itself* counted twice, for its box
    and in the picture (`nonscaling2`, `cssscale`).
  - *SVG pictures without a size* are 300 by 150 pixels, or what they say of the two; a
    percentage is no size, and with a `viewBox` alone they are as large as fits into that, as
    in Chromium (`svgnosize`). They were as large as their ink. Left: one of 0 by 0 pixels is
    shown as a broken picture.
  - *Entities* that an SVG file declares in its doctype (`<!ENTITY ns_svg "…">`, as Illustrator
    writes) are read (`svgent`). An entity that is not declared is a fault of the file, and one
    that names itself, or grows too large, is left as text (the others show nothing of such a
    file). Entities in files of their own are not fetched.
  - *SVG posters* of videos are drawn (`svgposter`).
  - *Legends* stand on the border of their fieldset (`fieldlegend`, `fieldlegend2`,
    `fieldlegend3`; `servo-layout/flow/fieldset.rs`), also where the fieldset is a flex or grid
    container (`<fieldset class="flex"><legend>`: the legend was one of the items), and a
    fieldset keeps the margins in it to itself. What is absolutely positioned in a fieldset
    begins below its legend.
  - *`appearance: textfield`*, also as `-moz-appearance`, takes the arrows from a number field
    (`spin2`), as nearly every shop's quantity field asks for.
  - *Borders of a gradient* (`border-image: linear-gradient(…) 1`) on boxes that aren't square
    showed only the beginning of it: WebRender took the height for the width (`bordergrad`).
  - *A grid box with an `aspect-ratio`* grows with contents that are higher (`aspectmin`).
  - *How far a page scrolls* follows a `transform` that a script changes again and again
    (`shrinkover`), looked at at most five times a second.

- **Text round** (2026-12-26, from the same survey; `kwebt/textpages.py` compares the pages in
  `target/kite-test/bg/text/` with the answers of Firefox and Chromium):
  - *`line-clamp`* counts the lines of all blocks in the box, however deep, puts the "…" in the
    block that has the last line, and shows nothing of what comes after it (YouTube's Shorts
    titles, tripadvisor). A block that makes a context of its own (a float, a flex box) is not
    counted into, as in Firefox. A box with more lines than it may show is laid out twice, which
    takes about 12 µs for one with 50 words.
  - *List bullets* are Firefox's: its small font of bullets (`servo-fonts/bullet-font.woff2`,
    MPL-2.0) draws the disc, circle, square and the two triangles, so that they have its size and
    distance at any size of text, inside and outside, right to left, and with a `::marker` of
    another colour or size, always on the baseline of the first line. A marker with a font or `content` of its own is drawn as that says.
    A bullet outside stands beside the first line of an item that begins with a block, and may
    make a line of a fixed height half a pixel higher, as Firefox's does by a whole one.
  - *Web fonts* are fetched when a letter needs them, by `unicode-range`, weight, width and style,
    as in Firefox and Chromium: kweb fetched all of a page's at once. A font that is on its way is
    looked up by the character (`PendingFace` in `servo-fonts/font_context.rs`). `font-display` is
    heeded: text is hidden for up to 3 s with `auto` and `block`, shown at once in another font
    with `swap`, after 0.1 s with `fallback` and `optional`; a font that comes too late for the
    latter two is not used on this visit. Text in an `<svg>`, a canvas and a worker asks for its
    fonts too. On a page with 252 faces of which it needs six, kweb fetched 252 files (163 MiB),
    and now the same six (3.9 MiB) as Firefox and Chromium (`bg/text/manyfaces.py`).
    `document.fonts` (`status`, `ready`, `load()`, `check()`, the events) says what Chromium says.
    Firefox differs from both: it sends no `loading` event for the first fonts, also fetches the
    font of an element that is empty or has only spaces, and calls an `optional` font that came
    too late an error.
    A style sheet with fonts that comes when the text is there already has that text laid out
    again, so that it asks for them, but only if it names one of the new families
    (`latefaces.html`: twenty ways for a rule to come late).
    A file whose rule names no weight or style counts as normal, whatever it says itself.
    `kwebt/lazyfonts.py`, `bg/text/fontdisplay.py`, `facedefaults.html`, `svgfont.html`.
  - *Hyphenation* (`hyphens: auto`) has patterns for English and German built in: TeX's
    `hyph-de-1996` (MIT) and LibreOffice's `hyph_en_US` (a permissive licence of its own, after
    Knuth's and the TeX Users Group's). `scripts/hyphenation-patterns.py` makes the two files in
    `servo-layout/flow/inline/hyphenation/`. They are searched as they lie in the program, without
    being read first, and only a word that doesn't fit its line is looked up. Of 477 words and
    settings 475 break as in Firefox (`hyphwords.html`).
  - *Speed:* the layout of 1500 paragraphs of 60 words costs the same number of instructions as
    before, with and without `hyphens: auto` (`bg/text/longtext.html?kind=…`; times are no measure
    on a busy machine, `count.py` beside it counts).
  - *What a page keeps closed*: `hidden=until-found` and the `beforematch` event, and closed
    `<details>`, which are `content-visibility: hidden` now and no longer `display: none`. Find in
    page and links to a fragment open them. A page that measures what is in there before it opens
    it slowly gets the real sizes, and from then on the document's are always laid out; until then
    they cost nothing and fetch no fonts (`SkippedContents` in `servo-layout/context.rs`). What is
    in there has no text for `innerText` and a selection, can't have the focus, and is not told of
    to a screen reader.
  - *Smaller things found on the way:* `system-ui` is the desktop's font (Kite tells kweb which);
    spaces of a fixed width take room at a line's end; bidi isolates are placed as wholes;
    `offsetParent` is also an element with a `transform`, a `filter` or `contain: layout`;
    addresses in a style sheet that a script constructs are relative to the document's `<base>`,
    or to the sheet's own `baseURL` (no font of such a sheet was found in a `srcdoc` frame);
    `scrollHeight` is no longer a pixel more than `clientHeight` for a line of plain text, nor too
    small in a box of `height: 0`; spaces that hang at the end of a line in a `<span>` don't make a
    box scroll; the text of a `<details>` is in a selection that goes over it (it was missing from
    a copied article); a list item in a row with `align-items: baseline` stands there by its text
    and not by its marker; `getComputedStyle(details, "::details-content")` has values.
- **White pages, late fonts, and pages with a service worker** (2026-12-26, the survey's third
  round, with Kite's default settings and at second visits). Tools in
  `target/kite-test/survey/`, pages in `target/kite-test/site/`.
  - *What a page asks for while its service worker answers.* Everything the scanner reads ahead
    (scripts, sheets, `<link rel=preload>`) came out empty when a worker answered: the bytes
    were not kept for the element that comes for them. ardmediathek.de was blank from the
    second visit on (`swparser.py`, 33 cases; `again.py` visits a site three times, the last
    time after Kite was started anew).
  - *The page before stays until the new one has painted.* Kite showed white from the moment the
    server answered. Now the old picture is there until the new page has something to show, for four
    seconds at most, as in Chromium (`servo-paint/old_page.rs`).
  - *The first painting comes while the page is still loading*, 50 ms after there is something to
    show and nothing holds it back, not only when the parser is done. Style sheets hold it back
    only if they apply: not one of a `<link disabled>` (which isn't fetched either), for another
    medium, or an alternative one nobody has chosen; `blocking="render"` does so too
    (`paintwait.py`, 98 cases; `linkdisabled.html`). A link that is enabled again has its sheet
    back at once and tells `load`, so that a page can switch between designs without a flash
    (`kwebt/sheetchange.py`).
  - *`image-set()`* in `content` and in `list-style-image` (cnn.com's lead pictures were missing;
    `contentset.html`).
  - *Line names in subgrids:* those of the parent grid and those of the subgrid's own list are
    known to its items, also as areas, through any number of subgrids, and `getComputedStyle()`
    has them with `repeat()` written out (apple.com's cards lay on each other;
    `subgridnames.html`). A subgrid whose span is automatic takes one track, as in Firefox
    and Chromium, though the standard counts its list of names.
  - *Several CSS animations on one element:* Servo stopped looking after the first that was
    there already, so that the second never began to run once it was no longer paused; they are
    also applied in the order of the list now, and one that begins paused tells `animationstart`
    (`animlist.html`).
  - `getComputedStyle().textDecoration` leaves out the colour if it is the text's own.
  - *Sliders* (`<input type="range">`) are laid out as in Firefox and take a page's styles for
    their parts, `::-moz-range-thumb`, `::-moz-range-track` and `::-moz-range-progress`: price
    filters and volume bars had Kite's own knob on a bar of its own over the page's
    (`survey/sliders.py`). The knob stays within the control at both ends. With `appearance: none` there
    is nothing but the knob, and the control is as low as the page makes it. Rules for
    `::-webkit-slider-thumb` don't count, as in Firefox. *Check boxes and radio buttons* can be
    smaller than 13 pixels; the 1 by 1 ones that menus hang on took their room. `width: auto`
    gives them their own size, and a page's `border` and `padding` for all its fields don't
    make them larger (`bg/sites/smallcontrols.html`). *Fields without a border* (`border: none`)
    and with `box-sizing: border-box` are no longer six pixels too wide and high
    (`fieldborders.html`).
  - *Grid:* columns in per cent of a container whose width comes from `min-width`
    (`gridminpct.html`), and rows that items over several of them share (the Guardian's
    galleries had 120 pixels too much above the headline). `survey/gridfuzz.py` makes
    grids by chance and lists those where Firefox and Chromium agree and Kite doesn't.
  - *`font-size: 0`* takes no room, also with letters of a font that has pictures for them, and
    sizes below one pixel are drawn (`fontsize0.html`).
  - *Answers packed with zstd in several frames* (Spotify's) are read to the end, not to
    the end of the first frame (`survey/answers.py`, 169 cases with the other packings).
  - *Pictures that `content` puts before or after an element* follow its `visibility`
    (`survey/contentvis.py`).
  - *A `<use>` with `href` and `xlink:href`* is drawn (`bg/sites/usehrefs.html`; the renderer took neither).
  - *What changes deep inside an inline `<svg>` is drawn:* a `transform`, `points` or `href`
    that a script sets, elements that come and go below a `<g>`, other text. Only the
    `<svg>`'s own children and styles were watched, and Europe's countries stayed grey on
    european-union.europa.eu (`bg/sites/svgdeep.html`).
  - *A page's icon:* one is fetched of those it names, chosen a tenth of a second after the last, as
    in Firefox (a drawing, or the one of the size that is needed; the next best if it can't be had).
    Kite fetched them all and showed the last. npmjs.com names thirteen, and refused
    pictures of the page, probably for so many requests at once. ICO files whose PNGs have no alpha channel are read
    (`survey/pageicons.py`; `pageicons.py kweb` without a display).
  - *`text-wrap: balance`* also after a float (gov.uk's heading) and beside one
    (`bg/sites/balancefloat.html`).
  - *Subgrids within subgrids*, up to sixteen deep, and none is sized by itself in the
    direction it takes from its parent (figma.com's price table; `subgriddeep.html`).
  - *`min-height` in per cent of a column whose own height is only known once its contents are
    laid out* (zdf.de's teasers had their texts at the top), and items of a flex box that
    leaves exactly nothing over keep their sizes (`colminpct.html`).
  - *`clip: rect()` and rectangles in `clip-path: polygon()`* also cut off fixed boxes inside
    (web.de's pictures that stand still while the text scrolls over them; `fixedclip.html`).
  - *Content-Security-Policy with `'strict-dynamic'`:* an inline script that an allowed script puts
    in runs, whatever its nonce, as in Firefox and Chromium. Bing's weather chart and its map
    were missing. A nonce given by `script.nonce = "…"` alone counts too. And the sample of a
    refused script (`'report-sample'`, trusted types) is cut after forty characters, not
    bytes: cut within an "ü" it ended the tab (`survey/strictdynamic.py`; `strictdynamic.py kweb`
    without a display). Kite has its own copy of the crate `content-security-policy` for it.
  - *A CSS `transform` in the `style` of an element inside an `<svg>`* moves it: with a unit
    (`translate(40px, 0px)`) it did nothing. And long, thin drawings are drawn as large as they
    are up to 16384 pixels, not made at 5000 and stretched (`bg/sites/svgstyletransform.html`).
    `transform: none`, in a style sheet too, puts the attribute `transform` out of force
    (2026-12-29, `svgtransformnone.html`). Left: where a script changes only between `none` and
    no `transform` at all, the drawing is not made anew.
  - *Resource timing of what the cache gave:* `responseEnd`, `responseStatus` and the sizes, which
    were 0 (`survey/cachedtiming.py`).
  - *`upgrade-insecure-requests`* leaves what is on this computer alone (`localhost`, `127.0.0.1`,
    `[::1]`), as in both others: a page under development with that policy had neither sheets nor
    pictures (`survey/upgradelocal.py`; `upgradelocal.py kweb` without a display).
  - *Scripts and sheets with `integrity` whose answer is empty* (a 204 from the cache) are checked
    like any other. It was a panic in Kite's own process, and the page waited for the script for
    ever (`survey/integrityempty.py`, no display).
  - *Filters and sharp edges in inline `<svg>`s:* `color-interpolation-filters="sRGB"`, which drawing programs
    write for every shadow, and `shape-rendering="crispEdges"` had no effect, because the
    renderer didn't know the words in the small letters that computed values have: shadows were
    too light, bars had grey seams. `drop-shadow()` in an element's `filter` wasn't drawn at all, and filter
    functions are no longer cut off half a shape's size around it (`bg/sites/svgcrisp.html`).
  - *The wheel over a fixed box* that has nothing to scroll (`overflow: auto`, as consent dialogs, banners and
    popovers have) moves the page: such a box hangs beside the page's scrolling in the scroll tree, and
    the search for something to scroll ended there (`survey/fixedwheel.py`).

Written but not checked yet: the hovered link's address and the pointer's shape are
passed on to Kite.

Sites tried: example.org, Wikipedia, GitHub, DuckDuckGo's results and MDN render and
can be read, with the icons they draw with CSS masks. YouTube's start page loads and
shows its consent notice. (It did not load at all at first, "client error
(SendRequest)": its pages come with 20 KB of HTTP headers, and the HTTP/2 client in
Servo's network crate refuses a response with more than 16 KB of them. kweb's patch
raises that to 256 KB.)

## What does not work yet

Against what Kite asks of QtWebEngine (the list is from `docs/architecture.md` and a
walk through `WebTab.qml`):

| Kite uses | In kweb |
|---|---|
| `alert`/`confirm`/`prompt` | Done (2026-12-20). A dialog of Kite's over the page (`KwebDialog.qml`), with the page's host over what it says; the rest of the window goes on, and a tab behind shows its dialog once looked at. The page's script stands still until it is answered. Going elsewhere, Back, Stop, Reload and closing the tab answer it no and end the script, so a page cannot hold a tab with a row of them; from a page's second dialog on there is "Don't let this page show more dialogs", until the page has gone. As in other browsers, a frame of another site's and a page that is being left (`beforeunload`, `pagehide`, `unload`) ask nothing: `confirm` is false at once. Test `kwebt/pagedialog.py`. |
| "Leave this page?" (`beforeunload`) | Done (2026-12-20). A page that has a listener for it, and in which the user has done something, is asked before it is left: by a link or a script and by a reload (Servo asks there), for an address typed, Back and Forward (not where the step stays in the page), a tab closed (its tab comes to the front), a window closed and Kite quit, one page after the other. The words are Kite's: "What you have done on it may not be saved." A shortcut of Kite's is not "doing something": a modifier key alone does not count. A page whose script is busy with something else for 0.8 s is left without its say. Not asked: a frame of another site's; `history.back()` by a script; a tab that is moved to another window, which loads its page anew. Test `kwebt/leaving.py`. |
| Context menu entries | Cut, copy, paste, select all, the link and picture addresses, opening in tabs and windows, searching for the selection work. Block Element too, and on a video or sound: Play / Pause, Loop, Show Controls, its address. Undo and Redo (2026-12-21). Saving a link or picture and copying a picture are done by Kite, which fetches them. Servo says that text is selected somewhere in the page, not whether the click was on it. |
| Downloads | Done (below). Not paused: the response keeps coming. One that broke off is fetched again, the rest alone where the server allows. |
| Save Page | Done (below): complete, HTML only, MHTML. |
| Find in page | Done (2026-12-13). The find bar searches the page's text as it is shown: its shadow trees (closed ones too) and the frames of its origin, not what `display: none` or `visibility` hides, nor the text in form controls. A match may run over inline elements (`fo<i>ob</i>ar`), white space is collapsed, and without "Match case" neither case nor diacritics are told apart ("cafe" finds "Café"). Every match is marked yellow and the one the bar is at orange, as in Chromium; the page sees nothing of it (no selection, no `CSS.highlights` entry) until the bar closes, which leaves that match selected and a link it is in focused. Enter and Shift+Enter step through the page's matches and then a frame's, as Chromium goes frame by frame; the match is brought to the middle of the window and of any box that scrolls it; typing on stays where the bar was. The search is in the engine (`dom/findinpage.rs`, drawn with the Custom Highlight API's marks; about 20 ms on a page of 900 KB), the stepping in Kite's script world (`KwebPage.qml`). `kwebt/findpage.py`. Since 2026-12-26 also what a page keeps closed but lets be found, as in Firefox: `hidden=until-found` and closed `<details>` count, and are opened when the bar goes to a match in them (`kwebt/finduntil.py`). Not searched yet: frames of other origins, text fields and text areas. |
| Print | Done (2026-12-21), see "Printing" below: Kite's print dialog and "Save Page as PDF", the page's own `print()`. |
| Spelling | Done (2026-12-21), see "Spelling" below: a red line under words that no dictionary knows, and others for them in the page menu. |
| PDF documents | Shown with pdf.js (below), also in an `<embed>` or `<object>`. A file is opened by QtWebEngine (Kite keeps files with it), with Chromium's viewer. |
| Certificate warnings | Done (2026-12-20): Kite's warning, as for QtWebEngine's pages, with what is wrong in plain words. Going on holds for that certificate (by its SHA-256) of that host, until Kite ends or for good; the exceptions in Settings → Privacy → Certificate Exceptions hold in both engines (`kweb::set_certificate_exceptions`, asked on the network's threads about certificates that are not in order alone). No going on where the server has said it is only to be reached with a certificate in order (HSTS), or the issuer has taken it back. What a page loads from such a server fails without a word, as in other browsers, unless it was accepted. The lock in the address bar does not say "secure" of a page reached this way. Servo's error page had a button of its own that accepted a certificate for every host: gone. Test `kwebt/certwarn.py`. |
| Withdrawn certificates | Done (2026-12-29), after a certificate has passed every other check: servo-net (`certificates.rs`, `is_revoked`) takes from it what lists go by (its issuer's key, its serial number, the Certificate Transparency logs it is in and since when) and asks Kite (`kweb::set_revoked_certificates`), which looks it up on this computer in Mozilla's list, CRLite, the one Firefox has (`kite_core::revocation`; the mirror of the rustls project's `upki`, whose files hold the same as Mozilla's: all 55 compared, 2026-12-29). A server can't hide it by sending a made-up certificate of its issuer's name first: every one of that name is asked about. Refused then: the page, with Kite's warning and no way on, and whatever another page wants from there. Settings → Privacy → "Refuse certificates that were withdrawn", on by default. 7 to 20 MB on the disk (a large file once a month, two of 200 KB a day), 1 MB in memory; a look-up takes some 10 µs. Not known: a certificate newer than the list (it comes twice a day), one that is in no public log, and one withdrawn within hours of being issued may be missing until the next month's list, since the file that has it does not speak for its time yet and the next one doesn't repeat it (seen with two of SSL.com's test sites; in Firefox by the same rule). Nor are the certificates in between (intermediates) looked up, which Firefox has another list for (OneCRL). Tests `kwebt/revoked.py` (own authority and list) and `kwebt/dev/revokedreal.py` (the real ones). QtWebEngine has no such check, and offers no place for one. |
| HTTP sign-in (a server that asks for a name and a password itself) | Done (2026-12-20): Kite's dialog, with the logins it keeps, for pages and frames; Basic and Digest (MD5 and SHA-256, which routers and cameras ask for; servo-net `signin.rs`), and what an address names (`https://user:password@…`). It is sent along to that origin until Kite ends, and is written nowhere but in Kite's password store, if asked to remember. Not: Negotiate and NTLM, and a proxy that asks (its login belongs in its address). What scripts load is not asked for, only signed in to once the page was. Test `kwebt/signin.py`. |
| Permission prompts, notifications, protocol handlers | Asked in Kite's bar over the page, kept as for QtWebEngine's pages: the camera and microphone, where the user is, notifications (2026-12-20, above). Protocol handlers (2026-12-21): `navigator.registerProtocolHandler` (Servo's, behind a preference, now on) is told to Kite (`Event::ProtocolHandler`), which asks in the bar and keeps the answer with the site, as for QtWebEngine's pages (`WebTab.askLinkHandler`, shared now); a link of that kind (`mailto:`, `web+…`) then goes to the site instead of the desktop. The link is handed as it is, as in Firefox. Test `kwebt/protohandler.py [kweb|qt]`. |
| Sound and video, the rest | Protected media (EME, 2026-12-22, below): Clear Key, and Widevine with a CDM that Chromium, Chrome or Firefox downloaded, or Kite when the user says so. "Mute Tab" works (2026-12-20): apart from what a page mutes itself, for files, media sources and Web Audio, and for the pages that come after in the tab (`kwebt/tabmute.py`); the tab's "playing" mark knows of media elements, not of Web Audio. A page's sound goes to the system's default output. Not tried: live streams, 1080p and above, other video sites. |
| Private windows, containers | Done (2026-12-07, below): private windows' pages have Servo's private set of cookies, storage and cache, gone with the last private window; each container its own, in `kweb/containers/<id>`. |
| Chromium's developer tools, a debugger | A kweb tab has tools of Kite's own instead (below), without a script debugger or profiler. Servo also speaks Firefox's remote protocol; that is not switched on. |
| Stop, load progress | Servo cannot stop a load and reports stages, not a fraction. |
| Private file storage (the origin private file system) | Done (2026-12-21). `navigator.storage.getDirectory()` and its handles as Firefox has them (servo-script `dom/opfs/`, the files `opfs.rs`): files and folders made, read (`getFile()`, its type by its name), removed, `resolve()`, `isSameEntry()`, `for await` over a folder (`entries()`, `keys()`, `values()`; the generator learned `[Alias="@@asyncIterator"]` and an iterator interface on `%AsyncIteratorPrototype%`, `KwebAsyncIterator`), `createWritable()` (a WritableStream whose sink is a copy of the file, put in its place at `close()`, thrown away at `abort()`; strings, buffers, Blobs, `write`/`seek`/`truncate` commands) and, in dedicated workers, `createSyncAccessHandle()` (what SQLite's OPFS storage uses), with the spec's locks. Each origin's files are in the profile's `opfs/` (a container's in its own folder), and go when its data is cleared; private windows have none, as in Firefox (`SecurityError`). Not there: handles sent to workers by `postMessage`. Test `kwebt/opfs.py` against Firefox (`shot`: `KWEB_PROFILE`, `KWEB_CLEAR`, `KWEB_CLEAR_SITES`). |
| The Cache API (`caches`) | Done (2026-12-21). All of `CacheStorage` and `Cache` (`match`, `matchAll`, `add`, `addAll`, `put`, `delete`, `keys`; `ignoreSearch`, `ignoreMethod`, `ignoreVary` and `Vary`; `caches.match` with a `cacheName`), in pages and workers (service workers use the same, since 2026-12-26): Servo had `open`, `has`, `delete` and a `keys()` of names, behind the service workers' pref. Each origin's caches are kept in the profile (`caches/`, a container's in its own), with a site's data and cleared with it; a private view's are in the engine's private folder and go with the last private view, as Firefox has them in private windows. A deleted cache stays for the `Cache` objects that still have it until the next start, as in Firefox. What the two test pages ask comes out as in Firefox, error texts too. `cache_api.rs` and `dom/serviceworker/cache*.rs` in servo-script. Test `kwebt/cacheapi.py`. |
| `for await` over a ReadableStream | Done (2026-12-21, with the above): `for await (const chunk of response.body)` and `values({preventCancel})`, as Firefox has them (`dom/stream/readablestreamasynciterator.rs`, a read request of its own that lets go of the reader when the stream ends or fails; leaving the loop cancels the stream). The generator also learned to name a method `return`. Test in `kwebt/opfs.py` (`site/rsiter1.html`). |
| Plain requests from a page of the computer's own | Done (2026-12-21): a page on `http://127.0.0.1` or `localhost` (a router's or a dev server's, say) could open no plain WebSocket and fetch nothing plain from another name, "blocked as mixed content": Servo counts such a page as trustworthy, and so as one whose plain requests are mixed content. Firefox lets them through, and so does kweb now; a page over HTTPS still may not. Why a WebSocket failed is now logged (`net_traits`, debug). Test `kwebt/wsmixed.py`. |
| Fingerprint protection, local storage turned off, DNS over HTTPS | Done (2026-12-21). Fingerprint protection is the engine's own (servo-script `fingerprint.rs`), not Kite's script for QtWebEngine (`js/fingerprint.js`), whose replaced functions checks for tampering see: for the sites it is on for (by the document's or worker's own host, as the script's `@match`), pictures read from canvases (`getImageData`, `toDataURL`, `toBlob`, `convertToBlob`, WebGL's `readPixels`) and sound from `OfflineAudioContext` and `AnalyserNode` get the script's tiny changes, chosen by place, so a part of a picture reads as the whole's part; the seed is Kite's per site and session (`fingerprintSeed`). WebGL names no maker or card ("Mozilla"), `hardwareConcurrency` is 4 in pages and workers, the usable screen is the whole screen. Local storage off: `localStorage` is `null`, as in Firefox and Chromium with it off; `sessionStorage` stays, as in QtWebEngine. DNS over HTTPS (servo-net `dns.rs`, RFC 8484 by POST over HTTP/2 or 1.1, the system's certificates): "auto" asks the server first and the system when the server fails or knows no such name (so a router's name still works), "secure" only the server; `localhost` stays the computer's and `.local` names the system's. Connections and WebSockets; not yet the names of STUN and TURN servers (WebRTC). Test `kwebt/privset.py` (`dohserver.py`, a test CA in `certs/doh-ca.crt`; `shot`: `KWEB_FINGERPRINT=host:seed,…`, `KWEB_LOCAL_STORAGE=0`, `KWEB_DOH=auto:https://…`, `KWEB_TEST_DOH_CA`). |
| Forced dark mode | Done (2026-12-21). Kite's "force dark" (Settings → Appearance, or a site's own choice in Site Settings) for kweb's pages, as Chromium's for QtWebEngine's: as the display list is built (servo-layout, `forced_dark`), backgrounds lighter than the middle (Lab lightness over 50) and text, borders and lines darker than it have their lightness turned round, their hue kept; what is dark already, pictures and shadows stay; a page that paints no background gets a near-black canvas. Per view (`WebView::set_forced_dark`, told to every script thread with the view's state, which has its documents painted anew at once). Test `kwebt/forcedark.py` (`shot`: `KWEB_FORCED_DARK=1`, the input steps `forcedark`, `forcelight`). |
| Dark pages (`prefers-color-scheme`) | Done (2026-12-21). Pages are told what the desktop prefers, as QtWebEngine's are (Qt's colour scheme, `KwebPage.qml`), and look as in Firefox: a page that names no colour scheme stays light (Servo took the preference for it: light text on a white canvas); `color-scheme: light dark` or `<meta name="color-scheme" content="light dark">` is dark when dark is preferred, with a dark canvas (the root's Canvas colour, where Servo left the view's white), text and controls; `dark` alone is always dark. The meta no longer changes `prefers-color-scheme` (Servo took it for the preference); it gives the page's supported schemes to Stylo's device. Test `kwebt/darkpages.py` (`shot`: `KWEB_DARK=1`). |
| Input methods, dead keys | Done (2026-12-20). A page's field that takes text and where its caret is are told to Kite (`Event::TextField`, servo-script `ime.rs`), whose view then takes an input method (Qt's, on Wayland the compositor's: IBus, Fcitx, on-screen keyboards; Qt's own for dead keys and the Compose key) and puts the list of words by the caret. What is composed stands in the field underlined, each change in the place of the last, in text fields and in editable content (Servo had text fields only); the events are Chromium's, step by step in 40 cases (`kwebt/composecmp.py`). Where there is no field the page gets plain keys. With an input method on, Wayland hands every letter over as text already typed: the page gets it as the key it was, without its place on the keyboard (`code` is empty). The field's text around the caret is not told, which a few input methods use to change words typed earlier. Tests: `kwebt/deadkeys.py` (X11), `wl/steps-compose.sh` with an input method of the test's own (`wl/fakeim.c`). |
| Memory given back | Since 2026-12-08 what is freed goes back to the system a few seconds after a sidebar, the developer tools or a tab closes, a tab is unloaded, or a page finishes loading (`Browser.trimMemory`: the QML engine's garbage and unused compiled components, then `malloc_trim` on a thread of its own; `Main.qml` `trimSoon`). glibc keeps freed memory in the main heap and in each thread's own, so what a panel or a page had taken stayed Kite's. Where the memory of many tabs is (2026-12-08, twelve sites, 831 MB of heap): style 143 MB, pictures 132, web fonts 113, JavaScript 87 and 188 of its own heap, DOM 76, the interface 66, rasterised SVG pictures 51, layout 47. Transparent huge pages are off for Kite except where a library asks for them (`no_huge_pages`, main.rs: `PR_SET_THP_DISABLE` with `PR_THP_DISABLE_EXCEPT_ADVISED`, without the flag before Linux 6.18; `KITE_HUGE_PAGES=1` leaves the system's setting): where a system gives them to everything, the kernel makes a 2 MiB page of every stretch with one small page in use, so what was handed back came back as zeroes (2026-12-09, a Kite idle on one page: the threads' heaps 716 → 1,046 MB in a quarter of an hour, 1,034 MB of it huge pages). |
| Ids that repeat | 2026-12-09: a YouTube watch page scrolled far down grew slower with every screen of comments, until it stood still. Servo's index of ids and names (`TreeOrderedIndexMap`) forgot the order of every id that more than one element has whenever one of them came or went, and found it again by a walk over the whole document before the next layout and the next `querySelector`. A site whose components have no shadow trees has the same ids in every one of them, and adds and takes away such elements all the time (a ripple, a tooltip). Now an element is put at its place in the order when it comes (`add_in_order`: most often the last; else found by halving, with `Node::precedes_in_tree`, which roots nothing) and taken out when it goes, so the order is never lost. On a page of 112,000 elements with such ids (`site/longpage.html?n=4000&dup=1`, debug build): appending twenty cards 398 ms, now 53 ms (36 ms without such ids). `site/idorder1.html` checks the order in 42 cases. |
| IntersectionObservers when nothing moves | 2026-12-09, the same page, a recording of a running Kite with the two fixes above: the script thread still busy all the time while the pointer moved over the player, two fifths of it working out every IntersectionObserver for every one of its targets at every rendering update (YouTube observes every comment and thumbnail: thousands), a tenth in the hit test of each pointer move. Now an observer is only worked out when something can have changed for it: a reflow laid boxes out, made the stacking context tree anew or moved a scroll offset, the user scrolled (`Window::geometry_generation`), or the observer got or lost a target or passed one over for its delay (`IntersectionObserver::take_needs_update`); always in a document inside another, and for an observer with a target in another document. `site/iostill1.html`: the same notifications as before through 23 kinds of change. |
| Containers of container queries after a layout | 2026-12-09, the next recording of the same page (all fixes above in): a seventh of the script thread in `LayoutThread::update_container_sizes`, which went through every fragment of the page after every layout as soon as any page in the process had asked for a container's size. Now a box found to be no container and to have none in it is not gone into again (`Fragment::containers_with_sizes`, `no_containers_below`; a style repaired in place that changes `container-type` makes that unknown everywhere, `CONTAINER_STYLES_EPOCH`). `site/cqdyn1.html`: the same styles as before through 18 changes, and the six pages with container queries give the same answers and pictures. |
| A small change on a long page | 2026-12-09, the same page with all comments loaded: the video's controls faded in steps and the preview on the time line lagged. After any change, however small, two passes went through every box of the page. (1) The place of each box in the page (its cumulative rect), worked out for the whole fragment tree at the first question about a box's place after each layout: now only where something can have changed (`Fragment::update_cumulative_content_rects`: a box whose children were gone through since it was made and are given the same rect as then is not gone into; what holds an absolutely positioned box, which can be laid out anew on its own inside fragments that stay, is always gone into as far as to it). `site/longpage.html?n=4000&mut=1` (112,000 elements, optimized build): a question after a small change 32 ms, now 8.5 ms; `site/cumrect1.html` gives the same answers as before in 110 snapshots of boxes of many kinds after changes of many kinds. (2) The stacking context tree, made anew in full for every layout and for every change of a transform (each step of an animation of one, YouTube's progress bar and its preview): see the next row. |
| The stacking context tree of what is near | `display_list/tree_cull.rs` (2026-12-09). While the tree is built, a box far from what can be seen (twice the display list's margin; its reach is the rect that holds it and every box in it wherever they are, turned by transforms and cut off by a box that scrolls, with what any box in it paints beyond itself; not its scrollable overflow, which leaves out what is above and to the left of a box) is left out with all in it, unless something in it has to be in the tree wherever it is: an `<iframe>`, a view transition name, a `scroll-state` container, an initial scroll target, perspective, 3D, a motion path, a clip path. That is found once for a box and kept with it (`summary`; a box made anew by a layout looks at its children's, not at all in them). A box of no node (the block around a card's first lines) is not left out as one, the boxes in it are: that a box was left out is found by the nodes above the one asked about, and no node has such a box (the size of an inline box in one read as nothing). An absolutely positioned box that stands in a box left out but is placed by a box further up (a tooltip in every card of a list, held by the page) is not left out with it: the summary lists such boxes, and the tree's making goes to each in the place of the box left out (not if a box between the two makes a stacking context or is a container timing root: then that box stays in the tree). Which box holds an absolutely positioned one is told by the styles, as the tree's making does it, not by where its fragment hangs (in a table's cell it hangs elsewhere). What is kept with a box is dropped when boxes in it move without a layout (`clear_scrollable_overflow`), when one in it is laid out anew in place (`mark_fragments_as_descendants_changed`), and when a change of style alone has it hold, let go or draw in itself the boxes that stand in it (`style_repaired`). What follows: how far boxes are scrolled is kept beside the tree (`scroll_offsets_kept`: a box left out has no node in the scroll tree, and `overflow: hidden` boxes are such nodes too); a question about a box left out is answered without the tree where that can be (`offset_to_viewport_without_tree`), else the tree is made anew with that box and the boxes it is in, which stay in it for five seconds after the last question (`keep_in_tree`); what the walk up from a box finds for such a question is kept with the boxes above it until something changes (`query::ancestors_for_query`, `ANCESTORS_EPOCH`: the observers of a list ask about each of its boxes, all under the same ones); a page that asks about more than eight new boxes in a second gets a whole tree, which stays whole for half a second, twice as long each next time, eight seconds at most (`make_tree_whole`; also for a scroll set by script on a box the tree does not have); a scroll of three quarters of the display list's margin makes a new tree (`scrolled_out_of_tree_area`); not during a view transition, with anchor positioning or with accessibility on. `KWEB_NO_TREE_CULL=1` switches it off, `KWEB_TREE_NO_ASKED=1` has every such question make a whole tree, `KWEB_TREE_WHOLE_MS` sets the time a whole tree stays (tests: 0). `KWEB_TREE_CULL_LOG=1` says for each tree what it left out, how many boxes it kept and why (near, must be in the tree, reach near, asked about), how long it took and why a whole one was whole; the same goes to the file `kweb-tree-log.<process id>` in `$XDG_RUNTIME_DIR` for as long as that file is there, with a line for every reflow (how long, and whether it laid out, made the tree, made a picture), so that a running Kite can be asked: `target/kite-test/perf/live.sh` makes the file for its recording and sums it up (pictures and layouts a second and what their reflows took, trees, why whole; and the processor time of each thread, in its own code and in the system; counts and times, nothing of the page). On the page of 112,000 elements, optimized build: a frame with a small change 62 ms, now 18 ms; twenty cards appended, to the next frame, 68 ms, now 25 ms. `site/treecull1.html` (60 sections with boxes of every kind above, scrolled about in 21 steps): positions, offset parents, scroll offsets, what is under a grid of points and the observers' notifications are the same with and without (524 KB of answers), and so are the pictures after each step, but for the antialiasing of some text: with all the page's scroll frames in the tree WebRender has more than its 16 cache slices and merges them into one, which draws text in grey levels; with those of what is near it does not. `kwebt/cullwheel.py` (the wheel, with and without culling) found the first cut's fault: boxes pulled far up out of their sections were missing. `site/treecull2.html` is the same for cards whose boxes are placed from outside (tips, boxes placed elsewhere in the page, in floats, inline blocks, scrollers, a lone table cell, under transforms and opacity, nested, fixed; boxes that grow from far cards to here; cards that become stacking contexts, get filters, `will-change`, transforms, `isolation` and lose them): same answers (1.1 MB), same pictures at all 34 steps. Both by `kwebt/treecull.sh <page> <steps>`, in three ways (off, boxes kept for questions, whole trees for questions). With a tip in every card of the long page a frame with a small change is 95 ms without and 42 ms with (the tree itself 52 ms and 6 ms); there the tree is 7 % of what is left, the rest is the layout of 8,000 boxes held by the page and the observers. |
| Observers' targets that are far away | An intersection observer worked out every one of its targets whenever anything on the page had moved; with thousands of targets (every comment and thumbnail of a video page) that was most of a frame once the tree above was small. A target that did not meet the root before and whose box the stacking context tree left out is passed over (`IntersectionObserver::margin_for_far_targets`, `Layout::query_far_from_viewport`): such a box is, with all in it, more than a viewport away from what the viewport shows (the tree's margin is two, and a scroll of three quarters of one makes a new tree), so it does not meet the viewport now either. Only for the viewport as root, a root margin of at most a viewport and no scroll margin. The question reads nothing but the two marks the tree's making leaves on a box (passed by, left out), from the target upwards until one is found, and leaves the mark of being left out on the boxes it went through, so that the other targets under the same box find it at once (reading the styles of each target's parent was a fifth of the script thread on a recorded video page). Even that walk, for thousands of targets at every change, was a sixth of the script thread of an optimised build, all of it waiting for memory: so a box that is left out has a name (`BoxFragment::far_run`, a number never given twice), which it keeps for as long as what was found in it stands (`tree_cull::keep` takes it away when the box's summary is made anew, which every change in the box has done); the answer for a far target is that name, the observer keeps it with the target (`IntersectionObserverRegistration::far_known`) and gives it the next time, and a name that is among those of the tree that is there (`StackingContextTree::left_out_runs`) is answered without a look at the node. A box that layout made a new fragment for has a new name, so after a layout the targets under such boxes are walked once. The tree's log line counts the three answers (by name, by a look, not far) and `perf/live.sh` sums them; if the frame's layout has made the tree stale, the tree is made there and then, and is the one the picture is made from (a tree made between reflows is told to script by the next one, `tree_built_untold`). `RootCollection::unroot` no longer moves its note of where a vector of roots is being dropped when a root at the end goes (roots made while the vector was gone through had each of its elements looked for from the end). `kwebt/iowheel.py` (five observers, with margins, a threshold and a box as root, the page and a box in it scrolled with the wheel in ten steps): the same targets intersecting at rest with and without; `treecull.sh` compares what four observers are told on both pages, with questions in between and alone (`?ioonly`). `kwebt/iorun.sh` (`site/iorun.html`): targets in far boxes that come into view in ways that make as few new boxes as can be (a transform or an offset changed in place, a box placed from outside, another slot, a holder that lets go, a move between two boxes that are each laid out alone while the observers knew the target by its card's name): the observers are told the same with and without, and most answers were by name; with the name not taken away in `keep` it fails at the move between the two boxes. |
| Walks after a layout that went into every card | `Fragment::update_cumulative_content_rects` and `Fragment::containers_with_sizes` pass over what was gone through and cannot have changed, but took any box with an absolutely positioned box in it as one that can (that box may be laid out anew in place): nearly every card of a list has one. The box of a node is told when that happens (`LayoutBoxBase::mark_fragments_as_descendants_changed`, for every node above the box laid out anew), so it is passed over like the rest and gone into again when told; a box of no node is not told and is gone into as before. `site/treecull2.html` has such boxes moved, changed inside and made containers; its answers are those of a build from before both. |
| The HTTP cache on disk read whole at every entry | Servo's `disk_cache.rs` (the cache in memory holds 5,000 addresses; what it lets go of is stored in `http-cache.sqlite3` in the profile and taken from there when asked for again) asked SQLite for the sum of all entries' sizes after every entry stored or taken, and for all keys and sizes at every start. The size is kept after the data in a row, and SQLite reaches it only through every page the data is on: each time the whole file was read (127 MB in the profile it was found in, 2026-12-09: eleven seconds in the system of thirty on a video page, on the network threads, holding the lock every other request waits for). Now: an index with age, key and size answers the question at the start (0.2 ms where it was 23 on a file of 114 MB), the total is kept as entries come and go, an entry stored again replaces its note in the list (it was there twice), and when the cache is full the oldest entries go (the newest went: a full cache dropped each entry as it came and kept what it had for good; and with an empty list it would not have stopped). `kwebt/diskcache.py`: 5,400 cacheable resources, all asked for again, and again after a restart. |
| A crash when Kite ended, after a page had started a shared worker | Kite 1.0.2 fell at exit whenever a page of the session had made a `SharedWorker` (GitHub's socket worker is one): five seconds after its window had gone, `MOZ_CRASH(mozilla::detail::MutexImpl::~MutexImpl: pthread_mutex_destroy failed)`. Servo keeps its shared workers in a list of the process (`SHARED_WORKERS`, `dom/workers/sharedworker.rs`) which holds what is needed to send to each, so a worker's thread waits in its event loop for good; nothing tells it to end, not the last page that used it going, not the engine shutting down. Its JavaScript runtime stays, the engine waits for every runtime before it shuts down (`JSEngineSetup::drop`, a look every 50 ms, without end), Kite gave the engine five seconds (`Engine::shutdown`) and then ended with `exit()`, whose handlers destroyed the lock that SpiderMonkey's helper threads were waiting on. Now: while it waits, the engine tells every shared worker to end (`exit_all_shared_workers`; at every look, one may only then have come up), and Kite ends in 0.2 s. And whatever else keeps the engine from winding down no longer ends in a crash: `Engine::shutdown` says whether it did, and if not Kite ends with `_exit()` (`kwebview::engine_left_running`, at the end of `main`, when all of Kite's own is saved). Since then a shared worker also ends when nobody owns it any more, where it had lived until Kite ended with what it held (GitHub's its connection, after its tab was closed): the list keeps each worker's owner set, the windows that made a `SharedWorker` object for it (`SharedWorkerRegistryEntry::owners`, a window named by the address of its global scope, added with the list locked where the worker is found or claimed, `find_or_claim_shared_worker`; taken out again by a constructor that cannot use the worker, `release_owner`); a window that goes (`Window::clear_js_runtime_common`: its page is closed, or left and no longer kept for going back) is taken from every set (`SharedWorker::owner_gone`), and a worker whose set is empty is told to end five seconds later if it still is (`end_if_still_without_owners`; thirty for one made with `extendedLifetime`), so a page opened again at once finds it as it was, which the standard allows ("a short implementation-defined timeout"). A page kept for going back still owns its workers. `kwebt/sharedlife.py`: two tabs with one worker, closed one after the other, a third opened within the five seconds (the same worker, its count going on), all closed (the worker's thread is gone, a page opened then starts another), a page left for another site (the worker stays), its tab closed (gone); on the build before, it fails at each of the three ends. `kwebt/workerexit.py` (dedicated and shared workers in twelve arrangements of pages, frames, tabs and pages left for others; quit with Ctrl+Q: status 0, soon, no report; with `net` the shared workers are left running by `KWEB_TEST_LEAVE_SHARED_WORKERS`, and Kite must end cleanly after its five seconds). How it was found, from a core without symbols: the address written to is 0 and the value a line number (MOZ_CRASH), the string next to it names the function; glibc's list of exit handlers (`r15` in `__run_exit_handlers`: next, index, then 32 bytes an entry) gives the object, a `pthread_mutex_t` whose `__nusers` was 8 with no owner (threads in `pthread_cond_wait`); `set sysroot` to a folder with `usr` and `app` linked to the Flatpak runtime's and the app's `files` names the libraries' functions; for Kite's own frames the source locations that the code around an address refers to (`Location` records in the binary) name the file and line; the thread's name was in the core (`SWW:` and the worker's address). |
| Backspace in editors built on Lexical, and the caret keys in editable content | Reddit's comment box took no Backspace. An editor built on Lexical takes the key for itself and asks `Selection.modify("extend", "backward", "character")` what it is to delete (a browser knows better than it what a character is, it says); Servo had no `modify()`, the call threw and nothing was deleted (Ctrl+Backspace and Delete the same). And the arrow keys, Home and End did nothing in any editable content: `Document::perform_editing_action` returned at `MoveCursor` with a TODO. Both are now one thing, `execcommand/contenteditable/caret.rs`: the content of the editing host (else of the body) is laid out as a row of stops, the places a caret can be, in the document's order: before and after each character as the user sees it (a grapheme cluster, `unicode-segmentation`), each picture, control or box that is not to be edited, and one on each line with nothing on it; between two stops is one such thing or a line break (a `<br>`, a kept line feed, a block's edge; a `<br>` that ends a block makes no line, two do). White space that collapses is one space, its first character, and none at the start and the end of a line. A stop has two points where two text nodes meet. By a character: the next stop. By a word: Unicode's words (`split_word_bounds`: "foo.bar" is one, "baz-qux" two and a hyphen), one word going on through inline elements; forward to a word's end, backward to its start, as browsers do on Linux. To a line's end and by a line: layout is asked where the stops are (`Window::text_rects_query`), since where a line wraps is not in the document; a line with nothing on it has no caret in layout and counts by the document's breaks. `Selection::move_focus` is what `Selection.modify()` (all its words but sentences, which do nothing) and the keys call (`ModifySelection::Yes` with Shift); a selection moved by a character without Shift becomes a caret at its end that way; when a selection is extended its two ends are said as Chromium says them, the start as the start of what follows and the end as the end of what is before, so that hidden text and collapsed space beside an end are outside. Not done: the visual order of text that runs both ways, a column kept over several moves by a line, which of two lines a caret at a wrap is on (End stays before the space that wraps, where Chromium is after it), scrolling the caret into view after a move, sentences. `kwebt/selmod.py` (`site/selmod1.html`: 36 editable snippets, each moved and extended both ways by the six steps, walked six moves in a row, and what a Backspace and a Delete would take; run in QtWebEngine and in kweb: 1,190 answers the same, 6 different as meant) and `kwebt/caretkeys.py` (`site/caretkeys1.html`: 31 keys in a plain editable box and 17 in one that takes Backspace as Lexical does, pressed in both engines: the same after each). Tried on Lexical's own playground: six Backspaces took nothing away before, and six characters now. |
| The kinds of `<input>` | 2026-12-10, gone through by MDN's list. By script (`site/inputs1.html`, 363 checks of what the HTML Standard says: the type, what a value is cleaned to, values as numbers and dates, steps, validity, selection, form data, pseudo-classes) five things were wrong and are fixed: a slider's value stayed 50 when `min` and `max` came after `type` (it is cleaned anew when they or `step` change, and a value never set is the default again); `valueAsDate` of a local date and time was a date (it has none); a file input with no file sent no entry (it sends an empty file, as servers expect the part); `autocomplete` was read as written (now as the standard reads it, `autofill_value`); there was no `showPicker()`. Known and left: no folders (`webkitdirectory`), `:default` for a form's default button. **Date, time, datetime-local, month, week** were text fields that took the standard's own form typed by hand. Now `input_type/datetime_editor.rs`: the field shows the value as the user writes dates (the formats are Qt's, `QLocale` short date and time, told once: `kweb_set_date_formats` → `script::pickers::set_date_formats`), in parts: day, month, year, hour, minute, seconds where `step` counts them, before or after noon. Digits fill the part that is typed into and go on to the next when it is full; the arrows step it, with a wrap; Backspace clears it; a typed separator goes on; an unfinished value is the empty one, as in other browsers. The text widget is kept: `value_text()` gives the display, the part typed into is its selection for layout (`maybe_update_shared_selection`), the keys come as a text control's editing actions (`perform_editing_action`), a click finds its part by a text hit test. **Pickers**: a button in the field (a calendar or a clock, `TextInputWidget::ensure_picker_button`), Space, or `showPicker()` ask the embedder: `script::pickers` (a sink and `answer_picker`; the element waits with a `Trusted` and a task source) → `kweb::Event::Pick` / `View::answer_pick` → `KwebView.pickRequested` / `answerPick` → `KwebPicker.qml` (a month grid with the weeks' numbers for a week, twelve months for a month, spin boxes for a time; `min` and `max` grey days out; Clear, Today). **Colour**: Servo asked for a picker and kweb dismissed it; it is the desktop's colour dialog now (`Dialogs.ColorDialog`), the input no longer takes the picker away when it loses the focus to it, and the page is told (`input` and `change`: Servo set the value and said nothing). **Sliders** took the mouse only: arrows, Page Up and Down, Home and End now. `kwebt/dateinputs.py` (each kind typed, stepped, cleared, picked; the colour dialog; the slider's keys). Not done: an image button without a picture shows no `alt` text; a button with no label is tiny; `<select multiple>` is a drop-down; no suggestions from a `<datalist>`; the time popup counts 24 hours whatever the format. |
| Form controls drawn as the desktop's | 2026-12-10: in line with how they look in Plasma, by a style sheet inside Kite that a page's own (a reset.css, say) overrides, as in Safari. `crates/kite/src/css/kweb-controls.css`: Breeze's frames, fields and buttons (Light and Dark by `light-dark()`, so by the page's own colour scheme), 3px corners, the accent colour on hover, focus and what is checked, for fields, buttons, check boxes, radio buttons, sliders, progress bars. It is a style sheet of the user agent's origin that comes after Servo's own (`layout_api::set_embedder_stylesheet`, set by `kweb::set_control_styles` before the engine starts; a layout thread reads it once), so anything a page's style sheet says wins, and its rules are in `@-servo-native-appearance`, so `appearance: none` takes them all away (but the colours of progress bars and meters, which would show nothing at all without). Sizes are left as they were (Chromium's, matched on an earlier ask): a page laid out around its controls keeps its layout. The accent is the desktop's (`QPalette::Accent`, told by `kweb_set_accent`), which a page can read from a control's computed style, hence a setting: `engine.kwebDesktopAccent` (off: Breeze's blue), beside `engine.kwebDesktopControls` (off: Servo's plain boxes). `KWEB_CONTROLS_CSS=<file>` tries another sheet, also in `examples/shot`. |
| Controls of a frame of another site's, placed | 2026-12-10: the calendar of a date input in MDN's examples opened at the top left of the view, not at its input. Those examples are frames of another site's, which are laid out on a script thread of their own: the frame knows its own boxes but not where it is in the view, so what it opened (a date picker, the list of a `<select>`, the place a menu reports for "Inspect Element") was placed from the frame's corner. A frame now learns its place from its mouse events, each of which comes with its point in the view and its point in the frame (`Window::corner_in_view`, used by `DocumentEmbedderControls::frames_offset`; frames of the same site are passed through exactly, as before). Left: that place is as old as the last mouse event over the frame, so a control opened by the keyboard after the page around the frame was scrolled is off by the scroll, and a frame no mouse was over is placed from its corner. `KwebPicker.qml` also stood cut off at the window's bottom where it fitted neither under its input nor above (a date and time's, in the middle of a window): it now stands at the bottom of the view, all of it shown. Driver `kwebt/pickplace.py [scale]` with `site/pickplace1.html` and `pickplace2.html` (the frame from `localhost`, the page from `127.0.0.1`): popups found in the screen's picture, at scale 1 and 1.25, also after a scroll. |
| A tab that waits for its server says so | 2026-12-10. A link opened in a new tab seemed idle for a while before the page loaded. The page was asked for at once (a quarter of a second after the click, measured), but Servo tells of a load only when the new document starts, which is after the server's answer: for the seconds a slow site takes, a tab opened from a link said "New Tab" with a still icon, and a link followed in its own tab or an address typed showed nothing either. Now the constellation says with its navigation request whether it is the web view's own page that goes somewhere (`NavigationRequest::main_frame`), and tells when such a navigation is called off after the answer (a 204, or a file to save: `WebViewDelegate::notify_navigation_called_off`); kweb passes both on (`Event::Navigating`, `Event::NavigationCalledOff`). `KwebView` has `navigatingUrl` and counts that time as `loading` (progress 5): set by the engine's word, and by Kite itself where it asks for an address (`setUrl`, a view made for one), not for an address that is only another place in the shown page; ended by the page's load, by the calling off, by a crash. A new view's empty first page tells of its own load after the navigation away from it: that does not end the wait. A tab with no page yet shows the address it is going to (`WebTab._viewUrl`); one that shows a page keeps that page's address until the next has come. Not done: Stop during the wait (kweb's Stop does nothing), Reload, and Back/Forward show no wait. `KWEB_TRACE_EVENTS=1` prints what each view is told. Driver `kwebt/navwait.py` (a server that answers after three seconds: a new tab, a link, a typed address, a file to save, a 204). |
| A WebAssembly trap ended Kite | 2026-12-10, from a crash record of Kite 1.0.3 (SIGILL in a worker thread, the instruction at the saved address a valid one). kweb's JavaScript engine leaves what a WebAssembly module must not do (`unreachable`, a division by zero, a read outside its memory) to the processor to refuse, and its signal handler turns the SIGILL or SIGSEGV into the page's `WebAssembly.RuntimeError`, the thread going on at a stub. Kite's crash handler (`crates/kite/src/crash.rs`) puts itself in front of all other handlers again ten seconds after Kite starts and when QtWebEngine starts; it wrote a crash report, called the handler before it, and then ended the process "whatever the one before did". So from ten seconds into a session any page whose WebAssembly trapped took Kite down, with a crash report (Kite 1.0.0 to 1.0.3). Now the handler looks at where the thread is to go on once the handler before has returned (`resumes_at`: the saved instruction pointer): changed means the fault was caught, the report is taken back (the file cut to its length before, or removed), and nothing is raised. Driver `kwebt/wasmtrap.py` with `site/wasmtrap1.html` (three kinds of trap, fifty times each, on the page and in a worker, loaded after Kite's handler is in front; then a SIGSEGV sent to Kite must still end it with a report). |
| Kite's own pages as garbled blocks | 2026-12-10, in Kite 1.0.3: all `kite:` pages were garbled pixels, with nothing readable. The pages QtWebEngine shows in a kweb session (`kite:config` and the like), after any page had used WebGL. surfman sets `DRI_PRIME=1` (a hardware adapter) or `LIBGL_ALWAYS_SOFTWARE=1` (a software one) for the whole process each time it makes a context descriptor, and never puts them back; `servo-webgl` makes one per WebGL context. In a kweb session QtWebEngine is started late, at the first page of its own, and opened its display with `DRI_PRIME=1`: on a machine with two graphics cards (a Radeon RX 7900 XTX and the processor's own) that is the other card, and its textures in the window's scene were garbage. Found by the variable in the crash dump of that session; reproduced with a copy of the released Flatpak (`target/flatpak-1.0.3-copy`, run by `target/kite-test/flatkite103-wl.sh`) on the Wayland harness. Fixed where the descriptor is made (`with_graphics_environment_kept` in `servo-webgl/webgl_thread.rs`), and Servo's software context is made inside `gpu::with_environment_kept` too. Driver `kwebt/gpuenv.py` (Wayland harness: a WebGL page, then `kite:config`; QtWebEngine's processes must not have the variables, the page must be drawn). |
| A crash some seconds after a tab with a video was closed | 2026-12-10, in Kite 1.0.3: SIGSEGV in a thread named `kwebsourcebuffer16:audio-0`, in `gst_task_func`'s unlock of the task's lock, the lock's memory holding other data by then. In kweb-mse (the Media Source library, `crates/kweb-mse/gst-mse`) the task that feeds a track to the player holds its source buffer while it runs. Once the page has let go of its media source the task is the last to hold it; when the player goes (Kite frees the players of pages that were left, since 1.0.3: before, they were never freed and this never ran) the task's push fails, it lets go, and the source buffer is disposed of from inside the task's own function: `clear_track_feed` freed the feed with the lock GstTask had still to unlock. Mostly nothing came of it; a crash when the memory had been given out again in those microseconds, and a write into someone else's memory at other times. The feed and its lock are now the task's own and are freed with the `GstTask` (its destroy notify), which the task's thread holds until it has left; the source buffer only tells the task to end. The same for the two other tasks whose owner can be let go of on their own thread: the event queue's (a signal's emission holds the owner; its lock was a part of the object) and the element's ready-state task; both also tried to wait for themselves. `kwebt/msefeed.py` (`site/msefeed1.html`: two videos with unended media sources and more appended than the player takes, the tab closed, several rounds) runs Kite with `MALLOC_PERTURB_`, which makes freed memory garbage at once: the build before falls in the first or second round, with the same stack. |
| A picked file as a request's body ended the tab's page | 2026-12-10, in Kite 1.0.5: a tab on Reddit stood still after a video was given to its upload. `crash.txt` of that run: a panic of the script thread, `readablestream.rs` "Native reading of a chunk can only be done with a default reader". A request's body that is a file on disk (a picked `File`, or a slice of one, given to `fetch` or `XMLHttpRequest.send`; not one inside a `FormData`, which is put together in memory) is read through its blob's stream, and `TransmitBodyConnectHandler::start_reading` (`servo-script/fetch/body.rs`, as upstream has it) acquired the stream's reader only for a stream that script gave as the body: the first chunk the network asked for found none. Now a reader is acquired for either, once, and a stream that cannot be read fails its request and not the thread. Two more faults of the same path, found by the test: a slice of a file read as a stream gave the file from its first byte on (the slice was read by its parent's entry in the file manager; it now gets an entry of its own first, `give_file_slice_its_own_entry` in `globalscope.rs`, which the file manager reads by its range), so an upload in pieces sent the file's start with every piece; and a file sent to an address that answers with a 307 waited without end (its stream cannot be read a second time, the network side sent an empty body under headers that promised all of it): the request now fails (`BodySink::fail` in `servo-net/http_loader.rs`). Not done: sending the file again after such a redirect (works once the file's bytes are in memory, as after a `FormData`), and such a body is still gathered whole in memory by the network side before it is sent. Driver `savedoc/upload2.py` with `site/upload2.html` (a 24 MB file picked through the stand-in portal; by fetch, by XMLHttpRequest with progress, a slice, in a form, to a redirect; a server of its own compares what came; in two orders, as a file read once for a form stays in memory). |
| A response whose connection was lost passed as whole | 2026-12-10, found while looking at what becomes of a download that breaks off: kweb saved the file short and called it complete. Servo's network side ended a body the same way whether it had all come or the connection was lost (`http_loader.rs`, the body task's `map_err` sent `Data::Done` for any error but a decompression one), so every reader took what there was for the whole: a download, a script, a picture, `fetch()`. Now a body that breaks off is a network error where the answer says where its body ends (a `Content-Length`, chunks, or HTTP/2's and HTTP/3's own frames). One that ends where the connection closes (HTTP/1 with neither) cannot be told from a whole one, and servers close such connections uncleanly: taken as whole, as before and as Chromium does (its download of such a body is "complete" too). What came of a broken body is not kept in the cache to answer from (`response.aborted`, as for a fetch called off). A page that breaks off is still shown as far as it came; a `<video>`'s file that breaks off is a network error of the element, as the standard has it, where it used to end early. `kwebt/dlretry.py`. |
| A database deleted under an open connection ended the tab's page | 2026-12-10, in Kite 1.0.5 too: `crash.txt` had a panic of a script thread, `idbtransaction.rs` "CreateTransaction failed: DbNotFound". A page deleted an IndexedDB database (`indexedDB.deleteDatabase`) while a connection to it was open, and then asked that connection for a transaction. Servo's backend deleted the database at once (steps 5 to 9 of the standard's "delete a database" were a TODO), and the page's side unwrapped the backend's answer. Now the backend tells the open connections (a `versionchange` event with no new version; sent as version 0, which no database has, since the message's type is in a crate kweb does not patch) and the request waits until they have closed, as an open request that upgrades does (`OpenRequest::Delete` has `pending_close` and `pending_versionchange`; `handle_version_change_done` and `close_database` come back to `delete_database`). A message that comes for a request that no longer waits on it is left alone (upstream asserted, and in a release build went on to upgrade). And a transaction asked of a database the backend does not have is an `InvalidStateError` for the page. Not done: the `blocked` event at the request (its callback takes a result only). `kwebt/idbgone.py` with `site/idbgone1.html` (a connection that stays open, one that closes when told, one of an aborted first upgrade). |
| Every run left a folder in the temporary folder | The same day, seen beside it: 304 folders `/tmp/.tmpXXXXXX/clientstorage` on one machine, one for each run of Kite or `shot`, and a warning at the top of every log ("Failed to initialize ClientStorage engine"). It is the private pages' storage (kweb gives the private set no folder, so that it never writes where the public one does): client storage made a temporary folder for its registry, through which the private pages' IndexedDB databases get their place too, and meant to keep it for as long as its thread runs with `let _ = temp_dir` in the thread's closure, which takes nothing into the closure: the folder was removed as `new` returned, and made anew by the thread (or not, hence the warning), with nothing left to remove it. Now kweb makes the folder (`crates/kweb/src/private_storage.rs`: `kweb-private-<pid>-<time>` in the temporary folder, since 2026-12-31 in memory, for the user alone), gives it to Servo (`servo::set_private_storage_folder`, `storage::new_private_storage_thread_group`; local storage stays in memory) and removes it when the engine has shut down. It holds a lock on a file in it for as long as its process lives; an engine that starts removes the folders whose lock nobody holds, which is what a crash leaves. Servo's own guard is bound to a name now, for embedders that give no folder. In the Flatpak the temporary folder is the sandbox's own and went with it. Folders of earlier versions are not looked for (one may be in use by a Kite that runs; they go with the next restart of the machine where `/tmp` is in memory). `kwebt/privtmp.py`, and a unit test. |
| A page with many hidden menus stood nearly still while it scrolled | 2026-12-10: coingecko.com slowed the browser down. Kite had five style threads busy (11 s of processor time in 5 s) with the script thread at a fifth of one. In the optimised build: scrolled, the page made 4.5 pictures a second, each reflow took 20 ms, and it went on for seconds after the scrolling stopped. The page places 87 hidden drop-down menus with Popper after every scroll event, each of which sets an inline style and three `data-popper-*` attributes and then asks for a layout. Three things, each found after the one before was gone: (1) kweb's `:has()` (`Element::relative_selectors_changed`) had everything a `:has()` hangs on above a changed element matched anew for any attribute set, and the sheet has `body:has(.gecko-mind) .gecko-page-body` and the like: every one of those 87 changes restyled the whole body, 13,000 elements, on the style threads. Now only where a `:has()` of the style sheets that reach the element may look at what changed (`layout_api::has_looks_at`, by the maps the style system keeps for the selectors inside `:has()`: the classes before and after, the id, the attribute's name; an attribute that pseudo-classes go by, `href`, `disabled` and the like, where a `:has()` has a pseudo-class in it; text only for `:empty`; the document's sheets through `Layout::has_looks_at`, a shadow tree's own on the way up). Children coming and going are as before. (2) The style of an element inside something that is not displayed was worked out anew, with all above it up to the first styled element, for every single property script asked of it; Popper asks a dozen of each menu and of what it is in. Now kept (`query::undisplayed_style`, stylo's `UndisplayedStyleCache`) until styles are worked out anew or the tree changes (`Layout::note_dom_version`, the document's `inclusive_descendants_version`). (3) Every reflow, also one that has nothing to do, put together the context for loading fonts (the request's client with its network partition key, the policy container, the preloads); now only one that restyles. Measured in the optimised build under Xvfb, scrolling the page by keys: 4.5 → 29.6 pictures a second, the style threads from 2.4 processors to none, and quiet when the scrolling stops. What is left on the script thread is the page's own script and the DOM calls it makes (some 1,000 questions a second). The reflow's line in the log (`KWEB_TREE_CULL_LOG`, `perf/live.sh`) says how long styling took. `site/has2.html` (each kind of change a `:has()` looks at still restyles, in a shadow tree too; what none looks at costs nothing) and `site/hiddenstyle1.html` (what is kept does not outlive a change of class, sheet, tree or inherited value; asking again costs little). Seen and not looked into: the page's Highcharts chart in the first card is drawn wrong (large filled shapes). |
| A chart drawn as a few huge shapes | 2026-12-10, coingecko.com's first card: Highcharts lays a chart out by measuring its labels, and kweb had none of what SVG has for that (`getBBox`, `getCTM`, `getScreenCTM`, `getComputedTextLength`, `getSubStringLength`, `getTotalLength`, `getPointAtLength`; and `getBoundingClientRect` gave zeros for what is in an `<svg>`). Every place and size came to NaN, and the chart's small watermark, whose `transform` had a NaN in it, was drawn unscaled. Now in `servo-script/dom/svg/geometry.rs`, worked out from the document (an inline `<svg>` is drawn from a copy by resvg, which has nothing to ask): shapes from their attributes, paths with kurbo, a group from what is in it through the children's transforms, the matrices from the `transform` attributes and the `viewBox`. Text is measured with the fonts the page's own text is set in (`canvas::measure_plain_text`, the canvas's way), as plain lines: a `<tspan>` with an `x` starts one anew, `text-anchor` moves a line as a whole; what is drawn is set by resvg with its own choice of font, so a width may be a few percent off what is seen. A transform that cannot be read counts for none, as in other browsers. Left out: text on a path, per-character places and rotations, lengths given by CSS properties, `<use>`, strokes and markers in the box. (Since 2026-12-23 a transform that CSS gives counts in the matrices, and the pointer is found with the same measures: see "The SVG DOM" below.) `site/svgmeasure1.html` (42 checks: exact for shapes, matrices and lengths, within bounds for text). |
| The keys scrolled in jerks where the wheel ran evenly | 2026-12-10, on coingecko.com after the above: the wheel scrolled smoothly, j and k (Vim keys) lagged. The wheel is answered by the renderer at once (since 2026-12-02); the keys were not. Vim keys scrolled from a script in the page, a step with every animation frame (`plugins/vim-keys/page.js`), the arrows jumped a line once script had seen the key, and Page Up and Down glided by steps the script side took (`Window::perform_a_scroll`): all at the pace of the page's script thread, which on that page works for some 35 ms at every scroll. Now the renderer makes such a scroll by itself (`paint_api::ScrollGlide`, `servo-paint/glide.rs`): script says how far a box is to go (`By`, `To`), or how fast while a key is held (`Hold`, then `Release` with how far a tap is to have gone at least), and the renderer moves the box a part of the way with every frame, telling script where it is as it does for the wheel. A glide aims at a place and ends there to the pixel; the wheel, a finger or the page setting the box's place ends it. It is stepped as the event loop turns, woken at each frame's start by a mark of its own (`BaseRefreshDriver::wake_at_next_frame`): frame observers are only told when the embedder paints, and the observers' own mark holds painting back. With Kite's "Smooth scrolling" the arrows, Page Up and Down, Home, End and the space bar all go this way (`do_keyboard_scroll`; a key held, which repeats, adds to where the box is heading); without it they jump as before. Vim keys ask through `__kwebGlide(element, kind, x, y)`, a function of kweb's page worlds, and keep their own steps for QtWebEngine. Measured in the optimised build on coingecko.com: j held 122 frames a second and never more than 17 ms between two, the wheel 109; on `site/glide1.html?busy=40` (script at work 40 ms at every scroll) in the debug build 123 against 105. `KWEB_TRACE_FRAMES` has Kite print the time of each picture the engine has ready. Driver `kwebt/glidekeys.py` (where each key takes the page, a tap of j exactly a step, a box of its own, the wheel taking over, the busy page, smooth scrolling off). Left: the first press of an arrow still waits for script to see the key, and a held arrow starts, rests and goes on as the keyboard's repeat does. |
| The browsers' names over MDN's compatibility tables stood on their heads | 2026-12-10. Each column's head is a column flex box with a label that is `writing-mode: vertical-rl` and turned half round (`transform: rotate(180deg)`), to read from the bottom up. Two faults of Servo's. Text in a vertical writing mode got its tall, narrow line but was painted with its letters upright, one beside the other; the half turn then showed them upside down. It is painted on its side now: the text fragment's display items are made as for a horizontal line and put in a reference frame turned a quarter (`sideways_text_frame`, `display_list/mod.rs`), which carries glyphs, decorations, shadows and the selection with it. Letters that should stay upright in a vertical line (CJK) are turned with the rest. And a flex line worked out an item's cross size by the container's axes, not the item's own: an item whose writing mode is across the container's was given its text's length as its width (a square, which put the label beside its column), and in a row its line's height as its length (`FlexItem::cross_axis`, `flexbox/layout.rs`). Since 2026-12-24 such a box is sized by its lines in a block, an inline block, a float, a table cell, a grid or absolutely positioned too, and the lines of `vertical-rl` start at the right (see "Vertical labels and headings"). `site/vertical1.html` with `kwebt/vertical.py`. |
| An empty field showed its placeholder as if selected, and no caret | The same day, seen in Reddit's search field; it was every empty text field with a placeholder that has the focus. An empty field's selection is "from no place to no place" (`sorted_selection_character_offsets_range` of an empty text), and the placeholder's text, which borrows the field's selection to draw the caret, took that for all of itself. The placeholder now gets the caret's place alone, at its start (`selection_for_text_node`, `TextInputWidget::set_text_run_selection`). The caret before a placeholder has the placeholder's grey. `site/placeholder1.html` with `kwebt/placeholder.py`, which types into the field. |
| A picture in a Reddit comment opened the comment's page | The same day: a click on a picture in a comment did not enlarge it. The picture is a link that opens a new tab; QtWebEngine shows the picture's own page there, kweb the comment's. Reddit's server decides: the picture's address answers a browser with a page of Reddit's, the enlarged picture when the request says it comes from Reddit, the comment's page when it says nothing. kweb said nothing: for a link or `window.open()` that opens a new tab, Servo took the referrer of the window that is opened, which is new and empty, where the navigation is made "using the source document" (`follow_hyperlink` in `links/relations.rs`, `WindowProxy::open`). A named window that exists got its own page's address as the referrer, which was wrong as well. `kwebt/newtabref.py` (a plain link, one clicked as a copy outside the document, as the Navigation API polyfill that Reddit gives Firefox does, and one in its own tab; `qt` for QtWebEngine's answers). |
| A tab kept the pages of the site it had left | The same day: a tab that goes from one site to another need not keep the first one's memory. Servo keeps the last pages of a tab alive for Back (3 in Kite), whatever their site, each with all it holds. Half a minute after a tab's last change of page, the pages it keeps that belong to another site than the one it shows are closed like those beyond the three (`release_left_sites` in the constellation; a site as cookies know it, so `old.reddit.com` and `www.reddit.com` are one); their places in the history stay and Back loads them again. Not a page that answered a form sent with POST, which loading again would send again: that one stays as long as Servo keeps it. Settings → Web Engine, "Let go of a site's pages when the tab has gone to another site" (`engine.kwebReleaseLeftSites`, on; the seconds in `engine.kwebLeftSiteSeconds`). Reddit's feed after 120 Page Downs, then example.com (optimised build, all of Kite): 1,072 MB, 494 MB once it was let go of; Kite with example.com alone is 299 MB. A page loaded again by Back or Forward goes back to where it was scrolled to, which Servo did not do for any page it had closed (the fourth one back, too): the page's place is noted when its document goes (`paint_api::scroll_places`, one record for the process), handed to the document that takes its place in the history, and scrolled to after the load event, again every quarter second for six seconds while the page is still shorter than it was, unless something else scrolls it first. `history.scrollRestoration`, which Servo lacked, says "manual" for a page that sees to this itself, and it is left alone. `kwebt/closemem.py site` and `stay`, `kwebt/backplace.py` (plain, the page's rows coming late, manual, kept). |
| A panic of a page's thread cost a quarter of a gigabyte and more for good | Found the same day while measuring the above. When a script thread panics (its tabs then say that they crashed), two backtraces were made and their frames named: Servo's log hook made one for the embedder, which kweb never used, and Kite's panic hook one for the crash report. Naming frames reads the program's debug information and keeps it: nothing in a release without any, 250 MB each in the build with line tables (one in std, one in the `backtrace` crate), far more in a debug build, and neither was ever let go of. Servo's is no longer made (`logging.rs`); Kite's is made with the `backtrace` crate, whose cache is emptied after the report is written, and the heap trimmed (`crash.rs`). The panic that showed it: a frame of another site was still loading when its parent had gone elsewhere, and Servo asserted that the parent document is active (`parent_origin_and_internal_ancestor_origin_objects_list`); there is no list then, as for the case beside it. Not reproduced outside Reddit; `kwebt/frameleave.py` leaves pages with a slow frame of another site in three ways. |
| A backlog of small tasks kept the picture standing | The same day, long tasks as a measure of kweb's responsiveness: kweb has the Long Tasks API, so the engine now writes what it measures: with `KWEB_LONG_TASKS=1`, or while `perf/live.sh` records a running Kite, every task over 50 ms with its kind, and every frame over 50 ms with its rendering update's share, its tasks and their time (`long_task_log`; numbers only). On Reddit (optimised build) single long tasks are the page's own script, up to 200 ms; kweb's rendering update is seldom over 50 ms. What was kweb's: a turn of the event loop ran every message that had gathered before it updated the rendering, so hundreds of small tasks, none of them long, held the picture for a fifth of a second. A turn now stops after 32 ms, keeps the rest in its order for the next turn and updates the rendering (`turn_budget`, `held_messages`; `KWEB_TURN_BUDGET_MS`, 0 for Servo's way). `site/backlog1.html`: 300 tasks always waiting for two seconds, 8 animation frames before (the longest gap 243 ms), 61 with it (33 ms), and the same number of tasks done. |
| An endless page keeps adding memory | The same day, on Reddit's feed, which need not keep what is out of view. Measured with the optimised build, all of Kite, r/popular and 120 Page Downs: 794 MB loaded, 1,072 MB after; QtWebEngine 606 MB and 954 MB. Most of what is added is the page's own, in both: its elements and its script's data, which a browser cannot drop. Of kweb's own, the decoded pictures were the part to look at, and they are bounded as meant (`KWEB_PICTURE_LOG=1` writes the count: some 15 MB drawn, the idle ones up to the 96 MB allowed, 230 of 250 let go of); the allocator holds 540 MB in use there and has given back nearly all it freed. New: a picture that nothing has drawn for 45 seconds is let go of whatever the allowance (`IDLE_AFTER`, `let_go_long_idle` in `servo-pixels/discard.rs`; one that script asks for, to draw on a canvas, counts as in use), so that a feed that is no longer scrolled keeps only what is near: 941 MB a minute after the scrolling above, where it stayed at 1,040 MB (QtWebEngine 895 MB). The base is what is left to look at: 190 MB more than QtWebEngine with the feed just loaded. heaptrack on such a session: record raw (`heaptrack -r`) and convert after, or the record ends minutes before the session does; printing a record of 40 million allocations takes over half an hour. |
| A tab whose page's thread ended stood still, with no word | The same day, the other half of it: Kite went on, the tab took no input and showed its last picture. Servo learns of a panic through the `log` logger it installs (`Servo::setup_logging`: an error logged by a panicking thread makes the constellation close that thread's pages and tell their web views), and Kite has a logger of its own (`crash.rs`), so the constellation never heard. Kite's panic hook now tells the engine (`kweb::report_panic`, by `Servo::constellation_logger`, a kweb addition), and kweb sets `hard_fail` off (Servo's default ends the whole process on a page's panic, for its test runners: with the report alone, Kite would have gone down with the tab). The tab then shows Kite's "This tab has crashed" with Reload, as for a QtWebEngine page whose process ended. The engine puts a page of its own in the crashed one's place ("Servo crashed!" with a backtrace): `KwebView` takes neither its load nor its title for the tab's (`m_crashPage`), the message covers it, and Reload loads the address afresh (the engine's reload starts from that page, which is sandboxed: the page came back with its scripts blocked). Pages that share the thread (same site, opened from one another) go with it. `KWEB_TEST_PANIC=1` makes `console.count("kweb-test-panic")` panic on the page's thread, there being no page that does so on demand. Driver `kwebt/tabcrash.py` with `site/tabcrash1.html` (the message, a second tab works, Reload, again, F5). |
| Cloudflare's "Verify you are human" comes back again and again | 2026-12-11: the box is clicked, the check goes on, vanishes, and is there again. **Not solved.** Reproduced on a page behind Cloudflare's managed challenge: after the click the widget reports `fail` with code 600010 and the page loads the check anew; QtWebEngine and Firefox 161 pass from the same address, with the same clicks (XTEST on Xvfb). Firefox still passes with fingerprint resistance on, an older version in its user agent, and with WebRTC, notifications, speech, gamepads, media devices, service workers, the private file system, audio, WebGL, resource timing or offscreen canvases switched off, so Cloudflare does not judge this visitor by such things; what it holds against kweb is something Servo does that no browser does. How it was looked for: the same tracing script in both (`KWEB_SCRIPTS` in kweb; Firefox through its remote protocol, `--remote-debugging-port`, `script.addPreloadScript`), which wraps every method and getter of every interface and logs calls and what comes back, and a diff of the two logs; `KWEB_THROW_LOG=1` (every DOM error thrown at a page, new) and `KWEB_NET=1` for `shot` (every request with its headers, new). The check sends the page with `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy`, and decides before the click: Firefox is let through at the click, kweb is given a proof of work first and refused after it. The rows below are what the comparison found and what was done; each is right now and none was enough. Known and left: canvas shadows are not drawn (`shadowBlur` with `fillRect` draws nothing at all), the boxes of emoji in `measureText` are not scaled to the font's size, `SharedArrayBuffer` cannot be posted to a worker and `Atomics.wait` is refused there, the private file system (`navigator.storage.getDirectory`, which the check tries in a worker) and `originAgentCluster` are missing, sizes in resource timing are 0, a style object is a `CSSStyleDeclaration` where Firefox's is a `CSSStyleProperties`, `-moz-` system colours, and the other wordings of binding errors ("Value is not an object."). |
| What a navigation said of the user was wrong three ways | The same day, later, for the above (and not enough for it either: the check still comes back). Read off Firefox 161 and Kite on one local server through six navigations each (`cfcheck/navff.py`, `navk.py`, `navcmp.py`: the start address, a script's `location.href`, a form sent by script, a link clicked, an address typed, a reload). (1) An address typed in or opened from outside came with `Sec-Fetch-Site: cross-site` and no referrer, where a browser says `none`: Servo did not know that the user had asked the browser itself. (2) Every page loaded at the top said `Sec-Fetch-User: ?1`, also one a script went to by itself, which is how a challenge page loads itself again; Firefox says it only where the user had just done something in the page. A navigation's request now carries which it is (`net_traits::request::UserNavigation`: the browser's own loads and reloads; a page's with the window's transient activation; a page's without), told from where the navigation starts to where its request is made in a header of the load data that is taken off there and never sent. (3) A form that is sent had its `Referer` before `Content-Type` as a page's `fetch()` has it; Firefox has it after `Origin`, as for every navigation. Also: a reload gave the page itself as its referrer (now the page's own, or none); and a reload asked nobody: Servo set the request's reload flag and did nothing with it, so a page the cache held for fresh was shown from the cache, and Reload brought nothing new. It now asks the server whether the page has changed (`If-Modified-Since`, `If-None-Match`; before `Priority`, and with no `Cache-Control`, as Firefox does), and the cache holds a response for stale when the request asks for the server's word (`request_demands_revalidation`), which it did only by way of a header. All six kinds are Firefox's now, header for header and in order, but for `Connection` and the place of `Host` (HTTP/1.1 only) and what Kite's own settings add (`DNT`, `Sec-GPC`: Firefox sends the same two in the same place when told to; checked, as it no longer has a setting for the first). Looked at and not it: `Accept-Language` (Firefox 161 writes `en-US,en;q=0.9` as kweb does); a worker made from a blob's address that is revoked right after runs (`site/blobworker1.html`). |
| A click on a label was a script's click for its control | Found for the above, and a fault for every page. A label passes a click on to its control. Servo did that with `click()`: an event that is not trusted, at 0, 0, with no pointer, and the control did not get the focus. In Firefox the control gets a copy of the user's click (trusted, same place, same pointer) and the focus; Chromium the same without the pointer. Now as in Firefox (`HTMLLabelElement::activation_behavior`); a click that script made on the label stays untrusted. Cloudflare's box is a check box inside a label, mostly covered by the label's text and drawing. With it: `click` and `auxclick` are pointer events (`pointerId`, `pointerType`; they were plain mouse events), `auxclick` also comes for the right button, `pointerdown` and `pointerup` have no click count, and a `contextmenu` event presses nothing. |
| Mouse events gave the place in the frame as the place on the screen | The same day. `screenX` and `screenY` were `clientX` and `clientY`: a click in a frame near the page's corner claimed to be at the screen's corner, which is what a click made by an automation tool looks like (the best known tell there is). Now the place on the screen: Kite says where the view is in its window and the window on the screen (`kweb::Screen::view_x`, `paint_api::view_places`; told again when either moves), and script adds the pointer's place in the view. On Wayland the window's own place is not known and counts as 0, as in Firefox. New with it: `movementX` and `movementY`, `layerX` and `layerY` (the nearest box placed absolutely or held by a scrolling box, as Firefox has it), and under the Firefox name `mozInputSource` and `window.mozInnerScreenX`/`Y`. |
| `offsetX` and `offsetY` were the place in the viewport | The same day. They are the place in the target's padding box; Servo took the widths of the target's borders from the place in the viewport, so a click in the middle of a 24 px box said it was hundreds of pixels outside it. Wrong for every script that places something by them (sliders, drawing on a canvas that is not at the page's corner). Now from the target's box, and still after the event has been dispatched, as in Chromium and Firefox. |
| The headers of `fetch` and `XMLHttpRequest` were in no browser's order | The same day. kweb sends its headers in Firefox's order (bot checks compare it with the browser named), but only a page's own request had been compared. Firefox puts the headers a script set right after `Accept-Encoding`, in the order they were set, and the `Referer` in another place for each kind: before them for a page's `fetch()`, after them for a worker's and for a preflight, after `Connection` for `XMLHttpRequest`, `sendBeacon` and everything else; kweb put what the script set last. `Priority` is `u=4` for `fetch`, frames and workers, `u=6` for a beacon and absent for `XMLHttpRequest`. A request now says who makes it (`net_traits::request::Asker`). Also: a preflight has `Accept-Language`; a frame's load no longer says `Sec-Fetch-User: ?1`; requests that carry cookies into another site's page say `Sec-Fetch-Storage-Access: none` (Firefox 161); a worker made from a blob sends the blob's origin as its `Referer` where it sent none; and a failed `fetch()` rejects with "NetworkError when attempting to fetch resource." (it told what went wrong, "Network error: CORS check failed", which Cloudflare's worker sends home). Read off a local recorder with Firefox 161 beside it; sixteen kinds of request agree, a beacon and a worker's script lack `Sec-Fetch-Storage-Access`. |
| A PNG with damaged data was a broken picture | The same day. Browsers read a picture as it comes: if the head is sound it loads at its size, with what could be read; Servo's reader took all or nothing. Cloudflare sends a PNG whose data lacks the zlib wrapping, draws it and reads the pixels: Firefox answers 67 by 30 white pixels, Chromium the same size and nothing in it, kweb said `error`. Now such a PNG loads with the rows that could be read, the rest white as in Firefox or see-through under a Chromium name (`damaged_png` in `servo-pixels/decoding.rs`). A picture cut short by a lost connection is the everyday case. Only PNG; not interlaced ones. |
| A font face of bad data, and `document.fonts.check` | The same day. Cloudflare makes a `FontFace` from ten bytes of garbage under the name of a font it found installed. In Firefox and Chromium such a face is in `error` when the constructor returns (Servo: `unloaded` for a moment), `document.fonts.check()` exists and says the family is not ready, `document.fonts.load()` for it is rejected, and once the face is added, text in that family goes to the next family in its list: a page's face stands before the system's font of its name even when it failed. All four now so (`hide_system_family` in `servo-fonts`; faces that script added count for `load()` and `check()`, which only knew those of style sheets), and the reasons are worded as Firefox words them. |
| Binding errors in Servo's words | The same day. A bot check calls a row of methods on the wrong object and with no arguments and reads the messages: Firefox says "'arc' called on an object that does not implement interface CanvasRenderingContext2D." and "Document.createElement: At least 1 argument required, but only 0 passed", Servo said '"this" object does not implement interface CanvasRenderingContext2D' and 'Not enough arguments to "Document.createElement".', which are no browser's. Now Firefox's for these two kinds (the name is the called function's own, so getters say "get href"); a `SecurityError` from `history.pushState` likewise. The others (a value that is not an object, a bad enumeration value) still have Servo's. |
| An HTML document was a `Document` | The same day. `document instanceof HTMLDocument` was false and `Object.prototype.toString.call(document)` "[object Document]"; in every browser a page's document is an `HTMLDocument`, as are those of `createHTMLDocument` and `DOMParser` for HTML, and libraries and bot checks ask. Servo has the interface and never made one. Now made (`Document::new_with_proto`). Under the Firefox name an `ImageData` no longer lists `colorSpace` and `pixelFormat`, which Firefox does not have. |
| Cross-origin isolation | The same day. A page that sends `Cross-Origin-Opener-Policy: same-origin` with `Cross-Origin-Embedder-Policy: require-corp` (or `credentialless`) is cross-origin isolated in every browser: `crossOriginIsolated` is true, `SharedArrayBuffer` is there, and the clock is finer (Firefox: steps of 20 µs where it is whole milliseconds otherwise). kweb had none of it, not even the `crossOriginIsolated` property, and Cloudflare's check asks for it and reads the clock's step in a worker. Now a page that asks is isolated and its workers with it (`GlobalScope::set_cross_origin_isolated`); a frame needs the page around it to be, as well (since 2026-12-26: its own headers alone did it before). What kweb does not do is hold the page to its side: what it embeds without leave is still loaded, and all pages share one process, where a fine clock and shared memory make it easier for a page to find out about another by timing. Hence a setting, on: Settings → Web Engine, "Give pages that ask for it precise clocks and shared memory" (`engine.kwebCrossOriginIsolation`, `kweb::set_cross_origin_isolation`). `kwebt/isolated.py`; the rows above are in `kwebt/botcheck.py` with `site/botcheck1.html`. |
| A crashed tab and a page that could not be loaded, as a start-up screen of the 1990s | 2026-12-11: see what can be said of a crashed tab and of "connection timed out", and show both like a BIOS's screen after its self-test, Kite's logo in letters at the top left, the rest line by line, with a prompt that takes words like "retry" and is the way into Zork I. It is one screen for both engines, drawn by Kite over the engine's own page (`PostScreen.qml`, words in `postscreen.js`, the setting `appearance.retroErrorScreens`, on; off, the plain message and the engine's page as before). The logo is drawn in letters (`kite_ascii_logo_uncolored.txt`, given the same day in place of a first one drawn by hand, which they found poor), each letter in the colour the icon has at its place: `postlogo.py` reads the drawing and the icon and writes `postlogo.js`. It is set in letters half the text's size and smaller where the window is narrow or low, in squares of two letters, so that the globe is round. What can be said, crashed tab: the address and title, the engine, what the page's thread said as it ended and the place in the engine's code (kweb; the panic's message and location, which Kite's panic hook hands to the engine and the engine back with the crash), or how the page's process ended and its exit code (QtWebEngine), how long the page had been there, Kite's memory at that moment, where the crash report is, the time, and that other tabs go on. A failed load: the address, the server and port, the address that was tried if the name stood for another, what went wrong in plain words (no answer, refused, no such name, network unreachable, closed, port not allowed, too many redirects, secure connection, proxy, a damaged answer), how long the page was waited for, the proxy setting, the engine's own words and the time. Two things kweb had to learn for it: the reason (it said "client error (Connect)" for a wrong name, a refusal and a silent server alike; now the whole chain of causes and the address tried, `servo-net`'s `connector.rs`, `NetworkError::from_hyper_error`), and it is passed on (`Event::LoadFailed.reason`). Three traps: the engine tells of the failure before it tells the load of its error page as started, so the view keeps the word until that load has ended (`m_failedUrl` in `kwebview.cpp`; told at once, the start that followed took it back); the page the engine puts in a crashed one's place came the same way as a failed load and is no longer told as one; and a step back to a page the engine had kept brings no load at all, so the screen also goes when the tab's address is no longer the failed one. kweb gives up on a server that does not answer after 15 seconds (Servo's `network_connection_timeout`); QtWebEngine waits as long as the system's own connection attempt does, which is minutes. Not known to either engine, and so not said: how far the connection got in detail (name looked up, connected, sent) beyond what the error names, and for kweb how long each step took. The game: `kite-core`'s `zmachine.rs`, a version 3 Z-machine written for it (every memory access checked, a faulty story is stopped with a word; saved games in a form of its own, one per profile in `games/zork1.sav`, a private window's in memory), running the story file Microsoft published under the MIT licence in 2025 (`resources/zork1/`, unchanged; `LICENSE` at the prompt shows the licence). `ZORK` starts it, Esc comes back, and it is not in `HELP`. Drivers: `target/kite-test/post/post.py kweb|qt` with `silent.py` (a port that neither takes nor refuses a connection: a timeout without a far machine). |
| Enlarging a picture on mobile.de left the listing without its pictures | 2026-12-11: all pictures of the listing were gone until it was loaded again. "Vergrößern" puts the gallery in full screen and makes it anew inside (new `<img>` elements, lazy, with a `srcset` and `sizes="100vw"`), leaving makes the small one anew. Seen in the running page through the developer tools' console: the new pictures were `complete` with a natural size of 300 by 150, which is what an element with no picture at all says. Going into full screen changes the window's size, a picture with a `srcset` then chooses its file again, and where the file it chose was one another element had loaded already, Servo made the new request "completely available" without giving it the picture (`react_to_environment_changes_sync_steps`: the step "set image request's image data to that of the entry" was not there). The element was blank for good. Not mobile.de's alone: any page of such pictures in a window made larger and smaller again. Fixed; `site/srcsetenv1.html` (its pictures in a frame whose width changes), checker `kwebt/srcsetenv.py`. Two more on the way. An element in full screen was not over the page: Servo's style sheet says `-servo-top-layer: top` of it, a value the property does not have (`none`, `auto`), so nothing was ever in the top layer, and layout had no other painting order for it either: every positioned box later in the page was painted over the picture or video in full screen. Now the value is `auto`, a modal dialog has it too, and the stacking contexts of such boxes become the last children of the root's (`StackingContextTree::top_layer`); `site/toplayer1.html`, `kwebt/toplayer.py`. Still as before: what an ancestor does to its content (a transform, a clip, opacity) holds for an element in the top layer too, where the standard says it does not. And the same inline `<svg>` in two places is one picture in the image cache, which went from the cache when the first of them left the page; it now goes with the last (`Window::svg_picture_taken`; `site/svgtwin1.html`, `kwebt/svgtwin.py`). That was looked at because the heart and the envelope on the listing's buttons were gone after the gallery had been in full screen; it is the one way found for that, the page of the test did not show the fault before the change, and whether the icons stay on mobile.de now is not known. Looking at the site: `target/kite-test/mobile/live.py` (a Kite on the harness's display that does what is written to a file, a line at a time) and `js.sh` (an expression evaluated in the page through the console, its answer read from the log). The site's bot check (Akamai) let Kite with kweb in from the search page, refused `shot` and QtWebEngine outright, and after about a dozen page loads within an hour refused Kite as well: the fix was not seen on the site itself. |
| What stood beside a field or button higher than its text stood at its top | 2026-12-11, on mobile.de's start page: the magnifying glass in the search field is far too high. Not the `<svg>`: a plain box in its place did the same. The field is an `<input>` of 44 px in a `<span>` with `position: relative`, and the icon is placed in that span (`top: 50%` and a shift back). The span's box is where the line's baseline puts it, and the line took the field's baseline for one near the field's top: Servo centres an `<input>`'s text with `margin-block: auto` on a flex item, and the flex container gave its parent the item's baseline less the margin `auto` had come to, where the baseline it had was counted from a margin of none (`adjust_baseline` in `flexbox/layout.rs`); and a button moves its contents to its middle and left its baselines where they were (`flow/mod.rs`). So a letter beside a field of 44 px stood 13 px too high, beside a button of that height 12 px, and so did every box of a line that hung on its baseline. Both fixed: within a pixel of QtWebEngine for eighteen kinds of control (`site/inputbaseline1.html`, with its numbers), and nineteen ways of placing an icon in a field (`site/svgcentre2.html`). The site's markup came from the Internet Archive's copy of the page (the site refuses the test profile, and the style sheets of that copy are gone), so the rule that places the icon is a guess from the picture that fits to the pixel; the pages are in `regress.sh`. Seen on the way and left: kweb's plain `<input>` has a border of 1 px where Chromium's has 2. |
| Icons from SVG files were huge | 2026-12-11: Font Awesome's icons were drawn very large on some sites. Not the `<svg>` element: 37 ways of putting such an icon into a page as one, and Font Awesome's own script in three versions, came out as in QtWebEngine to the tenth of a pixel (`site/faicons1.html`, `faicons2.html`), and what such a page said of itself (a console snippet, `kwebt/icondump.js`, that names no host) was that it has no `<svg>` at all. It was the files: an SVG document with a `viewBox` and neither a width nor a height, which is what an icon set's files are, has a shape and no size. kweb took its `viewBox` for a size in pixels (448 by 512 for Font Awesome's), so an `<img>` of it with no size, or with a width only from its container, a `content: url()`, a list marker and an image button were that large, and as a background or mask it was drawn at that size into a box of 16 px, of which one saw an empty corner. Now such a picture says so (`ImageMetadata::sizeless`, from the root's attributes as `SvgFit` reads them; a percentage is no size either), and: an `<img>` or generated content takes the width there is, or what one given dimension and the shape make; a background or mask with `background-size: auto` is fitted into its area; a list marker's picture fits a square of the font's size; `naturalWidth` and `naturalHeight` are the shape fitted into 300 by 150 (131 by 150, as Chromium says; it was 448 by 512). An `<input type="image">` gives its size to its picture (a `height` on it was the button's alone, and the picture stayed as large as its file). `site/faicons3.html` with `kwebt/faicons.py` (45 boxes and 14 painted cells against QtWebEngine's), `site/inputimage1.html`; how two browsers' answers are laid side by side: `kwebt/cmpqt.sh` (numbers) and `kwebt/cellcmp.py` (the dark pixels of each cell of two pictures). Left: an SVG file shown by an `<image>` inside an inline `<svg>` is not drawn (`embed_images` writes decoded pictures only); one in an `<object>` has the wrong box (right since 2026-12-25); an image button with no picture does not show its `alt`; a list marker's picture is a square of 1em as the standard has it, where Chromium's is half that. |
| Memory of animated pictures | 2026-12-11: Kite took 14 GB with one tab open, r/kde. Six blocks of memory made up nearly all of it, two of 4.8 GB each, and the same sizes came back in a test Kite on that page: its animated GIFs. An animated picture was decoded whole when it arrived, every frame at 4 bytes a pixel, and kept so until its page closed (a 9 MB GIF of 357 frames at 720×450: 463 MB). Now an animation that comes to more than 20 MB decoded (Firefox's `image.animated.decode-on-demand.threshold-kb`) keeps its first frame and its file, and its frames are decoded one after another while it is drawn in a tab that is in sight, three ahead of the one shown (`pixels::stream`); out of sight nothing is decoded. Where decoding is slower than the animation it plays late rather than skipping, since a GIF's frames build on one another. r/kde: 9.0 GB before, 1.0 to 1.5 GB after, in the debug build. `kwebt/animbig.py` plays a 600-frame GIF, an animated WebP and an APNG whose frames say which they are (`kwebt/animgen.py`): the frame for the clock shows, whole, round the loop too, at 180 MiB where the GIF's frames alone were 614 MB. Smaller animations are kept whole as before. |
| Animated pictures that kept the processor busy | 2026-12-21: memory is spent to spare the processor, as some sites have many GIFs. A large animation decoded frame by frame as it plays (above) now keeps each frame it decodes, and after its first loop plays from memory with no decoding at all. All pictures' kept frames share a budget of an eighth of the memory, a gigabyte at most; a picture over a third of it (the screen recordings of r/kde) is always streamed, and when the budget is spent, the frames of pictures not shown for 30 seconds go first, else the new picture streams. The 800×600 GIF of 150 frames: 7.1 % of a core streamed, 1.7 % kept, for 276 MB more. Settings → Tabs, "Animated pictures: keep their frames once played" (`tabs.keepAnimationFrames`, on). `stream.rs` in servo-pixels. Test `kwebt/animbig.py`. |
| Long words and `overflow-wrap` | 2026-12-11, found while comparing the keys below with Chromium: kweb read `overflow-wrap` (and `word-wrap`, and `word-break: break-word`) and did nothing with it, so a word or an address longer than a line ran out of its box, and a `<textarea>` scrolled sideways for it. A word too long for a line of its own is now cut where the line ends; `anywhere` and `word-break: break-word` also make the least width of the text a character's, `break-word` does not, as the specification has it. `site/overflowwrap1.html`: 18 cases (after other words, in spans, beside a float, with `nowrap`, least widths, a table cell, textareas), each with the same numbers as QtWebEngine. Left out: text from right to left, and blocks with a `::first-line` style. |
| Up and Down in a text area | 2026-12-11: where text wraps, Up and Down often jumped to the very beginning or end of it. The keys went by the lines of the text itself. They go by the lines as laid out now, keep their distance across over shorter lines, and from the first and the last line go to the start and the end, with Shift too. `kwebt/textlines.py` presses 54 keys in three runs in QtWebEngine and in kweb: the same selection after each. (A caret's `selectionDirection` is "none" in kweb and "forward" in Chromium; not changed.) |
| Icons that vanished | 2026-12-11: on Reddit the icons for comments, votes and such suddenly disappeared. A fault of 1.0.6: identical inline `<svg>`s share one decoded picture, and since that release the shared picture was still taken out of the cache when one of them left the page or was drawn anew, with the others left blank. It stays now while anything draws from it. `site/svgtwin2.html` (eight rows of the same icon, one removed, resized, put back) with `kwebt/svgtwin.py`; on Reddit the icons stayed through scrolling, waiting and opening a thread. The first form of this fix froze the engine on a page with an animated inline `<svg>` (a lock taken twice by one thread, at the third picture of the animation); `kwebt/svgspin.py` caught it before it was committed. |
| Canvas shadows | 2026-12-11, from the Cloudflare hunt's list: with `shadowColor` and `shadowBlur` or an offset set, a 2D canvas drew nothing at all, neither shadow nor shape. Shadows are drawn now for rectangles, paths, strokes, text and pictures. `site/canvasshadow1.html`: 11 cases read back pixel by pixel, each within what two blurs differ by of QtWebEngine's numbers (a blurred edge is 87 here and 85 there). |
| Shared memory with workers | 2026-12-11, same hunt: a cross-origin isolated page (the check is one) could not give a `SharedArrayBuffer` or a shared WebAssembly memory to its worker, nor clone one, and a worker could not `Atomics.wait`. Compared with Firefox 161 on `cfcheck/site/sab1.html` and `sab3.html`: the same answers now, the memory is really shared and a waiting worker is woken. Not done: a `WebAssembly.Module` to a worker (Firefox clones it, kweb throws `DataCloneError`), shared memory through a `MessageChannel`. |
| Cloudflare's "Verify you are human", third round | 2026-12-11 evening: still asks again after the click (one live run, with the two rows above, the emoji box, `img.loading` and `originAgentCluster` in). What Firefox 161 has and kweb has not, of what was probed: `WebAssembly.Module` to a worker, `navigator.storage.getDirectory`, `CSSStyleProperties` as the class of a style object, a `SharedArrayBuffer` through a `MessageChannel`. |
| Links that are rewritten and then redirected | 2026-12-11: an `http://youtu.be/…` address did not open, the tab stayed empty. Kite asks for an `http:` page over https and for a page address without its tracking parameters; the site then redirected, and the engine showed Kite's request filter the first address of the chain again, not the redirect's target, so that target was rewritten back to the first address, twenty times, to the limit of redirects. The filter is shown the address that is asked for now; a content blocker's rules also see where a redirect leads, which they did not. `kwebt/rewriteredir.py`: an address with a tracking parameter that a local server redirects, in both engines (20 requests and an empty tab before, one request and the page after). |
| Cloudflare's "Verify you are human", fourth round | 2026-12-12. A recording of the network after a click showed what the loop is: the check is passed, Cloudflare sets `cf_clearance`, the page reloads with the cookie, and the reload is refused (403) and asks again. So the check's verdict comes through, and Cloudflare does not trust it on the next request. Its scripts read many things; found by comparing them with Firefox 161 on local pages (`cfcheck/site/`, held by `kwebt/fxprobe.py`) and fixed: the console ran logged objects' getters (a page tells developer tools and automation by that); `getComputedStyle` gave values where the standard and Firefox give an empty declaration (the check's own probe: a span under a closed shadow root without slots); there was no `CSSStyleProperties`; more than thirty names only kweb has, `document.servoGetMediaControls` among them; check boxes kept 13 by 13 under a page's size and lost two pixels to a border; canvas text was measured with unhinted glyph boxes where Firefox's are whole pixels. Still asked again after these, in five live runs. The reload after a pass then said `Sec-Fetch-Site: same-origin` where Firefox says `none` for a script's reload of a page the user asked for (`cfcheck/site/nav5.html`, `nav6.html`, `kwebt/navreload.py`): fixed, and the reload was still refused. Not done: `::before` without `content` has no computed style; interfaces Firefox has and kweb lacks (Firefox passes with many of them switched off). |
| iframe srcdoc | 2026-12-13. kweb had srcdoc (Servo's), and 12 of 13 plain cases came out as in Firefox 161 (`cfcheck/site/srcdoc1.html`): content, scripts that reach the parent, set, changed and removed by script, srcdoc over src, sandboxes, relative URLs, nested, `load`, a whole app's document talked to by `postMessage`. A harder page (`srcdoc2.html`: fifty changes in a row, removal while loading, `document.write` into it, external scripts, forms and links in it) found the crash: a frame with `src="about:srcdoc"` (or that address typed) ended the page's script thread, the tab with it. That load fails as a network error now, as in browsers, and a lazy srcdoc frame, which stayed empty for good, loads at once. `kwebt/srcdoc.py`, `kwebt/srcdockite.py`. |
| Cloudflare's "Verify you are human", fifth round | 2026-12-13. Swapping cookies settled where the fault is: kweb with Firefox's `cf_clearance` gets the page (so its TLS, HTTP/2 and headers are trusted), and the `cf_clearance` kweb earns is refused even by a fresh kweb. So the verdict comes from what the check's scripts read. Comparing with Firefox 161 on local pages (`cfcheck/site/`) and a traced run found, and fixed: there was no `DynamicsCompressorNode`, so the audio fingerprint the check takes threw half way (now Firefox's compressor, its output Firefox's within 4e-7 a sample); resource timing had no protocol and no sizes (`nextHopProtocol` empty, every size 0) and lacked seven of Firefox's members, `serverTiming` among them (now as Firefox, with `Server-Timing` parsed); `postMessage()` with no arguments threw other words than Firefox (overloads now say Firefox's); `toJSON` showed attributes a page cannot see; Web Audio names Firefox has not are hidden under its identity. Still asked again after these, in three live runs, under the Firefox identity and under kweb's own. The check now runs its audio fingerprint through: one of its three renders is Firefox's to the bit, the one with an oscillator is not (Firefox's triangle, square and sawtooth come from band-limited wave tables; Servo's are drawn plainly). Ladybird, which Cloudflare lets through, names itself, and its compressor passes the sound through unchanged. Not done: Firefox's oscillator, a WebSocket over HTTP/2 (the check opened one over HTTP/1.1 for kweb only, Firefox was never sent one), Firefox's words for argument conversion errors and DOMException messages, `WaveShaperNode`, `getFrequencyResponse`, OPFS. |
| A tab that ended on picking a file | 2026-12-12: picking a file to upload on an image board crashed the tab. Kite 1.0.7's crash report named the place: the input's type was changed while the picked files were still being handed over. The page clears its file input from its `change` handler by setting `type` to text and back, and those events ran while the engine still held the input's type. The events now run after. Colour pickers had the same fault. `savedoc/upload3.py` with `site/upload3.html` picks a file through the stand-in portal: with 1.0.7's order the tab's thread panics, now the page gets the file and goes on. |
| Pasting into Reddit's comment box, and its caret | 2026-12-12: nothing could be pasted into Reddit's comment boxes, and no caret showed there. Two faults. The paste reached the page, but its editor (Lexical, which Reddit's box is made with) asks whether the event is a `DragEvent` before it reads the clipboard, and kweb had no `DragEvent`: a ReferenceError, and nothing pasted. It has the interface now (pages can make one; kweb's own drag events came later). And kweb painted a caret only in text inputs and text areas, never in editable content (`contenteditable`). It does now, while the editable box has the focus: in its text, before a `<br>` (an empty line), and in an empty box, where `text-align` puts it. `site/lexical1.html` (Lexical 0.54 from npm, in the page and in a shadow root) with `kwebt/lexical.py` (typing and a paste, as QtWebEngine); `site/ce2.html` with `kwebt/cecaret.py` (the caret empty and after typing, in plain, script-made and shadow boxes and in Lexical: the same places as QtWebEngine's, to the pixel) and `kwebt/cecaret2.py` (a new line after Enter, and no caret once the focus is in a text field). The ring round a focused editable box is there since 2026-12-24. Not done: a caret in right-to-left and vertical text. |
| Icons cut out with a polygon | 2026-12-12: on GitHub's list of a user's repositories the "Previous" and "Next" links had no icons. GitHub draws their chevrons as a coloured 16 px square cut to shape by `clip-path: polygon()`. kweb clipped only convex polygons (with clips made of rectangles), and a polygon that is not convex was not clipped at all. Such a polygon is now drawn into an alpha mask at the screen's resolution and clipped by that (kept by shape and size, let go when no display list uses it), and clicks go by its shape. A star drawn in one line was let through as convex (it turns the same way at every corner) and showed only its middle: it goes by the mask now, with `evenodd` leaving the middle empty. `site/clippoly1.html` with `kwebt/clippoly.py` (chevrons as GitHub writes them, on a span, a box and a link's `::after`; a convex triangle; both stars); `kwebt/ghpager.py` looks at the live page. |
| A page with animated terminals was garbage, unmasked, and stood still at times while it was scrolled | 2026-12-22, of superlogical.com/rex. Four things. The terminals (xterm.js with WebGL) make their letters on a canvas, draw it onto itself, read it back and send it to the graphics card: drawing a canvas onto itself and putting pixels were wrong. Masks were done for icons and boxes only, and here whole pictures fade out by gradients. While the page was scrolled its script styled the whole page dozens of times, for rules with `:has()` and for sheets that came. And the terminals have a wheel listener that may cancel, for which the renderer waited everywhere on the page: when the script sets up the next scene, for 150 ms at worst, the page stood still. Measured in Kite on a 4K screen of 60 Hz over the same scroll (`KWEB_FRAME_LOG=1` writes when each frame was painted): when every turn of the wheel waits, gaps of up to 148 ms between painted frames in a window of 1600×1070 and 181 ms in a maximized one; now none over 34 ms in either, and 60 frames in every second. The page's own frames (what moves in it) still have one gap of 150 to 200 ms where Firefox's longest is 66 ms: script, shaders, a garbage collection in one piece. `kwebt/`: `putimage.py`, `getimage.py`, `maskgroup.py`, `p3svg.py`, `pretty.py`, `webkitgrad.py`, `sheetchange.py`, `wheelboxes.py`; `site/has4.html` and `has5.html` change a page at random and ask after each change whether every `:has()` rule still holds |
| Links around a heading had no size, and hidden parts of an `<svg>` had one | 2026-12-22, found while checking that kweb does all of Speedometer's work (`perf/speed/truthcmp.py`: the pages hold the same after each of the 58 steps as in Chromium and Firefox). `getBoundingClientRect()`, `getClientRects()` and `offsetWidth` now give an inline element the boxes of the blocks in it, and what is in an `<svg>` a box only where it is shown. Seen by the reader: going to `#section`, where that is an `<a>` around a heading, ended below the heading. Against Firefox on a page of 84 such elements (`site/blockinline1.html`): of 265 answers 134 were others, now 17, none of them about this. What is left there: `<use>` has no box, columns do not part the blocks in an inline element, an element with a `transform` is no `offsetParent`, and there is no vertical writing. |
| The search field and the dropdowns in a site's navigation bar were wrong | 2026-12-22, of a site made with Bootstrap 3. Four things, none of them the site's alone. **The dropdown buttons were two lines high:** their label floats at full width, and the arrow after it went below the float; in text that may not wrap everything stays on the line (`nowrapfloat.py`, 62 cases). **The search field was hardly wider than its padding:** it has `width: 99%` in a box that is as wide as what is in it, where a percentage counts as if there were no width, and kweb then had nothing for a text field; a field now has its own width there, in floats, inline blocks, tables, flex rows and grids, and shrinks to nothing only where Firefox and Chromium let it (`pctinput.py`, 104 cases). **The tops of the letters were cut off:** `Helvetica` is Nimbus Sans on many systems, a font that says it is only as high as a capital letter, and Servo clips text to what the font says. In ten such fonts "ÄÉ" was drawn as "AE". **The same text sat two pixels too high:** Firefox knows the Nimbus fonts by name and takes the better one of their two sets of metrics; so does kweb now (`textbounds.py`). Measured beside Firefox on the site: every box of the bar has the same height and place, but for 3px in the field's own width |
| Prime Video: "This video is unavailable" | 2026-12-23, after the two faults below: a short shimmer, then the player's words for whatever it has no words for. Its log in a running Kite (`primekit/watch.py`) had the cause: film, licence and keys came, and 25 ms after the first samples a key went from "usable" to "internal-error". Amazon asks for `SW_SECURE_DECODE`, the CDM decoding the video itself, which kweb said it offers and did not do: it had the CDM decrypt and decoded the video with GStreamer. A CDM whose licence asks for more gives no decrypted sample out. kweb now has it decode all Widevine video (H.264, VP9, VP8, AV1), as Chromium and Firefox do ("Protected media" below: `kweb-mse/src/cdm_video.rs`). Seen the same with Google's test film and its licence `GTS_SW_SECURE_DECODE` before, and gone after (`kwebt/cdmvideo.py`, online). With it a film played on amazon.de the same day, jumps included (its log). |
| Prime Video: "An unknown error occurred during content loading" | 2026-12-23, on amazon.de. Amazon's player appends its next piece from within the `update` event of the last. kweb let `updateend`, which comes right after, set `updating` back to false though the new append had begun; the player, told in `updateend` that nothing was under way, appended once more and got an `InvalidStateError` ("still updating") with `updating` false, which it takes for the end of everything. The page loads the film before "play" is pressed, so the player had failed by then and said only that. (Found with Amazon's own player on a page of ours, playing a protected test film of Google's: the same message from the same places in the script; it plays now, loaded ahead or not, with pauses and jumps. An account's film: the row above.) A source buffer now does what the standard has, in Firefox's order (`servo-script/dom/media/sourcebuffer.rs`): `updatestart`, `update` and `updateend` are queued by the page's side as it asks and as the player is done; `updating` is false before `update`, and whatever is begun in there stays begun. **After `abort()`** the page may go on at once, as it should: what it asks for waits until the player is done with the piece that was given up (it was refused). And half a segment that is given up is forgotten: the next was read as its other half, which ended the video with a decode error (`crates/kweb-mse`, `pieces.rs`). `kwebt/mseorder.py`: sequences of these against Firefox, several rounds, as the first fault came and went with the machine's speed. |
| XML documents lost their names' prefixes | 2026-12-23: Prime Video said "video not found" after Widevine had been downloaded. The filter lists of Kite's content blocker rewrite the video manifests (DASH, XML) of that site to take adverts out: read with `DOMParser`, written again with `XMLSerializer`, even when nothing is taken out. kweb wrote `<cenc:pssh>` as `<pssh xmlns="…">` and `cenc:default_KID` as `default_KID`, and Amazon's player, which reads the manifest with a parser of its own, looks for the names with their prefixes. That this was all there was to it is not proven: playing needs an account. Compared with Firefox on such a manifest and some seventy small documents (`kwebt/xmldoc.py`), all of this was wrong and is right now: **writing** (`servo-script/dom/xml/serialize.rs`, for `XMLSerializer`, `innerHTML` and `outerHTML` of XML documents and an XML document given to `XMLHttpRequest.send`, which went out as HTML): prefixes, the namespaces of attributes, `xmlns=""`, `xml:lang`, CDATA sections, the identifiers of a doctype, the XML declaration, `<a/>`, line breaks in attributes. The namespaces are settled as Firefox does. **Reading** (`xml5ever`, a patched crate now): `xmlns` and `xmlns:…` are attributes of the element (they were dropped, so `lookupNamespaceURI` found nothing), a CDATA section is a node of its own (its text went into the text around it, a character at a time), and the XML declaration is no node. The documents of `DOMParser`, `XMLHttpRequest` and frames are `XMLDocument`s. In HTML, the attribute `xmlns` of an `<svg xmlns="…">` was named ":xmlns" (html5ever gives it an empty prefix), so `getAttribute("xmlns")` was null. The inline `<svg>`s that go to the SVG renderer are still written without prefixes, which it does not need. **Left:** a document that is not well-formed gives no `<parsererror>` (after a wrong end tag it ends there, other errors are passed over), and `innerHTML` is set with the HTML parser in XML documents too. |
| Boxes left out of the tree were painted after all | 2026-12-23: a tab with a 3D game (pokebonk.com) ended after twenty minutes, "index out of bounds: the len is 64 but the index is 64". The stacking context tree leaves out what is far from the viewport and judges each box by how far that box paints beyond itself; the display list was culled by the farthest that any box of the page paints. With one shadow as large as the window (`box-shadow: 0 0 0 100vmax`, the usual way to darken all around a spot; that site's tour has one), or a `filter: url()`, nothing was far for the display list, so it painted boxes the tree had left out, with the numbers of the scroll nodes and clips that an older tree had given to them. If that tree had more nodes the tab ended; if not, the box was drawn in another box's place. That the game was at this very point when it ended is not proven (the report says that a picture was being painted, and the site has such shadows). Now the painter and the hit test pass over what the tree left out, and what a tree's making left on a box is only given together with that tree's number, for painting too (before, only for questions about places). A box that was left out and then comes to paint farther by a new style alone has the tree made anew. `site/staleid2.html`, `kwebt/staleid2.sh`: two of its first three cases ended the tab before. |
| Headings filled with a gradient (`background-clip: text`) | 2026-12-23. A background, or a layer of one, shows only where the text of the box is; `-webkit-text-fill-color` is the colour of the letters. The layer is painted in a group of its own, over which the text of the box and of what is in it is drawn in black as a mask (the blend mode made for `mask`); the text itself comes later in its own colour, which is mostly clear. Where the browsers differ: lines, `text-emphasis` marks and floats count as text, and each layer goes by its own clip (Chromium); turned, scrolled and cut-off text counts where it is seen, with its opacity (Firefox); a line without a colour of its own has that of the letters (Chromium). Printed too, although backgrounds are not. `site/cliptext1.html`, `kwebt/cliptext.py`: 56 cases against pictures of both browsers. |
| Inline boxes broken over lines, thick lines, `text-emphasis` | 2026-12-23, found with it. A link or a highlighted phrase that went over the end of a line had round corners at each line and its background began anew on each: it is one box that is cut (`box-decoration-break: slice`), with the background going on from line to line, from the right for text from right to left. A gradient began again in the last pixel beside a border when its box ended within a pixel: the tiles are on whole pixels now. A line through the text is as thick as the font says and a thick one has its middle there; one over the text grows away from it. The marks of `text-emphasis` were too far from the text (4 pixels at 40): the em boxes of the mark and the text touch. `site/inlineslice1.html`, `kwebt/inlineslice.py`, against Firefox. Left: shadows and picture borders of a part go around that part. (`writing-mode: vertical-rl` put its columns from left to right until 2026-12-24.) |
| Stop, and Reload while a page loads | 2026-12-12: a page that was still loading could be neither stopped nor loaded again. For a kweb tab Stop did nothing at all; Reload was not heard while a navigation waited for its server (Servo reloads the page shown and keeps a navigation on its way), nor was an address typed then; and a page whose script kept its thread busy heard neither Stop nor Reload until the script ended. Now Stop calls off a navigation still waiting and stops the page shown loading (as `window.stop()`); Reload while a navigation waits asks for that page again; an address typed takes the place of the page on its way; and a Stop or Reload ends a script that has kept its page busy for half a second (as Firefox's "Stop It"), after which the page goes on. `kwebt/stopload.py` with `stopload/srv.py` (a server that never answers, a picture that never comes, a page busy for 30 s). "Reload, ignoring the cache" was a plain reload with kweb then; it asks the servers anew since (`ViewCmd::ReloadAnew`). |
| Video by hls.js from MPEG-TS | 2026-12-12: on kaa.lt no video played, and requests were sent without end. Its player (Vidstack with hls.js) sets a source buffer's `timestampOffset` to minus the stream's first time (MPEG-TS from ffmpeg starts at 1.4 s); kweb's media source library could take no negative offset, and in "segments" mode took none at all. hls.js had its append refused, set the media source up again, and again, every tenth of a second. The offset is signed now and applied as the standard has it; and a position before the first frame (0 while the media starts at 0.083 s) counts as the start, as in Chromium, or autoplay did not always begin. `site/hls1.html` (hls.js 1.7.5 from npm, a stream made by ffmpeg in `site/hls/`) with `kwebt/hlsplay.py`, with and without hls.js's worker; on the site, the episode played (checked once). |
| Comments that vanished (Disqus) | 2026-12-12: on omgubuntu.co.uk the comments below an article vanished as soon as one had scrolled to them. Disqus sizes its frame by what the frame reports, its `<html>`'s height. When the frame came into sight Disqus added a script to its `<head>`, and from then on kweb gave `<html>` a height of 0 (its computed height "auto") while `<body>` kept its own: the frame was set to 0 high. An element added under one without boxes (`<head>`, anything `display: none`) made layout build the box tree anew without laying it out, so the root element had a box without fragments. It is laid out now. `site/rootbox1.html` (six such changes); on the site, the frame keeps its height (checked once). |
| A PDF in an `<object>` | 2026-12-12, found by the full test run: since 1.0.8 a PDF in an `<object>` showed pdf.js's toolbar over an empty grey page. The change that gave a frame that is `display: none` no computed styles (Cloudflare's check looks for that) also hit the document of an `<object>`, which kweb loads in an iframe of the object's own shadow tree, hidden until the load ends; pdf.js read its container's position as "" and stopped. Such a frame is now judged by the object it belongs to. Test `kwebt/pdfembed.py`. |
| Links to other programs (`mailto:`, `smb:`, `ftp:`) | 2026-12-12. No browser engine loads FTP any more (Chromium and Firefox dropped it in 2021, and never had SFTP); they hand such addresses to the desktop, where the file manager opens them. kweb followed a link to any such address and showed "Error loading page". Now an address of a scheme kweb cannot load is refused in `request_navigation`, and for the page itself Kite shows the bar it shows in QtWebEngine tabs, "This page wants to open … in another app". `ftp:` is no longer counted as a scheme a browser loads (kite-core `KNOWN_SCHEMES`), in either engine. Not there: HTTP/3 and WebTransport (`navigator.registerProtocolHandler` came on 2026-12-21); WebSocket (`ws:`, `wss:`) works. Test `kwebt/extlinks.py`. |
| Looping a video from the menu | 2026-12-12. A video or sound with `loop` already played round in kweb; what was missing was a way for the user to make one loop. The context menu has Loop now, ticked while the element loops, in both engines (QtWebEngine had the action, Kite's menu didn't offer it). In a kweb page the menu had no media entries at all: Servo told the embedder only of links and pictures. kweb's Servo now names the `<video>` or `<audio>` under the pointer, whether it loops and shows its controls, and its address, and plays or pauses it, turns its looping and its controls on and off (`servo-embedder-traits`, a patched crate since then). So a kweb page's video has Save Media As, Copy Media Address, Play / Pause, Loop and Show Controls; Picture-in-Picture was left out there until kweb had it (2026-12-23). Test `kwebt/medialoop.py`. |
| Memory that grew with each reload | 2026-12-12. A page with a frame of another site (an ad's, say) kept a whole copy of itself for each reload. The frame starts with `about:blank` on its parent's script thread; when it goes on to the other site its page is on another thread, and the parent's thread kept the frame's browsing context with its frame element, which held the old document, its script data and its layout. Now a document that goes takes its frames' browsing contexts with it (`ScriptWindowProxies::remove_frames_of`). A page with 40 MB of script data and such a frame: +56 MB a reload before, +4 MB over ten reloads after. Pages without such frames (pictures, fonts, video, workers, canvas, same-site frames) were already flat. Test `kwebt/reloadmem.py`. |
| What kweb supports, as a list | `docs/kweb-status.md`, written by `docs/kweb-status/make.py` from the property names kweb and Chromium report (`site/csslist.html` run in each: 540 and 673 names) and from notes kept in the script; with the kinds of `<input>`. Shown on the website (`docs.html?doc=kweb`). After blitz.is/status/css. |
| Memory of videos | 2026-12-08: a `<video>` held 160–190 MB at 1080p, played or not (a page of a dozen, 2 GB). Since then libav's video decoders get Firefox's thread numbers by the picture's width (8, 4, 2 or 1; it was one a processor, 16 at most, each with pictures of its own: `limit_decoder_threads`, servo-media-gstreamer), and 8 MB of a file wait in the player's source, not 50 (`MAX_SRC_QUEUE_SIZE`); the fetch that is stopped when that is full goes on at the byte the player's data ends at (`playback_need_data`: it was a seek to the playback position, refused before a video's metadata, so that such a video never began). About 95 MB a video now. A video that is paused, has ended or was never played lets its player go after 15 seconds (`Idle` in servo-media-gstreamer's `player.rs`; Settings → Tabs → "Let go of a video's player when it has been paused for a while", `tabs.releaseIdleVideos`): GstPlay is stopped, the element keeps its picture and state and script hears nothing; `play()` or a seek makes the pipeline anew, has the page fetch from the file's start (asked for as a seek of the source to byte 0) and seeks to where it was before a picture is shown. Six unplayed 1080p videos: 829 MB, 441 MB once let go (the page without them 297 MB). A media source's player (YouTube's) is let go the same way and the media source stays, with what the page appended: it is parked (`MediaSource::park` in `kweb-mse`; detached, it would close and be emptied), and the source element of the pipeline made anew is attached to it again to start where the old one stood (`attach_again`; no seek, no event, and the page may append meanwhile). Script is told what the new element has around the position once it has enough, or after a second as it is (`settle_ready_state_of`). Six 1080p media sources of 41 MB each: 1,059 MB, 807 MB once let go. Not a media source without a length (a live stream). A player that script lets go of is freed (2026-12-09: the handlers its signal adapter and pipeline keep held the player itself, so it was stopped and never freed: GstPlay's thread stayed, and a media source with all the page had appended; closing a tab with six media sources left 587 MB where 353 MB are now). Freeing one takes care GstPlay does not take itself: freed by its own thread it cannot wait for that thread to end, which goes on with a GstPlay that is no more, and every message it posts holds it while the message lives, so the last hold may be given up on that thread whoever gave up theirs. Every hold on a player (`HeldPlayer`: the handlers', the helper threads', script's when it drops the player) is therefore given up on one thread (`kweb-media-drop`), and the last one in order (`free_player`): the pipeline is stopped for good, GstPlay's thread is waited for to have done what it was at (through its main context, which the handlers take note of), then GstPlay goes; what the players held is handed back to the system when that thread has been quiet for three seconds. Without this Kite fell within seconds on a page that makes and drops players quickly (`site/mediachurn.html`; 250 players of a 1080p video, then none: 335 MB). The task that feeds a media source's track to the player waits a quarter of a second for new data and is woken to be cancelled (it looked fifty times a second once a track had been fed all there was, half a percent of a processor for each such track). glibc's thresholds are fixed at start (`tune_allocator`, main.rs: blocks stay in the heaps up to 32 MiB, a heap's free end over 1 MiB goes back), without which what was freed stayed resident. |
| Unloading tabs | Done (2026-12-08): a tab kweb shows is unloaded by letting its page go and keeping its address, title and icon, as a restored tab that hasn't loaded yet (`WebTab.unload`); shown again, it loads anew. What Chromium keeps of a discarded page is lost: the way back and forward, and how far the page was scrolled. Sound playing and typed, unsent text keep a tab loaded as for QtWebEngine's pages; the page says of both through a script of its own (`js/kweb_keep.js`, "kite-keep"), which also gives kweb's tabs their sound mark. Sound made without a media element (Web Audio) is not seen. |
| Picture-in-picture | Done (2026-12-23): only the video, where the page allows it. Pages have the API as Firefox has it (`requestPictureInPicture`, `exitPictureInPicture`, `pictureInPictureElement`, `PictureInPictureWindow`, the two events, `:picture-in-picture`, `disablePictureInPicture`, the `picture-in-picture` permission for frames), and Kite's own ways in (address bar button, a video's menu, Ctrl+Shift+]) use the same in kweb's pages, for videos in frames of other sites too. The page stays in its tab, where a sign stands in the video's place; the player's frames go to `script::picture_in_picture` instead of the painter, `crates/kweb/src/small_window.rs` makes pictures of about the window's size of them on a thread of its own, and `KwebVideo` (`cpp/kwebview.cpp`) draws them in `plugins/pip/KwebVideoView.qml`: click to play or pause, a time bar, mute, Space, the arrow keys and M; dragging moves the window. One at a time in the whole browser. With the plugin off `document.pictureInPictureEnabled` is false. Subtitles stay in the page. Not done: `documentPictureInPicture` (a page's own HTML in the window). Tests `kwebt/pipapi.py` (against Firefox's answers), `wl/steps-pip.sh` to `-pip5.sh` in Kite. |
| `pagehide` and `pageshow` in frames | Done (2026-12-23, found as an embedded player did not say again, after Back, that it has a video). When a page is left, the documents in its frames are told as in Firefox (`pagehide`, hidden), and told again when it is shown again; before, only the page itself was. Not done: `unload` in the frames of a page that is not kept. Test `kwebt/framekept.py`. A frame that is taken out of a page (2026-12-30) hears `pagehide` (not to be kept), hidden and `unload`, and so do the frames in it, of any site; those of the page's own thread before `remove()` returns. The standard has them end unheard, every browser tells them (whatwg/html#4611), and a player taken away stayed in Plasma's media controls as playing. Test `kwebt/framegone.py`, with Firefox's answers for 13 ways to take one out. |
| Tabs moving between windows | Not done. |
| Proxy settings, DNS over HTTPS, User-Agent and language settings | Not passed on. Servo has HTTP proxies only. |
| Passwords, form fill | Done (2026-12-21): saved logins, addresses and new passwords as in QtWebEngine's pages, by the same script, suggestions and questions, but nothing saved is given to a script: see "Logins and addresses" below. `kwebt/logins.py` does all of it in both engines. |
| Web MIDI (`navigator.requestMIDIAccess`) | Done (2026-12-21): the engine's own objects (`MIDIAccess`, the ports and their maps, both events; `dom/midi/` in servo-script), on Kite's MIDI as QtWebEngine's pages have it: the same questions, the same answers kept for the site (plain access and SysEx apart, also for `navigator.permissions.query`), the same devices and hot-plugging. The page's side speaks Kite's protocol for QtWebEngine's script (`js/webmidi.js`) through Kite's world: "kite-midi" world messages out, `__kwebMidi` in. For the page itself, not its frames, as before. A page with MIDI devices is not kept for Back, and lets them go when it unloads (as in Chromium). A time given to `send()` is not waited for: the message goes at once. Test `kwebt/kwebmidi.py`, with a synth of the test's own. |
| Game controllers (`navigator.getGamepads()`) | Done (2026-12-23), with Firefox's names (`hand`, `pose` and an empty `hapticActuators`; no rumble, which Firefox lacks on Linux too). `crates/kweb-gamepad` reads the kernel's input devices on a thread that runs only while a page that is not put aside wants them. It learns from sysfs which ones are controllers, so no keyboard is ever opened; ones that come and go are seen (inotify). What the kernel calls a gamepad has the "standard" layout (Xbox controllers by cable and by Bluetooth, PlayStation, Nintendo, whose upper and left buttons have other numbers), a joystick or a wheel its buttons and axes in the kernel's order. A window is woken when something changed, at most once until it has looked, and takes the state (`dom/gamepad/pads.rs`): Servo sent each move of a stick through the constellation to the page with the focus, and a page opened later never heard of a controller. As in Firefox a page hears of controllers by the first button pressed while it is shown, and keeps them over Back. A real controller works in a game (tried 2026-12-23); the tests have made-up ones (`KWEB_TEST_GAMEPADS`; `kwebt/gamepad.py`, `kwebt/padtabs.py` in Kite's tabs). The Flatpak has `--device=input` for it. On the way: `permissions.query` knew five names no browser has ("gamepad", "bluetooth", "speaker" …), said "prompt" for the wake lock, which nobody is asked for, and an unknown word in a dictionary has Firefox's error text. |
| ktiler.org's simulator did nothing | 2026-12-23: `can't access property "mode", screen.modeIcon.dataset is undefined`. SVG and MathML elements had no `dataset`; SVG ones no `className` object (`SVGAnimatedString`; a plain string), `ownerSVGElement` or `viewportElement` either. And an SVG attribute that stands for a property was read as the property's own values alone: `fill="var(--ink)"`, `inherit` and the like left the shape black. Test `kwebt/svgattrs.py`, against Firefox's answers. Still missing of the SVG DOM: most of what single elements have (`createSVGPoint`, `x.baseVal`, `transform.baseVal`, `points`, `href.baseVal` …, 20 of its interfaces), and `vector-effect: non-scaling-stroke` is read but not drawn (both done since: the next row, and "SVG in a page" below). |
| The SVG DOM, and the pointer in an `<svg>` | Done (2026-12-23), after ktiler.org's simulator showed how much was missing. Every SVG element's interface has its members, as Firefox has them: lengths, numbers, angles, enumerations, strings and booleans as `SVGAnimated…` objects, the lists (`SVGLengthList`, `SVGNumberList`, `SVGPointList`, `SVGTransformList`, `SVGStringList`), `SVGTransform` and `SVGMatrix` objects that write the attribute they are of, `preserveAspectRatio`, `getPathData()`/`setPathData()`, `isPointInFill()`, `isPointInStroke()`, the characters of a text, `getCTM()` for nested `<svg>`s, `createSVG…()`, the clock of an `<svg>`. An `<a>` in an `<svg>` is a link (`href` and `xlink:href`, the keyboard, the context menu, `:link`), and `<image>` says `load` and `error`. **The pointer** now reaches what is drawn in an `<svg>`: until then every click, `mouseover` and `:hover` was the `<svg>`'s own, since it is drawn as one picture, so links in it did nothing and charts showed no values. `dom/svg/hit.rs` goes through the shapes from the topmost down: fills and strokes with dashes and corners, text, `<use>`, nested `<svg>`s, transforms, clip paths of shapes, all values of `pointer-events`, and what is drawn outside the box with `overflow: visible`. 3,300 shapes of 100 points each take under a millisecond. Left out: `<script>` in an `<svg>` is not run, `<animate>` and its kin do nothing (their interfaces are there), HTML in a `<foreignObject>` is found as the `<foreignObject>`, `vector-effect: non-scaling-stroke` is known to the pointer but not drawn. Tests against Firefox's answers: `kwebt/svgapi.py` (750 answers, 24 meant to differ), `svghit.py` (forty drawings, 400 points in each), `svglink.py` (links, `:hover`, cursors, tooltips and keys). |
| Audio worklets (`AudioWorklet`) | Done (2026-12-23), with Firefox's names, errors and scope: `context.audioWorklet.addModule()`, `AudioWorkletNode` with its parameters, port and `processorerror`, and in the worklet `registerProcessor`, `AudioWorkletProcessor`, `currentFrame`, `currentTime`, `sampleRate`. Every context has one thread of its own for its processors (`AudioWorkletThread` in `dom/worklet/worklet.rs`), and the context's sound asks it for each 128 samples (`audio_worklet_node.rs` in servo-media-audio; about 5 µs there and back in a debug build, for sound that lasts 2,900). A script that is late makes the context silent for as long, 100 ms at a time, and what the page asks of the context is done in between; in an offline context it has 20 s. A script in a loop without end holds up neither the page nor Kite, and ends with its page. A processor that gives its arrays away gets new ones, as in Chromium; in Firefox it fails. Interfaces of the CSS Typed OM that transforms use stay out of the audio scope, as `DOMMatrix` isn't there. Tests `kwebt/audioworklet.py` (against Firefox's record) and `kwebt/audioworkletlife.py` (loops, 1500 nodes, shared memory, a live context on a sound server of the test's own). Not tried with a real site or heard on real speakers. |
| `WebAssembly.Module` in messages | Done (2026-12-23), as sound and worker libraries hand their code over: to workers, audio worklets (also in `processorOptions`), through ports and broadcast channels, to other windows, and in `structuredClone`; it was a `DataCloneError`. The reader's module shares the compiled code (`JS::WasmModule`, held by `bindings/wasmmodule.rs`; it relies on the layout of a small C++ class of SpiderMonkey's, to be looked at when mozjs is upgraded; the same in 153.6 and 153.8). History states and IndexedDB refuse one, as in Firefox. Unlike Firefox a frame of another site gets it too, instead of a `messageerror`. Shared memory goes through ports as well now, on isolated pages, to globals of the same origin. A message that came through a port has no `origin`, as the standard has it. Test `kwebt/wasmclone.py`. |
| Text to speech (`speechSynthesis`) | Done (2026-12-23), as Firefox on Linux has it, by speech-dispatcher, the service screen readers speak with. `crates/kweb-speech` speaks its protocol (SSIP) over its socket and starts it if it isn't running; no library is needed, and without the service there are no voices. One utterance at a time is given to it (`dom/speech/` in servo-script). Without a voice of its own an utterance has one for its language, the document's or the user's: a language without a region has the voice of its home ("fr" is fr-FR), "zh" is Mandarin, "no" Bokmål. A muted tab speaks silently (what is being said as it is muted ends), and a page or frame that is left is silent at once. Unlike Firefox: the service lists each voice again with each of a hundred alterations ("Polish+male3"), 14 805 here, and only the 141 plain ones are shown; volume 0 is silence (in Firefox it is half as loud). As in Firefox `pause()` holds back what has not begun but does not stop what is being said (the service goes on to the end of it), and there are no `boundary` or `mark` events. (Firefox's part for the service says so itself: it has no support for the boundaries of words or sentences.) A tab whose page speaks, or a frame in it, has the mark of one that plays sound (2026-12-26, `kwebt/speechmark.py`), not at volume 0. Not heard on real speakers yet: the tests have a silent stand-in (`SPEECHD_ADDRESS`; `kwebt/speech.py` against Firefox's record, `kwebt/speechlife.py`) and the real service with a sound server of its own (`kwebt/spdreal.sh`); there its PulseAudio output, the service's default, never told the end of an utterance (it waits for a delay that a sink without hardware does not report), its PipeWire output did. The Flatpak has `--filesystem=xdg-run/speech-dispatcher:ro` for it, as Firefox's has; the service can't be started from the sandbox, so it must run before Kite does, or its socket be on: `systemctl --user enable --now speech-dispatcher.socket`. |
| Fonts in workers | Done (2026-12-23, after a game whose worker letters its signs: `self.fonts` was undefined there). A worker has `FontFace`, `FontFaceSet`, `FontFaceSetLoadEvent` and `self.fonts`, with faces of its own: the page's are not seen in it, nor its in the page (`FontContext::new_for_worker`; Servo handed workers the page's). `ready` is there as soon as none of the worker's faces loads. `font` of a worker's canvas is followed, where all its text came out in 10px: `fonts::CanvasFonts` keeps a small stylist with "10px sans-serif" as the style that relative sizes go by, as the HTML standard has it and Chromium does (Firefox ignores such sizes); a window's offscreen canvases go by it too. Fonts are fetched by the worker's own address and `font-src`. What came out in pages while comparing, all as in Firefox and Chromium now: a face taken out of the set with `delete()` or `clear()` draws no more, and `clear()` leaves the style sheets' faces; a face added but not loaded is fetched when text is drawn that it is meant for (`want_unloaded_faces`) and by `document.fonts.load()`, which takes the face of the nearest weight, style and width, and heeds `unicodeRange`; its attributes hold after loading too, `sizeAdjust` is there, and a family name that is no name is taken as a string; a face with a source that is none keeps its attributes; `ready` and `loadingdone` wait for the face's own "loaded"; `document.fonts` lists the faces in the order of the style sheets; `font` of a canvas refuses `inherit` and `var()` and says `oblique`, light weights and widths. And in every page's text: a face that its rule calls bold is not emboldened further whatever its file calls itself, several rules for one file each keep their own weight, style and scale (the first one drawn decided for all), and a variable font goes no further than its rule's range. `kwebt/workerfonts.py`, 719 answers beside Firefox's. Left: service workers don't run in kweb, so their fonts were not tried. |
| Servo 0.9 | Done (2026-12-24): kweb was built on 0.8. With it come SpiderMonkey 153.8 and the security fixes in the libraries it uses, `random()` in CSS, Servo's own popovers and top layer, and lines of `vertical-rl` that go from right to left. All of `target/kite-test/site` was drawn with the old and the new engine and the pictures compared, and the whole regression set was run; that found what the merge had broken (lists, typed dates, seeking in videos). How it was done, and what to look for the next time: `crates/kweb/servo-patches/README.md`. |
| Vertical labels and headings (`writing-mode: vertical-rl` in an ordinary page) | Fixed (2026-12-24), found by the comparison above. Such a box had the width of the page for the length of its lines: one line high and as wide as the page, with its text over what came after it. Its lines are as long as its height or its text now, and it is as wide as its lines take, in blocks, inline blocks, floats, positioned boxes, table cells and grids. `site/orthogonal1.html`: 19 boxes with Chromium's sizes, of which the old engine had 3. Left: a flex item with several vertical lines in a container of a fixed height. |
| Drop-down lists | Since 2026-12-24 a list opens at the press of the button and not when it is let go, as in other browsers (a page can prevent it, for a list of its own); Space, Alt and an arrow, and F4 open it, which no key did; and a click on the element while its list is shown closes it, where it opened again. `kwebt/selopen.py`, the same as in QtWebEngine. Since 2026-12-25 the arrow keys, Home, End, Page Up and Page Down and typed letters choose without the list being open, as in Firefox (`ax/axselkeys.py`: the same after each of 40 keys), and options that a page hides are not in the list. |
| Screen readers | Done (2026-12-25): see "Screen readers" below. |
| WebGPU | Done (2026-12-26), behind a setting that is off: see "WebGPU" below. |
| `requestVideoFrameCallback()` | Done (2026-12-26), found with WebGPU: three.js's new renderer takes a video's pictures only when it is told of a frame, so its video textures stayed black, on WebGL too. As in Firefox: before the callbacks of `requestAnimationFrame()` and with their time, also for a video that is not in the page or not shown, and not for a frame that was there before the page asked. `kwebt/videoframe.py`, Firefox's answers. |
| `getVideoPlaybackQuality()` | Done (2026-12-26). `totalVideoFrames` counts the frames of this media that came to be shown; a seek does not begin anew, another file does. `droppedVideoFrames` counts those that came from the player when the time of the next one, and 17 ms more (a picture of the screen), had come. The player shows them all the same, late, where Firefox leaves them out, so what the number says of a machine that is too slow is the same. A frame that the painter never got to, as the next was there already, is not known here and not counted. `kwebt/videoframe.py`. |
| Links in editable text | Fixed (2026-12-24): a link that can be edited is not followed, and one with `contenteditable=false` is, as in Firefox and Chromium. `site/celink1.html`. |
| Canvases drawn by a worker (`transferControlToOffscreen()`) | Done (2026-12-24). A page hands a canvas to a worker, which draws it while the page is busy; handing it over threw an InvalidStateError, and even in the page itself such a canvas stayed empty. 2D, WebGL 1 and 2 (which workers did not have at all) and `bitmaprenderer` (and WebGPU, since 2026-12-26). What a worker draws is a *frame* at its next rendering step, with its `requestAnimationFrame`, and a frame has its size: the element's `width` and `height` follow with it, as in Firefox and Chromium. The page can read the last frame (`drawImage`, `toDataURL`, `createImageBitmap`, a texture). The two sides know each other by a number (`placeholder.rs` in servo-pixels, `dom/canvas/placeholdercanvas.rs` in servo-script), so it doesn't matter through how many workers, ports or frames the canvas went; pixels go to the renderer without a copy, WebGL's stay on the graphics card. Where Firefox and Chromium differ kweb is with Chromium: the last frame stays when the worker has ended, and `captureStream()` works. An `OffscreenCanvas` can be a WebGL texture too. Test `kwebt/workercanvas.py`. |
| Canvas: clips, `clearRect`, `save()` and `restore()`, `alpha: false` | Fixed (2026-12-24), found while comparing the above: of 289 cases, which Firefox and Chromium paint alike but for four, kweb had 200 wrong. Under a clip nothing worked that goes by what the canvas has there: neither `clearRect` nor any `globalCompositeOperation` but the usual one. `clearRect` with a turned rectangle, or under a round clip, could clear the whole canvas, and was put in the wrong place after something was drawn with a transform. `restore()` took the current path along with the transform (`save(); scale(); arc(); restore(); stroke()`, as ellipses are drawn) and dropped the clips of the outer states. An `evenodd` clip was a plain one after the first frame. A context with `alpha: false` was transparent. Tests `kwebt/canvasclips.py`. |
| Screen Wake Lock (`navigator.wakeLock`) | Done (2026-12-20). Servo had `request()`, with no way to release and nothing behind it. The page asks, Kite asks the user as for QtWebEngine's pages ("wants to keep your screen on", remembered for the site until Kite ends), and the desktop keeps the screen on while the page has a lock and is shown: a tab that is hidden or left lets go. For the page and frames of its site. `wakelocks.rs` in servo-script. Test `kwebt/holds.py`. |
| Pointer lock (`requestPointerLock()`) | Done (2026-12-20), on Wayland, where Kite has the desktop hold the pointer (`cpp/pointerlock.cpp`, as for QtWebEngine's pages). In kweb it is the engine's own, not a page script: mouse events go to the element that has it, with `movementX` and `movementY` in whole pixels and `unadjustedMovement`; Esc, another tab or window, the page itself or the element's removal end it. The moves go straight to the page's thread, added up until it takes them. `pointer_lock.rs` and `dom/document/pointerlock.rs` in servo-script. Tests `kwebt/holds.py`, and `wl/steps-holds.sh` under a KWin. |
| Web Locks (`navigator.locks`) | Done (2026-12-20): pages and workers of a site share their locks across tabs (a private window's and a container's are apart); `shared`, `ifAvailable`, `steal`, `signal` and `query()`. What a page or worker held is free once it is gone; a page with a lock is not kept for Back. The 16 checks of `site/weblocks1.html` come out as in Firefox. `weblocks.rs` and `dom/weblocks/` in servo-script. Test `kwebt/weblocks.py`. |
| A page in a tab that is hidden | Since 2026-12-20 it knows: `document.hidden`, `visibilityState` and `visibilitychange` follow the tab, for frames and for tabs opened behind too. Servo slowed a hidden page's timers and told it nothing, so that pages which rest in the background did not. Test `kwebt/visible.py`, the same in QtWebEngine. |
| GPU painting | Done on Wayland (textures shared with the window); on X11 the graphics card paints and each picture is copied to the window. |
| Whose doing a request is, for its cookies (`SameSite`) | Done (2026-12-25). Servo sent a site's cookies with everything, whoever asked for it, so any page could have a form sent to a bank with the user logged in there. Now as Firefox 162, asked case by case (81 kinds of request and 18 of what the browser starts itself; kweb answers all alike, with processes and without): `Strict` goes only with what the site itself asks for; `Lax` also where the user is led there by a link (`GET`, at the top); a cookie that says nothing goes everywhere, and `None` is only kept if it is `Secure`. `http:` and `https:` are one site; a redirect over another site makes it that site's doing; a page in a frame is another site's if any page around it is, for `document.cookie` too; such cookies are not set by what another site asks for either. A reload, by the button or by script, is still the doing of who led to the page first, for `Sec-Fetch-Site` as well (the button said `none` always), and says no `Sec-Fetch-User`; an address typed in that a server sends on says `none` still. What is around a page and who led there is noted by the constellation (`net_traits::cookie_sites`), in Kite's process: a page process that was taken over can say nothing of it that gets it another site's cookies. Kite kept a cookie that says nothing as `Lax`, which made no difference before; it keeps it as "unspecified" now (those kept until now stay `Lax` until the site sets them again). `kwebt/samesite.py`, `kwebt/samesitenav.py` (`fx`: Firefox). |
| Pictures that cannot be loaded | 2026-12-25, found with a survey of real sites: stackoverflow.com's front page hung its tab and took gigabytes. A picture was missing, and the page's `onerror` sets the same address again; kweb remembered the failure and said so at once, in a microtask, so that nothing else ever ran. Setting the address asks the server again now, as in other browsers (the picture may be there by then), and what the picture memory has at hand is told in a task. That alone had the page ask 85 times a second for as long as it was open, as Firefox does with such a page, and Stack Overflow refuses whoever asks too often (429), so it never ended: an address that failed five times in a row in one element is told as failed only after a pause from then on, a second, two, four, up to half a minute. Backgrounds still remember a failure. Also, backgrounds and other pictures of style sheets from another server came without its cookies. `kwebt/imgagain.py`. |
| The check before 4chan's captcha | 2026-12-26: asking for a captcha brings up Cloudflare's "Verify you are human" with Kite's own user agent. **No cause proven.** Looked at live three times that day, on the board's page as a visitor meets it, each time with a new profile and without clicking on the check: kweb as Firefox, kweb naming Servo and Firefox 162 itself all get the same box that wants a click (4chan's server answers the first request for a captcha with the check, whoever asks). So a browser that passed before is let through by the cookie of that, and one that did not is asked. What was gone through is what a page and its workers can see in 28 kinds of place, against Firefox: pages, frames of the same and another site, sandboxed, `srcdoc`, `blob:`, `data:` and empty ones, and every kind of worker in them (`kwebt/contexts.py`), and the check's course rebuilt on a local server, up to the reload with the cookie of a pass and after a restart (`kwebt/checkpage.py`). The rows below are what that found. The first is the one the check can see on 4chan and could not in the rounds of early December, which opened the check as a page of its own. |
| Isolation, in frames | 2026-12-26. The check on 4chan is a frame that asks for cross-origin isolation in a page that does not. kweb said `crossOriginIsolated` there, with `SharedArrayBuffer` and a clock in steps of 20 µs; a browser says no. A frame's document is isolated now only if it asks and the page around it is, one without an address of its own is as the page that made it, and workers are as their document. What is around a document is said by the page around it when the frame loads (`LoadData::kweb_apart_around`). `Origin-Agent-Cluster` is followed: `originAgentCluster` says so, and `document.domain` cannot be changed there. `timeOrigin` has the same steps as the clock. `kwebt/contexts.py`. |
| Steps to a "#…" within a page | 2026-12-26: in the menu of a FRITZ!Box the address changed and nothing else did. Its pages go by `#/network` and wait for `popstate`, which kweb fired at Back and Forward only; every browser fires it at a link, `location.hash` and `location.replace()` too. With it: `history.state` is null at the new entry (it stayed the one before's); an address replaced by `location.replace("#…")` or, where there were several entries, by `replaceState()` is the one Back and Forward lead to (it was the old one: `replace_history_state` took the page's first entry for its last); a link to where the page is adds no entry; a form with `POST` to the page's own address and a "#…" is sent (it was taken for a step within the page, and the box goes to its pages so after signing in); `hashChange` of the `navigate` event as in Firefox, and `PopStateEvent.hasUAVisualTransition`. `kwebt/hashnav.py`, with Firefox's answers. |
| Sign-in windows ("Continue with Google") | 2026-12-26: Plex's Google login failed. The page opens a window of Google's, and a hidden frame of Google's in the page then finds out who signed in, by its cookies: those of a third party, which Kite refuses as it comes, so it heard "nobody" (`user_logged_out`). (The console's word on "deprecated" libraries is Google's to Plex.) Firefox refuses them too, but not to a site whose window the page opened and the user clicked or typed in: that one has its cookies in that page for 30 days. The same here (`servo-net-traits/window_access.rs`): granted in Kite's process, which knows who opened what and hears of the user's clicks before any page; for the two sites and the container; not where all cookies, or that site's, are refused; kept in `kweb/window-access.tsv` (a private window's in memory only), gone when cookies are cleared. Settings → Privacy → Cookies, "Allow cookies to a site whose sign-in window you used". `kwebt/popupcookie.py`, Firefox's answers with `firefox`. |
| Cookies that say `Partitioned` | 2026-12-26. A site shown in a frame may keep such a cookie even where cookies of third parties are refused (Settings → Privacy), since it is kept for the page at the top alone: the same frame in another site's page does not get it. kweb took them for ordinary ones, so none was kept in frames of other sites, and with third-party cookies allowed they went everywhere. Now as Firefox 162: they must be `Secure`, are kept by the site of the page at the top (`ServoCookie::partition`, `net_traits::CookiePlace`), for requests, `document.cookie` and web sockets alike, and a frame of a page's own site within another site's has its own. Deleting a site's cookies deletes those kept under it, too. Those in jars of before stay valid on their own site until the site sets them again (`kwebt/oldjar.py`). Not as Firefox: cookies of third parties without the word are ordinary ones here, kept or refused by the setting; Firefox keeps them by the page at the top. `kwebt/partcookie.py`. |
| Two sites in frames of one another | 2026-12-26. A page with a frame of another site that has a frame of the first could hang both: each process asked the other for its document's origin and those around it, and waited. The constellation knows them now, told by each document when it begins (`KwebDocumentOriginDetails`, checked by the gate: a process can only say its own), and no page asks another. |
| Files and folders for uploads | 2026-12-26: uploading to a QNAP failed with "file.relativePath is undefined". The page takes `File.webkitRelativePath` apart, which every browser has ("" for a file chosen alone); Servo has it, and with it the File and Directory Entries API, behind a switch that was off. On now (`dom_entries_api_enabled`), with what was missing: a field with `webkitdirectory` opens Kite's folder dialog, which asks before a site gets all of a folder; a folder dropped on a page is one for `webkitGetAsEntry()`, read folder by folder as the page asks (`FileManagerThreadMsg::DroppedFolder`, `ReadFolder`: the page has numbers, no paths, and only for what the user dropped on it; links are left out, as in Firefox). What is dropped on a file field is the field's (`dnd.rs`, `file_field`; `webkitEntries` then has it): one file, any number if it is `multiple`, a folder if it is for those; it was opened in the page's place, and is not even where the field can't have it, as in Firefox. A field shows the name of what was chosen, also when a script sets `files`. A chosen file whose name is no UTF-8 took all others with it. `kwebt/entries.py` (shapes and answers beside Firefox's, a QNAP's steps, a folder chosen and dropped), `kwebt/entrieskite.py`. |
| Blobs and their addresses | 2026-12-26: "Save the theme file" on a page began a download of unknown size that never ended. The page takes the address back at once (`a.click(); URL.revokeObjectURL(a.href)`), as many do, and kweb looked it up later: nothing was saved, and frames, new tabs and the page itself went nowhere that way either. What is at the address is kept now when a page goes to it (`KeepForNavigation`, half a minute at most). Kite's list showed a download that breaks off before it has a place as coming for ever (`KwebDownload.qml`); it is shown as failed. Found with it, all as old as the engine: an address of a part of a blob (`blob.slice()`) led nowhere, and parts of parts had the wrong bytes and sizes; a tab ended when a page had only the part and the whole was collected, and when a page gone back to used a blob it had; two addresses of one blob were the same after the first; a blob without a type said `text/plain`; blobs that once had an address or were read stayed in memory as long as the page, their addresses for ever. Each address has an entry of its own now that goes with the page or worker that made it. `bg/blobgone.html` (27 uses of an address taken back at once) and `bg/blobcut.html` (133 of 139 as Firefox or Chromium; left: what XMLHttpRequest calls a blob without a type, `document.contentType` of text without a type, types that are none), `kwebt/blobmem.py` (memory and lifetimes), `kwebt/dlblob.py` (in Kite). |
| Names that came up by themselves | 2026-12-26. An interface not meant for a page (its switch is off, or it is not Firefox's under that name) appeared on `window` once the engine made an object of it. No longer. |
| Reload after a check, and smaller things | 2026-12-26, all as Firefox: `location.reload()` says again where the page came from, also if the page's own policy keeps quiet about itself to others; empty, `srcdoc` and `blob:` frames have the cookies of the page; `storage-access` in `navigator.permissions`; a frame of another site, and its workers, are told "denied" for what they cannot ask for; `globalPrivacyControl` in workers; the words of the errors for storage, cookies and the private file system in a document without an origin, and for `fetch` of what is no address. |
| Copies of an answer | 2026-12-26: the check of freemyipod.org (Anubis) stayed at "Calculating… 0kH/s" in 1.1.10. It compiles its WebAssembly with `compileStreaming(answer.clone())`, and that never ended for a copy, or for an answer made by script; Servo 0.9 had put that right. `bg/wasmstream.html` asks 117 kinds of it, all as Firefox. Found with it: `AbortController.abort()` did not reach the copies of an answer, which were read to the end (`bg/abortcopy.html`). |
| Frames without an address of their own | 2026-12-26. A `srcdoc` frame that was loaded again (by its script, or going back) came back empty: it has its text and its policies again. A strictly sandboxed frame could not go anywhere since pages run in processes of their own: the gate took it for another's. `document.cookie` was empty in `srcdoc`, `about:blank` and `blob:` frames, which have the cookies of the page that made them. `kwebt/bgkept.py` (`frreload2`, `sandboxgo`, `cookieframes`). |
| Web fonts of style sheets that come and go | 2026-12-25. otto.de's tab ended in debug builds: a font rule that another overrides is kept (its font is used if the other's fails), but counted as removed, and was removed a second time with its style sheet. And a style sheet with nothing but `@font-face` rules that came after the page was laid out did not reach `document.fonts`, as it concerns no element; and a rule that went left its face there. `kwebt/fontstandby.py`. |
| A sandbox | Done (2026-12-25): the pages of each site run in a process of their own, in a sandbox, and Kite looks at what it asks for. Settings → Web Engine → "Run each site's pages in a sandboxed process of their own", on by default; off, all pages run inside Kite's own process, without a sandbox. See "A process for each site" below. |
| SpiderMonkey 153.9 | Done (2026-12-27): the JavaScript engine by itself, without a new Servo, for the ten flaws of Mozilla's advisory mfsa2026-138 (memory freed too early, limits not checked). Servo 0.9 asks for mozjs 0.28 (153.8); the patches of four of its crates ask for 0.29.2, and nothing in Servo's code had to change. `site/jsengine1.html` uses what the fixes touch, in a page and in a worker; `kwebt/jsengine.py` compares it with the version before and with Firefox. How to do the next one: `crates/kweb/servo-patches/README.md`. |
| `FinalizationRegistry` | 2026-12-28. Its callbacks never ran: SpiderMonkey tells its host, in the middle of a garbage collection, that there is something to clean up, and nobody listened. Pages that give memory of WebAssembly back that way (what wasm-bindgen and Emscripten make does) only ever took more: in `site/finreg2.html` 23,904 of 28,000 requests found the memory full, now none. They run as in Firefox in the page, frames, workers of every kind and AudioWorklets (`kwebt/finreg.py`, `kwebt/finregstress.py`); for a page kept for Back they wait until it is shown again, as the standard has it, where Firefox loses them. |
| Idle time (`requestIdleCallback`) | 2026-12-28. kweb had it, but not the idleness: a timer ran the callbacks 4 ms later, busy or not, and promised each 50 ms. Work put off "until the page is idle" then held up what moves on the page (`site/ric1.html`: frames of 54 ms beside an animation; Firefox, Chromium and now kweb 17). There are real idle periods now: with no task waiting, a period of 50 ms at most begins, which ends 1 ms before the next frame is due or as the next timer is; callbacks asked for by idle callbacks wait for the next one, and `timeout` runs a callback on a busy page. A hidden page gets one callback a second. Not as in the others: on a page that is never idle, where they run none, one has 3 ms every two seconds, since a page that keeps up there may not here. kweb's IntersectionObserver never depended on it (`kwebt/ric.py` with Firefox and Chromium beside it, `kwebt/ridlekite.py`). |
| What a server or a page forbids | 2026-12-29. Three rules that were not kept everywhere. A script or style sheet whose server calls it something else and says so for certain (`X-Content-Type-Options: nosniff`) ran if it came from another site: kweb looked at what the page may see of the answer, which has none of the server's headers. A page's Content Security Policy didn't hold in its worklets, where `eval`, `Function` and WebAssembly worked whatever it said; a worklet has the page's policy now, as it is when the worklet's scope is made (`WorkletGlobalScope::policy_container`), and as in Firefox and Chromium nothing is reported from there. And cookies named `__Http-…` and `__Host-Http-…` are taken only from a server, with `Secure` and `HttpOnly`: a page's script can't pass its own off as the server's. Tests `kwebt/nosniff.py` (504 ways) and `kwebt/workletcsp.py` (ten policies), against Firefox and Chromium, and wpt's `fetch/nosniff`, `cookies/prefix`. |
| Pages that were left stayed in memory | 2026-12-29: a page of this project's issues on GitHub took about 800 MB. Freshly loaded it takes about 310; each further load of a GitHub page, or a reload, added some 80 MB for good. A callback that something outside the page keeps (the database thread, a server's connection, the sound thread, a timer) held an object of the page firmly (`Trusted`), and with it the window, its scripts and its document. The worst was IndexedDB: the factory keeps its callback and the callback kept the factory, so no page that had opened a database ever went. A callback now holds what the page has *lent* it (`GlobalScope::lend`, `dom/globalscope/pagehold.rs`): when the page or worker ends (`clear_js_runtime`) everything lent is taken back and the callback finds nothing. So do IndexedDB, WebSockets, sounds without an end, push subscriptions, the shared worker's link to the page that began it, view transitions and intercepted navigations whose promise never settles; a page's timers end with it (`AbortSignal.timeout(60000)` kept it a minute); custom highlights held their ranges firmly and are traced now. A worker that its page ended also closes its databases, as one that ends itself did. The collection 5 s after a page went runs a second time where a page that is gone is still there: what the first frees may have held one (after any `fetch()` one page stayed until the next was left). **For new code: a `Trusted` in a callback that something else keeps is a leak; use `lend`.** Measured in Kite, four reloads of that page: 396, 408, 390, 385, 388 MB (before: 7 reloads to 923). `KWEB_COUNT_WINDOWS=1` prints how many windows are in memory after each collection; `kwebt/heldpages.py` uses 99 features of the web, one at a time, reloads and fails where more windows stay. |
| A shared worker fell silent when the first page's tab was closed | 2026-12-29, seen in `kwebt/sharedlife.py`. A shared worker speaks in the name of the page that began it. Three seconds after that page had ended, Kite no longer knew it for its process's (`kweb_bridge::theirs`, since 1.1.11's process a site) and refused all the worker said: of two tabs of a site with one worker, the second was cut off once the first was closed, if its address had been typed or opened by Kite. A page that ended stays its process's now, as those did whose number the process had made itself; numbers are never given twice. One that went on to another process is still that one's alone after three seconds. |
| A page could refuse the user's Reload | 2026-12-29, found by that test. A page whose `navigate` listener cancels every navigation (or intercepts it) was not loaded again by Kite's Reload button or F5: kweb asked the page first. A reload by the browser is not announced to the page now, as the standard says and Firefox does (tried in both); `location.reload()` still is. `kwebt/navapi.py`. |
| Downloads were lost now and then | 2026-12-29, from the regression run before 1.1.14 (`kwebt/dlretry.py`), in Kite since 1.1.11. An address that turns out to be a file to save, as the first thing in its tab or on another site than the page before, sometimes came to nothing: no download, no word of it. The page's process tells Kite of the download and then gives its navigation up, and Kite hears the two on different ways. If the second came first, the process had no page in that tab any more, and Kite refused what it said (`caller_has_view_now`). The process now waits until Kite has the download (`START` in servo-script's `downloads.rs`, a `Question` instead of a `Word`); what Kite checks is as strict as before. `kwebt/dlfirst.py` opens 24 at once, each from a site of its own. |
| Columns came out half as wide | 2026-12-29, on a page with a form: twelve checkboxes in two columns were squeezed together, their words broken over three lines and one cut off by the next column. The box floats (`float: left` with `column-count: 2`), so its width goes by its content, and kweb took the content's width as if there were one column. Now it is as in Firefox and Chromium: as many times that width as there are columns, with the gaps between them; a box across all columns counts once. Where the two differ (with a `column-width`), it is as in Chromium: a column is never narrower than its content asks for. Left: `contain: inline-size` on such a box (the browsers count the gaps), and columns in vertical text, which kweb doesn't have. `colwidth.html` in `kwebt/sitepages.py`. (The page's own error in the console, `t.dataAdapter is null`, is the page's: Firefox says the same.) |
| Sites couldn't read what they had saved before 1.1.11 | 2026-12-29, seen in the log of an error report ("Error reading structuredclone data"). A value in a site's database (IndexedDB) lay on disk as a message between two pages is written: field after field, with nothing that says which. 1.1.11 has a field more in the middle, and from then on `get()` gave a `DataError` for every value of an earlier Kite. The bytes were still there, so those values are back now, encryption keys too (three kinds of them had changed places in Servo 0.9: an HKDF secret would have come back as an HMAC key). From now on a value says how it is written, and each part of it which it is (`structured_data/stored.rs` in `servo-constellation-traits`): a new part needs only a new number, and a field added to a message doesn't compile until it is said whether it is kept. `crates/kweb/tests/stored_values.rs` reads values that 1.0.6, 1.1.14 and 1.1.15 wrote, at every check; `kwebt/idbold.py` has a profile that four older versions wrote in, and uses all 21 kinds of values in it. Found with it: a picture (`ImageBitmap`) was saved without its pixels and never came back, and with all pages in one process what was saved was an address in memory, which ended Kite when it was read (1.1.9 and 1.1.10 did): pictures are saved with their pixels now, and what older versions saved of one is a `DataError`. And a blob from the database could take the place of a blob that the page had just made, since it brought its number along from an earlier start of Kite: it gets a new one. |
| A search in a database's index found nothing | 2026-12-29, found with the row above: see "IndexedDB's indexes". Found with it: a store with keys of its own making (`autoIncrement`) that are part of the value (`keyPath`) gave two records the same one when they were added in two transactions right after each other, so the second was refused, or took the first one's place with `put()`. The page gave the number, by what it knew when the transaction began; the database gives it now and writes it into the value (`set_number`). A record put under a small number set the counter back, and the next one took the place of an older one. `site/idbkeygen.html` (`kwebt/idbindex.py idbkeygen`). |
| Links of youtu.be ended in an error page | 2026-12-29: "A service worker's response is of a kind that the request can't have" was what it said. YouTube's service worker answers with the page that is asked for ahead while the worker starts (navigation preload). That response had with it by which addresses the user was led there, so after a redirect from another site it counted as one that had been redirected itself, which a worker may not answer with. The worker is told of the page's own address alone, as in Firefox and Chromium. `kwebt/swhop.py`. |
| Text went into a text field it was only flicked over | 2026-12-29. A drop counted for what was under the pointer at the last move that the page had heard of. The page is now asked once more, where the button was let go. `kwebt/seldrop.sh`. |
| What a site's database had done stayed when it was aborted | 2026-12-30, known since the row about indexes: see "IndexedDB's transactions". Found with it: a page that left, or crashed, in the middle of a transaction that writes blocked that database for all other pages of the site until Kite was started again; and a database could be deleted, or get another version, while a page that had closed it was still writing. |
| Sound and video after Back | 2026-12-31, found by the audit. A page kept for Back had lost the players of its `<audio>` and `<video>`: what had played stood still when the page was shown again, and `play()` did nothing (Servo cleans up every media element of a page that is left, kept or not). They now rest with the page and go on with it, and what the page or the user had paused stays so, also an `AudioContext` the page had suspended, which went on by itself before. A page that is just loading a stream which can't be stopped and gone on with (a radio station) is not kept, or it would be loaded for nobody: Back loads it anew (`kwebt/backsound.py`). |
| A page began under the address of the one before | 2026-12-31, found by the audit (`kwebt/extfix.py`), seen in about one load of three on a busy computer. That a page begins to load comes from the page's own thread, its address from another; where the first was faster, all that is done at a page's start was done for the page before: extensions heard of a visit to the wrong address (and one's badge for the new page was lost), and the sign for a certificate that was passed over was the other site's. The view keeps the start until the address is there (`KwebView::loadState`). |
| Private windows leave nothing on a disk | 2026-12-31. Three things of private windows could be written to one, though all went again: the part of a plain video or sound file that is there already (GStreamer's `downloadbuffer`; players that feed Media Source never had one), what sites store (IndexedDB, the Cache API, private files), where the temporary folder is on a disk, and the whole profile of `kite --private`. Kite now names a folder in memory (`Config::private_dir`, `kite_core::util::memory_dir`: `/dev/shm`, else the runtime or temporary folder, if it is a tmpfs), and all three are there, with a download that has no place yet; it goes as before, with the process, the engine, or at the next start after a crash. So that a film doesn't fill the memory, the part of a file is kept there only for files up to a quarter of what is free, and 1 GB at most (`page_sandbox::room_for_copies`; asked once the size is known, before anything has come); of a larger one there are 32 MB around what plays (GStreamer's ring buffer), and a jump out of them asks the server again. Without a folder in memory the storage is in the temporary folder, and videos are played as such large ones, which is also so when the pages run in Kite's own process. What a computer short of memory moves to its swap space is beyond Kite. `kwebt/privdisk.py` puts a word everywhere a page can and searches all of Kite's folders for it while it runs, with an ordinary window as the control; `kwebt/privseek.py` jumps about in films of four kinds, kept and too large |
| Extensions and kweb's cookies | 2026-12-31. The two engines keep their cookies apart, and the `cookies` API knew only QtWebEngine's: with kweb showing the pages, an extension saw none of a page's cookies, was told of none, and `set` and `remove` said that all went well while the page kept what it had. An extension that deletes cookies when a tab is closed did nothing. It sees both engines' now as if there were one (`crates/kite/src/cookies.rs`): what it removes goes in both, also from the files of a container that QtWebEngine hasn't opened; what it sets is set in each that shows pages, by the rules a server's cookies go by, and refused aloud otherwise (a foreign domain, a name with a semicolon). kweb's jar tells of every cookie that comes or goes (`cookie_watch.rs` in `servo-net-traits`; not of private pages'), for `cookies.onChanged`. Containers are in it, one that no page was opened in too, and cookies that say `Partitioned`, which an extension gets by asking for them (`partitionKey`) as in Firefox. A file an extension downloads is asked for with kweb's cookies as well. The cookie list in Settings has what QtWebEngine stored earlier also while it isn't running, and removes it there (`kwebt/qtstored.py`). `kwebt/extcookies.py`, with Firefox beside it. |
| A page load told twice, and extensions' scripts too late | 2027-01-01. An extension heard of each page load twice (`onBeforeNavigate` and `onCommitted`), once as the page was asked for and once as it began: the first time the tab still showed the page before, and a script put into the tab went there. A download, or an answer without content, was told of as a page. On the first visit to a site uBlock Origin puts its scriptlets in at `onCommitted`; they were there before the page's own first script on 6 of 12 sites, and on the others never. Each is told once now, in Firefox's order, and the page's own scripts wait for what an extension puts in then: see "In Kite" below. Found with it: a page that began while the one before was still loading was not told of as a page that begins at all (what belongs to the page before stayed, its scroll bar and icon among it), and Back to a page that was kept was told of as a step within a page. `kwebt/extnav.py` (Firefox's answers beside it), `kwebt/exthold.py`, `kwebt/ubofirst.py`. |

### A process for each site

Decided on 2026-12-24, for the time when kweb is the engine Kite starts
with: a page that takes over the engine must not have Kite's process, the user's files or what
other sites know. So the pages of each site have a process of their own. Around each is a
sandbox (no files but the ones it needs to run, no network, no sound server, no other program:
"The sandbox" below), and Kite looks at what each asks for (the cookies of its own site and no
others: "What a process may ask for" below).

On by default since 2026-12-25: Settings → Web Engine → "Run each site's pages in a sandboxed
process of their own" (`engine.kwebProcesses`, `Config::page_processes`), read when the engine
starts. `KWEB_PROCESSES=0` or `1` says otherwise, for tests; without it `shot` has processes,
too.

- **Which pages share one:** the pages and frames of a site (`example.org`, with all its
  subdomains), in all tabs. A private window's and a container's are apart, and so are
  sandboxed frames. A frame of another site is in that site's process, so what it holds never
  reaches the process of the page around it. Kite's own pages (`kite:`) have one, too. A
  process ends five seconds after its last page.
- **What stays in Kite's process:** the network, cookies and storage, painting, WebGL, the
  list of tabs and their history, and all that asks the user or the desktop something.
- **What they are:** the `kite` program itself, started as `kite-page`. It becomes a page
  process before it has touched Qt (`kweb::page_process::be_one_if_asked`).
- **How they speak with Kite:** what Servo has channels for goes through those. What kweb adds
  goes through `kweb-bridge`, in four shapes, each a `static` in its module: a `Word` (a page
  tells Kite something), a `Question` (it waits for the answer), an `Order` (Kite tells the
  pages) and a `Setting` (kept by Kite, known to all). With one process they are plain calls,
  so there is one code for both. *Rules that came out of faults:* whoever handles an `Order`
  or a `Setting` must not ask a `Question`. What Kite must know before a message on one of
  Servo's channels is a `Question`, not a `Word`. After an answer on one of Servo's channels,
  what Kite said over the bridge before it is there for certain only after
  `kweb_bridge::catch_up()`.
- **When one crashes:** the tabs that show a page of that site have crashed, and no others;
  Kite goes on. If only a frame was in it, the frame says so ("This part of the page has
  crashed.") and the page around it goes on. A page kept for Back is loaded again. What the
  user or an extension asked for before the crash was told is loaded then: writing the report
  takes a moment (seconds in a debug build), and "crashed" used to stay over the next page
  (`KwebView::afterCrash`; `kwebt/crashnext.py`). That is done once, as it can be the very
  address that ends the process. If the process ends under the page that stands for the crashed
  one, that page is made anew: a second crash in a row left the tab without any page, and it took
  no address any more. A tab whose very first page was still on its way has no page to put there:
  the engine says so (`Event::NoPageLeft`), and Reload makes another view (`kwebt/swkite.py`, both).
  The report is in Kite's `crash.txt` ("a process for pages"), with the backtrace, and what the process
  has to log is in Kite's log.
- **A frame of another site scrolls the page around it** (2026-12-26), when something in it gets
  the focus or is scrolled into view, as in Firefox and Chromium; it stopped at the frame's edge
  before, so a field in an embedded form stayed out of sight. The frame's process sends the
  rectangle, within its frame, and how it is to stand (`KwebFrameScrollIntoView`), the
  constellation passes it on from the document that is in the frame to the page around it, and
  that cuts it to the frame as it has it. So a frame can bring itself into view and nothing
  else, and hears nothing of where it is or whether anything moved. A place in the page
  (`#there`) does not go beyond the frame, as in Firefox. `bg/farscroll.html`: the same steps
  in a frame of the same site and of another.
- **`storage` events reach frames without an address of their own** (`about:blank`, `srcdoc`),
  and what those store is heard by the others (2026-12-26). The constellation went by a
  document's address and knew nothing of the origin these inherit. The event names its origin
  now; the constellation tells only pages of the process that has the site, and the script
  thread there only documents of that very origin. The gate holds the sender to its own.
  `bg/stframes.html`.
- **What it costs** (optimised build): 73 ms instead of 43 ms until a small page is there that
  needs a new process. Kite needs some 90 more open files for each, and raises its own limit
  for them. The sandbox adds nothing that could be measured. Speedometer 3.1 comes out 1.4 %
  lower (2026-12-25, three runs of five each: 16.7 instead of 16.9).
  *Memory* (2026-12-25, Kite with real sites, `membench`): 35 to 50 MB for each process. Five
  light pages take 855 MiB instead of 651 (6 processes), nine mixed ones 2.6 GiB instead of 1.9
  (15 processes, as their frames of other sites have some). A page that is almost empty takes
  37 MB: half of that is what the dynamic linker writes for each process anew, for Kite itself
  and for QtWebEngine's and Qt's libraries, which a page process loads and never uses.
  Processes forked from one that is linked already would share it (Chromium's way); not done.
  What a page asks Kite for has to go there and be looked at, and that is slower than a call in
  the same process: 1000 times `localStorage.getItem` 24 ms instead of 2, `document.cookie` 41
  instead of 4, 100 pictures of a megapixel out of a canvas 360 instead of 92, 30 000 WebGL
  calls and 100 textures of 512×512 194 instead of 15. 300 small fetches take 235 ms instead of
  214, one of 40 MB no longer.
- **Two faults it brought to light** (2026-12-25), both found while it was made the default.
  *Pages drawn before their fonts:* what Kite's own threads told the painter (the font service:
  "here is a font") went over the channel library's one forwarding thread, what a page process
  told it (a drawing with that font) through the gate and straight there. With the forwarding
  thread late the painter had a drawing with a font it did not know, and panicked, which takes
  every tab's picture. Six frames of different sites on two processor cores did it in 23 of 24
  runs. Now what Kite's process says goes straight there as well
  (`GenericCallback::new_for_this_process`). `kwebt/fontrace.py`.
  *A page process of 5 GB:* theverge.com reads its stored values in a thousand IndexedDB
  transactions at once, and whenever one ended Servo told the page of all others that might
  commit: 800 000 messages, for each of which the channel library sets 200 KB aside. Without
  processes it was 1.5 GB for some seconds. A transaction is announced once now, until
  something about it changes. `kwebt/idbmany.py`: 45 MB instead of 1.4 GB, and done in 3
  seconds instead of not in 14.
- **Freed memory goes back:** some seconds after a page has loaded Kite gives the memory that is
  free in its heaps back to the system, and tells the page processes to do the same
  (`page_process::give_back_memory`).

#### The sandbox

A page process goes into it before anything else, while it has one thread
(`kweb/src/page_sandbox.rs`; `crates/kweb-sandbox`). Two things of Linux's make it, which need
no rights and no helper program, and work inside a Flatpak:

- **Landlock** (Linux 5.13) for files. It can read programs and libraries (`/usr`, `/app`), the
  folders fonts are in, GStreamer's list of plugins, and what the computer is (`/proc/cpuinfo`).
  It can write to one folder of its own (`~/.cache/kite-pages/…`; with private pages, one in
  memory), for the part of a video that is there already; it goes with the process. No signals to processes outside.
- **seccomp** for all else: a list of the calls the engine makes. What is not on it fails: any
  socket but a pair, other programs and processes, other processes' memory. The list is in
  `kweb-sandbox/src/calls.rs`, with what each is for.

If the kernel has no Landlock, files can only be opened to be read, and Kite's log says so. If
the kernel refuses one of the two for another reason, the other still counts, the page is shown
all the same, and the log says "This process has no sandbox" with the reason.

What a page needs from outside, Kite's process does for it, asked over `kweb-bridge`:

| What | How | Where |
|---|---|---|
| Sound out | The samples through a socket pair, 120 ms ahead; Kite plays them, and says what is heard by now | `kweb-sound` |
| Microphone, camera, screen | Kite opens them and sends samples and pictures the same way. The echo canceller, in Kite, is told what is played | `kweb-capture/src/afar.rs` |
| Calls (WebRTC) | Kite has the sockets. Only STUN goes to and from an address until it has answered with STUN, so that it is no way into the local network | `kweb-rtc/src/net.rs` |
| Fonts | Kite looks for the family; the process reads the file | `servo-fonts` |
| What sites store in files (OPFS, `caches`) | Kite reads and writes, and only in the folders of that process's site | `kweb-files`, `servo-script`: `opfs.rs` |
| Speech | Kite speaks with Speech Dispatcher | `kweb-speech/src/afar.rs` |
| Speech to text | Kite passes the page's sound on to a process that does nothing else, and the words back | `kweb-dictation/src/kite.rs` |
| Push messages | Kite has the subscriptions and their keys; a process asks for a registration of its own origin only, and what it gets is without the private key | `servo-script`: `push.rs`, `crates/kweb/src/push.rs` |
| Notifications of service workers | Kite keeps them; a process shows, lists and closes those of its own origin's registrations only | `servo-script`: `kept_notices.rs` |
| Notifications of pages | Shown in the name of the process's own origins, and only if Kite's own look at the answer says that the user allows them; a page comes to the front once for each click on one, and `clients.openWindow()` needs a click that Kite has seen | `servo-script`: `notices.rs`; `kweb`: `engine.rs` |
| Widevine | Kite finds or loads it; the process reads its folder | `kweb-eme` |

*A page's pictures and fonts in Kite's own windows* (2027-01-01): the developer tools show a request's
picture, the picture at an address and the page's web fonts, and Copy Image takes a picture out of
the page. Each such file is opened in a process of its own, `kite-picture` (`kweb/src/pictures.rs`),
which is given the file, gives back pixels and ends; Kite makes a PNG of those. Until then Kite did
it: Qt's picture formats and FreeType, in the process that has everything. It is in the page
processes' sandbox, and can read the system's fonts (for an SVG with text) and nothing else; it has
20 seconds, 3 GB, and leaves no core dump; there are three at most at once. A raster picture is opened as
pages open theirs, an SVG by the same code as in a page (`draw_svg` in servo-net's `image_cache.rs`;
without its `<foreignObject>`s), and a font is checked and rewritten first, as every web font is.
Kinds that pages can't show (TIFF, JPEG XL) have no preview. `kwebt/devopen.py`.

*The graphics card:* with "Decode video on the graphics card" on, a page process has the card's
render node, since GStreamer decodes in it. That is the largest hole left: the driver is a lot
of code. A process of its own for decoding would close it. With the setting off it has no
device but `/dev/null`. What pages do with the card themselves (WebGPU) happens in yet another
process, with a sandbox of its own: see "WebGPU" below.

To see what the sandbox would refuse: `KWEB_SANDBOX=log`, each thing once on the standard
error. `KWEB_SANDBOX=0` leaves it out. *Rules that came out of faults:*

- A library that is refused a folder may give up something else without a word (GStreamer its
  buffer for downloads, then seeking), so what is refused is looked at, not only what fails.
- Sound for a live stream must start by itself: a sink that waits for its buffer to be full
  waits for ever if the buffer is longer than what is sent ahead.

Tests: `crates/kweb-sandbox/tests/fence.rs` (a process in it tries what a page that has taken it
over would), `kwebt/procs.py` (the engine alone), `kwebt/procskite.py` (in Kite),
`procdefault.py` and `procset.py` (the setting), `ownloader.py` (the AppImage's way to start),
`modref.py` (what modules import), `flatplay.py` (video in a Flatpak build), and
`sitesurvey.py` (real sites: refusals, crashes, memory; by hand); all others,
which have it unless `KWEB_PROCESSES=0` is set.

#### What a process may ask for

A page that has taken over its process can have it say whatever it likes, past all that script
checks. So Kite goes by what it knows itself: which process has which pages, in which tabs, and
the site each process was made for (`kweb-bridge/src/theirs.rs`). A process has senders of its
own for everything it can ask (`servo-constellation/gate.rs`, *the gate*); what comes through
them is looked at on a thread for that process, so one that asks for much, or announces what it
never sends, keeps no other waiting. What kweb's own words and questions ask is looked at in the
same way: `Word::only` and `Question::only` beside each. (With all pages in Kite's process
nothing of this is there.)

| Of | A process gets |
|---|---|
| Cookies | Those of its own site, and never `HttpOnly` ones |
| Responses | No `Set-Cookie`. What another site has not allowed it to read (CORS) only if it can be shown or run, with the headers that takes: HTML, JSON and XML are withheld (`Shield` in `servo-net-traits/src/theirs.rs`; as Chromium's Cross-Origin Read Blocking). The page cannot tell: a picture or a script made of one of these does nothing either way |
| Pages | Documents of its own site. What is sent on to another site goes on in that site's process, with what has been sent along the way |
| Requests | In its own name, and for a tab only its own page's or frames' documents in it: as another tab's, or as the tab's own page while it has only a frame there, a request would take that site's first-party cookies, its six places and its sign-in window. That the user asked the browser for it only where that is so; that another site led there only if that is known, or was the style sheet naming it; for what a module imports a page may name any (the module's address, or its own `<base>`) |
| Storage | `localStorage`, IndexedDB, caches of its own origins; broadcast channels of theirs, each container and the private windows apart |
| Service workers | To register, look at, speak to and end those of its own origins. What a worker says (an answer to a request, that an event is over) counts only from the process Kite started it in. A request goes to the worker of the page, or of the page's own worker, that asks for it, if both that and the origin asking are the process's own |
| Tabs and frames | It speaks for its own pages. It may send a frame, the page around it or a window it knows elsewhere, but not into Kite's own pages or the user's files |
| Another site's window | To send it elsewhere, if the HTML standard lets it; that the user has just clicked in the page is looked up, not believed (`Constellation::may_navigate`) |
| A frame's load by another site's page | Servo has the page *around* a frame begin what the frame's own page has asked for. That one gets the site it goes to and a number to give back, not the address, the form or what was typed into it (`told_to_page_around`) |
| WebGPU | A graphics process of its own, which it speaks to without Kite, and nothing if the setting is off. What that process says to Kite is a new frame for a canvas, by a number that cannot be guessed; the size and the memory it names are looked at |
| Pictures, fonts, canvases, WebGL | Those made for it; the pixels as many as it says there are. WebGL calls that read or write memory have their sizes checked (`servo-webgl/src/pointers.rs`) |
| The clipboard | After a paste, or the user's word |
| Speech to text | The words of the sound that it sends itself, which it has from a microphone only by the line below. To have a model downloaded it can only have the user asked, over its own tab |
| Camera, microphone, screen, place | After the user's word; until then no names, and numbers for the devices that differ from site to site |

*What is refused* is an error in Kite's log, "page process 3 (example.org) may not …", and is
not done; an answer that was waited for is "none", and a request fails (`refuse_request`; a page's
own `fetch("chrome:…")` or `<img src="ftp:…">` comes to that too, and waited for ever before). It should never happen to a page that has not
taken over its process: such a line is a fault, in the page or, more likely, here.
`KWEB_GATE=log` lets it through and only tells of it, and `KWEB_GATE=refuse:<file>` or
`log:<file>` writes it to a file too, which is how the rules were found to be wide enough (all
pages and drivers). *Rules that came out of faults:*

- What a process says of a page may come after Kite has seen the page go: it speaks for it for
  three more seconds (`LAST_WORDS`).
- What is allowed for a page process is seldom what script does *directly*: a picture nobody
  sees is given up under its number and put back later; workers name no tab; a font in a style
  sheet of another site is asked for in that sheet's name, and what a module of another site
  imports in the module's.

- What a process hands over in a file is read only if it is one, of a size (`whole` in
  `kweb-bridge/src/wire.rs`): a pipe that says nothing, or 1 TB of nothing, cost it nothing.

- What comes *over a channel* need not be a message at all. `ipc-channel` was made for processes
  that trust each other: the start of a message of 2⁶⁰ bytes ended Kite, one whose rest never
  came stopped the thread that listens to all tabs, and one that was too short made it panic. Its
  copy here (`third_party/servo/ipc-channel`) takes such a packet as the end of that one channel,
  makes room only for what has come, waits for the rest of a message without keeping the others,
  reads 64 messages of one channel at most before it hears the others (a process that sent
  without a pause was the only one heard), and takes no memory that could shrink while it is read (memfds are sealed). So no two processes
  may share a channel to Kite: one could close it for the other.
- An answer that is *not read* fills its channel, and Kite's thread waited there with all tabs'
  canvases. After ten seconds the channel is closed and the process that made it ended
  (`PATIENCE` in `page_processes.rs`, `end_stuck` in `kweb-bridge`: "Page process … does not read
  what it is told"). A script that is only busy is no such thing: what is said to it in ten
  seconds doesn't fill a channel, and a thread of its process, not script, reads them.
- A thread that answers all tabs (WebGL, storage) must not take for granted that somebody is still
  there for the answer (`or_gone` in `servo-base`), nor a number that script would have refused.
- Messages with messages in them are looked into (what is drawn on a canvas comes in batches).

*Left:* what is dragged over a tab can be read by any process with a page in it. A process can
crash Kite with a display list that is not what it says it is, or that it changes meanwhile. Whether a
link was visited can be asked. Text can be put *on* the clipboard without the user having done
anything. `text/plain` or HTML without any tag passes for a script or a picture, as in Chromium.

Tests: `kwebt/forged.py` (a build for testing with `KWEB_FORGE=1` has a page's process ask for
another site's things: `servo-script/forge.rs`), `kwebt/garbage.py` (what is no message, answers
nobody reads, drawing on others' canvases, while another site's page goes on beside it; the unit
tests of `ipc-channel`), `kwebt/redirways.py` and `redirwin.py` (pages
sent on to other sites: forms, frames, windows, Back; the same with processes and without),
`kwebt/procgone.py` (a process that is killed leaves nothing behind in Kite's).

### Script worlds: extensions, plugins and Kite's own page scripts

Kite's WebExtensions and plugins are Kite's own code on top of five things
QtWebEngine gives it. Servo has two of them; kweb's patches to Servo's script
crate add the others (`dom/worlds.rs` there, described in
`crates/kweb/servo-patches/README.md`).

| Needed | For | In kweb |
|---|---|---|
| Scripts put into every page at a chosen moment (before the page's own, when read, after), in all frames | content scripts, the blocker's cosmetic rules, Vim keys | `kweb::set_user_scripts`: a list for all views, changed at any time, each script with its moment, its world and whether frames get it. Which pages a script is for is read from its user script header (`@match`, `@include`, `@exclude`), as Chromium does. |
| Separate script worlds: one for Kite, one per extension, apart from the page | content scripts must not see the page's variables, nor the page theirs | A world is a second global object for a document, with the JavaScript built-ins of its own and the page's DOM. **It keeps names apart; it is not a wall** (below). |
| A channel from those scripts to Kite that the page cannot use | every extension API call; plugins' messages | A world's `console` and `__kwebPost(level, text)` are the world's own and reach Kite as `Event::Message` with the world's number, not through the page's console. Kite answers by running code in the world (`View::evaluate_in`). |
| Addresses of Kite's own (`moz-extension:`, `kite:`) | extension pages, background pages, Kite's pages, an extension's files in a page | `Config::schemes`, through Servo's `ProtocolRegistry`: Kite answers for `moz-extension:` with an extension's files, by the rules QtWebEngine's pages are served by (`extension_file` in `kwebview.rs`). Extension pages and Kite's pages are QtWebEngine's. |
| Seeing, blocking, redirecting and changing every request | `webRequest`, `declarativeNetRequest`, the blocker | There (2026-12-20): blocked, sent to another address, answered with a stand-in, sent with other headers. What it is for the blocker and the extensions is below. |

**How a world looks to its scripts** follows Firefox's content scripts: `window`,
`self`, `document` are the page's; `globalThis`, and `this` at the top of a script,
are the world's. A name that isn't the world's own is looked up on the page's window.
So `window.x = 1` in a world is seen by the page (in Chromium and Firefox it is not);
a `var`, `let`, `function` or `globalThis.x` at the top of a script is not.

**What a world does not protect against.** A page has one object for each thing in
its document, and a world's script handles those same objects. A page that replaced
`addEventListener` or `fetch` is handed whatever a world's script passes to it,
including the script's functions, and can work its way into the world from there.
QtWebEngine's worlds (and Firefox's) give each world its own view of every object;
kweb's do not. Nothing happens by accident: a page's own names and a world's do not
meet, and a page that replaces `console`, `JSON` or `Promise` changes nothing for a
world. But a page written to attack Kite's scripts in kweb could read what a content
script holds, which for an extension means calling its API as that content script.
That is why extensions in kweb pages have a switch of their own,
"Let extensions run their scripts in pages" (`engine.kwebExtensions`, on by
default as kweb itself is opt-in), and why passwords and form fill are not brought to
kweb through a world.

**Logins and addresses** (2026-12-21). `forms.js` runs in Kite's world of every document, as
it does in QtWebEngine's, with `kweb_forms.js` in place of the web channel. What it is not
given is anything saved. It says that there is a login form, what was sent off, which field
has the focus; and, asked, which fields there are and what for (`__kiteLoginPlan`,
`__kiteAddressPlan`: a list of places in the document). Which value goes where is worked out
in Rust (`kite_core::fillfields`) by the address of the document as the engine has it, and
the engine writes them (`View::fill_fields`, servo-script's `fill.rs`), with its own `input`
and `change`, each field once, and what is of an address only where a field can be seen (a
list of choices excepted). So a page that has worked its way into the world can lie about its
fields and comes by no more than what it shows: `kwebt/logins.py` has one that does
(`site/logins-evil.js`). QtWebEngine fills in a field the user has clicked even where nobody
sees it; kweb does not.

**A page's own policy is not for them** (2026-12-20). A page can forbid inline styles and
plain text as markup (`Content-Security-Policy`, Trusted Types; GitHub does). kweb held the
worlds' scripts to that as well, so on such a page a site's own CSS (Site Settings), what the
content blocker hides and the extensions' style sheets took no effect. A `<style>`, a style
attribute or markup that a world's script puts in is let through now, as in other browsers
(`worlds::called_from_a_world`: whose script called); the page is held to its policy as
before, also where a world's script calls one of its functions. What a world's script has
the page load (a picture, a frame) still goes by the page's policy. Test `kwebt/worldcsp.py`.

**In Kite** (`Main.installKwebScripts`, `KwebPage.qml`):

- World 1 is Kite's and the plugins', 10 to 255 one per extension, as with QtWebEngine.
- An extension's content script reaches the runtime through its world's channel
  (`content_transport.js` uses `__kwebPost` where there is one); `KwebPage` hands the
  call to `Extensions.call` with the address of the document it came from, as kweb
  reports it, and sends answers and messages back into the world, in the page and
  its frames. Extension pages (background, popup, options, sidebar) stay QtWebEngine's.
- **Frames** (2026-12-26). `webNavigation.getAllFrames` and `getFrame`, `allFrames` and
  `frameIds` of `scripting` and of `tabs.executeScript` go by the engine's own list of a tab's
  documents (`View::list_frames`), so frames without a content script count, too. Which of
  them an extension may run something in is decided in Rust, for each by its own address
  (`Runtime::frames_to_inject`; one without an address goes by the page it is in). A frame's
  number is the same everywhere (`sender.frameId`, `onCommitted`, `parentFrameId`) and stays
  when the frame goes elsewhere: a world knows its own as `__kwebFrame`. On QtWebEngine's pages
  the numbers are Kite's, given anew by each page. Also: some window is always the current one
  for `tabs.query`, the one that had the focus last if none has it. `kwebt/extframes.py`, whose
  answers are compared with Firefox's.
- **A page that comes** (2027-01-01) says so itself, as Kite's world ("kite-start" with the
  document's id; `worlds.rs`), and its address comes from the engine another way: once both are
  there, extensions are told (`KwebPage.arrives`), so that the tab has the new address and a
  script goes into the new page. If an extension listens to `onCommitted`
  (`Runtime::hears_of_pages`, asked as each page starts, `kweb::set_pages_wait`), the page's
  own scripts wait, as for a style sheet that blocks them, its `async` ones too. The
  extension's page says when its listeners are done and what they put in with
  `document_start` has run (`api_core.js`), and the page goes on (`View::go_on`): a few
  milliseconds, and none without such an extension. Scripts that an extension registered
  while the page was on its way, too late for its start, run in it before it goes on (uBlock
  Origin does that for the tabs that are there as Kite starts); those it registers on hearing
  of the page are for later ones, as in Firefox (`_.hears`, `Held::had`). One that doesn't answer holds a page up
  for a second and a half at most, and no other page until it has answered. A page kept for
  Back says that it is shown again, and is told of like any other. Extensions' scripts that
  don't ask for `document_start` run at once as well, where Firefox waits until the page is read.
- Plugins' messages (`kitePluginSend`) arrive the same way. `WebTab.runInFrames` and
  `runInMainFrame` run in world 1 of the kweb page.
- The blocker's scripts for a site are asked for as each document starts
  (`kwebview.rs`), so also on the first page of a site reached by a link they are there
  before the page's own scripts.

**Extensions and the page's requests** (`crates/kite/src/kweb_requests.rs`; 2026-12-20). It works, as in QtWebEngine: requests
are blocked, scripts answered with uBlock Origin's stand-ins, ads hidden, its scriptlets run
before the page's first script, and a page it blocks is replaced with its notice.

- A request is decided by Kite's own rules (dangerous sites, https, a child's profile), then
  the extensions' blocking `onBeforeRequest` listeners and `declarativeNetRequest` rules,
  then Kite's blocker, which stands down while an extension blocks for itself. An address a
  request is sent on to is looked at again, up to six times.
- An extension takes milliseconds to answer. The engine's thread does not wait for it: the
  filter hands back work (`kweb::Decision::Later`) that up to twelve threads do
  (`asking.rs` in kweb), and only the request waits, two seconds at most. Twenty requests an
  extension takes 150 ms each for were through in a third of a second; in QtWebEngine, which
  asks on the interface's thread, in three. With no extension that listens nothing changes.
- The extension is told the tab, whether the request is a frame's, and what kind it is
  (`websocket` and `ping` too). A page opened by another is asked for before it has a tab;
  its requests wait for that, 0.7 s at most.
- A stand-in of an extension's is the content of its file. A page of its own in place of a
  frame can't work there; the frame is empty.
- A navigation is told to extensions as the page is asked for, as for QtWebEngine's pages
  (it was when the page had loaded: too late for what is to be there before its scripts).

**Frames** (both engines, 2026-12-20). What an extension puts into a certain frame
(`frameId`, `frameIds`) went into the page itself. It goes into that frame now, found by the
extension's content script in it, and the extension hears of the frame (`webNavigation`
`onBeforeNavigate`, `onCommitted`) as that script starts. In kweb, an answer to a script goes
to the one document it is for (`View::evaluate_in_document`, by the number the script's
message came with): frames of other sites were never answered, neither extensions' scripts
nor the content blocker's general rules, and frames of the page's own site all heard each
answer.

**Ready at start** (both engines). Pages wait at Kite's start until an extension that judges
requests is ready, which is asked with a request nobody makes. uBlock Origin could say yes
before its listener for all requests was there (it adds one for its own files first), and the
first pages went past it. Its page now keeps the question until there is a listener it is
for, or half a second after it has loaded.

Tests: `kwebt/reqjudge.py` (an extension that does each of these, in either engine),
`kwebt/ubokweb.py` (uBlock Origin itself), `kwebt/frameblock.py`.

**Not there in a kweb page:**

- An extension's own pages inside a page (a frame such as a password manager's inline
  menu): they would have no line to the runtime, so `moz-extension:` serves files
  only (style sheets, pictures, fonts that the manifest lets the site load). Unlike
  QtWebEngine's, these loads are held to the page's Content Security Policy.
- Of `webRequest`, what neither engine has in Kite: blocking in `onHeadersReceived` and the
  later events, `filterResponseData`.
- Frames from another site are not reached by code Kite runs in all frames
  (`runInFrames`); user scripts do run in them, and a frame that has sent a message is
  reached through that (`runInDocument`).
- Vim keys' hints for links inside frames.

## Service workers

Since 2026-12-26 a site's service worker runs in
kweb: it is installed, kept, woken for its pages' requests, and answers them, also with no network.
Settings → Web Engine → Pages and Scripts → "Service workers" (`engine.kwebServiceWorkers`, on)
turns them off: pages then have no `navigator.serviceWorker`, as in Firefox with its pref off.
What is there is kept for when they are turned on again.

**Who does what.**

- *The keeper* (`servo-net-traits/service_workers/keeper.rs`) is a thread in Kite's process that
  holds everything: the registrations, their workers and scripts, the pages and workers there are
  (*clients*) and who answers for each, the jobs that wait for each other, the events that are
  under way, and the requests a worker has been asked. It does what the standard calls "in
  parallel", one thing after the other, so there are no locks and no races between processes.
  `store.rs` keeps registrations and scripts in the profile (`kweb/serviceworkers/<origin>/`, a
  container's in the container's folder). A damaged file loses that origin's workers and no more;
  the page registers them again.
- *A worker* is a thread in the process of its site (`servo-script/dom/serviceworker/`), which the
  constellation starts, if need be with a new process (`servo-constellation/service_workers.rs`).
  Each time it runs it has a number of its own, by which the keeper knows whether what comes is
  from it. It ends 30 seconds after its last event, or with its process; the next event starts it
  again. After three crashes in a row it is left alone for five minutes, and its pages are the
  server's. No program and no page waits for one to end.
- *Requests* go to a worker in `servo-net/service_workers.rs`, from the fetch itself: after Kite's
  blocker, the extensions and the content security policy have judged them, before the HTTP cache
  and cookies. Pages none of whose origins has a worker pay a look into a set for it.

**What a worker's own requests are to Kite.** The same as a page's: they go through the blocker and
the extensions' `webRequest` (as those of the page the worker belongs to, `asks_as`), get cookies
by the same rules (for a worker in another site's frame those of a third party), and use the same
connection settings. *A request a worker answers from its cache* was judged as the page asked it. So
what the blocker blocks stays blocked though the worker has it. QtWebEngine doesn't ask Kite about
such a request at all, and shows it.

**Apart.** By container, private windows (nothing is written down, and all is gone with the last
such window) and, for a frame of another site, by the site around it: a worker registered in a
frame answers only within that site's pages, as Firefox and Chromium have it. Caches, IndexedDB and
`localStorage` are not kept apart that way in kweb, so such a worker shares those with the site's
own. What pages and workers of a site tell each other through a `BroadcastChannel`, and `storage` events,
stay within the container and within private windows. (Until 2026-12-26 they did not, and a site open
in both could tell its private page who the user is in the other; `kwebt/chanapart.py`.) Kite's cookie
list shows a site's workers with their size and removes them; "Clear history, cookies and cache", a
site's data and a container's data take them along.

**Nobody's pages.** A document that its server sandboxes (`Content-Security-Policy: sandbox` without
`allow-same-origin`) has the site's address and is not the site's: it has no worker, none sees it in
`clients`, and what it loads is not answered by one. Only the page's process learns of that header, so
it tells the keeper (`NOBODYS`: less than it had is all it can ask for itself), and each request is
looked at anyway: whose it is must be whose the client is.

**A certificate that was only passed over** is not enough for a worker, as in Chromium: it would answer
for the site long after, also once the connection is in order again. Its script, and those it imports,
are then not to be had.

**What there is an end to.** A worker may have five minutes for an event. What it, or another of its
site's, has a worker do by `postMessage()` is within the time it has left itself, or two of them kept each
other going for ever with no page open; and with no page open they may have another worker looked for
three times a day (each new one has its own time to be installed). A page load sent along
(`navigationPreload`) ends when the event is over and the page has its answer. What pages ask in a loop
is written down once a second at most, and a process that says much waits after each 256 things until
the keeper has heard them: one page could keep it from all others. An origin's workers have 1 GiB of
code together, and there are limits, far above any use, to what else can pile up in Kite's process
(`MOST_…` in `keeper.rs`).

**Reload past the cache** (Ctrl+Shift+R) also goes past the worker: `Reload` has a kind of its own
from Kite to the page's load (`NavigationType::ReloadAnew`). The page itself is then fetched past
the HTTP cache too; what it loads is as fresh as its headers say.

**Different from Firefox on purpose:**

- `matchAll()` never lists a service worker itself (Chromium's way; Firefox does).
- `Service-Worker-Allowed` with an address of another origin is refused, as in the standard and
  Chromium.
- A request with `keepalive` goes to the worker (the standard, Chromium).
- Firefox unregisters a worker after three page loads it failed. kweb asks the server for such a
  page, as Firefox does each time, but keeps the worker: a push subscription would go with it.
- `event.request.signal` is told when the page gives the request up (the standard).

**Left:** a request whose body is a file or a stream goes to the server without asking the worker.
What a worker sends faster than it is read is held in memory. A page load sent along that the worker
did nothing with is not what the page gets: the server is asked again. A policy that forbids a worker's
script stops it but isn't reported. `cookies` (the CookieStore) of a registration is not there, nor has it a name.

**For Kite's side:** `keeper::fire(registration, name, data, by_user, done)` wakes a worker with an
event and says how it went: push messages and notifications come that way. `clients.openWindow()` and
`client.focus()` work while an event with `by_user` is handled; Kite opens the tab
(`Config::open_tab`, `Browser.serviceWorkerOpens`).

*Rules that came out of faults:*

- The server may answer a page sent along before the worker has started. What comes for a worker
  that hasn't been asked yet must wait for that, or it waits for ever (every page of a site with
  Workbox's `navigationPreload` stood still after a restart).
- A page load sent along that the worker answers with (`respondWith(event.preloadResponse)`) goes on
  after the event is over: what came of it later than that was dropped, and a page that its server
  sent in pieces stood still half way.
- What is wrong with an answer is told without its address if the answer is closed to the page:
  `cache.add()` said in its error where another site's server had sent the request on to.
- A request that is sent on as it is keeps the headers the browser gave it: `fetch(event.request)`
  had lost the `Range` of a video, which then had no length.
- What a worker says after it was told to end is not a forgery: the last runs are remembered.

**Testing.** `bg/swshape1`, `swlife1`, `swfetch1`, `swfetch2` and `swq` ask Firefox, Chromium and kweb
the same (`swthree.sh`, `swcmp.py`; `swserve.py` is their server), and `swmedia1` about videos a
worker answers for; `swborders1` about what a worker or a page is not to be told: closed answers, pages
that are nobody's. `kwebt/swpages.py` holds kweb to the answers that were compared. `kwebt/swlasting.py` is the engine
alone over a profile's life: restarts without a server, containers, private windows, clearing,
frames, damaged files, workers that throw, loop or never answer, updates while pages are open, and
an event from Kite's side. `kwebt/swkite.py` is the same in Kite with its blocker, the switch and a
worker that takes its process down (`swkite.py qt`: QtWebEngine), `kwebt/swlimits.py` what there is an
end to, and `kwebt/swforged.py` a page
process that has been taken over asking for another site's. With `shot`: `KWEB_INPUT` knows `swlist`,
`swfire`, `swoff`, `swon`, `forget`, `forgetall` and `reloadanew`; `KWEB_SW_IDLE` and
`KWEB_SW_PATIENCE` (milliseconds) shorten the waiting.

## `Clear-Site-Data`

Since 2026-12-28 a site can have what it keeps with the user forgotten, as it signs them
out for one: `Clear-Site-Data: "cookies", "storage"` in an answer. Servo did not know the header.

**What goes.**

| Word | |
|---|---|
| `"cookies"` | those of the whole site (for `www.example.com` all of `example.com`), `HttpOnly` and `Partitioned` ones too; what the user typed into the server's own sign-in window |
| `"cache"` | what the host's addresses gave, in memory and on disk, preflight answers with it; its pages kept for Back and Forward |
| `"storage"` | for the very origin: local and session storage, databases, private files, the Cache API's caches, service workers |
| `"*"` | all three |

Read as in Firefox: the words exactly so, with their quotes; what is not known is passed over.
It counts for every kind of request (pages, frames, pictures, `fetch`, workers, redirects, errors)
that sent the user's cookies along, over a safe connection (https, or this machine), and it is done
before the page has the answer (after 5 seconds the answer goes on without). An answer a service
worker made up does nothing. A `Set-Cookie` beside it goes with `"cookies"`.

**What does not.** Only the set of data the answer came to is touched: a private window's, a
container's or everybody's. In a page of *another* site it never does away with what the answering site has for
itself, only with cookies it could set there: `Partitioned` ones, and where the settings let it have its
ordinary ones there, those (which is how signing out of many sites at once works), but none that say `SameSite`:
a picture in somebody's page must not sign the user out. A Widevine CDM's own files stay, as in Firefox.
There is no setting: it is the site's word about its own data.

**Open pages** go on. A database that is open gets `abort` on what runs and `close`, without
`versionchange`; one opened after is new and empty. Other pages of the origin have a `storage` event
with no key, where there was something (as in Chromium), and `controllerchange` when their worker goes.
A page that is asked for *while* its site clears the cache isn't kept: requests note a count at their
start (`http_cache::Forgotten`) and are stored only if the host has not been cleared since.
A request that waits for another's answer to come whole asks the server itself when that answer's entry
leaves the cache (`waits_for_entry`). It waited for ever before, also after Kite's own "clear the cache".

**Who does what.** `servo-net/clear_site_data.rs` reads the header (from `http_network_fetch`, and a
WebSocket's handshake) and sees to cookies, sign-ins and the cache. The rest is asked of
`servo/site_data_cleaner.rs` through `net_traits::site_data`: a thread of its own, which has every set's
storage threads, the service workers' keeper and the private files, and tells the constellation
(`SiteDataCleared`) of the pages. None of it can be asked for by a page's process (`gate.rs`).

**Kite's own clearing** (a site's data, everything, on quitting, a container's) left databases that
the running engine had: cookies and local storage went, IndexedDB stayed. It takes them the same way now.

**Databases nobody has opened since the start** (2026-12-28): `indexedDB.databases()` did not list them, and
`deleteDatabase()` said it had deleted them and did not. The IndexedDB thread knew only what it had open; it asks
the storage's register now (`ClientStorageThreadMessage::Databases`). Test `kwebt/idblist.py`.

Tests: `kwebt/clearsite.py` (77 answers beside Firefox's and Chromium's), `clearsets.py` (private windows,
containers, an unsafe address), `clearmid.py` (an answer still coming), `ownclear.py` (Kite's own clearing).

**Left:** local storage and databases aren't kept apart for frames of other sites in kweb, so there is
nothing of theirs to clear there. `"executionContexts"` and `"clientHints"` do nothing, as in Firefox.

## WebGPU

Since 2026-12-26 kweb has WebGPU, **off unless the user
turns it on**: Settings → Web Engine, "Let pages use the graphics card themselves (WebGPU)"
(`engine.kwebWebGpu`; `kweb::set_webgpu`, for pages
loaded from then on). Off, because Firefox 162 on Linux has it off:
kweb says it is that Firefox, and `navigator.gpu` would say that it is not. The names
(`navigator.gpu`, `GPUDevice` and the other `GPU…`) are not there then, in windows or workers.
It also lets every site give work to the driver of the graphics card, which is much code. It
needs page processes (`engine.kwebProcesses`).

What there is: all of the standard that Firefox 162 has with `dom.webgpu.enabled`, in windows and
in workers (dedicated, shared and service workers; Firefox has it in service workers where it has
it on by itself, Windows and macOS), on the page's and on offscreen canvases, and
`importExternalTexture`, which Firefox has on Windows and macOS only. That takes videos and
WebCodecs' `VideoFrame`, as `copyExternalImageToTexture` does. The shapes of the names,
the limits and features, and what 92 calls answer (right ones and wrong ones) were compared with
Firefox's. Servo's crates do it, with wgpu 30: `servo-script-webgpu` (what a page sees),
`servo-webgpu-traits` (what the processes say to each other), `servo-webgpu` (the work), much of
it written anew. kweb was built without them before; why is not recorded.

**The graphics process.** Servo does the work on a thread of the browser. There a fault of the
driver, or one of the places where wgpu stops with a `panic!`, would end the browser. In kweb each
page process that uses WebGPU has a process of its own for it (`kite-gpu`; `process.rs` and
`kite.rs` in servo-webgpu, `be_graphics` in `kweb/src/page_process.rs`):

- It is started when a page asks for an adapter, and not before: neither Vulkan's loader nor a
  driver is loaded for anybody else. It goes when its page process does, or 10 seconds after the
  last adapter, device and canvas in it.
- It hears the page process directly. All that Kite's process hears of it is that a canvas has a
  new frame or none any more, and what it logs. Which canvas that is it says with a number that
  cannot be guessed.
- It is in the page processes' sandbox (`graphics_arguments` in `kweb/src/page_sandbox.rs`), with
  the card's render node and the driver's files to read, whatever is set for videos, and with
  nothing to write to. So Mesa keeps no compiled shaders: each visit compiles them anew.
- It may have 8 GB of memory (or half of what the computer has), files of memory included, which
  is where Mesa's software renderer has everything (`watch.rs`); and it is the first that the
  system stops when there is none left. Memory on the card is limited as in Firefox: what would
  take more than 95 % of it is refused, "out of memory".
- If it ends, for whatever reason, the pages' devices are lost (`device.lost`, reason
  "unknown"), the pages go on, and another is started when one asks for an adapter again. After
  the third such end in one page process there is no adapter any more, and at most three run at
  the same time.
- A shader that never ends: the kernel resets the card's queue after some seconds, and the device
  is lost. *On most cards the desktop gets through that, but not on all: a reset can take every
  program down that draws on the card, the desktop with them.* No browser can prevent it, which
  is the other reason for the setting. Mesa's software renderer has nobody to stop it: there kweb
  ends the process when nothing got done in 30 seconds, or one request took twice that
  (`watch.rs`, on a thread of its own, as that driver stands in the call meanwhile).

**How a canvas gets on the screen.** A frame is copied, on the card, into one of a few buffers
that Kite's painter draws from (`shared_image.rs`: a dma-buf; `egl.rs`), and is not read back. The
page is painted once the card is done with it. Where the painter is on another card than the
page's adapter, or paints in software, the frame is read back into shared memory (`memory.rs`),
and so it is after the painter's driver has refused such a buffer. What the graphics process says of a
buffer (its size, how long the rows are, how much there is) is checked before the painter hears of
it (`checked` in `kite.rs`): WebRender ends the program for a negative stride. `rgba16float` canvases are drawn
into eight bits a channel first (`blit.rs`); that is all the painter knows. `toDataURL`, `toBlob`, `drawImage` and textures
of WebGPU canvases read them back once, when asked.

**What it costs.** Kite's program is 11 MB larger for it (199 MB, without debug information). As
long as no page asks for an adapter nothing runs and nothing is loaded. A page with one moving
triangle (800×600) took as much of the processor as with WebGL (a fifth of a thread, all
processes together), and 30 % where frames are copied from another card. Its graphics process had 46 MB.

**What a site learns of the card:** as in Firefox no name (`adapter.info` is empty), and no limit
higher than Firefox's. With fingerprint protection on for the site the limits are the standard's
default ones, as with Firefox's `privacy.resistFingerprinting`.

**Without a card:** with no Vulkan driver `requestAdapter()` gives `null` at once; with Mesa's
llvmpipe alone it gives that, with `info.isFallbackAdapter`. Both as in Firefox.

**Pictures of videos** (`gpuexternaltexture.rs`). An external texture is a texture of eight bits a
channel that the picture is copied into, already in the colour space asked for, as wgpu cannot
take a video's own planes with Vulkan. The same picture imported again, for the same device and
colour space, is the same object again and is not copied again, as in Firefox. A video's lasts
until the task is over; imported again while the video still shows that picture, it is of use
again, and what it was bound to with it. A `VideoFrame`'s lasts until the frame is closed. What was handed
to the card before still is drawn. A closed frame throws an `InvalidStateError`, as the standard
has it (Firefox tells the device of it instead).

*Rules that came out of faults:*

- wgpu does not bear names (ids) it does not know, and a page process that is taken over can send
  any. Such a request is dropped (`try_to_handle`); any other panic ends the graphics process.
- A page makes thousands of requests for a frame, so they go together, at the end of a task or
  as soon as something waits for an answer (`requests.rs` in servo-webgpu-traits).
- What a thread does as it ends must not log or ask: what goes over the bridge needs something
  of the thread that may be gone, and a panic there ends the process (`wire::pack`).
- Making an object of an interface puts the interface's name on the global, whether the page may
  see it or not (Servo's generator): `getContext("webgpu")` on an insecure page gave it
  `GPUCanvasContext`, which Firefox does not have there. `[SecureContext]` ones are asked now.
- What must be given back must be given back when something fails, too: a canvas whose frames
  could not be converted lost a texture for each.
- The garbage collection has to be told what lies in the graphics process and on the card
  (`holding` in servo-script-webgpu). It saw a few small objects, and what a page made for each
  frame and forgot (views, groups; for some pages textures) stayed for minutes: 4 MB a second.
- gleam has no `glEGLImageTargetTexture2DOES` for desktop GL, though Mesa does.
- `STRICT_WEBGPU_COMPLIANCE` and `apply_limit_buckets` don't go together in wgpu 30.0.2: no
  adapter is found.

*Not there, or not as it could be:* the features `subgroups` and `primitive-index` (Firefox has
neither); `reflect`, `refract`, `faceForward`, `extractBits` and `insertBits` in constant
expressions of WGSL (naga 30.0.2; they work in shaders, and Firefox's newer naga has them);
an external texture is a copy of the picture in eight bits, not the picture itself, so what a video
of ten bits has beyond that is lost.

Tests: `kwebt/webgpu.py` (pages against answers that were compared with Firefox's, pictures in
both ways of painting, and nothing there with the setting off; on llvmpipe),
`kwebt/webgpuattack.py` (forged names and sizes, endless shaders, all the memory there is,
killed processes; on llvmpipe *only*), `kwebt/webgpukite.py` (Kite on a headless KWin),
`kwebt/videoframe.py` (videos' frames, how many there were). `shot` has it with `KWEB_WEBGPU=1`.
`KWEB_WEBGPU_LOG=info` (`debug`, `trace`) has wgpu say more, `KWEB_WEBGPU_PATIENCE` is the 30
seconds from above. `MESA_VK_DEVICE_SELECT=<vendor>:<device>!` picks a card, and
`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json` llvmpipe. Checks that take the
card to its limits have to run on llvmpipe: a reset would take the desktop along.

## Screen readers

Since 2026-12-25 Orca and other
assistive programs read kweb's pages, and work with them, as they do Firefox's. Nothing of it
costs anything while no such program runs: a page is looked at only once something has asked for
what is in it.

On Linux such programs ask over D-Bus (AT-SPI). Kite's own window answers through Qt. An object
of Qt's for each paragraph of each page would be slow and large, so Kite answers for pages itself:

- **In the page's process** `dom/document/reader/` (servo-script) goes through the document after
  a layout and makes a list of what a reader is to know of: roles, names and descriptions (by the
  standards' rules, HTML-AAM and accname), states, values, tables, relations, live regions, and
  texts with the place of each line and letter, which layout gives (`servo-layout/reader.rs`).
  Only what has changed since the last time is sent. It is done at most ten times a second, and
  so that it takes no more than a tenth of the time (sooner when a key has moved the focus or the
  caret).
- **In Kite's process** `crates/kweb-access` keeps those lists, a tree for each view with the
  documents of its frames in their places (which may be of other processes), finds which events
  follow from a change, and answers the questions. It knows nothing of D-Bus or Qt.
- **`crates/kite/cpp/access.cpp`** stands on Qt's connection to the accessibility bus. It answers
  for `/org/a11y/atspi/accessible/web/<view>/<page>/<id>`, says what a page's view has in it, and
  hands every other question to Qt.

What a program does (press, choose, set a value, put the caret somewhere, select, write into a
field, scroll) goes back to the page's process as the user's own act: clicks are trusted, the
focus goes where the caret is put, `beforeinput` and `input` are told, and Undo knows of it.

Orca reads a page aloud once it has loaded. A key interrupts it, and it then puts the caret where
it had been reading. kweb has acted on the key by then, so for 0.4 s after Tab a caret that is put
outside what has the focus is not regarded: the first Tab in a page was lost to it.

Pages say `toolkit: Gecko`. By that Orca reads them with what it has for web pages: moving by
headings, links and form fields, reading by lines, tables, live regions. Its script for programs
made with Qt knows nothing of those.

White space that stands alone between two elements where a line is wrapped is not shown and has
no fragment in layout, but it keeps the words apart: the line box remembers it
(`PositioningFragment::wrapped_at`). Without that `<b>one</b> <i>two</i>` was read as one word
when the line happened to end there.

Two things in it are for Orca's sake. The document has a `tag`, as Chromium's has; without one the
arrow keys stop at each block right below it. And what has `role="status"` is told as a section
marked as live and not as a status bar, whose changes Orca passes over in a program made with Qt.

What came of it for everybody with a keyboard:

- Tab at the last thing of a page goes on to Kite's own controls, and from those back into the
  page; it ended there (`tab_focus.rs`).
- What is in a field is selected when Tab comes to it.
- A closed `<select>` is changed with the arrow keys, Home, End, Page Up and Page Down, and by
  typing how an option begins. No key but those that open the list did anything.
- Options with `hidden` or `display: none` are not in the list.
- In an opened list Tab takes what is marked, as in Firefox and Chromium; it did nothing.
- `focusin` and `focusout` are told of elements only, not of the window.

**Testing.** `target/kite-test/ax` runs Kite, Firefox and Chromium on a display and an
accessibility bus of their own, with nothing said aloud (a stand-in takes the place of the speech
service): `axdump.py` writes down what a page tells, `axevents.py` what it tells of its changes,
`axact.py` what a reader does and what the page hears of it, `axtabs.py` and `axselkeys.py` the
keys, `axscale.py` whether the places told are right on a scaled screen and with the page zoomed,
`axreal.py` the headings, links, buttons and the like of a public page, and `orcall.sh` and
`orcacmp.py` what Orca itself says key by key, against what it says in Firefox. On five public
pages with 115 to 669 such things kweb tells the same as Firefox, but for one picture without a
name and what differs with each load (advertisements, the age of a comment). They showed what
pages made for testing had not: signs the styles put beside a heading, hidden or with other words
for reading (`content: "#" / ""`), were in its name. `kwebt/screenreader.py` runs the first six
and compares with what was approved.

Different from Firefox on purpose: date fields and media controls are kweb's own and are read as
they are; a list with several choices is one that opens, its rows are check boxes; a misspelled
word is said to be one. Pages that QtWebEngine shows are read by its own means.

## Printing

Since 2026-12-21 kweb's pages are printed as QtWebEngine's are: Kite's print
dialog, or "Save Page as PDF", and a PDF that goes to CUPS or to a file. Before, "Print" said that
it was not there yet, and a page's `print()` did nothing.

**How it goes.** Script lays the document out for the medium `print`, as wide as the paper has
room for, takes what it draws, and lays it out for the screen again (servo-script `printing.rs`);
nothing of it is seen. Where the user prints, the page has a moment in between to adapt by script,
as many do to their width: 80 ms, and as often again as it has changed meanwhile, before what it
draws is taken, and once more before it is shown again. (React draws anew a turn of the event loop
after `matchMedia` has told it; printed at once, such a page was as for the screen.) A page that
prints itself stands still meanwhile, in other browsers too. No transition begins in either direction and running
animations go on where they were; on paper there is a copy of them, which ends where the styles
for paper take them away (`animation: none`, by which pages show what else would fade in). Boxes
keep how far they are scrolled. What only the styles for paper ask for (a picture, a font) is
waited for, six seconds at most, and the document laid out once more.

**The sheets.** Servo has no layout in pages, and there is none now: the document is laid out as
one page, as tall as it comes out, and where it is cut is found afterwards (servo-layout
`print/pages.rs`). A sheet is that page moved up and cut off. So nothing is laid out twice for a
long document, and boxes side by side are cut at one height. Every place between two things is
weighed: how much of the sheet would be left empty against what would be cut through, a picture,
a box with `break-inside: avoid`, a table's row, the first or last lines of a paragraph (`orphans`,
`widows`), a heading and its text (`break-after: avoid`, which headings have here on paper). (It
began as a rule, that the first thing that may not be cut goes to the next sheet; on Wikipedia,
where figures float beside text and overlap one another, that went on from one to the next and
left half a sheet empty.) `break-before` and `break-after` with `page` and its like, and another
`page` name, begin a sheet. A table's heading is shown again on every sheet it goes on to, what is
`position: fixed` on every sheet. In columns whose lines are not level there may be no height
between lines: then a line is on the sheet that has its middle, whole, with its underlines and
what stands above it.

**`@page`** sets the margins and the size (`:first`, `:left`, `:right` too) and what is printed in
the margins (`@bottom-center { content: counter(page) " of " counter(pages) }`; text in its font
and colour, `servo-layout/print/labels.rs`). The margins the user chooses in the dialog come before the
page's. A page can turn the paper in a printer (`size: landscape`), but not have another; a file
is as large as the page says.

**The PDF** is written by `crates/kweb-print` with the krilla library, from the same drawing list
the renderer gets. Text stays text, with the characters behind the glyphs, so that it can be
marked, searched and copied; fonts are embedded with the letters used. Borders, gradients and SVG
pictures are shapes, a JPEG goes in as the file it came as, links work, also those to a place in
the page. A page wider than the paper is laid out up to one and a half times as wide and made
smaller, as Chromium does. Frames are printed at their size, those of other sites by their own
threads, which the writing waits for (five seconds).

**`print()`** waits for the user, as in other browsers, so that `print(); close()` works; before
the page is loaded it waits for that. `beforeprint`, `afterprint` and `matchMedia('print')` tell the
page. A frame's button prints the frame. A page that asks again and again is not heard after the
second no, until its user does something in it. A tab with a PDF document prints that file.

"Print backgrounds" (Settings → Browsing) leaves backgrounds out, but for those of
`print-color-adjust: exact`, and makes text that was light dark enough to be read.

Not done: a size or margins of their own for named pages (`@page wide`); blank sheets for
`break-before: left` and `right`; backgrounds and borders of margin boxes; `blur()` and
`backdrop-filter`, which a PDF has no word for; the page's styles for paper inside an `<svg>` of
the page (it is printed as it is on the screen).

Compared with QtWebEngine's PDFs of the test pages: the same number of sheets, cut at the same
places; Wikipedia's article on kites is 16 sheets in a third of a second (debug build), Chromium's
18. GitHub's page of a project showed two faults of the layout on paper that were there on the
screen as well: a table of `table-layout: fixed` whose first row is one cell over all columns, and
text that may not wrap two inline boxes deep. Tests: `kwebt/printing.py` (the engine, with
poppler's tools), `kwebt/printkite.py` (the dialog, with stand-ins for `lp` and `lpr`),
`kwebt/savepdf.py`, `cargo test -p kweb-print` (the weighing of cuts).

## Spelling

Since 2026-12-21 what is typed in kweb's pages is checked as in QtWebEngine's:
a word that is in no dictionary has a red wavy line under it, and a right click on it offers what it
might have been, at the top of the page menu. (QtWebEngine's tabs had the lines before, and nothing in
Kite's menu for them: they have the suggestions now as well.)

**The dictionaries** are the ones that the system has for all its programs, Hunspell's (`.aff` and
`.dic`), in `hunspell` and `myspell` under the data folders; QtWebEngine has a format of its own
(`.bdic`), with the same words. What is checked is the
system's languages (`LANGUAGE`, or the locale's) while none were chosen, and nothing if there is no
dictionary for them. Settings → Browsing lists the languages of both kinds, and only those
whose files are there: a Flatpak's runtime has links for all languages, and files for the ones that
Flatpak installs. `crates/kweb-spelling` reads them with `spellbook`, which follows Hunspell's rules,
in Rust. They are read when a field with text in it has the focus for the first time, on a thread of their
own: 10 ms and 7 MB for English, 70 ms and 36 MB for German. A few have a line that is wrong ("A/S" in the
Danish one, a rule numbered 0 in the Turkish one): it is left out, as Hunspell does. Tried with 28
languages' (`KWEB_DICTIONARIES=<folder> cargo test -p kweb-spelling -- --ignored --nocapture`).

**What is a word** is said in `words.rs`: not addresses, e-mails, names of files, handles, tags, what
has a digit in it or capitals within ("getElementById"), nor what is in a script that none of the
chosen dictionaries is for. A word is right if one of them knows it, so two languages can be mixed. "Add
to Dictionary" keeps a word for good (`web.spellcheckWords`), and Settings → Browsing takes it out again.

**What is checked:** a textarea, a line of text or a search, editable content, once it has the focus; not
where the page says `spellcheck="false"`, not a password, an address or a number, and not a line
that says by `autocomplete` or `inputmode` that it is for a name or the like. A line is let go with the
focus. (`spellcheck` tells pages what Firefox tells them, which leaves out fields of one line; QtWebEngine
checks them, and so does this.) The word that is being typed has no line until the caret leaves it or
nothing is typed for a second.

**How:** servo-script `dom/document/spelling.rs` looks at the field with each update of the
rendering. A text that is as it was costs nothing, and of one that has changed only the paragraphs
that did are looked up. A word can be in more than one text node (a part of it bold). The lines
are marks of the text, as find in page's are (`dom/highlight.rs`), so nothing of them is in the page
for its scripts to see. In a text of 290,000 characters with 1,700 wrong words a key takes 105 ms
instead of 85 in a textarea, 4 instead of 3 in editable content.

**Another word in its place** is an edit of the user's, with `beforeinput` and `input` of the type
`insertReplacementText`. In editable content they carry the word in `dataTransfer` and where it goes
in `getTargetRanges()`, as in other browsers: editors that do the edit themselves (Lexical, which Reddit
and others use) take it from there. The words are thought of on another thread, and the menu waits 0.4 s
for them at most.

**What is left:** grammar; the language of a page or a field (`lang`) is not looked at, all the chosen
languages are used everywhere, as in QtWebEngine.

Checked by `kwebt/spelling.py` (every kind of field, in the test renderer, with small dictionaries of
its own), `kwebt/spellkite.py` (Kite itself, `kweb` and `qt`: typed, clicked, added, switched off and on),
`cargo test -p kweb-spelling`.

## Copying, cutting, pasting and typing in editable content

Until 2026-12-21 a page's editable content (`contenteditable`) took nothing from the clipboard unless
the page did it itself, as the large editors do; nothing could be cut there; and what was copied from
any page came out as one word where it had been paragraphs. All of it was compared with Firefox 162 and
Chromium 140, 182 cases of pasting, cutting and typing (`kwebt/pasting.py`), driven the same way in
all three.

**Pasting** puts the clipboard's HTML where the caret is, else its text, else its picture
(servo-script `dom/document/pasting.rs`). The HTML goes through the engine's sanitizer first: no
scripts, handlers, frames or `javascript:` addresses, and nothing that is for a whole page, a style
sheet above all; `style`, `class` and data attributes stay. How it goes in
(`execcommand/commands/inserthtml.rs`) is as in Firefox: inline into the text, a paragraph in a paragraph
parts it, lines of plain text get a `<br>` between them. Where Firefox leaves something behind it is as in
Chromium: an empty line is replaced, a list goes into a list as its entries, and in a heading that is edited
by itself paragraphs become lines. "Paste as Plain Text" and Ctrl+Shift+V take the text alone. Pages have
the same as `execCommand("insertHTML")`, which their own handlers of `paste` call and which was missing.

**Cutting** puts what is selected on the clipboard and takes it out, and an emptied line keeps its
height. Pages hear `beforeinput` and `input` as `insertFromPaste` and `deleteByCut`, with
`dataTransfer` and `getTargetRanges()`. A page's own `execCommand` has no `beforeinput`, as in the
other browsers (the standard has one): an editor that refuses each and runs the command itself put
nothing in.

**The text of a selection** (`getSelection()`, Ctrl+C) has its paragraphs, lines, list entries and cells
apart, and a picture's `alt`, as Firefox's (`kwebt/copytext.py`; lists are not indented). A word out of bold
is copied as bold, a link's text as the link.

**Typing.** Servo took every `<br>` for one without effect ("TODO"). So Backspace at the start of a line took the
line before away as well, Delete at the end of one the next, and Shift+Enter at the end of a text showed no new
line. Now one is without effect at the end of a block with something on its line, and there only. Enter
in text right in the editable element parts it, and bold goes on after it. Ctrl+A stays within the element.

**In long texts** a letter took 17 s with 20,000 lines, and 16 s with 20,000 paragraphs: after each one every node
was compared with the selection, which counts its siblings. What is asked now starts and ends at the
selection (0.3 s and 0.02 s). Apart from editing, a text of 20,000 lines with `<br>` took 1.5 s to lay out,
as each line went through all inline boxes before it, and takes 0.1 s.

**What is left:** of the commands `formatBlock`, the lists' (`insertOrderedList`, `insertUnorderedList`)
and `justify…` are missing; editors with a history of their own have them. Text dragged into editable
content is not dropped there.

## Undo and redo

Servo had none: Ctrl+Z did nothing in a text field or in editable content, the menus' Undo said that kweb can't,
and `execCommand("undo")` was not there. Now Ctrl+Z undoes, Ctrl+Shift+Z and Ctrl+Y redo (KDE's keys and the
other browsers'), and so do Undo and Redo in the page menu and the Edit menu. What was compared with Firefox 162
(`kwebt/undoref/`: the same keys in each, `site/undo1.html` with the cases of `site/undocases.js`):

- **Steps.** Typing is one step until the caret is put elsewhere (a click, an arrow key) or something else is
  done; Enter and Shift+Enter are part of it, as in Firefox and Chromium. A run of Backspace is one, of Delete one;
  a paste, a cut, a word from the spelling menu, a command of the page's (`execCommand("bold")`) each one of
  its own. What an input method composes is one with what it becomes.
- **Where the selection goes.** As it was before the step that is undone, or after the one that is redone: a
  deleted selection comes back selected.
- **Events.** Before it, `beforeinput` with `inputType` `historyUndo` or `historyRedo`, which the page can
  cancel; after it, `input`, at the editable element the selection is in. With nothing to undo, nothing is
  said. An editor with a history of its own (Lexical, ProseMirror) takes Ctrl+Z or that `beforeinput` and does
  its own.
- **The page's commands.** `execCommand("undo")` and `("redo")` undo where the focus is (also in a text field),
  with an `input` event and no `beforeinput`, as in Firefox; `queryCommandEnabled("undo")` says whether there is
  something to undo there.
- **Text fields** have a history each, of what the user did; a value set by a script ends it (as in the other
  browsers). **Editable content** has one for the document, as in Firefox: Ctrl+Z in one editable element can
  undo what was typed in another before.

How: in a text field each edit of the user's is kept as the text it took out and put in, with the selection
before and after (`crates/kweb-editing`, with tests). In editable content every change an edit makes to the
page while it is done is noted where the page's mutation records are made: nodes that came and went, a text as it
was, an attribute as it was (`servo-script` `dom/document/undo.rs`). Undoing does them backwards. If the page
has changed what a step left (a script replaced the text), it does nothing and the history is forgotten; steps
of content that is no longer in the page are passed over, so that Ctrl+Z does not seem to do nothing. What is
done to new nodes before they go into the page (the paragraphs of a paste, as they are built) is not noted: the
nodes are taken out and put back whole. Undoing a paste of 10,000 paragraphs takes 1.6 s, as long as the paste
did; redoing too (it was 3 s, when the nodes went back one by one, and 80,000 changes were noted before).
Kept are the last 100 steps of a document, 200 of a text field. `kwebt/undo.py`.

What is not done: Chromium's answers could not be read for this (its key events were lost in the driver);
Firefox's history goes on through content a page replaced, kweb's passes over such steps.

## Speech to text

`SpeechRecognition` (2026-12-26), as Firefox 162 has it: on this computer, with Firefox's
models. No sound leaves the computer, and no part of it asks a server.

- *The way of the sound.* The page's process has the track, from `getUserMedia()` (so with the
  same question, marks and "stop" as any microphone) or the one given to `start(track)`. It
  makes 16 000 samples a second of it (`kweb-capture/src/samples.rs`), and Kite's process passes
  them on to the *recognition process* (`crates/kweb-dictation/src/process.rs`), which gives the
  words back. That one is started when somebody speaks and ended 5 s after the last use, with
  all its memory (some 165 MB for the English model, 820 MB for the other). It is handed the
  model as an open file, and its sandbox lets it open none, nor anything else. A fault in it is
  a `service-not-allowed` for the page, and the next `start()` has a new process.
- *One at a time*, in all of Kite, as in Firefox: another one's `start()` ends with
  `service-not-allowed`.
- *The engine* is [parakeet.cpp](https://github.com/mudler/parakeet.cpp) on
  [ggml](https://github.com/ggml-org/ggml) (both MIT), at the commits and with the patches of
  Firefox's (`crates/kweb-dictation/parakeet/`), so that the same recording gives the same
  words. `prepare.sh` there fetches the sources into `third_party/parakeet`, by commit and
  checksum; without them kweb is built without speech to text. It runs on the processor only.
  `build.rs` compiles it for x86-64 with AVX2 (Haswell, 2013, and Zen), and Kite asks the
  processor before it uses it: on an older one it would take longer than the speech itself, so
  pages are told that there is no speech recognition, and the names are gone from them. On
  aarch64 it is built for every processor (not tried). None of its functions can be seen by the
  rest of the program: `build.rs` links them into one object and hides all but its interface.
- *How many threads* it works with is found as it goes (`Pace` in `engine.rs`), four at first.
  They wait for one another thousands of times a second. On a computer that has more to do than
  this, some are always put aside, and then all together are several times slower than one alone.
- *The models* (`kite-core/src/speech_models.rs`): one for English (141 MB), one for some forty
  other languages (785 MB), from Mozilla's model hub, checked against a SHA-256 that is written
  there. (Firefox takes what is at the address. When Mozilla puts another file there, Kite says
  that what comes isn't the file expected until its list is brought up to date.) They are in
  `~/.local/share/kite/speech-models/` for all profiles. A page that wants one which isn't there
  has Kite ask in a bar, with the size (`SpeechModelBar.qml`; `crates/kite/src/dictation.rs`); it
  goes on by itself after the download, which can be called off, and goes on where it was if the
  line breaks. After "Not Now" a page that asks again is refused, until the user has done
  something in it again. A child's profile with locked settings uses the models that are there
  and can't have any downloaded.
- *Settings → Privacy → Speech to Text*: "Let pages turn speech into text", on; and the models,
  to download and to remove. Off, the names are gone from pages loaded from then on, and who is
  listened to gets an error.
- *What pages see* was asked of Firefox case by case (`bg/dictshape1.html`, `bg/dictframe1.html`):
  the names with `webkitSpeechRecognition`, `available()` and `install()`, the errors with their
  texts, secure contexts only, `on-device-speech-recognition` as a feature of frames. The order
  of events, their times and the words of three recordings too (`bg/dictwords1.html`). Unlike
  Firefox: a page hears of it when the recognition process has died (Firefox leaves it waiting);
  a track that has ended is an `InvalidStateError` (Firefox 162's tab crashes); a page that stops
  the track it gave gets its `end` (Firefox means to, and leaves it waiting); after `stop()`
  the last half second is still recognised (Firefox drops what waits).
- Tests: `kwebt/dictkite.py` (in Kite: the questions, a download with a break in it, the settings,
  two tabs, a frame of another site, a killed process, a private window, a child), `kwebt/forged.py` (a page process that
  asks for more), and the crate's own. They need the models (`target/kite-test/speech-models/get.sh`),
  a stand-in for the hub (`speechhub.py`), and never hear a real microphone. `RUST_LOG=kweb_dictation=debug`
  says what the process does; `KWEB_TEST_OLD_PROCESSOR=1` is a computer that can't.

## Sound and video

Servo plays media through GStreamer, when it is built with it: kweb's Cargo feature
`media`, on by default. A page's `<audio>` and `<video>` with a file as source play
what GStreamer has decoders for on the machine.

The players of the large video sites do not name a file. They make a `MediaSource`,
give it to the `<video>`, and hand it the video in pieces as it plays (Media Source
Extensions). Servo has none of that. kweb adds it:

- `MediaSource`, `SourceBuffer` and `SourceBufferList` in Servo's script crate
  (`dom/media/mediasource.rs` and beside it), `URL.createObjectURL(mediaSource)` and
  `srcObject`, and a media element that plays a media source: its ready state follows
  what the source has around the playback position, its length is the source's.
- Servo's player interface and its GStreamer player take a media source
  (`servo-media-player`, `servo-media-gstreamer`: two more patched crates).
- The work under them is `crates/kweb-mse`: GStreamer's own Media Source library, which
  takes the pieces apart and feeds the player. kweb builds a copy of it into itself,
  because the library as released stops for ever as soon as a page has two source
  buffers, and has a dozen more faults a real player runs into. `crates/kweb-mse/README.md`
  lists them.
- What the media is, the element knows from its header alone, the initialization segment
  (2026-12-22): GStreamer knows it once it has a first frame, and a page that waits
  for `loadedmetadata` before it appends any got none, nor `encrypted`, and never started. So
  kweb reads the header itself (`kweb_eme::header`: tracks, picture size with the pixels'
  aspect, length; MP4 and WebM), and once every source buffer has one, the element is at
  `HAVE_METADATA`: `durationchange`, `resize`, `loadedmetadata`, `encrypted`, then the source
  buffer's `update` and `updateend`, in Firefox's order; the header's length is the media
  source's. It goes on to `HAVE_CURRENT_DATA` only when GStreamer has caught up. A page that
  jumps before it appends (resuming a film) has the pipeline begin at that place
  (`kweb_mse::start_at`); before, it waited for ever at the start for what never came. That
  does not flush the pipeline: while playbin builds it a flush can wait for ever, and a slider
  dragged at the start stopped the page (never released; `kwebt/earlyjump.py`). The length is
  that of the header appended first, whichever the player is done with first. Of a
  video marked as turned (a phone's), kweb says the size before the turn, as it shows it.

What a page is told it can play (`MediaSource.isTypeSupported`) is what that library
can take apart and GStreamer has a decoder for: on a usual desktop WebM and MP4 with
VP9, AV1, H.264, Opus and AAC.

Not done: `activeSourceBuffers` is all of `sourceBuffers`; `SourceBuffer.abort()` does
not stop a piece the player already has (it is taken whole, and what the page asks for next
waits for that); no track lists on a source
buffer, no live seekable range, no media sources in workers, no `ManagedMediaSource`.

Two faults of Servo's media element had to go as well, which a player like YouTube's
runs into at once: a playing element's player was paused whenever the element's state
was looked at again, and an element without text tracks never fired `timeupdate`
(`crates/kweb/servo-patches/README.md`).

A page's volume and mute are done in kweb's player and are not handed on to the sound
server, where the loudness of a program's stream is the user's own setting (and is
remembered by the stream's name, for all programs that play through GStreamer as one).

In tests a page's sound is not to be heard: with `KWEB_AUDIO_SINK="fakesink sync=true"`
in the environment it is played to nowhere, at the speed it would be heard.

Known to be wrong still: once in a dozen loads YouTube's
player did not get past its first appends until the page was loaded again (not seen
since the lock faults in the library were mended, and not explained).

Tests: `target/kite-test/site/media/` has streams made with GStreamer and two pages,
`video.html` (files) and `mse.html` (a media source; `?fmt=mp4`, `?object`, `?seek=14`,
`?piece=20000`, `?remove=2`, `?eos=0`). `kwebt/msehead.py` compares what the header alone
tells a page, and early jumps, with Firefox's, in 33 cases (`site/msehead1.html`);
`kwebt/earlyjump.py` jumps while the pipeline is being built, once and many times in a row. `cargo run -p kweb-mse --example msetest` plays
streams through the library alone.

### WebCodecs

Decoders and encoders that a page works itself (2026-12-26): video editors, players that take files apart in the page, calls that pack their
own pictures. Servo has nothing of it. All that Firefox 162 on Linux has, with its names,
its order of members and its checks, in windows and dedicated workers of secure
contexts: `VideoDecoder`, `VideoEncoder`, `AudioDecoder`, `AudioEncoder`, `VideoFrame`,
`VideoColorSpace`, `AudioData`, `EncodedVideoChunk`, `EncodedAudioChunk`, `ImageDecoder`,
`ImageTrack`, `ImageTrackList`. (`MediaStreamTrackProcessor` and `VideoTrackGenerator`
Firefox has not, so kweb has not.) The script side is servo-script's `dom/webcodecs/`, the
rest `crates/kweb-codecs`, which knows nothing of Servo.

- **How a decoder or encoder works.** Each has a thread of its own, with GStreamer's
  elements in a row on it (`chain.rs`): what goes in at the front is worked through there and
  then, and what comes out at the end is collected. There is no pipeline, no clock and no
  other thread to wait for, so `flush()` is known to be done when the call returns, and an
  error belongs to the chunk that made it. The page's object keeps the queue and hands the
  thread four pieces of work at a time (`codec.rs`); the rest stays where `reset()` finds it.
- **Which codecs.** Decoding: VP8, VP9 (8 and 10 bit, 4:4:4), AV1 and H.264 (not H.265:
  every `hvc1` and `hev1` is "not supported"); Opus, AAC, MP3, FLAC, Vorbis, PCM. Encoding: VP8, VP9, AV1,
  H.264; Opus, Vorbis. `isConfigSupported()` says what is there: for an encoder one is made and
  asked. Firefox has no H.264 encoder without its downloaded OpenH264; kweb uses x264 or
  openh264, whichever GStreamer has. All of it is done by the processor: the graphics
  card's decoders are not used here (`prefer-hardware` is "not supported", as is true).
- **H.264 and its two ways.** With a `description` (avcC) chunks have lengths, without one
  start codes; an encoder gives either (`avc: { format }`).
- **Encoders' settings.** Bitrate modes, quantizers, `realtime` and `quality`, key frames
  where asked, temporal layers (`L1T2`, `L1T3`) for VP8 and VP9. A new bitrate or frame rate
  is taken over in mid-stream, other changes begin anew with a key frame.
- **Frames and memory.** A decoded frame is GStreamer's own memory, not copied until somebody
  wants its pixels; clones and frames posted to workers share it. All pictures of a process
  are counted. Decoders wait when they come to an eighth of the machine's memory (at least
  512 MB, at most 4 GB) until some are closed, and have forgotten ones collected; a page that
  closes none stands still instead of taking the machine down.
- **Threads.** There are at most 1024 decoders and encoders at work in a process (one more is
  "not supported"), and with more than 32 of them none gets threads of its own besides: a page had
  made four thousand threads in three seconds, and those of a user are numbered, Kite's too.
- **`VideoFrame`** is made of canvases, videos, bitmaps, pictures, other frames and buffers in
  all of Firefox's pixel formats, and can be drawn, put into WebGL textures and made into bitmaps.
  `copyTo` converts to RGB, in sRGB or Display P3. Where a site gets altered pixels from
  canvases (fingerprint protection), a frame of a canvas has them too.
- **`ImageDecoder`** (servo-pixels `frames.rs`) reads what a file holds from its blocks, also
  while it comes from a stream, and decodes a frame once its data is all there: PNG, JPEG, GIF,
  WebP, AVIF, BMP, ICO. Its frames have their colours multiplied with alpha, as Firefox's (not
  Chromium's). Small animations are kept decoded while there is much room.

- **What isn't the page's.** Pictures, films and canvases of another site make no frames
  (`SecurityError`), whatever way round they take, nor does protected media. A film counts as
  another site's as soon as any part of it was (each jump is a request of its own), and with the
  next film nothing of the last is left: neither its last picture nor one that its player still
  has under way (`FramesOfPlayer`, `Secrecy` in htmlmediaelement.rs). The same holds for Web Audio
  (silence) and `captureStream()` of a canvas (`SecurityError`; no more pictures once one is drawn
  on it). `kwebt/mediaorigin.py` tries them all, also in Firefox.
- **What a decoder leaves out** of a picture, because its data is damaged or forged that way, is
  zeros. FFmpeg's H.264 decoder leaves such parts as the memory was, and GStreamer hands out memory
  as the C library has it: pages saw pieces of another site's film there (2026-12-26). So
  GStreamer's memory is cleared in processes that decode (`clean.rs` in kweb-mse), for `<video>`
  and calls too (`kwebt/wcold.py`).
- **A picture's size is looked at before its memory is asked for** (servo-pixels, `check_size` and
  `gif_decoder`): what is refused memory ends, so a PNG of a hundred bytes that said 100000 x 100000
  ended the page's process (`kwebt/hugepic.py`; damaged pictures of all kinds by the hundred
  thousand: `kwebt/pixfuzz`).

*Otherwise than in Firefox, on purpose:* frames come in the decoder's own format (I420, NV12)
where Firefox gives BGRX for some; 4:2:2, 4:4:4 and 10 bit buffers make frames, which Firefox
declares and then refuses; `alpha: "keep"` is "not supported" for encoders (as in Chromium;
Firefox says yes and drops the alpha); time stamps may go backwards or be negative when
encoding H.264; after `flush()` an encoder goes on without a new key frame (the standard, Chromium); a still picture's `repetitionCount` is 0 (the standard, Chromium), not
Infinity. *Not there:* JPEG XL; the frames of an animated AVIF after the first; sound with more
than 64 channels (the system's Vorbis decoder crashes over it, as it does over a negative rate).
What comes as MP3 has to be layer III, which FFmpeg's decoder doesn't insist on: it crashes over
damaged frames of layer II (`kwebt/oddsound.py`).

Speed, 1080p, milliseconds a frame in a debug build on the machine of "Measured" below: decoding
H.264 4, VP9 1, AV1 5; decoded and drawn 10; encoding 12 to 14 (`bg/wcspeed1.html`).

*Rules that came out of faults:* `vpxenc` with temporal layers needs
`temporal-scalability-layer-sync-flags`, or it divides by zero; a key frame asked for in the
middle of a layers' pattern breaks the lower ones, so the encoder begins anew there;
`vp8enc` with a `cpu-used` of 0 or more chooses its speed by the clock, so pictures came out worse
on a busy machine: it gets a negative one (`bg/wcvp8speed.html?noise&at_once` shows how far pictures are off);
`svtav1enc` may wait for more pictures for ever and is not used; a decoder of pictures may
panic over a damaged file, so it is called where that can be caught, and `rav1d` (AVIF) is patched
to let it be caught: a damaged AVIF in any `<img>` had ended the page's process.

Tests: `cargo test -p kweb-codecs`; its examples `decode` (files, whole or damaged) and `encode`;
`kwebt/webcodecs.py` runs the pages `bg/wc*.html`, in windows and workers, against answers that
were looked through beside Firefox's, and with `kite` a round trip in a tab. `kwebt/wcabuse.py` does what
no page should (buffers that go away while they are read, absurd sizes, thousands of decoders), and
`kwebt/pixfuzz/` gives `ImageDecoder`'s side damaged pictures.
`kwebt/wcpages.py`
runs it as sites do, with mp4box.js, mp4-muxer, webm-muxer, Mediabunny and the W3C's samples
(kept in `target/kite-test/webcodecs-libs/`): films decoded to canvases in a worker, canvases
encoded, muxed and played in `<video>`. All of it comes out as in Chromium. What does not work:
encoding AAC and H.265 and decoding H.265 (nor in Firefox and Chromium on the
same machine), and two samples that want `MediaStreamTrackProcessor`, which only Chromium has.

### Files with odd headers

A file says itself how many channels, how many pictures a second and how large a picture it
has, and GStreamer's decoders believe it. A Vorbis file of 200 channels ended the page's process
(2026-12-26): above 64 channels `vorbisdec` goes on with a description it never filled in, at a
rate of 2³¹ and more it divides by zero, and a VP9 stream that calls its pictures 65536 wide
brings down `vavp9dec`. That is so in GStreamer 1.26, 1.28 and its development branch.

So kweb looks at what a stream says before a decoder sees it (`guard.rs` in `kweb-codecs`), in
the same way for `<video>` and `<audio>`, media source, `decodeAudioData` and WebCodecs: at the
description that comes with the stream, at Vorbis' own header, and at the size in each VP9
frame, which may change in mid-stream. Refused are more than 64 channels, more than 768 000
samples a second, a side of more than 16 384 or more than 134 million dots (AV1's sizes are left to its decoder,
which checks them itself). Those of rate and
side are Firefox's limits; Firefox plays Vorbis up to 255 channels, with a decoder of its
own. The page gets the error it gets of any damaged file.

`decodeAudioData` (`audio_decoder.rs` in servo-media-gstreamer) takes the first sound of any
file, also of a film, as Firefox does (it had refused files with pictures), up to 32 channels,
Firefox's limit too. Channels are told apart by their number; it had been by the place of their
loudspeaker, which sound without places has not, and that ended the process too. Errors
are `EncodingError`s in Firefox's words, where a page had seen GStreamer's own with paths of its
source. Sound of fewer than 100 samples a second is refused (Chromium wants 3000, Firefox
takes less): a small file that says one a second becomes gigabytes at the page's rate. One file may become 4 GB at most. And
At most eight files are decoded at once, on as many threads; the others wait
(`decode_in_turn`; it had been a thread and a pipeline for each call: 3000 of them, 4000 threads).
A file that only *lists* others (HLS, DASH, Smooth Streaming) has no sound: GStreamer's elements
for such would fetch what it names themselves, past the blocker, CORS and the proxy, and the page got the
sound of another server's file (`guard::choose`; in a page's sandbox there is no network, so
that was so only without processes). `<audio>` and `<video>` did the same, and there GStreamer
chooses its elements itself, so it has only those to choose from that kweb means to use
(`plugging.rs`): thirteen demuxers by name, none that opens an address, and of the sources of
addresses only kweb's own four, the others are taken out of the registry. An old way was left: a
QuickTime film of 100 bytes may say that it is elsewhere (`rmra`), and GstPlay goes there itself,
also to a file of the disk. kweb's own check for a wrong source ended the process at that, and
without processes the browser. It is a file that can't be played now, and so are the kinds that no
other browser plays (RealMedia, MXF, MIDI, IVF, DV, Y4M, and what only libav takes apart). hls.js
and dash.js use media sources and never needed any of it. `kwebt/medialists.py` tries 44 such
files with page processes (`1`) and without (`0`). And
GStreamer can lose a decoder's refusal (`multiqueue`, when the file ends at that moment), for
which the page's promise waited for ever; so if nothing is heard for half a second, the
pipeline's pads are asked whether one has given up.

`kwebt/oddmedia.py` puts 700 such files (`bg/oddmake.py`) through all four ways: 51 of 1760
answers had been the end of a process, now none is. What comes of each is kept beside Firefox's
and Chromium's answers.

*How long a file is* was not known when `loadedmetadata` came, in four loads of ten: GStreamer's
player tells of a medium first and asks for its length right after. The page saw a `duration` of
`Infinity`, as of a live stream, and nothing `seekable`, so a jump made at once was dropped
without a `seeked`. The length is now asked for before the page is told, except of a media
source, whose length is the page's to say (`player.rs`;
`bg/filelength1.html`, part of `oddmedia.py`).

*A video that goes while it is read.* One of those files, through a media source, blocked its
page for good now and then; every build before had it too. A page that lets go of a video while
a piece of it is taken apart, or fails, met races in the media source library and in how
GStreamer's player takes it (crates/kweb-mse, whose README says each): two threads that took two
locks in opposite order, a parser that went on after its source buffer was freed, a pad's task
that was let through again just as it was to stop, pads added to an element that had stopped. The
same task is what a jump waits for, so a jump while a player appends could stop a page as well.

One was GStreamer's own, in `GstPlay`, for any medium: it chooses among a medium's streams on the
thread that tells of them, for which it takes the pipeline's state lock, while its other thread
may hold that lock to stop the pipeline and wait for the first. Kite takes the lock before
GstPlay hears of the streams, and drops the news if the pipeline is being stopped
(servo-media-gstreamer, `collections.rs`). Another was the engine's, for plain files: a demuxer
that asks for another place in the file waits for the page's answer, and a page that has let go
of the video gives none. Nothing is asked any more then.

Players are freed one after another, so one that stood still kept all later ones, decoder and
all, until the graphics card's driver ended the page's process. A player that has not stopped
after two seconds is now left to a thread of its own and the next one is freed. GStreamer has at
least one more such place (`urisourcebin`, with a WebM file dropped just as its streams are
found), and there that one player stays until the page goes. `kwebt/msegone.py` lets go of videos, takes source buffers out and jumps, each time at
another moment.

After an append that failed, a page finds what Firefox and Chromium give it: the media source
closed if nothing could be read from the start, `InvalidStateError` from a further append, and
an error where an MP4 goes on with something that is no box (kweb had waited for its rest). A
broken picture is told of also while sound is being appended.

### Speeds, sound for a page's graph, types, and files that come to nothing

Faults that other work on media and a survey of popular websites had found (2026-12-26).

*A speed set at an awkward moment.* A video whose `playbackRate` was set right after `play()`
stood still at 0 now and then: with a WebM without an index in 23 of 40 loads, now in none of 40.
GStreamer's player (`GstPlay`) keeps one jump to do, and a new speed is one to it, to wherever
it thinks it is; so a speed took the place of a jump that hadn't been done yet, or of the start,
and in a file that can't be sought in it did nothing or stopped it. Place and speed are now told
together, on GstPlay's own thread, once it can do something with them (`bring_speed`,
`player.rs`); what can't be sought in gets an event that changes the speed from here on.
`preservesPitch` is in (it was missing): what keeps the pitch is GstPlay's `scaletempo`, which
is told nothing of the speed when a page doesn't want that. `kwebt/ratechange.py`: 26 ways to
set a speed (while it seeks or waits, several at once, `defaultPlaybackRate`, media source) with
seven files.

*Sound of a media element in a page's graph* (`createMediaElementSource`, visualisers,
equalisers) was taken for floating point whatever it was: a WAV was silent, Opus gave "not a
number", which silences a graph for good. All a player ever gave was kept as long as the graph
was, 1.3 GB an hour, and a graph that began later played it from the beginning. The player now
converts to what the graph takes, at the graph's rate and with up to six channels, and what
waits is a fifth of a second more than the last piece at most; what is older is dropped, as the
player's clock and the sound card's don't run alike. Volume, mute and speed come before the graph.
A video that was already playing when it got a graph was loaded anew (it stood still at its start,
`play()` was rejected, a media source was closed); its sound now changes its way between two pieces.
(`sound.rs` in servo-media-gstreamer; `kwebt/elementsound.py`.)

*Types* (`canPlayType`, `isTypeSupported`, `decodingInfo`) are answered as Firefox 162 does, of
which 326 were asked (`kwebt/mediatypes.py`; what GStreamer has no decoder for is still "no").
HLS and DASH are "no", and GStreamer's demuxers for them are taken out of the player's choice. The
survey had seen vimeo.com's player end with "Player error", and in the log one of those demuxers
giving up. With this build vimeo's player used its own script and a media source, and played
without the error; that the demuxer was the cause is likely, not proven.

*Autoplay and `preload`.* `preload="none"` had fetched everything all the same, unless script had
paused the video first, as many players do: then nothing was fetched, and it never played.
`autoplay` set on a video that had already loaded did nothing, so a page that sets it once the
video comes into view got a picture that stands still. As in Firefox now (`kwebt/autoplay.py`,
58 cases).

*What may play of itself* (2026-12-26). Servo let everything. As in Firefox now
(`servo-script/autoplay.rs`): until the user has clicked or typed in the page at the top of the
tab, or in any frame of it, the embedder says for the site what may (`Config::autoplay`): all,
only what is silent (muted, volume 0, or known to have no sound), or nothing; afterwards all
may, in frames too, until the page is left. An `AudioContext` is never silent. Always allowed
are a film opened by itself, extensions' pages, and pages that have the camera or the
microphone. What may not: `play()` is refused with `NotAllowedError`, `autoplay` does nothing,
an `AudioContext` stays suspended until `resume()`, or until something is started in it once it
may; what plays because it is muted is paused as it is turned up.
`navigator.getAutoplayPolicy()` tells the page. The console has Firefox's words for it.

A frame of another site is in another process, so Kite's process keeps which pages have been
used (`theirs::use_page`, with the frames around each page: `page_is_within`), from the clicks
and keys themselves as it hands them on: it is known before the page can have sent the frame a
message ("play" to YouTube's player), and no process can claim it. All pages around the frame
are activated by it too (`ScriptThreadMessage::UsedInAFrame`), as in the standard: Servo left
out those in other processes, so that a page told of the click by its frame could not go to full
screen, say. The page's menu, the small window and the desktop's media keys
(`__kwebMediaAction()`) count as the user too.

In Kite it is Settings → Browsing → Autoplay (`web.autoplay`: "silent" as it comes, "all",
"none"), with a choice per site (Site Settings, Page Info, and the site's popup in the address
bar, which lists it where something was blocked: `Event::AutoplayBlocked`); a choice made in a
private window is forgotten with it. QtWebEngine's tabs follow it as far as they can: it knows
only "all" and "what is muted", and doesn't hold Web Audio back. `kwebt/autoblock.py` (Firefox's
own answers, 69 cases: before a click and after, in frames, on the page gone to next),
`kwebt/autoplaykite.py` (in Kite, with QtWebEngine beside it), `kwebt/autoplaylook.py` (the
choice made in the popup, in Settings and in a private window).

*Files that come to nothing.* 45 of `oddmedia.py`'s answers were "nothing": no `error`, and the
page's `load` never came. A media source to which something was appended that is no media, and
that ends, now says so (`came_to_nothing`, kweb-mse), and one that ends with nothing in it has
the length 0. At a few plain files GStreamer itself stands still without a word (65535 channels, 4
billion samples a second; at some it went on asking itself for a format, at the cost of a whole
processor); if the file's end has left the source, nothing has moved for ten seconds and still
nothing is known of what is in it, that is an error now (`watch_for_nothing`, `player.rs`). A
server may take as long as it likes, and so may a key. `kwebt/mseempty.py`.

*A video drawn into a canvas* (ambient light around a player, face filters) had its colours
converted pixel by pixel in floating point, then multiplied by an alpha that is always 1: 8 of 10
instructions a page with a 1080p video used. In whole numbers, and eight pixels at a time where
the processor can, it is a twentieth of that (172 instructions a pixel, now 8.6, in an optimised
build; `to_pixels`, `video.rs`). A video that is only shown never went that way: its three planes
go to the graphics card as they are. Clearing GStreamer's memory (`clean_memory`) costs next to nothing,
as decoders use the same pictures again: it was measured and left as it is.
All ways out of a video (2d, ImageBitmap, WebGL, `toDataURL`) are held to the right colours by
`kwebt/videodraw.py`.

*How soon a file begins* (`reading.rs` in servo-media-gstreamer, `whole_file.rs` in
servo-media-player). GStreamer's elements go all over a file before they begin: `typefind` to
the end for tags and to the middle for MP3, `id3demux`, `qtdemux` and `matroskademux` to the
end. From a server without ranges each such jump was a request for the whole file from its
start: an MP4 in fragments or a WebM was fetched up to three times and began after 5 to 8 seconds
at 400 kB/s, a film of 42 MB was sent six times by a quick server. And from servers *with* ranges
files began after 2 to 4 seconds too, a film of 20 MB with its index at the end after 50. Firefox
needs 0.1 to 0.5. Now:

* What has come of a file that is sent only whole is kept (`WholeFile`, up to 64 MB of what the
  player may go back to), and a jump is served from it, or waits for the one answer that is on
  its way. Only what was let go is asked for anew.
* From such a server nobody goes to the end before the film has begun who can do without: the last
  128 bytes (tags, an MP4's `mfro`) read as zeros, and `matroskademux` is not told the length.
* The type is found out once, from the start, if that says it for sure; `parsebin` had looked
  again, in the middle and at the end.
* `downloadbuffer` forgets a jump it is asked for while it makes one of its own, back to what is
  missing, and who asked waited until the file had come up to there. Who reads waits for a moment now.
* A film plays when about a second of it is there (64 KB to 1 MB), not five seconds of download;
  each time it has to stop for more, twice as much is wanted, up to 10 MB (or five seconds of
  download, `downloadbuffer`'s own limit, which stays).
* Of a film in fragments `qtdemux` looks at the next fragment's start early, a megabyte ahead.
  `downloadbuffer` went there and back again. While the film plays, what comes within ten seconds
  is waited for; not in the three seconds after a jump of the film's, which goes where it wants.
* `downloadbuffer` counts what is there from who reads to where it *writes*: after a jump into a
  part that is there, while it loads another, that was nothing, and the film stood until the
  download came by (more than 9 seconds, now 0.1). What GstPlay hears is put right (`Reading::correct`).

The wanted amount is a property of `downloadbuffer`, which answers with a message at once. It must not be
set by who gets such a message on its way (a bus's sync handler): `urisourcebin` holds a
lock meanwhile that it takes again, and the film never went on after its first stop.

`kwebt/norange.py` holds ten files against Firefox: at 400 kB/s and at full speed without ranges,
and at 400 kB/s with them; how soon each plays, how often it is asked for, and jumps back and
ahead; how far films get in 25 seconds that need more than the line gives; and jumps to and fro
while a film is still coming (Firefox's answers are kept in `norange-firefox.json`; `FX=1` asks it again). Left: Ogg
needs its end for its length, so without ranges it begins when all has come, in Firefox at once.

*A film that doesn't say how long it is* (a WebM as `MediaRecorder` writes it) from a server without ranges:
GStreamer's guess from what has come was told as its length, so a film of 20 seconds was one of 0.8, had
`ended` and couldn't be gone about in. Its length is `Infinity` until the file is there whole
(`Reading::length`), then that of what came, and it can be gone about in as far as it was read.
`kwebt/nolength.py` (`bg/nolength.html`).

## Protected media (EME)

Encrypted Media Extensions as Firefox has them (2026-12-22): the same
names, in pages that are no secure context too, with Firefox's own `MediaKeys.keySystem`,
`MediaKeySession.error` and `MediaKeyError`, and its answers and words for what it refuses
(`kwebt/emeref/firefox-ck1.json`, recorded from Firefox 162). Two key systems: **Clear
Key** (`org.w3.clearkey`), which every browser has, the keys in the page's own JSON; and
**Widevine** (`com.widevine.alpha`), what streaming sites use, with a decryption module
(CDM) that is on the machine (below). Without one, or with Settings → Web Engine → "Play
video protected by Widevine (DRM)" off, Widevine is refused as Firefox refuses it when switched
off ("Widevine EME disabled").

- **The API:** `navigator.requestMediaKeySystemAccess` gives the first configuration offered
  that can be played (types and codecs as `canPlayType` answers them; no robustness, no
  distinctive identifier, temporary sessions only). `MediaKeys.createSession`,
  `generateRequest` with "cenc" (the `pssh` boxes of the "common" system), "keyids" or
  "webm" init data, the license request as a `message`, `update` with a JSON Web Key set,
  `keyStatuses` and `keystatuseschange`, `close` and `closed`. The promise of a step is
  settled a task before its event, in Firefox's order. Kite's `kweb-eme` has the logic, the
  page's objects are servo-script's `dom/eme/`.
- **`navigator.mediaCapabilities.decodingInfo`** with a `keySystemConfiguration` asks the
  key system as `requestMediaKeySystemAccess` does and gives its `keySystemAccess`, or says
  "not supported" (players such as Shaka ask this way first); without one, `null`. As Firefox
  answers (`kwebt/emeref/firefox-dinfo.json`).
- **`encrypted`:** a media element reads the boxes of what it fetches, and of what is
  appended to each of its source buffers, and tells each init segment's `pssh` boxes once
  ("cenc"), and of WebM each key id of its tracks (`ContentEncKeyID`, "webm"), as Firefox.
- **Playing:** the element tells its player its `MediaKeys`; GStreamer's demuxer marks the
  encrypted streams of an MP4 in pieces (Common Encryption, "cenc" and "cbcs"), and
  `parsebin` puts kweb's decryptor after it (`kwebdecrypt`, kweb-mse's
  `src/decryptor.rs`), which finds its pipeline's player and the key of each sample, or
  waits for it (`waitingforkey`, once for all the player's streams). In a media source the
  samples stay encrypted until they are played: its own demuxer is kept from putting a
  decryptor in. Files and media sources both play, where Firefox takes protected media
  through a media source only.
- **Differences from Firefox:** of a file (which Firefox does not take) `loadedmetadata`
  comes once the first frame is decrypted, not before the key (through a media source it comes
  with the header, as in Firefox); a `MediaKeys` bound to another element
  is refused with Servo's sentence for a `QuotaExceededError`.
- **What is protected stays so** (since 2026-12-26, as in Firefox; Chromium lets Clear Key's be
  read): the pictures of a video with `MediaKeys` are not drawn into a canvas, nor made into a bitmap,
  a `VideoFrame` or a texture, and its sound does not go into Web Audio. What played with keys
  remains protected when they are taken away. (Tests look at the picture all the same, in a debug
  build with `KWEB_READ_PROTECTED=1`.)
- **Widevine:** Google's CDM (`libwidevinecdm.so`) may not come with Kite. kweb uses the
  newest one that Chromium, Chrome or Firefox downloaded for itself (`~/.config/chromium/
  WidevineCdm`, `~/.config/google-chrome/WidevineCdm`, `/opt/google/chrome/WidevineCdm`,
  Firefox profiles' `gmp-widevinecdm`; `KWEB_WIDEVINE` names one), where QtWebEngine borrows
  one too, or the one Kite downloaded (below). kweb hosts it as Chromium does (its interface version 10, Chromium's header in
  `crates/kweb-eme/cdm/`, `host.cpp`), on a thread of its own that has every instance (one a
  `MediaKeys`) and their timers (`kweb_eme::widevine`). Sessions are the CDM's: its licence
  requests go to the page, which sends them to its licence server, and the answers back. The
  CDM decrypts sound for kweb's decoders; video it decrypts and decodes itself, as in Chromium
  and Firefox (2026-12-23): a licence may ask for that (`SW_SECURE_DECODE`), and a CDM that is
  asked only to decrypt then calls the key an "internal-error". `kwebvideodecrypt`
  (`kweb-mse/src/cdm_video.rs`) comes before `kwebdecrypt` for the codecs a CDM decodes: it
  holds the stream back until the page has given its player keys, then hands out pictures
  (Widevine), or the decrypted stream for GStreamer's decoders (Clear Key, or a codec the CDM
  will not have, H.265 say). H.264 gets start codes and its parameter sets before key frames,
  as Chromium gives it, what is encrypted moving along (`kweb_eme::h264`, which also reads
  the shape of a point and the colours). There is no decoding by the graphics card for such
  video, as in the other browsers on Linux; the CDM has one video decoder a `MediaKeys`.
  No distinctive identifier; persistent state where the page's configuration requires it
  (`persistentState: "required"`, as some services ask), the CDM's files kept in the site's
  folder of the profile (`widevine/`, beside the origin private file system's, and cleared
  with the site's data; in a private window in memory); temporary sessions only; robustness
  of software (`SW_SECURE_CRYPTO`, `SW_SECURE_DECODE`). `getStatusForPolicy` is the CDM's
  answer: kweb tells it of no protected output, as Chromium on Linux does, so a key that needs
  HDCP is "output-restricted" and a service is to choose a lower resolution. Played with Shaka Player and Google's demo
  streams and test licence proxy, in a Kite tab too: WebM (VP9) and MP4 (H.264, CENC).
  The CDM is loaded with a page's first Widevine `MediaKeys`, not when a page only asks
  whether there is Widevine (as sites and scripts that tell browsers apart do: Chromium and
  Firefox answer that from its manifest too). It is loaded into the page's process (Chromium and
  Firefox give it a process of its own),
  and kweb does not prove to it what kweb is (no "verified media path", which Firefox on
  Linux has neither): services that ask for that, or for hardware security, may refuse it or
  give lower resolutions. Prime Video plays, with subtitles, in the Flatpak too (tried
  2026-12-23, Kite 1.1.10); no other streaming service was tried yet.
- **Getting Widevine** (2026-12-22; the Flatpak sees no other browser's folders, and
  a computer may have no other browser): where there is none, Kite offers to download it from
  Google, as Firefox and Chromium do for themselves, but never without being told to. A page
  that is refused Widevine only because there is none (its configuration could be played else;
  not when the setting is off) makes a bar in its tab: "… asks for Widevine", with
  "Download…", "Not Now" (for that site until Kite closes) and "Never Ask"
  (`engine.offerWidevine`). The page has its answer before that ("no"): scripts that only ask
  to tell browsers apart are not to wait for a person. "Download…" opens a dialog with what it
  is, its size and Google's terms; only its button downloads. Then the bar shows how far it is,
  and offers to load the page again. A frame makes the bar only if the page lets it play
  protected media (`allow="encrypted-media"`, which players in frames have, as Chromium wants
  it): the frames of adverts and of checks for robots ask for Widevine too. Settings →
  Web Engine shows whose there is, downloads, updates and removes Kite's own. A child's profile whose
  settings are locked is offered nothing.
  Which file it is, is fixed in Kite (`crates/kite-core/src/widevine.json`: version, Google's
  addresses, size, SHA-512), taken over from the list Firefox ships with
  `packaging/update-widevine.py`, to be run before a release; another file than that is thrown
  away. It is kept in Kite's data folder for all profiles (`widevine/<version>/`); kweb has it
  at once, QtWebEngine from Kite's next start (`--widevine-path`, where it finds none itself).
  There is one for x86-64 only. Kite has no licence agreement with Google, whose terms ask for
  one: the dialog shows them. `kite_core::widevine`, `crates/kite/src/widevine.rs`,
  `qml/WidevineBar.qml`, `qml/WidevineDialog.qml`; servo-script's `protected_media.rs`.
- **Found on the way** (Shaka Player, as many sites use it): a media source named in a
  `<source>` element was not taken, only in `src`; a `<source type="">` was taken for a type
  that cannot play (Firefox ignores an empty one); the Media Source library refused every
  `appendWindowStart` (its test was turned round, `crates/kweb-mse/README.md`). And WebM's
  own encryption (`application/x-webm-enc`) is decrypted too.
- **Test media:** `kwebt/emeref/cencpack.py` encrypts an MP4 in pieces as a packager does
  (ffmpeg's own encryption counts every piece's samples so far in each, which GStreamer
  refuses); `kwebt/emeref/webmenc.py` encrypts a WebM its own way (a signal byte and an IV
  before each frame, `ContentEncodings`); `site/eme/` has a clip as cenc, cbcs and WebM with
  its key in `clearkey1.html`. Firefox plays them all through a media source, with the same
  events as kweb (which plays them from files too).
  `kwebt/clearkey.py` (the API against Firefox's answers, four ways of playing),
  `kwebt/widevine.py` (with the machine's CDM, offline: a session and its licence request;
  `--online`: Google's demo streams through `site/eme/shaka1.html`), `kwebt/cdmvideo.py`
  (online: Google's films whose licence has the CDM decode, H.264, cbcs, VP9 and AV1; jumps,
  other qualities, a jump while paused), `kwebt/eme.py` (in Kite:
  the key systems a tab offers, a Clear Key video, the setting; `--online`: a Widevine one),
  `kwebt/widevineget.py` (in Kite: which pages make the bar, its buttons, the dialog, the
  settings; `--online`: the download itself), `kwebt/widevineown.py` (both engines with the
  copy in Kite's own folder; also in the Flatpak, with `KT_KITE=$PWD/flatkite.sh`).
  `crates/kweb-eme/examples/wvprobe.rs` asks the CDM for a session without a page.

## Developer tools

A tab kweb shows has developer tools of Kite's own, in the place Chromium's have for
QtWebEngine's pages: F12, Ctrl+Shift+I, the menu, and "Inspect Element" in the page's
menu; docked at the right or the bottom, or in a window (`qml/KwebDevTools.qml` and
the `KwebDev….qml` files beside it; `WebTab.qml` shows them instead of Chromium's
while kweb shows the tab). Chromium's tools are only made while QtWebEngine shows the
tab, so opening the tools on a kweb page doesn't start QtWebEngine. In the Elements
tree a long tag or text wraps, at spaces or else anywhere, and its row grows
(`kwebt/dev/d40.py`).

An attribute's value is shown and edited between the quotation marks that are not in it
(`data-state='{"open":true}'`), and an `&` is written out only where it would be read as a
character; before 2026-12-21 every `"` in a value was `&quot;`, and the JSON of a
data attribute could not be read, let alone changed. A double click edits the row in its place,
wrapped as it is, with the word under the pointer selected; on the text an element holds, that
text. Enter is done (with Shift a new line), Escape leaves it as it was; F2 or Enter on a row
puts the caret before the tag's end. "Edit as HTML…" writes the element the same way, coloured,
and what it writes reads back as the page has it (`kwebt/devnodes.py`).

Beside the tree, the element's styles, its box and its computed style are one pane
that scrolls (2026-12-08; they were three tabs), and every value in it can be
rewritten, shown in the page at once: a declaration of a rule or of the element's
own style, a side of the margin, border or padding (a bare number is pixels), and
any computed property (a click anywhere on its row). A box or computed value is set
on the element's own style, and as `!important` where a stronger rule would still win
(the page script's `setComputed`); if it still has no effect there, the pane says
what it computes to. While the computed list is filtered its heading stays at the
top, a property of that very name first. `kwebt/dev/d41.py`.

JSON is laid out by its text (`sourcepretty.js`, `json`), in Network and in Storage: read and
written again, as it was until 2026-12-31, a long number came out rounded, and Storage wrote it
back so.

In the console, `console.info` lines are light blue with an "i" in the gutter and
`console.debug` lines yellow with a bug (drawn by Kite: icon themes' "report bug" is a
sad face); `console.log` is plain, and goes with Info in the Levels filter
(`kwebt/dev/d42.py`). `console.table` is a table across the console's width (Servo
hands it on as data, `ConsoleTable::to_json`, where it drew one in text): a heading
row, the rows on alternating grounds, narrow columns as wide as they need and wide
ones sharing the rest (their cells wrapping), strings without their quotes as in
Firefox, and a click on a heading sorts by it (`kwebt/dev/d43.py`).

What the network part knows beyond a request's start it has from the engine's network
code, which tells it while the tools are open and at no other time
(`KwebView.watchNetwork`, `networkEvent`, `networkContent`; `kweb::View::watch_network`;
`kweb_observer` in Servo's net crate): the headers sent and received, the status,
when the request was sent, when the head of the answer came and when it ended, and
the answer's content, of which the first 4 MiB are kept (96 MiB in all for a tab,
the oldest go first). An answer from the HTTP cache is told of too, with the
cache's copy. Limits: looking up the name and connecting are not timed apart (the
HTTP client does not say), so they are part of "waiting"; there is no call stack for
what asked (the initiator part has the kind of request, the page's own word for what
started it, and the referrer); what was asked before the tools were open is known
only by the page's timings, as is a page kept whole for Back when it is shown again; request
bodies are not shown. `kwebt/netpanel.py`
drives it on `site/net1.html`.

They have one bar: the element picker, their six parts (Elements, Console, Network, Storage,
Sources, Performance) as buttons with an icon and
a name, and at the right where they are docked and the button that closes them
(Chromium's tools keep the bar with the title "Developer Tools" for those, as they
bring their own tabs). The parts have their names while there is room; docked at the
side there mostly is not, and then the part that is shown has its name and the
others their icons alone, with the names as tooltips. `kwebt/devbar.py` takes
pictures of it, in an icon theme of choice.

| | |
|---|---|
| Console | The page's console lines (the latest 200 from before the tools were opened too), by level, with a filter. Beside each the time it was written, to the millisecond, taken on the thread that wrote it (a worker's line can be long on its way); on hovering, how long after the line above, in microseconds. While the times show, the same line again is a line of its own instead of a count; the clock button hides them (`devtools.consoleTimes`). A line to evaluate code in the page: Enter runs, Shift+Enter is a new line, Up and Down go through what was run. Names are completed as they are typed (2026-12-08): the page's global, and after a dot what the chain before it leads to (`document.body.st`), the page's and the console's own `let` and `const` too, a literal's kind (`"abc".`, `[1, 2].`, `1.5.`, `/x/g.`), and names declared earlier in the code being typed, their names read from what they are set to (`let p = {x: 1}` gives `p.x`; `new Map()`, a string, `document.body`), in a list above the line with the chosen name's rest dimmed after the cursor; Tab, Enter or Right takes it, Up and Down choose, Escape closes, Ctrl+Space or Tab asks for the list. The chain is followed through properties and the browser's own getters (`document.body`), never through a getter of the page's or a call; `consolecomplete.js` reads what is typed, the tools' script lists the names. What comes back can be opened: objects, arrays, maps, prototypes, getters, DOM nodes. A promise says what became of it. Each line says where it was written (2026-12-15): the file, line and column of the script that logged it, or of an uncaught error with its stack ("Uncaught TypeError: …"), as a link that opens Sources at that line; the engine hands the place on with the line (`Event::Console`). Where the script has a source map (`//# sourceMappingURL`, or the `SourceMap` header), places and stack frames are of the original files (`qml/sourcemap.js`, v3 and index maps, tested with node). The right button copies a line, its place, the value, or all lines, everywhere in the tools (`KwebDevCopyMenu.qml`). |
| Elements | The DOM as a tree that follows the page, with shadow trees and the documents of frames of the page's own site. For the chosen node: the style rules that apply (switch off, change, add), the computed style, the box. The pointer on a row shows the node's box in the page; the picker chooses a node by a click in the page. A row's tag, text or whole markup can be rewritten, a node deleted, found by selector or text. The addresses in a row are links (2026-12-29): Ctrl+click or the middle button opens one in a new tab, and the right button's menu has "Open Link in New Tab" and "Copy Link Address"; what the page's own menu would not open (a website's link to a local file, a script) isn't opened here either. The pointer on the address of a picture shows it small (until then not when it came straight from another row's address, whose "nothing here" arrived last); no other address is fetched before it is opened (`nodelinks.js`, `kwebt/dev/d59.py`). Fonts (2026-12-15, as Firefox's font viewer): the faces the element's text is drawn with, as the engine drew it, fallbacks included (layout keeps each text's font and lists them for the tools: `__kwebUsedFonts`), each shown in itself (a web font in the characters it has; one of icons alone in some of its own), with its names, where it is from (a system file, a web address), the weight, style and sizes it is drawn at, how many characters it drew and its variation axes; the page's faces on demand. Sliders and fields for size, line height, spacing, weight, width, italic and the font's own axes change the element as they move (`KwebDevFonts.qml`). |
| Network | The page's requests: address, method, what for, the answer's status, how long it took, and a timeline (each request's bar from when it started, with the moments the page's DOM was ready and the page had loaded as lines). Filter by address and by any number of kinds. A chosen request opens beside the list with its parts: headers both ways, a preview, the response, what asked for it, and the timing of its steps. The preview (2026-12-08) shows a picture as a picture (SVG too), JSON as a tree to open and close (a small answer open throughout, a large one at the top; Open All, Close All, Copy Value and Copy Path on a value; JSON lines and Google's `)]}'` guard understood), form data as fields, and other text laid out and coloured. The response is the text as it came, with its lines numbered and coloured by KDE's syntax highlighting (`KwebDevCode.qml`, shared with Sources), and "Pretty print" lays it out (JSON, HTML, XML, CSS, JavaScript; on by itself for what came minified or on one line). Markup is laid out by `sourcepretty.js`'s `markup`: an element a line, a little text kept inline, scripts and style sheets inside laid out, `pre` as it came. A click on a column's name sorts by it (up, down, then back to the order the requests came in; the timeline by start), and a column's left edge is dragged to widen it; the widths are kept (`devtools.netColumns`, 2026-12-15). |
| Storage | localStorage, sessionStorage and the cookies scripts can see, in a sidebar by kind and name (2026-12-08; they were tabs of rows): the one chosen in the middle, its value in an editor (JSON indented, saved back as compactly as it came), saved with a button or Ctrl+S, reverted or deleted; a cookie kept for the session or until a date (at most 400 days, as browsers keep them). Add and remove all by kind. `kwebt/dev/d44.py`. |
| Sources | The page's markup as it is now, its scripts and style sheets, in a sidebar by kind (Page, Script, Style) and name (2026-12-08; they were a drop-down list): the one chosen in the middle, its lines numbered, coloured by KDE's syntax highlighting (`KwebDevHighlight.qml`, loaded on its own: without the module the text is plain), and laid out where it came minified ("Pretty print": scripts and style sheets by `qml/sourcepretty.js`, tested with node; the markup by the page's tree). `kwebt/dev/d45.py`. Long code is shown in blocks of 250 lines, made and coloured as they come into sight (`KwebDevCode.qml`), so a minified script of a megabyte, laid out, is coloured throughout (2026-12-15). Under "Original" the files a script's source map names, from the map's own text or fetched by their address. |
| Performance | How much this tab takes, once a second while the part is shown, each with its last minute as a small graph (2026-12-12): the processor time of the tab's script thread, which runs its scripts, styling and layout, in per cent of one core; the JavaScript memory of the page (its window's zone: the collector's objects, what they hold in malloc such as arrays' contents, and compiled code), with that of all documents on its script thread beside it; and the pictures of the page painted a second, none while nothing changes. Below: the page's elements, frames and what it has loaded, and the processor use and memory of Kite with all its page processes. With a process for each site there are also the memory of the page's process, which is that of all the site's pages, and the number of processes. A tab's share of the processor is its script thread's: the tools' script asks the engine for the thread's id (`__kwebPerformance`, a function of the tools' world), and Kite reads that thread's time from /proc (`devstats.rs`, only for threads of its own and of its page processes). Pages of a site in several tabs share a script thread and its time; the part says how many documents do. Not counted for the tab: its workers, decoded pictures, and the painting and styling helpers all tabs share. `kwebt/dev/d55.py` takes pictures of it on an animated page and an idle one. |
| Rulers and grids | A button of the tools' bar, for checking a layout (2026-12-08): rulers along the top and the left in the page's CSS pixels, which go with the page as it scrolls and zooms and mark where the pointer is; a column grid (Bootstrap 5's 12 columns in the container of each breakpoint, Material Design's 4 · 8 · 12 columns, the 960 Grid's 12 or 16, Tailwind's 12 columns in its two usual frames (since 2026-12-16: `container`, as wide as the breakpoint, with `gap-4`; `max-w-7xl` with `px-4 sm:px-6 lg:px-8` and `gap-8`, Tailwind UI's), or one's own: columns, gutter, margin, widest); a square grid (8 to 100 px, every 80 or 100 px stronger); baseline rows (4 to 24 px); in one of five colours. A line at the bottom says what is drawn ("Bootstrap · container 1140 · 12 × 71 · gutter 24") and where the pointer is. Guides are dragged out of the rulers (down from the top one for a line across, right from the left one for an upright line), dragged again to move them and back onto the ruler to take them away; each says its x or y, goes with the page as it scrolls, and comes to rest on whole pixels, or on a line of a grid that is shown when one is within 5 px on the screen (the square grid's, the baseline rows', the columns' sides). They are this tab's while the tools are open ("Clear Guides" in the menu). Drawn by the tools over the page's picture (`KwebDevGuides.qml`), so the page has no part in it and the pointer goes through, but for the rulers and a strip of 7 px along each guide; the geometry is `designgrid.js` (unit tests). What is on is a setting (`devtools.rulers`, `devtools.columns`, …): the same in every tab, kept from one time to the next, shown while the tools are open. |
| Measuring | A button of the tools' bar (2026-12-15, as PixelSnap measures on a Mac): what is drawn is measured, in CSS pixels. The pointer shows lines to where the colour around it ends, left, right, up and down, and the width and height between those edges; a box dragged shrinks, when let go, to what is drawn inside it; a click on an element and the pointer on another shows the space between their boxes (from edge to edge where one is in the other). The edges are found in a picture of the page's view taken when measuring starts and again after a scroll (`cpp/pixeledges.cpp`, `KwebDevMeasure.qml`); while it is on the page gets no clicks or hovering. Escape clears, and then ends it. |
| Device sizes | A button of the tools' bar, for seeing how a layout answers to a device (2026-12-08): the page's view is given a device's size, so the page's width and height, its media queries and its layout are the device's for real, with the device's pixel ratio (`devicePixelRatio`, `srcset`, resolution queries: `KwebView.pixelRatio`) and screen (`screen.width`, `outerWidth`: `KwebView.emulatedScreen`). A bar above the page has the devices (phones, tablets, computers: `devicesizes.js`), the width and height to type, a button that turns it on its side, and the pixel ratio; handles at the page's right and lower edges and their corner drag it to any size ("Responsive"). A page larger than the tab is shown smaller, never larger ("Shown at 71 %"): the picture is scaled, the page's own pixels are not. The size last used is a setting (`devtools.deviceSize`); the mode is the tab's, while its tools are open. A device also has its user agent and its touch screen (the bar's "UA" list and touch button; a device from the list brings its own): the user agent is the device's own browser's (Safari on an iPhone or iPad, Chrome on Android, their versions reckoned from the date), sent with the page's requests and shown by `navigator.userAgent`; with a touch screen the left mouse button is a finger (touch events, a drag pans as a finger does, a tap is a click, the pointer alone is nothing), `navigator.maxTouchPoints` is 5, and `pointer` is `coarse` and `hover` `none` for the page's media queries (`KwebView.deviceUserAgent`, `touchScreen`; `net_traits::user_agents::set_device` in the patches). Both are taken up by a page as it loads, so the page is loaded again when either changes, entering and leaving the device sizes too. What a device's user agent does not change: the rest of `navigator` (`platform`, `vendor`), and how the connection itself looks, which stay kweb's. |

How they work: a script (`src/js/kweb_devtools.js`) is put into world 2 of the
document when the tools open, and into each document after; never while they are
closed, and closing them takes it out. The tools call its functions with
`runJavaScript` and hear from it through `worldMessage`. The console's code runs in
the page's own world as it stands (`runFormatted`: a page's policy against `eval`
doesn't matter, and its top-level `let` and `const` are in reach); the script
describes the outcome. Nothing is added to the page's DOM: the box around a node is
drawn by Kite over the page's picture. What a page can notice is the picker's
listeners while it is on, and the DOM observer. While the tools are closed, the only
cost is the last 200 console lines of the page, kept as text (`KwebPage.consoleLines`).

Checked with the drivers in `target/kite-test/kwebt/dev` (`run.py d1` … `d18`).

Limits, most of them the engine's:

- The network list doesn't time looking up a name and connecting apart from waiting, has
  no call stack for what asked, and doesn't show request bodies (see above). That a
  blocked request is marked as such was not checked.
- The page's console lines are text: an object a page logs can't be opened.
- Style rules are found by asking the page's style sheets: not the engine's own sheet,
  not what is inherited, not rules for `::before` and the like, no line numbers, and
  another site's sheet only where the page may read it.
- Cookies: only those scripts can see, by name and value.
- Frames of other sites and closed shadow trees are out of reach.
- The console has no `$0` and no top-level `await`.
- No script debugger, no profiler, no memory tools.
- Closing the tools forgets what they showed.
- Not tried: a dark theme, split view, pages much larger than 1700 elements.

## Speed

Speedometer 3.1 (browserbench.org), measured on 2026-12-02 with kweb's `shot` at
1280×900, three iterations, medians of what it says:

| Build | Score |
|---|---|
| kweb, release build, before the two fixes named above | 10.2 |
| kweb, release build | 11.1 |
| kweb, debug build (what `target/debug/kite` is), before the fixes | 7.0 |
| Kite with QtWebEngine (`docs/performance.md`) | 25.8 |

- A debug build is not for measuring: Servo's crates are optimized in it but keep
  their debug assertions, and one of them (that DOM objects are touched on the script
  thread only) was 44 % of the script thread's time while a page built DOM.
- The JavaScript engine is the same optimized one in both builds, with its compilers.
  In the tests the page's own script is a few per cent of the time; the rest is the
  engine making DOM nodes, styling and laying out.
- The jQuery test stood out: 1.5 s an iteration where the others take 30 to 500 ms. It
  writes its whole list anew with `innerHTML` at every change and then calls `focus()`
  on its text field. With the fixes it takes 0.7 s. What is left there is the making
  and unmaking of nodes: each to-do is seven nodes of the page and a text field's
  inner tree, each node with its object for scripts; about two microseconds a node.
- How it was looked into: `target/kite-test/perf` (perf with a build that keeps frame
  pointers, `--target-dir target/profiling`), with the stacks folded by function.

Measured again on 2026-12-03, with each test's time beside QtWebEngine's (Kite on the
test display, where QtWebEngine scores 20.6): kweb in release went from 10.9 to 12.4.
What was done, where the profile showed it:

| Test | Before | After | QtWebEngine | What it was |
|---|---|---|---|---|
| React-Stockcharts-SVG | 577 ms | 139 ms | 102 ms | Every `getBoundingClientRect()` laid the page out, and that serialized the whole chart's `<svg>` to draw it: 66 % of the time. An `<svg>`'s picture is now made at the rendering update only; a reflow for a query uses the attributes for the box's size, which is all it needs. |
| Charts-observable-plot | 181 ms | 112 ms | 52 ms | The copy of an `<svg>` given to the renderer had some 30 declarations written on every element. Now a child has only those that differ from its parent's (the renderer passes the rest down), or those its own markup sets; it is a fraction of the size, and so is the time to make it, to parse its style back, to encode it and for the renderer to read it. `kwebt/svginherit.py` checks inheritance in such a copy (`site/svginherit1.html`). |
| TodoMVC-jQuery | 724 ms | 655 ms | 133 ms | Walking a tree took and gave up a root (the record that keeps an object alive for the garbage collector) for every ancestor at every step; now only the node that comes next. A text field built its inner tree also in the document that `innerHTML` parses into, which is never drawn. Every mutation looked its window up by the JavaScript object's global, now by the node's document. |

A fragment (`innerHTML`, `outerHTML`, `insertAdjacentHTML`, `createContextualFragment`)
is parsed with its root kept out of the document the parser works in, so nothing in it
is connected while it is parsed: no style bookkeeping, connection steps or (for an
input) validity and inner tree for a document that is never shown. `kwebt/fragment.py`
checks 20 cases against QtWebEngine's results (`site/fragment1.html`). The time it saves
is small, about 1 % of the jQuery test: the cost of fragment parsing is the parsing
itself (making elements, about a quarter; inserting each into its parent, another
quarter; attributes), not the separate document (making it and moving the nodes out
were 5 %).

Then all twenty tests were profiled. What came of it:

- A text field's inner tree is made when layout first gives the field a box: a field
  that is not shown (the hidden edit field of every item of a to-do list) never makes
  it. Layout says which fields want one, script makes them and lays out once more
  before anything is drawn or measured, so a field measured right after it is
  inserted is as high as ever. jQuery test about 628 → 590 ms. `kwebt/lazyfield.py`
  (`site/lazyfield1.html`).
- The font a font group gives a character is remembered, by the character: text is
  laid out a character at a time, and each asked every family and `unicode-range`
  subset anew. That was a third of making the boxes of the rich text editor's text
  again (TipTap); the test as a whole is within its noise.
- Canvas colours that come out absolute are remembered by their text (Chart.js sets
  the same few strings for every shape): that test 69 → 64 ms.
- Measured and found to give nothing here: marking the stack roots' bookkeeping
  `#[inline]`, and thin link-time optimization for the release build.
- What the profiles show for the rest, none of it one fault: layout queries
  (`getBoundingClientRect()`, `offsetParent`) that lay out and build the stacking
  context tree (the news sites, Perf-Dashboard); `focus()` asking for styles (Svelte,
  Vue, Web Components); and in the rich text editor, Servo rebuilding the boxes of
  everything from the nearest independent formatting context at each edit, shaping
  all its text again.

Then the layout queries. `getBoundingClientRect()`, `getClientRects()` and
`offsetParent` no longer make their layout build the stacking context tree (the display
list's side of layout, which knows the transforms and scroll offsets of the spaces boxes
are in). When nothing around the element is transformed, sticky, clipped by a polygon,
collapsed or skipping its contents, and no scroll container around it is scrolled, the
box is where its place in the fragment tree says, moved only by the scrolling of the
viewport; otherwise the query builds the tree. In full runs, old against new: the news
site tests about 11 % faster, Perf-Dashboard a little; the total score within its noise.
`KWEB_CHECK_QUERIES=1` answers every such query both ways and prints where they differ;
`kwebt/queryrects.py` (`site/queryrects1.html`) runs that over the hard cases.

`focus()` and the focus fixup of each rendering update ask for an element's style, which
lays the page out. Measured: the fixup's share is the frame's layout, done there instead
of a moment later; a `focus()` that only restyled would save at most about 5 % of the
tests that focus often, and needs layout to keep its damage across reflows. Not done.

A sixth round (2026-12-04) measured what Speedometer times: `KWEB_MARKS=1` prints each
`performance.mark()` with the monotonic clock, so a `perf` recording made with that
clock can be cut to the steps Speedometer measures (the page loads and the runner are
left out). Against QtWebEngine (21.4 on this machine), and what was done:

- `innerHTML`, `outerHTML`, `insertAdjacentHTML` and `DOMParser` read plain markup on a
  fast path (`servoparser/fast_fragment.rs`), as Blink has one: a set of elements whose
  "in body" rules come down to "insert it here", plain attributes and the common
  character references. The rest, or anything that would close or reopen an element,
  goes to the parser untouched. Elements are made by the parser's own
  `create_element_for_token` in the target document, with no throwaway document.
  `DOMParser` lets the parser make the document of an empty string (`html`, `head`,
  `body`, quirks mode, as the markup would) and the fast path fills the body.
  `kwebt/fastfrag.py` compares 54 samples with the parser's result. jQuery 545 → 397
  ms, ES5 122 → 102, ES6-Webpack 187 → 145, Backbone 65 → 55.
- An input out of the document validates when it is inserted or its validity is asked
  for, not for each attribute the parser sets and not when it is removed (checked
  against QtWebEngine in `site/validity1.html`). A form control without a `form`
  attribute reads none.
- The font a font group gives a plain ASCII character (all but digits, `#` and `*`) is
  kept in a table without a lock: hashing, locking and the emoji property of each
  character were most of choosing its font. TipTap about 119 → 104 ms.
- The pictures of inline SVG: each element's style is written on the copy under a
  plain name (setting `style` parsed it for nothing), the same drawing gives its
  `data:` URL from a cache, and the declarations are compared with the parent's
  without hash maps (each parent's read once, looked up in their order). The stack roots: dropping a `Vec` of roots front to back took time
  in the square of its length; `unroot` now looks next to the last removal first.
  observable-plot 125 → 95 ms, React-Stockcharts 146 → 127.
- `transition: all` made every animatable property into two animation values and
  compared them for each element restyled: a property whose style struct is equal in
  the old and new style (compared once per struct) starts nothing and is skipped unless
  a transition of it runs (`kwebt/transall.py`, as QtWebEngine). A third of the news
  sites' style time.
- `getRootNode()` of a node out of the document (asked for each node `innerHTML`
  inserts) walks its ancestors unrooted; an element without a `nonce` attribute is not
  given the global and its CSP list when it is inserted.
- Style and layout use a quarter of the processors, 3 to 6, where Servo used 3 (6 here:
  about 3 % in full runs, two pairs).
- Measured and not done: shaping a word at a time (TipTap got slower: its text is
  mostly new, as nearly all its shaping is); a larger heap before collecting
  (`KWEB_GC`): jQuery collects five times in five iterations, 50 ms each, most of it
  finalizing DOM objects, and a larger threshold saves about 4 % at the cost of
  memory.

The display list is culled (2026-12-04, `display_list/cull.rs`): it is made of what can
be seen and a margin of a viewport's size around it, not of the whole page. Each node
of the scroll tree gets the area of it that is near the viewport: in a box that scrolls,
what of the outer area is in its scrollport, with the margin, moved by its scroll; under
a flat transform, what the transform takes that area to; under a sticky box or a 3D
transform nothing is culled. A box is passed over, with all in it that is not a
stacking context of its own, when the area that holds it and everything in it (the hit
test's, `bounds_for_hit_test`), made larger by the farthest any box of the document
paints out of itself (shadows, outlines, filters, border images, and the font size for
glyphs), does not meet that area. That farthest reach is found while the stacking
context tree is built; a style repaired without a new layout that reaches farther has
the tree made anew. When a scroll, by the user or by script, moves a box more than half
the margin from where it was when the list was made, a new list is made. The CSS images
of a box left out are asked for all the same, once, so they load with the page. Not
during a view transition. `KWEB_NO_CULL=1` turns it off. `kwebt/cull.py` draws
`site/cull1.html` and `site/cull2.html` scrolled by script in 16 ways with and without
culling and compares the pictures; `kwebt/cullwheel.py` does the same in Kite with the
wheel. TipTap 92 → 72 ms, Lit-Complex 42 → 37, Svelte-Complex 7 % less, the other
Complex-DOM tests 2 %. Full runs, alternating: 14.9 and 15.1 against 14.3 and 14.6
(TipTap 70 against 88).

Two other ideas were measured and not done. A text field's inner tree made only when
layout first needs it: since the field no longer makes it in the parsing document, what
it would save is about 4.5 % of the jQuery test, for a round trip from layout to script
and one more layout when a field is first shown. A style query that does not lay
out: in the Complex-DOM tests such a query's reflow is styling (58 %), building boxes
(22 %) and laying out (15 %), and only the last could be left out (and would mostly be
done at the next frame anyway): at most 1.5 % of the test. What makes those tests slow
is styling a large page: each step restyles some hundreds of elements.

Ninth round, 2026-12-13, to find the bottlenecks. A
run in a Kite window (`target/kite-test/perf/speedwatch.sh`) scored 14.8, the same
build without a window 14.9: Kite's window, page scripts and blocker add nothing. Against
QtWebEngine (21.6 on the test display, `perf/qtspeed.py`) the gap is in the vanilla
TodoMVCs (ES6-Webpack-Complex-DOM 3.3×, jQuery 2.8×, ES5 2.5×) and the small Complex-DOM
frameworks (1.7–2.1×); the framework-heavy suites are within 10 % and Chart.js is
faster. Their time is `innerHTML` and `querySelector`, and what each costs is spread over
many small per-node steps; a `querySelector` walk takes 7 ns an element against Chromium's
3.6, bound by memory (an element is 296 bytes and its fields lie on several cache lines),
where a per-element filter of attribute names changed nothing (measured, not kept). Done:
no custom element lookups for inserted elements until one is defined, the node type cached
in the reflector (not read from the JS object), one copy fewer of a text field's value, a
gone page's trees dropped when it goes (not by the collector inside the next test). jQuery
alone 344 → 321 ms; full runs 15.2 and 15.7 against 14.9 and 15.1 before.

Tenth round, 2026-12-22 ("figure out why it is so slow compared to Chromium"). Measured
with Speedometer served from this machine, five iterations, each browser bound to the same
twelve processor threads:

| | Before | Now | Firefox 161 | Chromium |
|---|---|---|---|---|
| Speedometer 3.1 | 16.1 | 18.8 | 24.3 | 29.7 |
| Time of the twenty tests, Chromium = 1 (geometric mean) | 1.85 | 1.61 | 1.24 | 1 |

Kite itself, not bound to any processors, on a headless KWin (`membench/classic.py speedo
kweb`, two runs each): 15.2 and 15.1 before, 17.8 and 17.6 now; 15.6 with the changes to the
code but without the profile.

On real sites the profile alone saves 6 % of the processor time of loading (eight sites, eight
rounds, both builds at the same moment) and 7 % of that of scrolling (four sites in Kite's
window); the frames were as many either way. See `scripts/pgo/README.md`.

What the measuring said first, as most of it rules something out:

- Nothing waits. In the timed steps the page's thread is on the processor all the time, and
  waiting for the style and layout threads is 0.15 %. With one such thread instead of six the
  score falls by a tenth.
- The code is not badly fed: kweb stands still for lack of instructions in 22 % of the
  cycles, Chromium in 28 %. kweb executes more instructions for the same step, and somewhat
  fewer in each cycle.
- No single part is slow. With every test weighing the same: SpiderMonkey 21 %, the page's own
  compiled script 19 %, the DOM 14 %, layout and text 10 %, style 9 %, allocating memory 8 %
  (from hundreds of places, none above 0.6 %), roots 2 %, the rest spread. Of all that, 29 % is
  under a reflow.

What was done:

| Change | Effect |
|---|---|
| Building with a profile (`scripts/pgo.sh`, `scripts/pgo/README.md`): the compiler is told what kweb does most. Chromium and Firefox are built so; Kite was not. The Flatpak and the AppImage of the releases are built so (after 1.1.8), a plain `cargo build --release` is not | 14 % |
| A frame's page is collected in the first idle moment after it goes, not in the middle of what the page does next | 3 %; ES5 18 % |
| `querySelector` passes over parts of the page that have none of the names it looks for | ES6-Complex-DOM 21 % |
| The styles of an `<svg>`'s elements are compared with the parent's as values, not as text | observable-plot 18 % |
| Roots are made and dropped in line | under 1 % |

And one fault, found because a run came out without a score: two frames loading the same script
that is to be revalidated (`no-cache`) could leave the second with an empty script, half of one,
or an error (`kwebt/refetch.py`, the patches' README).

Measured and not done: link-time optimization on top of the profile (6 % slower), more of
glibc's per-thread memory cache, huge pages (no difference).

What is left is spread out. The largest gaps to Chromium are ES6-Complex-DOM (2.7×), jQuery (2.4×,
`innerHTML`: some twenty small steps for each node, and the collector where the page itself makes
the garbage), Svelte (2.2×) and ES5 (2.1×). Where a next round could look: SpiderMonkey is linked as
Servo publishes it, built without a profile (some 3 % by estimate, for building it ourselves);
dropping DOM objects in idle slices instead of inside the collection (about a tenth of jQuery).

### Processor time on pages that move

Asked on 2026-12-13. WebRender does draw on the graphics card: on Wayland kweb paints
on it and hands the window the textures (`kweb: painting on AMD Radeon RX 7900 XTX …,
shared with the window` in the log); on X11 it paints there and copies each picture.
What costs the processor is the work before drawing, at every frame of something that
moves: the element restyled, the page's display list built again, WebRender's scene
built from it and its frame prepared.

Measured with `target/kite-test/wl/cpubench.sh` (Kite on a headless KWin, with the
graphics card; the processor time of Kite's whole process tree over 8 s, QtWebEngine's
helper processes included; the pages are `site/cpu/*.html`, an article with one thing
that moves), release build:

| Page | kweb before | kweb now | QtWebEngine |
|---|---|---|---|
| The article, nothing moving | 0.0 % | | 0.0 % |
| A clock that changes once a second | 0.1 % | | 0.4 % |
| A spinner (CSS `transform` animation) | 15.0 % | 9.8 % | 6.2 % |
| A box fading in and out (`opacity`) | 16.9 % | 7.4 % | 4.8 % |
| Twelve skeleton bars (`background-position`) | 15.0 % | 8.9 % | 10.8 % |
| A box moved by `requestAnimationFrame` | 13.0 % | 8.0 % | 9.4 % |
| An animated GIF of 800×600, 150 frames | 7.8 % | 7.6 % | 2.9 % |
| A 1080p H.264 video | 25.5 % | 11.8 % (graphics card; 18.6 % on the processor) | 15.4 to 17.0 % |

Again on 2026-12-21 (release build, one run each; kweb / QtWebEngine): the article 0.0 / 0.0 %,
the clock 0.1 / 0.6 %, the spinner 9.0 / 5.2 %, the fading box 9.8 / 5.2 %, the skeleton bars
11.9 / 12.6 %, `requestAnimationFrame` 9.2 / 8.4 %, the GIF 8.8 / 4.5 %, the video 9.6 / 16.6 %.
What is left: `transform` and `opacity` animations (a display list a frame, where WebRender
could change a bound property) and the GIF (decoded frame by frame, for memory).

Since 2026-12-21 a box that changes by its `transform` (`translate`, `rotate`, `scale`) or its
`opacity` alone, by a CSS animation, a transition or script, has a property binding in
WebRender: when the style engine finds that nothing else about it changed and the box is
bound, it gives it the least damage (its fragments take the new style) and notes it; the
layout works out the new matrix or opacity, puts the matrix in its scroll tree (for queries
and hit tests) and sends WebRender the values alone (`PaintMessage::UpdateAnimatedValues`):
no stacking context tree, display list or scene is made for that frame. A box that changes so
without a binding gets one at the next build, and keeps it for 5 seconds after it last
changed; nothing under a bound transform is culled, as the animation may bring it into sight.
Release build, kweb only: the spinner 9.6 → 8.1 %, the fading box 10.6 → 7.2 %, the box moved
by `requestAnimationFrame` 8.4 → 7.9 % (skeleton bars move `background-position`, which no
binding takes: 10.0 %). What is left is WebRender drawing each frame and handing it to Qt, and
the animated element styled anew at each tick (the cascade; selectors no more, below).
`KWEB_NO_BINDINGS=1` makes every frame whole as before. stylo's `servo/bound_values.rs`, the
layout's `display_list/bound.rs`. Test `kwebt/bound.py` (`site/bound1.html`: six cases must
end the same with and without bindings, answers and picture).

Selectors at each tick (the same day): Servo marked an animated element to be styled wholly
anew at every tick, and so matched every rule of the page that could be its against it, sixty
times a second, to find those it had. A tick now replaces the one rule that has the
animation's values and leaves the rest as matched (stylo's replacements, which Gecko does in a
traversal of its own for animations; Servo has none, so it is done in the normal one). It
shows with the page's rules, not with the animation: `site/cpu/rules.html`, 200 turning boxes
on a page of 4,000 rules, went from 171 % of a core to 32.5 % (QtWebEngine 15.5 %); the single
spinner, on a page of few rules, stayed as it was. `KWEB_ANIM_REMATCH=1` matches anew as
before. Test `kwebt/animtick.py` (18 cases as in Firefox). It found an older fault, mended with
it: an animation taken away while it ran (its class gone, `animation: none`) left the element
where it was at that moment for good.

The most of it was the frame clock: Servo's ticks 120 times a second, whatever the
screen, so on the 60 Hz screen every frame was worked out and drawn twice. kweb now
gives each view a clock at its screen's refresh rate (`crates/kweb/src/clock.rs`,
`View::set_frame_rate`, told by Kite's window from `QScreen::refreshRate`), as
Chromium and Firefox go; its ticks are counted from one start, so frames come evenly
however long one took. On a screen faster than 60 Hz that is more frames than before
(144 on a 144 Hz screen, where it was 120): Settings → Web Engine, "Move pages
at most 60 frames a second" (`engine.kwebFrameRate60`, off by default) caps it.

What is left: a spinner and a fade still cost kweb about half again what they cost
Chromium, which moves `transform` and `opacity` animations on its compositor without
the page's thread; WebRender could do the same with property bindings, and kweb does
not yet. The GIF was decoded frame by frame as it plays (`ImageFrames`), the price of
not keeping its 290 MB of decoded frames (above); since 2026-12-21 the frames are kept
once played, within a budget (below, "Animated pictures that kept the processor busy").

A video's frames were converted to BGRA on the processor (GStreamer's converter, in
the `vqueue` thread) and handed to the renderer as pictures of 8 MB each at 1080p. They
now go as the decoder makes them, in I420: three planes of one 8-bit channel each (1.5
bytes a pixel), given to WebRender as three pictures and drawn with its YUV primitive,
which turns them into colours on the graphics card with the frame's matrix (BT.601,
709 or 2020) and range. A video with transparency stays BGRA (the converter picks it
over I420 when the frame has alpha), and what reads a frame's pixels (a canvas's
`drawImage`, `createImageBitmap`, WebGL, WebGPU) gets it converted to BGRA on the
processor when it asks. `wl/yuvcheck.py` compares colour bars in BT.709 (H.264) and in
BT.601 at an odd size (VP9) on the screen and through a canvas with what they are
(within 2 of 255), and that a transparent video (VP8 with alpha) still shows what is
behind it. (QtWebEngine's colours there are up to 67 off the bars': Chromium manages a
video's colours for the screen.)

A session on YouTube recorded with `target/kite-test/perf/speedwatch.sh <url>` (2026-12-13)
found two more. After every new frame Servo had the page work out the cursor under the
pointer again, a hit test that also built the stacking context tree whenever the frame
had made it stale, at every frame of anything moving: about a sixth of the page's thread.
It is done at most every 100 ms now, and once more after the last change, as Chromium
does (`kwebt/cursorchange.py`); with the pointer over a page with a spinner the page's
thread went from 2.1–2.4 % to 1.5 %. And video is decoded on the processor: Servo leaves
out GStreamer's VA-API decoders ("issues on certain platforms"), and where the system has
no dav1d an AV1 video (what YouTube sends a browser that says it plays AV1) falls to
libaom, a slow decoder on one thread (11 % of a core at 1080p here). GStreamer's `va`
decoders are back now (only the old `vaapi` plugin stays out): video is decoded on the
graphics card where it can be, its frames come as NV12 (the UV plane drawn from a
two-channel picture), and Settings → Web Engine, "Decode video with the graphics
card" (`engine.kwebHardwareVideo`, on by default) turns it off for a driver that
misbehaves (since 2026-12-31 NVIDIA's decoders too, GStreamer's `nvcodec`; not tried on such a
card). The AppImage has both plugins since then, and looks for the system's drivers in the folders
distributions keep them in (`LIBVA_DRIVERS_PATH` in its `AppRun`; `kwebt/hwdec.py`, also with
Ubuntu 24.04's driver). A 1080p H.264 video went from 18.4–18.8 % to 11.6–11.9 % (QtWebEngine
15.4–17.0 %), a 1080p AV1 video from 21.1 % to 11.8 %; what is left of it is copying the
frames out of the graphics card's memory and into the renderer's.

## CSS and HTML against the standards' tests

kweb is not complete in either, and neither is Servo. Measured on 2026-11-28 with
`shot`; four measures, each of something else.

| Measure | What it says | kweb | To compare |
|---|---|---|---|
| [css3test.com](https://css3test.com) | Whether a property, value, selector or at-rule is *read*, for 1,262 features of 140 specifications of the W3C's CSS working group, drafts no browser has among them. Nothing about whether it is drawn right | 48 % (47 % before that day's work) | — |
| The HTML standard's own interface test, `html/dom/idlharness` of the Web Platform Tests (the test suite kept with the WHATWG's and W3C's standards) | Whether every interface, property and method the HTML standard defines is there, of the right kind: 6,154 checks | 5,339 (87 %); before that day's work 5,056 (82 %) | Servo's nightly as published on wpt.fyi: 5,287 (86 %). Chrome 158: 5,885 (96 %) |
| [browserscore.dev](https://browserscore.dev) | Which of 1,629 features of the WHATWG's and W3C's specifications a browser recognises (CSS properties, values and selectors, HTML elements, JavaScript interfaces) | 73 % (1,190 of 1,633 features) on 2026-12-14, with gap decorations; 71 % (1,154) earlier that day; 69 % (1,130) on 2026-12-02; 50 % (820) before the work on its results, below | Kite with QtWebEngine: 69 % (1,121 of 1,633); Ladybird (2026.50.1): 71 % (1,167) |
| [html5test.com](https://html5test.com) | 555 points for a list of features drawn up until 2016, standards of then and proposals that have since been dropped among them (HTML imports, `registerElement`, Web SQL, the application cache) | 395 | Not kept up: not a measure of today's standard |

The whole of the Web Platform Tests was not run on kweb. What wpt.fyi publishes for
Servo's nightly (of 0.8.0, which kweb was built on then, with Servo's testing switches on, so somewhat ahead
of kweb) and for Chrome 158, as subtests passed:

| Area | Servo | Chrome |
|---|---|---|
| `html/` (159,746 subtests) | 87.8 % | 96.3 % |
| of it: syntax (the parser) | 94.6 % | 99.3 % |
| of it: `dom` (interfaces, reflection) | 89.3 % | 97.5 % |
| of it: semantics (the elements) | 83.3 % | 94.0 % |
| of it: rendering | 91.3 % | 95.1 % |
| of it: canvas | 62.8 % | 84.4 % |
| of it: browsers (history, navigation, windows) | 61.7 % | 85.4 % |
| of it: interaction (focus, activation), editing | 47.0 %, 25.3 % | 85.2 %, 96.1 % |
| `dom/` | 96.9 % | 99.3 % |
| `css/` (211,874 subtests) | 56.6 % | 92.7 % |
| of it: CSS 2 | 93.1 % | 98.5 % |
| of it: flexbox, grid | 69.4 %, 62.8 % | 98.8 %, 86.6 % |
| of it: selectors | 67.2 % | 84.5 % |
| of it: multi-column, scroll snap, anchor positioning, shapes | 38 %, 20 %, 14 %, 8 % | 99 %, 97 %, 100 %, 100 % |

`target/kite-test` has nothing for these measures; how they were taken:
`shot https://css3test.com/ out.png 1200 1600 '<script that reads the page's results>' 25000`,
and `shot 'https://wpt.live/html/dom/idlharness.https.html?include=HTML.+' …` (also
`?include=(Document|Window)` and `?exclude=(Document|Window|HTML.+)`), reading the
rows of the `#results` table after 75 seconds.

What is missing, of what pages meet:

- **HTML:** `designMode`, and some of editing in the page; parts of the 2D canvas (`filter`, conic gradients, `isPointInStroke`, the text
  properties `letterSpacing`, `wordSpacing`, `fontKerning` and their like); event handler properties on MathML and some on SVG elements.
- **CSS:** of printed pages, what "Printing" below says is left; of multi-column layout: columns in a
  vertical writing mode (one column, as before), a break within a table, a flex or
  grid container or a nested multi-column box (they go into a column whole),
  `column-span` on a box that is not a child of the container; of motion path:
  `shape()`; coloured glyphs that are painted with gradients (`COLR` version 1:
  drawn in one colour);
  made-up sub- and superscript glyphs (`font-variant-position` where the font has
  none); view transitions from one page to the next
  (`@view-transition`); `-webkit-text-stroke`; letters that stay upright in vertical
  text, and tables, grids, sliders and progress bars that are vertical themselves.
- **SVG:** a picture that is an SVG file (`<img>`, a background, a tab icon) is
  drawn by the SVG renderer, which follows simple rules in the file's `<style>` and
  neither nested rules nor `var()` nor `calc()`: what such rules colour is black.
  browserscore.dev's tab icon, a ring with the score, is a black disc for that reason
  (`favring.html`). An `<svg>` in a page has none of this trouble: its `<style>` is
  followed by the page's own style engine. `@import` in such a `<style>` is not
  followed. An `<svg>` in a page without a `viewBox` is stretched to its box where it
  should not be scaled at all.

One rule kweb keeps: a property, selector or interface is switched on when the engine
does what it says, not to score. A page that asks "can you do this" (`@supports`,
`'loading' in img`) and is told yes takes its own way out away. The one exception is
what has no effect on this platform by its standard's own words (properties
of forced colours, hints the browser may pass over): those are read and do nothing.

### What browserscore.dev marked as missing

Of the 1,404 features it tests one by one, kweb passed 655 and Chromium (QtWebEngine)
882; 272 passed in Chromium and not in kweb. After the work of 2026-11-29 to 12-01
kweb passed 739, with none lost; after a second round on 2026-12-01 it passed 832,
and with motion path, the font properties, MathML, a third round of text and
scrolling features, hyphenation, the snap events, `accent-color`, the shapes of floats, `if()`, ruby, three
small properties, `reading-flow`, the highlight API, `resize`, local backgrounds,
`object-view-box`, the one-way values of `touch-action`, `@function`, `field-sizing`,
motion along shapes of SVG, `calc-size()`, `interpolate-size`, groups within groups
in view transitions, filters of SVG, the objects of animations of the style,
`initial-letter`, `::first-line`, scroll markers and font palettes on 2026-12-02 it passes 929; 14 are left that Chromium has. What was added
(`crates/kweb/servo-patches/README.md` has each with its files):

| | What | Left out |
|---|---|---|
| Web Animations | `element.animate()` animates (it was there and did nothing), with `play()`, `pause()`, `reverse()`, `finish()`, `cancel()`, `currentTime`, `playbackRate`, `finished`, `onfinish`; `getAnimations()` | An effect's own `easing` |
| Animations of the style as objects | `CSSAnimation` and `CSSTransition`: `getAnimations()` lists the animations and transitions that a style sheet runs, with `animationName` or `transitionProperty`, `playState`, `currentTime`, `startTime`, `effect.target` and its timing, `finished`, `finish` and `cancel` events, `cancel()` and `finish()`, and for an animation `pause()` and `play()` | The times are read and not set (`currentTime`, `startTime`, `playbackRate`, `reverse()`); a transition is not paused; `effect.getKeyframes()` is empty; those of pseudo-elements are not listed. A `CSSAnimation` that a script cancelled stays so until its name leaves the element's style |
| Scroll snap | `scroll-snap-type`, `-align`, `-stop`, `scroll-margin`, `scroll-padding`: scrolls by scripts, the wheel and the keyboard come to rest at snap positions | Snapping again when content changes; vertical writing modes |
| Smooth scrolling | `scroll-behavior: smooth` and `behavior: "smooth"`, switched by Kite's "Smooth scrolling" | Scroll promises |
| Containment | `contain`, `content-visibility`, `contain-intrinsic-size`; query containers have their own formatting context | `content-visibility: auto` skips nothing (it may); `hidden` gets no boxes for what is in it until a script measures that (2026-12-26); overflow of a box with layout containment |
| Counter styles | `@counter-style` and `CSSCounterStyleRule` | `speak-as`; symbols that are pictures |
| Second round | `Animation.commitStyles()`, `AnimationTimeline.duration`, `window.viewport`, `pagereveal` and `PageRevealEvent`, `ContentVisibilityAutoStateChangeEvent`; read with no effect: `orphans`, `widows`, `overflow-anchor`, `color-rendering`, `break-before`/`-after` with `column`, `avoid-column`, `avoid-page`, `recto`, `verso`, `forced-color-adjust: preserve-parent-color`, `pointer-events: bounding-box` | Paint worklets (Servo loads them and draws nothing: left off); snap events |
| Page rules | `@page` with its selectors, `size`, `page-orientation`, the rules for a page's margins (`@top-left` and the like), the `page` property, `CSSPageRule`, `CSSPageDescriptors`, `CSSMarginRule`: read, kept, shown to scripts, and followed on paper ("Printing" below) | `marks`, `bleed`; `page-orientation`; a size or margins for the sheets of a name |
| Typed Object Model | `CSS.px(5)` and its like, `CSSUnitValue` and the `CSSMath*` classes with their arithmetic (`add`, `sub`, `mul`, `div`, `min`, `max`, `equals`, `to`, `toSum`, `type`), `CSSNumericValue.parse()`, `CSSKeywordValue`, `CSSUnparsedValue` and `CSSVariableReferenceValue`, `CSSTransformValue` with its functions and `toMatrix()`, `CSSStyleValue.parse()`; `element.attributeStyleMap`, `element.computedStyleMap()`, a style rule's `styleMap` (`typedom.html`) | The colour classes (`CSSRGB` and their like, which no browser has); a value that is none of the above (a shorthand, a list with spaces) is a plain `CSSStyleValue` that says its text; `CSSImageValue` says no more than that it is a picture |
| Scroll-driven animations | `animation-timeline` with `scroll()`, `view()` and named timelines (`scroll-timeline`, `view-timeline`, `view-timeline-inset`, `timeline-scope`), `animation-range` with `cover`, `contain`, `entry`, `exit` and the crossing ranges, `animation-duration: auto`; `ScrollTimeline` and `ViewTimeline`, given to `element.animate()` with `rangeStart` and `rangeEnd` (`scrolldriven.html`, `sdwheel.html` with `kwebt/sd.py`) | `animation-play-state: paused` on such an animation, and its `animationstart`, `-iteration` and `-end` events; a timeline in the `animation` shorthand (the shorthand resets it, as in Firefox); `rangeStart` as an object and not as text; `startTime` of a script's animation on such a timeline still counts in milliseconds |
| View transitions | `document.startViewTransition()` and `ViewTransition` with its three promises, `skipTransition()` and `types`; `document.activeViewTransition`; `view-transition-name`, `view-transition-class`; `:active-view-transition`, `:active-view-transition-type()`; the pseudo-elements `::view-transition`, `-group()`, `-image-pair()`, `-old()`, `-new()`, styled by the page, animated by CSS and by scripts, read with `getComputedStyle`; the standard's default animation; groups within groups (`view-transition-group`, `::view-transition-group-children()`) | `@view-transition` (transitions between documents) and `CSSViewTransitionRule`; animation events of the pseudo-elements; a group does not take up its element's own transform. While a transition runs, text is drawn without subpixel smoothing |
| Anchor positioning | `anchor-name`, `position-anchor`, `anchor()` and `anchor-size()` in insets, sizes and margins (in `calc()` too, with fallback values), `position-area`, `anchor-center`, `position-try-fallbacks` with `flip-block`, `flip-inline`, `flip-start`, areas and `@position-try` rules, `position-try-order`, `position-visibility`, `anchor-scope`; `CSSPositionTryRule`; boxes follow their anchors through scrolling | A popover's button as its anchor without being named; anchors under a transform; anchors and boxes in different shadow trees |
| Multi-column layout | Columns that content flows through (it was one column): `column-count`, `column-width`, `column-gap`, `column-fill`, `column-rule` and its three properties, `column-span: all`; `break-before` and `break-after` with `column` and `always`, `break-inside: avoid`, `orphans` and `widows` | Vertical writing modes; breaks within tables, flex and grid containers; `column-span` deeper than a child; `break-before: avoid` and its like between two boxes; `::column` |
| Subgrids | `grid-template-columns: subgrid` and `grid-template-rows: subgrid` (2026-12-13; Discourse called kweb an unsupported browser for want of them, its check being `CSS.supports("(grid-template-rows: subgrid)")`). Built into Taffy, kweb's grid engine, which had none: the parent grid sizes its tracks with the subgrid's items as its own (those at the subgrid's edges counting its margin, border and padding), then hands the subgrid the tracks of its area, which it lays out on; subgrids in subgrids, in either or both axes, RTL. Firefox's boxes in twelve cases and after changes by script (`cfcheck/site/subgrid1.html`, `subgrid2.html`, `kwebt/subgrid.py`); the resolved value is Firefox's (`subgrid [] [] []`). Line names, the parent's and its own, since 2026-12-26 (`subgridnames.html`) | A subgrid's own `gap` in a subgridded axis is kept (2026-12-26); deeper than two subgrids in subgrids their items no longer size the outer grid |
| Scroll state queries | `container-type: scroll-state` (alone or with a size type), `@container scroll-state(…)` with `stuck`, `scrollable`, `snapped` and `scrolled`, their physical and logical values, `none`, the bare name, and `not`, `and`, `or` inside and around; the root element answers for the viewport | The state is noted when the page is drawn, after the layout, and the page laid out once more if a style changes with it (as the standard has it); a script that asks for a style in between gets the state of the last frame. `scrolled` knows the scrolls with a direction: the user's, the keyboard's and `scrollBy()`. `snapped` is the box at the nearest snap position while a box is scrolled (there are no `scrollsnapchanging` events); `block` and `inline` go by the container's writing mode, not its scroller's. `none` is also true of a box that is not sticky, or does not scroll (as in Chromium; the draft says no value is) |
| Text, third round | `text-emphasis` and its three properties; `text-wrap-style: balance` and `pretty` (and so `text-wrap`); `dominant-baseline`; `alignment-baseline: alphabetic`, `ideographic`, `central`, `mathematical`, `hanging`; `text-box-trim`, `text-box-edge`, `text-box` | Emphasis marks beside text that runs down the page (they are set over it); they take no room, so a tight line may show them in the line above. `balance` is for blocks of two to six lines, and neither it nor `pretty` works beside floats. Of a box set by a baseline other than the alphabetic one only its extent is known, so `mathematical` takes the box's middle line of formulas to be where its parent's is in proportion. `text-box-trim` is for a block whose lines are its own, not for one whose first or last line is in a block within it; the edges `ideographic` and `ideographic-ink` are taken as `text` |
| Scrolling and counting | `overscroll-behavior` and its four longhands (`contain` and `none` end a scroll at the box; nothing is drawn for an overscroll here, so the two are alike); `sibling-index()`, `sibling-count()`; `CaretPosition`, `document.caretPositionFromPoint()` and `caretRangeFromPoint()` | A box with `position: fixed` hands no scroll on to the page in any case (it is no part of what the page scrolls). |
| Hyphenation | `hyphens`, `hyphenate-character`, `hyphenate-limit-chars` | `auto` has patterns of its own for English and German (2026-12-26); another language needs its pattern file on the system. A Flatpak's runtime has none, and there `auto` is as `manual` in those languages (which the standard allows: no resource, no hyphenation). Patterns that change a word's spelling at the break are not read. A word in two fonts is not broken by `auto` |
| Snap events and the first scroll position | `SnapEvent`, `scrollsnapchange`, `scrollsnapchanging` (with the `on…` attributes), `scroll-initial-target` | Block is down and inline is across, as the snapping itself takes it. What a box rests at before its first scroll is worked out when that scroll comes, so a page whose layout changes between the two may get one event too many or too few |
| Form controls and masks | `accent-color`; `mask-clip` and `mask-origin` (which were read and not done), with `fill-box`, `stroke-box`, `view-box` and `no-clip` | The tick of a checkbox is black or white, whichever is read better on the colour. Masks of whole elements came on 2026-12-22 (below) |
| Read, with nothing to do here | `text-size-adjust` (and `-webkit-text-size-adjust`): this browser does not make the text of pages for wide screens larger on a small one. `dynamic-range-limit`: what is drawn is within the standard range in any case | A share of `dynamic-range-limit-mix()` is kept as it computes, `constrained-high` under its newer name `constrained` |
| The text cursor | `caret-animation` | |
| East Asian text | `text-autospace` (`normal`, `auto`, `no-autospace`, `ideograph-alpha`, `ideograph-numeric`, `insert`) | The value it has as it comes is `no-autospace`, as in the other engines today, and not the `normal` of the standard. The gap stays at the end of a line that is broken there. `punctuation` and `replace` are not read |
| Touch | `touch-action: pan-left`, `pan-right`, `pan-up`, `pan-down` | As Servo's `pan-x`, `pan-y` and `none`, read from the box that scrolls under the finger, not from the element that is touched and what it is in: on something that scrolls nothing itself (a map, a slider) the property does nothing yet. A pan that began the way that is named does not turn round in the same touch |
| Pictures | `object-view-box` | For `<img>`, `<video>`, `<canvas>` and the like, which have a size of their own; not for a picture that the `content` property puts in. The corners that `round` gives the rectangle are read and not cut |
| Backgrounds | `background-attachment: local` | The layer is placed in all that the box scrolls, from its padding edge, whatever `background-origin` says; on a box that scrolls nothing it is as `scroll` |
| Resizing by the user | `resize` | The size is written into the element's `style` attribute, as other browsers do, and is not kept from below what the page's own style gave (only from below 20 pixels). The grip is in the lower right corner, or the lower left where lines run from right to left |
| Highlights | `Highlight`, `HighlightRegistry`, `CSS.highlights`, `::highlight()` | Drawn are `background-color` and `color`; a highlight's `text-decoration` and `text-shadow` are not. The style is that of the rules that match the element the text is directly in: a highlight's style is not handed down from an ancestor's `::highlight()` to the text in its descendants, as the standard would have it. `getComputedStyle(element, "::highlight(name)")` does not tell the names apart. `type` is kept and does nothing, and there is no `highlightsFromPoint()`. In lines that run from left to right, as the selection |
| The order of reading | `reading-flow`, `reading-order` | For the Tab key. `grid-rows` and `grid-columns` go by where the boxes lie, so a box that spans is where its top left corner is. A `tabindex` above zero inside such a container still comes first, which the standard for HTML would have as zero there. Screen readers go by the order of the document |
| Ruby | `display: ruby`, `ruby-text`, `ruby-base`, `ruby-text-container`, `ruby-base-container`, `block ruby`; `ruby-position`; `ruby-align` | A ruby is one box on its line and is not broken between its pairs. `ruby-align: space-between` and `space-around` are as `center`: the letters of the narrower part are not spread. `ruby-position: alternate` is `over`. A base or annotation that is not in a ruby is as an `inline-block` |
| Motion along a shape of SVG | `offset-path: url(#shape)`, also in `offset` | The shape is an element of the same document: `path`, `circle`, `ellipse`, `rect`, `line`, `polyline` or `polygon`, by its attributes, in its own units, with no transform and no `viewBox` reckoned in, and lengths in other units than pixels not read. An address written in a style sheet of another address than the document's finds nothing. Another document's shape (`url(shape.svg#id)`) is read and finds nothing, as in the other engines |
| Dropped and raised first letters | `initial-letter` on `::first-letter` | The letter is laid out as a float with a copy of the letter in it: a selection does not show on it. For a raised letter no room is made above its line; it stands out over what is above. On a first child that is an inline box (not `::first-letter`) the property does nothing. Text of a line that is not the first is not kept clear of a letter that hangs below its float |
| Font palettes | `font-palette` with `normal`, `light`, `dark`, a name and `palette-mix()`; `@font-palette-values` with `font-family`, `base-palette`, `override-colors`; `CSSFontPaletteValuesRule` | For fonts whose coloured glyphs are layers of plain colours (`COLR` version 0 with `CPAL`), which were drawn in one colour before. Glyphs painted with gradients (`COLR` version 1) are still drawn in one colour, and fonts whose colours are pictures have no palettes. A rule is taken if it names a family of the element's `font-family`, whichever of those fonts a character is drawn in. `CSSRule.type` of the rule is 0 |
| Scroll markers and scroll buttons | `scroll-marker-group`, `::scroll-marker-group`, `::scroll-marker`, `::scroll-button()` with every name of a direction and `*`, `:target-current`, `:target-before`, `:target-after`, `scroll-target-group`; states on them (`:hover`, `:focus`, `:disabled`); `getComputedStyle(element, "::scroll-marker")` and the like | They are elements of the user agent's under the scroll container, which the page does not see; a click on one is a click on the scroll container for the page's listeners. A scroll container that has a shadow tree of its own gets none, and one that has them cannot be given a shadow tree afterwards. `tabs` is as `links`: every marker is a stop of the Tab key, and the arrow keys do not go from one to the next. A marker inherits from its group, not from its element; counters in its content count where the group is, and `attr()` reads nothing. For `scroll-target-group` the box that scrolls the first link's target is taken for all of them. No `::column`, so no `::column::scroll-marker`. Once a page has used any of this, every layout in the process looks through the page for it |
| First lines | `::first-line` (and `:first-line`), also from `getComputedStyle(element, "::first-line")` | The first line of the block's own text: `div::first-line` does not reach the first line of a paragraph in the `div`. `text-transform` changes letters one for one (a ß stays in capitals), and `none` on the first line does not undo a transform of the block. Of the first line's `background` the colour is drawn. Sizes taken from the content (`min-content`, `max-content`, a float as wide as its text) are measured in the block's style. An inline block on the first line does not inherit from it. An element in such a block whose style changes (a link under the pointer) has the block's boxes made anew |
| Filters of SVG | `filter: url(#id)`, `backdrop-filter: url(#id)` with `feGaussianBlur`, `feOffset`, `feFlood`, `feColorMatrix`, `feBlend`, `feComposite`, `feMerge`, `feDropShadow`, `feMorphology` | A `<filter>` with another primitive in it (`feTurbulence`, `feComponentTransfer`, `feImage`, the lighting ones, `feConvolveMatrix`, `feDisplacementMap`, `feTile`) is left out whole, and the box is drawn as without it. The filter is an element of the same document; an address in a style sheet of another address than the document's, or of another document (`url(filters.svg#id)`), finds nothing. `flood-color` and `flood-opacity` are read as attributes, not from a style. A percentage in a filter's or a primitive's region is of the box. On the elements of an `<svg>` itself filters are Servo's own business (it draws an `<svg>` as a picture) |
| Sizes from sizes | `calc-size()` in `width`, `height`, the least and greatest sizes and `flex-basis`; `interpolate-size` | Where the basis is a keyword or has a percentage in it, the calculation must be a line in `size` (sums, and products and quotients with numbers): one that is not (`min(size, 300px)` over `auto`) is left out and the size is the basis alone. With a basis that is a length any calculation is worked out. Not for the items of a grid. `content` as a basis in `flex-basis` counts as `max-content`. Under `numeric-only` a `calc-size()` among keyframes is not mixed with lengths |
| The look of form controls | `appearance` with `auto`, `none` and the names that mean `auto` (`checkbox`, `radio`, `button`, `textfield`, `menulist` and the like) | Servo draws its controls with a style sheet, not as the system does. `none` takes away what that sheet draws of check boxes and radio buttons; text fields, buttons, `<select>`, sliders, meters and progress bars look the same with `none` as with `auto` (for the first two that is what other browsers do too). `base` and `base-select` are not read |
| Text fields | `field-sizing` | An empty field with no placeholder is as wide as its padding, with no room kept for the text cursor. For `<select>` the property changes nothing: the box is as wide as the option that is shown either way |
| Functions | `@function`, calls `--name(…)` in any value, `CSSFunctionRule`, `CSSFunctionDeclarations`, `CSSFunctionDescriptors` | `@container` in a function. Functions in the style sheets of a shadow tree are not found. A local variable that names itself gives nothing, where the standard lets it mean the parameter of its name. The style object of the declarations holds the local variables; `result` is beside them, an attribute of its own, and not in `cssText` or `length`. Rules put into a function by `insertRule` are read as ordinary rules |
| `if()` | `if()` with `media()`, `supports()`, `style()`, `else`, and `not`, `and`, `or` | What `style()` asks for is compared as text with the property's value, and a `var()` within the condition is not replaced. What all branches refer to is worked out before the value, so a loop through a branch that is not taken still counts as one. A style with `media()` is worked out anew when the window is resized, as one with `vw` is; not when another media feature alone changes (the colour scheme) |
| Shapes | `shape-outside` (with `path()`), `shape-margin`, `shape-image-threshold` | A gradient as a shape is read and the float keeps its box. The shape is kept in rows two pixels high, and with a `shape-margin` it may reach a few pixels further than a true outline where that is steep. Not in a block whose lines do not run from the top down. A picture from another site must be allowed to be read (CORS), as the standard asks |
| MathML | `display: math`, `block math` and `inline math`; `font-size: math`, `math-depth`, `math-style`, `math-shift`; the family `math` (the first installed font with a MATH table); MathML Core's style sheet and its layout: `<math>`, `<mrow>` and its like, `<mi>`, `<mn>`, `<mo>` with the operator dictionary (space around operators, stretching across and along the line, large operators, movable limits, `minsize`, `maxsize`), `<mtext>`, `<ms>`, `<mspace>`, `<mfrac>`, `<msqrt>`, `<mroot>`, `<msub>`, `<msup>`, `<msubsup>`, `<munder>`, `<mover>`, `<munderover>`, `<mmultiscripts>`, `<mpadded>`, `<mphantom>`, `<merror>`, `<mtable>` with its rows and cells; the attributes `displaystyle`, `scriptlevel`, `mathcolor`, `mathbackground`, `mathsize`; `MathMLElement` with `style` | Right-to-left formulas (laid out left to right); `width` and `height` set by a page on an element of a formula (but the attributes of `<mspace>` and `<mpadded>`); `calc()` in the lengths of attributes; `columnspan` of `<mtd>`; a font with no MATH table gives the standard's fallback distances and stretches nothing; a stretched operator is not in a text selection |
| Motion path | `offset-path` with `path()`, `ray()`, `circle()`, `ellipse()`, `inset()`, `rect()`, `xywh()`, `polygon()` and a box alone, in the box of the containing block that the property names; `offset-distance` (a closed path goes round, an open one ends), `offset-rotate`, `offset-anchor`, `offset-position`, the `offset` shorthand; animated like any transform | `shape()` (off in the style engine, as for `clip-path`); the rounded corners of the containing block where only a box is named |
| Fonts | All of `font-variant-caps`: a font's own small, petite, unicase and titling capitals where it has them (also for `small-caps`, which was always made up), made up of smaller capitals where not; `font-synthesis` and its four properties: a slanted face is made of an upright one (italic text in a family without italics was upright), and that, made-up small capitals and made-up bold can be forbidden; `font-size-adjust` with every measure and `from-font`; `size-adjust` of `@font-face`; `font-variant-emoji`; `FontFace.variant`; `document.fonts.status`, its `loading`, `loadingdone` and `loadingerror` events and `FontFaceSetLoadEvent` | `font-palette`, `palette-mix()`, `@font-palette-values`; `font-synthesis-position` has nothing to forbid (no sub- or superscript glyphs are made up) |
| Counters | `counter()`, `counters()`, `counter-reset`, `counter-increment`, `counter-set` | |
| SVG in a page | `vector-effect: non-scaling-stroke`, `paint-order`, `clip-rule`, markers, `text-anchor`, `stop-color` and their like, as CSS and as attributes (with `var()` too) | |
| Smaller | `transform-box`; `text-underline-offset`, `text-underline-position: under`; system fonts in `font`; `scrollbar-width` and `scrollbar-color` for Kite's scroll handle; parts of the CSS object model | |
| No effect here | `forced-color-adjust`, `scrollbar-gutter`, `text-decoration-skip-ink`, `image-orientation: from-image`, alternative text in `content` | |
| Selectors, 2026-12-14 | `:playing`, `:paused`, `:seeking`, `:buffering`, `:muted` (states the media element keeps), `:volume-locked` (matches nothing: nothing locks the volume here); `:unchecked`; `:heading` and `:heading(1, 3)`; a meter's `:low-value`, `:high-value`, `:optimal-value`; `:local-link` (through `pushState` and changes of `href` or `<base>`); `:lang()` with a list of ranges and wildcards (and a fault of the matching fixed: `"*-CH"` matched `zh-Hant-TW`) | `:stalled`: the engine does not tell when a download stalls. `:heading(2n)` (the draft takes whole numbers) |
| Masks of boxes, 2026-12-14 | `mask-composite` (`add`, `subtract`, `intersect`, `exclude`) and `mask-clip` for masks whose layers are opaque fills (`linear-gradient(#fff 0 0)` and the like): what is shown, a box or a ring between two boxes, is clipped to, with the corners of `border-radius`. YouTube's ring round a live channel's picture is drawn so (it was a red disc) | Masks of pictures and of gradients that fade came on 2026-12-22: the element is painted as a group and the mask put onto it. `mask: url(#id)` (an SVG `<mask>`) is not done |
| Gap decorations, 2026-12-14 | Rules in the gaps of grids, flex containers and columns (CSS Gap Decorations): `column-rule-*` and `row-rule-*` colour, style and width as lists with `repeat(n, …)` and `repeat(auto, …)` (the colours going to the gaps in turn), `column-rule`, `row-rule`, `rule` as lists of rules; `*-rule-break` (`none`, `normal`, `intersection`: broken where an item spans the gap, or at every crossing), `*-rule-inset-cap-*` and `-junction-*` and their shorthands (where a segment stops short of the edge or of a crossing gap; percentages of that gap), `*-rule-visibility-items` (`all`, `around`, `between`: none beside empty cells), `rule-overlap` | Horizontal writing modes only. In a flex container, `visibility-items` changes nothing (every gap has items on both sides) and the rule between two lines is broken with `intersection` at the gaps between items of both lines. Lists separated by spaces, as earlier drafts had them (and browserscore.dev's tests), are read too; percentages in widths are not (no draft has them) |
| Rules and values, 2026-12-14 | `CSSMediaRule.matches`, `CSSSupportsRule.matches`; `overflow-clip-margin` by side, physical and logical (`overflow-clip-margin-top` … `-inline`); `text-indent` with `hanging` and `each-line`; `text-align-last: match-parent`; `@position-try` with the descriptors the standard names on `CSSPositionTryDescriptors` (insets, margins, sizes, self-alignment); `image-rendering: smooth`, `high-quality` (the smooth scaling `auto` does) | Read with nothing to do here: `column-fill: balance-all` (as `balance`: nothing is cut into pages or regions), `break-*: region` and `avoid-region` (there are no regions) |

The 14 that were left, by what they would take (subgrid's 2 done since):

- **Whole features, each a piece of work of its own:** view transitions between
  documents (2). (Subgrid, the other, is there since 2026-12-13.)
- **Need the renderer:** `-webkit-text-stroke` (it has no outlined letters).
- **Need drawing or controls that are not there:** text
  that runs sideways, the trimming of East Asian punctuation
  (`text-spacing-trim`).

Chromium itself does not pass 477 of the 1,404.

On 2026-12-14 the aim was Ladybird's score (71 %),
reached with 964 of the 1,404 single features, and with gap decorations the same day
73 % (1,000). Ladybird's results were taken with its
own WebDriver server (`kwebt/bscore/ladyscore.py`: the installed Flatpak, headless, a
throwaway profile), and `bscore/gap2.py <ours> <theirs>` lists what one passes and the
other not. What Ladybird has and kweb not, after the round: `mask-border`, `random()` (kweb has it since Servo 0.9, as Firefox does) and `inherit()`, `writing-mode: sideways-*` and
`text-orientation`, `max-lines` / `continue` / `block-ellipsis` (kweb has `line-clamp`
as the one property the newer drafts make of them), `:stalled`, `display: run-in`,
`corner-shape`, `mix-blend-mode: plus-darker` (WebRender has no such blend). The page
`kwebt/bsround.py` checks this round's work against Ladybird's and Firefox's answers.

`target/kite-test/site` has a page for each (`waapi.html`, `fillfwd.html`, `snap.html`,
`snapwheel.html` with `kwebt/snap.py` for the wheel, `smooth.html`, `contain.html`,
`counters.html`, `tbox.html`, `underline.html`, `kwscrollstyle.html` with
`KT_PAGE=kwscrollstyle.html kwebt/scroll.py`).

## Acid3

[Acid3](http://acid3.acidtests.org/) scores 100 of 100 in kweb as Kite sets it up.
Servo 0.8.0 as published scores 83. Thirteen of the points are fixes to Servo. The
last four are subtests that check what the standards have since changed, which no
browser following today's standards passes (Chrome scores 97 and Firefox 96, by
Wikipedia's count): kweb passes them by following the older rules in those four
places, which is a setting (`engine.kwebAcid3Rules`, Settings → Web Engine, on unless
switched off; without it kweb scores 96). The picture the test draws is the reference
rendering's, but for two pixels of a shade that is not to be seen.
`crates/kweb/servo-patches/README.md` has each subtest, what was wrong, the four
older rules, and the limits of the fixes.

To run it without Kite, with the list of subtests that fail:

```sh
KWEB_ACID3_RULES=1 cargo run -p kweb --example shot -- http://acid3.acidtests.org/ acid3.png 1024 768 \
    'document.getElementById("score").textContent + " | " + log' 8000
```

## Stages

1. **A page in a tab.** Done.
2. **A browser's basics:** the context menu and drop-down lists (done), dialogs,
   sign-in and permission prompts, file pickers, input methods, proxy and language
   settings, an engine per profile for private windows. All of it is kweb's and Kite's own work on top of what
   Servo already reports.
3. **Painting on the GPU (done on Wayland, 2026-12-05):** a rendering context of kweb's own that shares a texture
   with Qt's scene graph, instead of the copy.
4. **Kite's addresses and requests:** `kite:` and `moz-extension:` through Servo's
   protocol registry; redirects and header changes; extensions' say on requests.
5. **Script worlds and the channel**, in Servo: done as a patch, with worlds that keep
   names apart. Content scripts, the extension API in them and plugins' page scripts
   work; passwords and forms do without the wall (above). Left: worlds that are one (a
   view of each object per world, as Chromium and Firefox have).
6. **What Servo lacks outright:** downloads, find, printing, a sandbox, Media Source
   Extensions (all done since). Upstream or in kweb, one by one.
7. **Replacing QtWebEngine** when a day's browsing no longer needs the switch back.

Stage 6, and the wall of stage 5, are measured in years of Servo's progress, not in
Kite releases.

## Building

```sh
crates/kweb/servo-patches/prepare.sh        # once, and after a patch changed: Servo's crates with kweb's patches
cargo build
```

The first step makes `third_party/servo` (not in git). Cargo needs it to be there for
any build of this workspace.

- The first build compiles Servo: about 850 crates. SpiderMonkey comes as a prebuilt
  archive that its build script downloads. Needs clang, cmake, Python and gperf.
- Sound and video need GStreamer's development files to build (on openSUSE:
  `gstreamer-devel`, `gstreamer-plugins-base-devel`, `gstreamer-plugins-bad-devel`), and
  its plugins to play anything. Without them: kweb without its feature `media`.
- The debug `kite` is about 1.8 GB, 0.44 GB of them without kweb.
- `kite-core` and Servo's network code have to use the same version of rusqlite (0.41): only
  one SQLite can be linked into a program.
- Glyphs are drawn with the system's FreeType (and its libpng, for coloured ones; since
  2026-12-27), as Qt's are, and text is shaped by harfrust, which is Rust. Servo's feature
  `bundled` would build in the FreeType 2.13.2 and libpng 1.6.44 of the crate
  `freetype-sys`, whose newest version has them too, without the security fixes since: so
  kweb asks for Servo's `baked-in-resources` alone. In the Flatpak it is the runtime's, in
  the AppImage the system's, or its own on a system older than the one it was made on.
  Beside the built-in one no text measures otherwise, and a glyph takes half the time.
  Accents stand a little freer of their letters, and where FreeType is built with
  ClearType's rendering (openSUSE's is) the coloured edges are filtered as QtWebEngine's
  are; elsewhere, in the Flatpak too, they are as before (`kwebt/ftcmp.py`: two builds side
  by side).
- A library built into the program that the system has too is dangerous: the system's
  libraries in Kite's process (Qt; Pango, with which GStreamer draws the captions that are
  in a video file) find functions by name, the program's first. While Servo had a HarfBuzz
  of its own, a video with captions took Kite down in the system's, which had been handed a
  font made by the other (`captions.html` with `kwebt/captions.py`). `crates/kite/build.rs`
  has the linker keep such names to itself; `nm -D --defined-only target/debug/kite | grep
  -E ' T (hb|FT|dav1d)_'` is to show nothing.
- The Flatpak builds offline: `flatpak/update-cargo-sources.py` writes, besides the
  crates of `Cargo.lock`, `flatpak/kweb-sources.json`: the published Servo crates of
  `crates.txt` (Cargo.lock has them as path crates), the pdf.js release of `pdfjs.txt`,
  parakeet.cpp and ggml (`crates/kweb-dictation/parakeet/sources.txt`),
  and SpiderMonkey's prebuilt archive for the `mozjs_sys` of `Cargo.lock` (its checksum
  is written in the script, as Servo publishes none: a new `mozjs_sys` stops it until
  one is put there), and Speedometer (`scripts/pgo/speedometer.txt`), as the build trains
  with it: it is made with a profile (`scripts/pgo.sh`), and so builds kweb twice. They land in `kweb-sources/`, which the prepare scripts read
  (`KITE_SOURCES`) and `MOZJS_ARCHIVE` names; libclang is the LLVM 22 extension's.
  It builds from the patches, not from `third_party`: run `update-patches.sh` first. The
  build scripts of mozjs's glue crates run cbindgen, which asks cargo about the crate
  with the `Cargo.lock` it was published with (newer versions than Kite's, not
  vendored): the manifest deletes those. Sound and video play with a GStreamer of
  Kite's own, 1.28.10 (since 2026-12-27; before it with the runtime's, 1.26.11, which gets
  no more security fixes): the manifest builds it, with the plugins kweb uses and no
  others, and points GStreamer at them alone (`GST_PLUGIN_SYSTEM_PATH`), so that the
  runtime's old demuxers are never picked. (With the runtime's, seven of some 700 damaged
  files, H.264 and WAV, ended the page's process; with its own, none.) It is Kite's to
  keep new: see the security notices named in the manifest before each release. FFmpeg,
  dav1d and PipeWire's plugin are still the runtime's.
- The AppImage build runs `prepare.sh` when `third_party/servo`, `third_party/pdfjs` or
  `third_party/parakeet` is missing (never over one that is there: changes in it not yet in the patches would
  be lost), and carries GStreamer's plugins (the list is in the script) with what they
  link; `AppRun` points GStreamer at them alone, with its registry in
  `~/.cache/kite/gstreamer-registry-<version>.bin`. The workflow installs the
  development files and plugins (`.github/workflows/appimage.yml`).

## Measured

On the development machine (24 threads), debug build with optimised dependencies:

| | |
|---|---|
| example.org in `shot`: first picture / load finished | under 0.1 s / 0.27 s |
| Wikipedia article in `shot`: load finished | 0.42 s |
| Kite with one kweb tab on a Wikipedia article: memory of Kite's own process | 0.97 GB |

Against QtWebEngine (2026-12-07, `target/kite-test/membench/classic.py` with browsers
`kite,kweb`: the 1.0.1 AppImage on a headless KWin; five sites, Wikipedia, GitHub, MDN,
BBC News and the Guardian; three rounds):

| | QtWebEngine | kweb |
|---|---|---|
| Start to a local page's load | 1.61 s | 1.67 s |
| Memory with the five sites, all processes | 774 MB | 1,021 MB |
| Processor while idle (one core = 100 %) | 9.4 % | 46 % |
| Processor time to load them | 10.6 s | 34.9 s |
| Speedometer 3.1 | 23.7 | 14.4 |

Again on 2026-12-21, the same way
with a release build of that night's work on the same five sites (the Guardian's
international front page; which of its pages the first run had is not recorded), sound
sent nowhere:

| | QtWebEngine | kweb |
|---|---|---|
| Start to a local page's load | 0.73 s | 0.52 s |
| Memory with the five sites, all processes | 782 MB | 713 MB |
| Processor while idle (one core = 100 %) | 25.8 % | 18.4 % |
| Processor time to load them | 19.6 s | 17.3 s |
| Speedometer 3.1 | 25.5 | 15.1 |

kweb is now ahead in all but Speedometer. The idle level of both differs from the first
run's because the pages did (what moved on them that day); within a run the two engines
saw the same pages. Without the Guardian (four sites): memory 622 and 636 MB, idle 0.1 %
for both, loading 3.7 and 3.9 s. Logs in `membench/results/engines-2026-12-21*.log`.

The idle processor time was two pages in view, Wikipedia's animated banner and the
Guardian, mostly their script; the other three idle at about 0 in both. Where kweb's
memory went, by heaptrack (malloc 419 MB): SpiderMonkey 89 MB (and its own GC heap
73 MB), style 59, decoded pictures 56, Kite's own interface 55 (as with QtWebEngine),
layout 30, DOM 26, fonts and shaping 25 (web fonts and caches; files are mapped), HTTP
responses 23, the GPU driver 17, WebRender 12.5. Servo's own memory report can't be used
in Kite: it assumes jemalloc's answers for its blocks and reads nonsense under glibc's
malloc. `KWEB_MEMORY_REPORT=<file>` writes malloc's own counts every 15 s.
