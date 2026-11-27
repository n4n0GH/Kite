# kweb

kweb is Kite's own web engine. It lives in `crates/kweb`, is written in Rust, and is
built on [Servo](https://servo.org). On the `kweb` branch it runs beside QtWebEngine:
a tab is shown by one of the two, and can be switched.

This page says what kweb is, how it is put together, what it can and cannot do today,
and what has to happen before it can take QtWebEngine's place. It is an experiment.
Kite's releases are still QtWebEngine.

## Why it is built on Servo

The aim is a page experience that holds up against today's browsers. An engine written
from nothing cannot reach that: the engines that do are each the work of hundreds of
people over a decade and more. So kweb starts from the one Rust engine that already
runs scripts and can be embedded, and owns everything around it.

| | What it would mean for kweb |
|---|---|
| **Servo** (Rust; release 0.8.0, November 2026) | A library on crates.io with an embedding interface: views, input, request interception, custom address schemes, user scripts. Monthly releases that change that interface. Passes about two thirds of the web platform tests. Calls itself a prototype. |
| **Ladybird** (C++, moving parts to Rust; first alpha November 2026) | No embedding interface for other browsers, no hooks for content blocking or extensions. Its view is a Qt widget, Kite's window is Qt Quick. Looked at before and put off until its beta. |
| **Blitz** (Rust; Servo's style engine with its own layout) | No JavaScript. Not a browser engine. |
| **From nothing** | Years before a login form works. |

What kweb takes from each:

- **From Servo:** the engine itself. Parsing (html5ever), styles (Stylo), layout, scripts
  (SpiderMonkey), painting (WebRender), networking.
- **From Ladybird:** the shape of the boundary. The browser never touches the engine's
  types; it talks to a small interface of its own, and the engine runs apart from the
  user interface so neither waits for the other. Ladybird goes further (a process per
  site, the interface over IPC). kweb's interface is written so it can go there too:
  everything that crosses it is a message or plain data.

Nothing ties Kite to Servo beyond `crates/kweb/src/engine.rs`. A part of Servo that
has to be replaced can be, behind the same interface.

Where Servo itself is wrong or lacks something, kweb changes Servo: as patches against
the published crates, in `crates/kweb/servo-patches` (its README lists each one). They
are fixes Servo should have too, kept in a form that can be sent upstream.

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
| `crates/kweb/src/engine.rs` | The engine's thread. The only file that uses Servo. |
| `crates/kweb/examples/shot.rs` | Renders an address to a PNG without Kite, and can run a script in the page and print what it gives: `cargo run -p kweb --example shot -- <url> <file.png> [width height [script [wait-ms]]]` |
| `crates/kweb/servo-patches/` | kweb's changes to Servo's own crates, and the scripts that apply them |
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
- **All new tabs:** Settings → Browsing → Engine (`engine.kweb`, off by default).

kweb only shows web pages (http and https). Kite's own pages, extensions' pages, files,
private windows, container tabs and a child's profile always use QtWebEngine: kweb has
one set of cookies, and what keeps a child from a site only watches QtWebEngine's
requests (`Browser.kwebAvailable`).

Each engine has its own history. Back does not cross from a page kweb showed to one
QtWebEngine showed.

## What works

Checked with the drivers in `target/kite-test/kwebt` (Xvfb) and with `shot`:

- Pages load and show in a Kite tab, also at a screen scale of 150 %.
- Links, Back and Forward, Reload.
- Title, address, load state and the page's icon in the tab and the address bar.
- Typing into fields, key events with their `key` and `code`, the mouse wheel.
- `window.open` and links with a target open a tab shown by kweb.
- Zoom with Ctrl and plus or minus, and Kite's other shortcuts while the page has the
  keyboard.
- The context menu: Kite's own page menu, on a link, a picture, selected text, a field
  and the page. Opening a link in a new tab from it.
- Drop-down lists (`<select>`), also with groups, options that are switched off, and
  several choices: by mouse and by keyboard.
- Visited links look visited (`:visited`), by Kite's history: also for pages visited
  in a QtWebEngine tab. Pages cannot find out which links are.
- Visits are recorded in the history.
- Switching a tab between the engines.

Written but not checked yet: the hovered link's address and the pointer's shape are
passed on to Kite; requests are asked of Kite's content blocker (not tried against a
list that blocks something).

Sites tried: example.org, Wikipedia, GitHub, DuckDuckGo's results and MDN render and
can be read, with the icons they draw with CSS masks. YouTube does not load at all
("client error (SendRequest)").

## What does not work yet

Against what Kite asks of QtWebEngine (the list is from `docs/architecture.md` and a
walk through `WebTab.qml`):

| Kite uses | In kweb |
|---|---|
| Colour and file pickers, `alert`/`confirm`/`prompt` | Servo asks for them; kweb dismisses them (`show_embedder_control` in `engine.rs`). To be shown with Kite's own dialogs, as the context menu and drop-down lists are. |
| Context menu entries | Cut, copy, paste, select all, the link and picture addresses, opening in tabs and windows, searching for the selection work. Undo, saving a link or picture, copying a picture, Inspect Element, Block Element and what extensions and plugins add to the menu do not. Servo says that text is selected somewhere in the page, not whether the click was on it. |
| Downloads, Save Page | Servo has neither. |
| Find in page | Servo has none (asked for upstream in November 2026). |
| Print, PDF | Servo has neither. Kite's PDF viewer is QtWebEngine's. |
| Certificate warnings | Servo has no way to ask the user: a page with a bad certificate fails to load. |
| HTTP sign-in, permission prompts, notifications, protocol handlers | Servo asks; kweb doesn't pass it on yet. |
| Sound and video | Not built in: this machine has no GStreamer development files. With them, Servo plays what GStreamer can. No Media Source Extensions, so no YouTube-style players. |
| Private windows, containers | One set of cookies and storage per engine. Needs an engine (or a Servo) per profile. |
| Developer tools | Servo speaks Firefox's remote protocol; not switched on. Kite's are Chromium's, shown in a `WebEngineView`. |
| Stop, load progress | Servo cannot stop a load and reports stages, not a fraction. |
| Dark pages (`prefers-color-scheme`) | Left off: told "dark", Servo turns default text light on a white page. |
| Input methods, dead keys | Not passed on. |
| Unloading tabs, picture-in-picture, tabs moving between windows | Not done. |
| Proxy settings, DNS over HTTPS, User-Agent and language settings | Not passed on. Servo has HTTP proxies only. |
| Passwords, form fill, reader view, Vim keys, the element picker | All are scripts Kite puts into pages. See below. |
| GPU painting | kweb paints on the CPU and copies each picture to the window. |
| A sandbox | Servo's is unmaintained. Pages run inside Kite's own process. |

### Extensions, plugins and Kite's own page scripts

These are the hard part, and nothing of them works in kweb today. Kite's WebExtensions
and plugins are Kite's own code on top of five things QtWebEngine gives it:

| Needed | For | Servo 0.8 |
|---|---|---|
| Scripts put into every page at a chosen moment (before the page's own, when ready, when idle), in all frames | content scripts, the blocker's cosmetic rules, forms, Vim keys | Scripts can be added, but with one moment only (when the head is set up), and changes need a reload |
| Separate script worlds: one for Kite, one per extension, apart from the page | content scripts must not see the page's variables, nor the page theirs | None. Every script runs as the page. |
| A channel from those scripts to Kite that the page cannot use | every extension API call; passwords | None. Console messages are the only way out, and the page can write them too. |
| Addresses of Kite's own (`moz-extension:`, `kite:`) | extension pages, background pages, Kite's pages | There: `ProtocolRegistry`. Not used by kweb yet. |
| Seeing, blocking, redirecting and changing every request | `webRequest`, `declarativeNetRequest`, the blocker | Seeing and blocking: there, and wired to the blocker. Redirecting and changing headers: no. |

The custom addresses and the rest of request handling are kweb's work and can be done.
Script worlds and the channel are not: they sit inside Servo's script engine. The ways
there are to bring them to Servo upstream, or to carry a patched Servo. The Servo
project closed its WebExtensions request as "not planned" in November 2026, so the
script worlds would have to be argued for as an embedding feature, not as extensions.

Until then a tab that needs an extension is a QtWebEngine tab.

## Acid3

[Acid3](http://acid3.acidtests.org/) scores 100 of 100 in kweb as Kite sets it up.
Servo 0.8.0 as published scores 83. Thirteen of the points are fixes to Servo. The
last four are subtests that check what the standards have since changed, which no
browser following today's standards passes (Chrome scores 97 and Firefox 96, by
Wikipedia's count): kweb passes them by following the older rules in those four
places, which is a setting (`engine.kwebAcid3Rules`, Settings → Browsing, on unless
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

1. **A page in a tab.** Done on this branch.
2. **A browser's basics:** the context menu and drop-down lists (done), dialogs,
   sign-in and permission prompts, file pickers, input methods, proxy and language
   settings, an engine per profile for private windows. All of it is kweb's and Kite's own work on top of what
   Servo already reports.
3. **Painting on the GPU:** a rendering context of kweb's own that shares a texture
   with Qt's scene graph, instead of the copy.
4. **Kite's addresses and requests:** `kite:` and `moz-extension:` through Servo's
   protocol registry; redirects and header changes.
5. **Script worlds and the channel**, in Servo. Then content scripts, the extension
   API, plugins' page scripts, passwords and forms.
6. **What Servo lacks outright:** downloads, find, printing, a sandbox, Media Source
   Extensions. Upstream or in kweb, one by one.
7. **Replacing QtWebEngine** when a day's browsing no longer needs the switch back.

Stages 5 and 6 are measured in years of Servo's progress, not in Kite releases.

## Building

kweb is a Cargo feature of the `kite` crate, on by default on this branch:

```sh
crates/kweb/servo-patches/prepare.sh        # once, and after a patch changed: Servo's crates with kweb's patches
cargo build                                 # Kite with kweb
cargo build -p kite --no-default-features   # Kite as before, QtWebEngine alone
```

The first step makes `third_party/servo` (not in git). Cargo needs it to be there for
any build of this workspace, also one without kweb.

- The first build compiles Servo: about 850 crates. SpiderMonkey comes as a prebuilt
  archive that its build script downloads. Needs clang, cmake, Python and gperf.
- The debug `kite` is about 1.8 GB with kweb (0.44 GB without); a rebuild after a
  change in Kite takes about as long as before.
- `kite-core` uses rusqlite 0.38 instead of 0.41: Servo's network code uses that one,
  and only one SQLite can be linked into a program.
- The Flatpak and AppImage builds are not set up for kweb. They build offline, and
  SpiderMonkey's download is one of the things that needs an answer there.

## Measured

On the development machine (24 threads), debug build with optimised dependencies:

| | |
|---|---|
| example.org in `shot`: first picture / load finished | under 0.1 s / 0.27 s |
| Wikipedia article in `shot`: load finished | 0.42 s |
| Kite with one kweb tab on a Wikipedia article: memory of Kite's own process | 0.97 GB |

Speed against QtWebEngine has not been measured.
