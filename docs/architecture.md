# Architecture

Kite is a web browser with a Rust core, a QML interface and two engines that render the pages:
QtWebEngine (Chromium), and kweb, Kite's own on Servo ([kweb.md](kweb.md)), which is chosen in
Settings or for a tab. It's modelled on Falkon, and several QML files still name the Falkon class they correspond
to. Extensions are Firefox WebExtensions, implemented by Kite itself rather than by Chromium.

## The layers

```
                     ┌──────────────────────────────────────────────┐
                     │ crates/kite/qml, crates/kite/plugins         │
                     │ The interface: windows, tabs, menus, settings│
                     └───────┬───────────────────────────┬──────────┘
          QML singletons     │                           │  WebEngineView,
          (cxx-qt)           ▼                           ▼  WebEngineProfile
┌────────────────────────────────────┐      ┌──────────────────────────────┐
│ crates/kite/src                    │      │ QtWebEngine / Chromium       │
│ Browser, Extensions, Passwords,    │      │ The pages themselves         │
│ FormFill, the App state            │      └──────────────▲───────────────┘
└───────┬──────────────────▲─────────┘                     │ schemes, request
        │ plain Rust calls │ C ABI (ffi.rs)                │ interceptor, cookies
        ▼                  ▼                               │
┌───────────────────┐  ┌───────────────────────────────────┴──┐
│ crates/kite-core  │  │ crates/kite/cpp                      │
│ Data and logic,   │  │ What only C++ can do: start-up,      │
│ no Qt, unit tested│  │ QtWebEngine hooks, printing          │
└───────────────────┘  └──────────────────────────────────────┘
```

A tab that kweb shows has a `KwebView` (`cpp/kwebview.cpp`) where the drawing has the
`WebEngineView`: it reaches the engine (`crates/kweb`) through `src/kwebview.rs`, and what its pages
ask the network for is judged in `src/kweb_requests.rs`.

**Where new code goes:** logic and data go in `kite-core`, where they can be tested without Qt. The
`src/` layer exposes them to QML. C++ is only for what Qt offers no other way to reach. QML holds the
interface and the state that belongs to it, such as which tabs a window has.

## Repository layout

| Path | Contents |
|---|---|
| `crates/kite-core/src/` | The core library, see [below](#kite-core-data-and-logic) |
| `crates/kite-core/src/webext/` | The WebExtension platform |
| `crates/kite-core/src/webext/js/` | The `browser.*` API and the scripts injected into pages |
| `crates/kite-core/examples/` | Developer tools: `amo-install`, `dnr-check`, `kwallet-check` |
| `crates/kweb/` | kweb, Kite's own engine on Servo, and its patches to Servo ([kweb.md](kweb.md)) |
| `crates/kweb-*/` | What kweb is made of besides, each a part of its own: sound and video, calls, the camera, printing, the sandbox … (the table under "How it is built" in [kweb.md](kweb.md)) |
| `crates/kite-bus/` | How Kite connects to the D-Bus buses (with zbus), shared by `kite-core`, `kweb-capture` and `kweb-push`: in a Flatpak also through `xdg-dbus-proxy` before 0.1.6, which zbus no longer minds by itself; and how the desktop's portals are asked |
| `crates/kite/src/` | The QML singletons and the C ABI |
| `crates/kite/src/js/` | Page scripts: fingerprint protection, wake lock, Web MIDI, scrollbars, Google sign-in identity, the light look and the context menu on sites that want neither, pointer lock, kweb's developer tools, what the Page Info window asks a page |
| `crates/kite/cpp/` | The C++ layer |
| `crates/kite/qml/` | The interface, see [ui.md](ui.md) |
| `crates/kite/plugins/` | Plugins that ship with Kite, see [plugins.md](plugins.md) |
| `crates/kite/icons/` | Kite's own icons, used as a fallback icon theme, and a link to the application icon: compiled in, it's the window's icon when none is installed |
| `crates/kite/build.rs` | Compiles the QML module and resources, including every plugin file |
| `data/` | Desktop file, application icon and AppStream metainfo |
| `packaging/appimage/` | `build-appimage.sh`, and `install-appimage.sh`, which installs or updates an AppImage for the user |
| `flatpak/` | The Flatpak manifest, the crate list it builds offline from (`update-cargo-sources.py` remakes it), and `make-site.sh`, which turns a build into the repository users update from; `.github/workflows/flatpak.yml` runs both on a release |

## Start-up

1. **`main()` in `src/main.rs`** reads the arguments (`--profile`, `--private`, URLs) and, when
   several profiles exist and the user asked to choose, runs the picker as a separate process
   (`kite --pick-profile`, `cpp/profiles.cpp`). The profile has to be known before QtWebEngine starts.
   With parental controls set up, a profile that isn't a child's opens only with the parent
   password (`parental_gate`, see [parental-controls.md](parental-controls.md)).
2. **`state::init`** opens the profile and builds the global `App` (`src/state.rs`), reached from
   anywhere through `app()`.
3. **Chromium flags** are set from settings, because they can't change later. That's why proxy and
   overlay scrollbar settings need a restart.
4. **`kite_bootstrap` in `cpp/bootstrap.cpp`** registers the URL schemes, initialises QtWebEngine,
   creates the `QApplication` and loads the `Main` QML component.
5. **Profile hooks:** when `Main` is created, the C++ layer installs the scheme handlers, request
   interceptor and cookie hooks on its profiles (`kite_install_profile_hooks` in `cpp/glue.cpp`), then
   calls `Main.start()`.
6. **`Main.start()` in `qml/Main.qml`** installs the page scripts, then restores the session or opens
   the first window.

## How the layers talk

### QML to Rust: the singletons

`cxx-qt` turns Rust structs into QML singletons, imported with `import org.kde.kite`:

| Singleton | File | Covers |
|---|---|---|
| `Browser` | `src/browser.rs` | Settings, history, bookmarks, sessions, search, site settings, downloads, plugins, printing |
| `Extensions` | `src/extensions.rs` | Installing extensions, the API calls from their pages, effects back to QML |
| `Passwords` | `src/passwords.rs` | The password store and its backends |
| `FormFill` | `src/formfill.rs` | Saved addresses and form autofill |

Rust gets called with strings and JSON, and answers the same way or through a signal. Slow work runs
on a thread and comes back through `qt_thread().queue(...)`, because QObjects may only be touched on
the Qt thread.

### C++ and Rust: the C ABI

`src/ffi.rs` holds both directions: `kite_cpp_*` functions are implemented in C++ and called from
Rust, and `kite_*` functions are implemented in Rust and called from C++. Buffers crossing from Rust
are a `KiteBuf`, released with `kite_buf_free`.

| C++ file | Does |
|---|---|
| `cpp/bootstrap.cpp` | Start-up, the application-wide input filter `KiteInputFilter` (Alt menu bar, mouse gestures), favicon tracking |
| `cpp/glue.cpp` | `KiteSchemeHandler` (`kite:`, `moz-extension:`), `KiteInterceptor` (every request), cookie store hooks, DNS over HTTPS, the certificate lookup for `kite:certificate` |
| `cpp/print.cpp` | Qt's print dialog, then CUPS through `lp` or `lpr` |
| `cpp/profiles.cpp` | The profile picker (cards, and the dialog that crops a profile's picture), and the dialog asking for the parent password |
| `cpp/pointerlock.cpp` | Pointer lock for pages on Wayland: the compositor locks the pointer and reports its moves (pointer-constraints, relative-pointer), which `js/pointerlock.js` hands to the page |
| `cpp/activation.cpp` | An xdg-activation token for a window Kite asks another program to show (Show in Folder) |
| `cpp/kwebview.cpp` | `KwebView`, a page shown by kweb as a Qt Quick item |
| `cpp/access.cpp` | The pages kweb shows for screen readers, on the desktop's accessibility bus |
| `cpp/desktopstyle.cpp` | The desktop's application style, and the one Kite draws its windows with |
| `cpp/pixeledges.cpp` | `PixelEdges`, the edges in a picture of a kweb page for the developer tools' measuring |

### Web pages and the browser

Scripts run in Chromium's isolated worlds, which the page can't reach:

| World | Used by |
|---|---|
| `0`, the page's own | Only what pages must see, such as `navigator.wakeLock`, and what's only there, such as `navigator.mediaSession`. Never anything secret |
| `1`, Kite's | Password and form scripts, plugin page scripts, the extension bridge |
| Others | One each per extension, for its content scripts |

A page script tells the browser something by printing a console message that starts with
`Main.frameSecret`. The page can neither see nor forge that secret. `WebTab.onJavaScriptConsoleMessage`
recognises it and routes the rest. Extension pages and the bridge world use a `QWebChannel` object
instead (`qml/ExtBridge.qml`).

## Core components

### kite-core: data and logic

| Module | Responsibility |
|---|---|
| `paths`, `profiles` | Profile folders, the profile list, locks |
| `shared` | `Shared`: the data both the interface and the extension runtime use |
| `settings` | Preferences as a flat JSON object. `defaults()` lists every setting |
| `config` | The `kite:config` page: every setting and its value, to change directly, also those Settings has no control for (like Firefox's about:config) |
| `welcome` | The first-launch page, `kite:welcome`: importing bookmarks, choosing a search engine and how private Kite should be. A level only sets settings that each stay in Settings |
| `db` | Opens `browsedata.db` (Falkon's schema) |
| `history`, `bookmarks`, `favicons`, `downloads` | What their names say. Bookmarks use Falkon's format |
| `session` | The last session, closed tabs and windows, named sessions |
| `search` | Search engines and address bar input (address or search?) |
| `shown` | How addresses are shown where the user decides by them (address bar, link under the pointer, a site's questions, popup windows, history): a site's name that reads as another's ("аррӏе.com" in Cyrillic) as `xn--…`, by Unicode's security report (UTS 39) and much like Chromium; nothing invisible, no name and password before the host. `SiteInView.qml` keeps the end of a name longer than the field in view |
| `sitesettings`, `privacy` | Per-site settings, with what a site was told when it asked to open links of a kind (mailto:, magnet:) and where such links then go, as QtWebEngine keeps neither past the session; tracking parameters and HTTPS upgrades |
| `adblock`, `html_filters`, `filter_syntax`, `safebrowsing` | The built-in content blocker: filter lists, uBO's scriptlets (`resources/`), the rules Brave's engine drops (HTML filters; others put its way), and what each page gets (`page_plan`), which `Main.prepareAdblock` puts in the view's scripts before the page exists; dangerous-site protection |
| `parental` | Parental controls: the parent password, child profiles and what each is held to, the site filter and its lists, safe search ([parental-controls.md](parental-controls.md)) |
| `passwords`, `kwallet`, `formfill` | Saved logins and their backends; saved addresses |
| `sealed` | Cookies sealed on disk, with a key kept in KDE Wallet ([below](#cookies-sealed-on-disk)) |
| `certs`, `certview` | Accepted certificate exceptions; the `kite:certificate` page |
| `revocation` | Certificates that were withdrawn by who issued them, for kweb's pages: Mozilla's list (CRLite) as the `upki` project's mirror has it, in `revoked-certificates/` beside the profiles, one for all of them. Asked for every four hours once kweb runs, on a thread of its own; a set of files is put in use when all of them are there, have the right hash and can be read. A look-up reads some words from the files, so that they needn't be in memory. A Kite under test downloads none (`KITE_TEST_REVOCATIONS`) |
| `reader`, `startpage`, `standin` | Reader view pages (the reader-view plugin extracts the articles); custom start pages; generated stand-in files |
| `backup`, `browser_import` | The settings file; importing bookmarks from other browsers |
| `plugins` | Parses and checks plugin manifests; installs, lists and removes plugin files |
| `translate` | Offline translation for the Translate plugin: Firefox's models, run by the `fxtranslate` engine. Only the list of models and the models a user picks are downloaded, each checked against its hash ([plugins.md](plugins.md)) |
| `plasma/` | The Plasma Integration plugin's side of the desktop: downloads in the panel's progress (`jobs`), KDE Connect (`kdeconnect`), KRunner finding open tabs (`krunner`), media controls (`mpris`, with `players` choosing which page's media the desktop controls, and `pictures` fetching what it shows of it: the desktop is given a file and never an address, or it goes online for it itself) |
| `desktopcolors`, `privatecolors` | The desktop's colours inside a Flatpak when they change while Kite runs (the sandbox keeps the `kdeglobals` it started with); the purple of private windows, and the colour scheme that gives their titlebar the same |
| `midi` | MIDI devices for Web MIDI, through ALSA's sequencer, loaded when needed |
| `instance` | One Kite to a profile: what's started on an open profile hands its URLs to the Kite that has it, and ends |
| `kwin`, `screensaver` | KWin scripting (picture-in-picture staying on top); screen inhibition |
| `crashlog` | The log file and crash reports in `logs/<profile>/`; scrambling addresses (all of them once a private window has opened, see `kite/src/crash.rs`) |
| `zmachine` | A Z-machine, version 3, and the story it runs, Zork I (`resources/zork1/`, MIT): the game behind the prompt of a crashed or failed tab's screen |
| `filemanager` | Show in Folder: asking the file manager (`org.freedesktop.FileManager1`, which the Flatpak may talk to), or the portal from inside a sandbox that doesn't allow that, to open a file's folder with the file selected. With the portal, the connection is kept until the request has ended: xdg-desktop-portal stops answering if the caller leaves while the file manager is still starting. The activation token for its window on Wayland comes from `cpp/activation.cpp` |
| `net` | Kite's own requests (lists, suggestions, add-ons, what extensions fetch through Kite): whose certificates they accept, how long they wait, and the way out they take. `Route` is that way, from "privacy.proxy": one answer for Chromium's switches, Kite's own client, the certificate lookup and yt-dlp. A proxy that is asked for and can't be used is no way out at all, never the direct one |
| `util` | Small helpers: timestamps as Falkon stores them, atomic file writes, a URL's host, safe names for files others named, and the names of QtWebEngine's spelling dictionaries (`resolve_spell_languages`; kweb's are `crates/kweb-spelling`) |
| `camera`, `location` | The camera in the Flatpak, through the desktop's portal; where the user is, from GeoClue |
| `fillfields` | Which saved login or address goes into which field, for kweb's pages |
| `httpleads` | Where a site's http address leads, before the user is asked about it with HTTPS-only |
| `lockedkey` | A key kept in memory that is never written to swap |
| `settings_index` | What the Settings pages say, for searching them |
| `speech_models`, `widevine` | Getting the models for speech to text; getting Google's Widevine, when the user asks for it |
| `external` | Starting outside programs with Kite's environment and files kept from them: native messaging hosts and an external download manager (arguments split like a shell's, never run through one) |

### kite-core: the WebExtension platform

| Module | Responsibility |
|---|---|
| `webext/amo`, `xpi`, `registry` | Finding, downloading, unpacking and tracking extensions |
| `webext/manifest`, `i18n`, `matchpattern` | `manifest.json`, `_locales`, URL patterns |
| `webext/scripts`, `js/` | The `browser.*` API injected into extension pages and content script worlds |
| `webext/runtime` | The API backend: messaging, tabs and windows mirror, storage, alarms, menus and more |
| `webext/identities` | The containers as extensions know them (`contextualIdentities`), with Firefox's icons |
| `webext/storage`, `dnr`, `blocking`, `compat` | `browser.storage`; `declarativeNetRequest`; blocking `webRequest`; shims for Firefox internals |
| `webext/native` | Native messaging: finding hosts, framing, running them |

`Runtime` knows nothing about Qt. A call goes in and a list of `Effect`s comes out, so it can be
tested without a browser. See [An extension API call](#an-extension-api-call).

### crates/kite/src

| File | Responsibility |
|---|---|
| `main.rs` | The entry point, arguments, Chromium flags |
| `spelldicts.rs` | Where QtWebEngine finds its spelling dictionaries: the system's folder, or in an AppImage those made here from the Hunspell ones |
| `crash.rs` | The logger (stderr and `kite.log`), the panic hook and the signal handler for native crashes |
| `postscreen.rs` | For the screen of a crashed tab or a failed load (`PostScreen.qml`): what Kite and the machine are, and the games under way |
| `state.rs` | `App`, the process-wide state, and background updaters |
| `browser.rs`, `extensions.rs`, `passwords.rs`, `formfill.rs` | The QML singletons |
| `ffi.rs` | The C ABI, serving `kite:` pages (`serve`) and intercepting requests (`kite_intercept`) |
| `rpc.rs` | The API transport for extension pages in sub-frames, where the `QWebChannel` isn't available |
| `native_hosts.rs` | The running native messaging hosts |
| `kwebview.rs` | kweb for `cpp/kwebview.cpp`: the engine, its settings, the C functions a view is made of, and what its pages are served by Kite |
| `kweb_requests.rs` | What becomes of the requests of kweb's pages: the content blocker's rules, extensions' and Kite's own, as `kite_intercept` does for QtWebEngine's |
| `containers.rs` | What a container's pages keep, in both engines, and its going |
| `sealed.rs` | QtWebEngine's cookies from and to the sealed store |
| `cookies.rs` | Both engines' cookies as extensions have them (`cookies.*`): seen together, removed from both, set in each that shows pages |
| `siteanswers.rs` | What sites were answered when they asked for the user's location or to show notifications, for both engines |
| `push.rs` | Push messages for kweb's service workers (`kweb-push`): when a site may get them, and telling its worker |
| `pagesave.rs`, `errorreport.rs` | Saving a page kweb shows; the report that "copy" on an error page makes |
| `access.rs`, `devstats.rs` | kweb's pages for screen readers (with `cpp/access.cpp`); the figures of the developer tools' performance part |
| `dictation.rs`, `translator.rs`, `widevine.rs`, `ytdlp.rs` | What the windows show of these, and their downloads: speech to text, offline translation, Google's Widevine, the video download plugin's yt-dlp |
| `startpage.rs` | The `kite:start` page |

### The main QML objects

| Object | File | Owns |
|---|---|---|
| `Main` (one) | `qml/Main.qml` | Web profiles, the windows, the action list, session saving, plugin helpers, page scripts, answering extensions' UI requests |
| `BrowserWindow` (one per window) | `qml/BrowserWindow.qml` | `tabModel`, tab groups and trees, split view, `runAction`, the window's menus |
| `WebTab` (one per tab) | `qml/WebTab.qml` | One `WebEngineView` and everything per-page: loading, permissions, certificate errors, unloading |
| `ExtBridge` (one per view) | `qml/ExtBridge.qml` | A view's end of the web channel: the object pages are shown (`channel`, signals and functions only), and beside it whose view it is |

**A `WebTab` must not be the delegate of the `Repeater` over `tabModel`.** The delegate is a small
item that creates the tab with `webTabComponent` and retires it. A removed delegate loses its QML
context at once but is deleted a moment later, and a script result arriving in that gap crashes
inside Qt. Keep this structure.

## How things flow

### Changing a setting

1. Settings and the palette call `Browser.setSetting(key, json)`. In the Settings window a change
   waits in `pending` (`PreferencesWindow.set`) until Apply, which `applyChanges` saves; pages read
   through `get`, which sees what's waiting.
2. `set_setting` in `browser.rs` stores it, applies anything Rust acts on itself, and emits
   `settingChanged`.
3. The `Connections` on `Browser` in `Main.qml` reacts. Keys listed in `liveKeys` update
   `Main.liveSettings`, which the interface binds to. Keys in `profileKeys` are reapplied to every
   profile, and some keys rebuild the page scripts.

### A request

Every request from a page QtWebEngine shows goes through `KiteInterceptor` to `kite_intercept` in `ffi.rs`, **on the UI
thread, so anything slow there stutters the interface and video**. In order, it handles: private
windows in a child's profile that may have none, the child's list of sites, dangerous-site protection for page loads, tracking parameters and HTTPS upgrades, `webRequest`
listeners and `declarativeNetRequest`, then the content blocker. The requests of kweb's pages are
judged by the same rules, away from the UI thread (`kweb_requests.rs`).

### A kite: page

`KiteSchemeHandler::requestStarted` in `glue.cpp` receives it. Almost all go to `serve` in `ffi.rs`,
which matches on the page name:

`kite:start` (with `speeddial`, `newtab` and `home`), `kite:search`, `kite:favicon`, `kite:startpage/…`,
`kite:reader`, `kite:dangerous`, `kite:blocked` (parental controls), `kite:https-only`, `kite:welcome` and `kite:config`.

`kite:certificate` is the exception. It answers later from C++, after its own TLS connection. Any web
page can link to a `kite:` address, so pages that act on their parameters check the request's
initiator first.

`kite:config` (`kite_core::config`, with `config_page.js`) lists every setting. It's refused to web
pages, as it can change settings. Its changes come back as console messages with a secret token only
that page has: `WebTab.onJavaScriptConsoleMessage` passes them to `Browser.configCommand`, which goes
through the same steps as `setSetting`.

### An extension API call

```
extension code: browser.tabs.create(...)
  ▼  js/api_core.js                the promise-based API
  ▼  the bridge world (js/bridge.js), the WebChannel, or rpc.rs in sub-frames
Extensions.call(...)               src/extensions.rs
  ▼
Runtime::call(...)                 webext/runtime.rs: checks the token and permissions
  ▼  returns Vec<Effect>
Extensions::apply(...)
  ├─ Reply / Deliver   → back to the extension's pages
  ├─ Ui                → Main.onUiRequest, which does it and answers through ui_reply
  ├─ Native            → native_hosts.rs
  └─ Changed           → QML refreshes its toolbar buttons, menus and so on
```

Effects from other threads go through `apply_effects_async`.

### Native messaging

`runtime.connectNative` produces `Effect::Native(NativeOp::Connect)`. `native_hosts.rs` finds and
starts the host with `webext/native.rs`, whose threads hand messages to
`Runtime::native_message` and `native_closed`. Hosts get none of Kite's open files, and none of the
AppImage's environment.

### Saving a session

`Main.saveSession()` collects each window's tabs with `WebTab.saveState()` and passes them to
`Browser`, which writes them through `kite_core::session`. On start-up, `Main.restoreWindow` recreates
tabs *lazily*: a restored tab has only a `pendingUrl` until it's on view (`WebTab.wake()`).

### Profiles, private windows and containers

`Main` holds `profile`, `privateProfile` and one profile per container (`containerProfile`). Each gets
the same hooks and scripts (`allProfiles`, `installUserScripts`). Extensions only run in private windows
if allowed. `kite --private` uses a throwaway profile folder, deleted at exit. It is in memory
(`Profile::open_private`, `util::memory_dir`: `/dev/shm`, else another folder that is a tmpfs), as is
what private pages need files for (`Config::private_dir` in kweb): nothing of either is to be on a
disk. What a crash left there goes at the next start.

The containers are one setting, `privacy.containerList`. Settings and extensions
(`contextualIdentities`, `webext/identities`) both change that list, and each hears of the other's
changes: `Runtime::containers_changed` compares it with what extensions were last told. Extensions know
a container by a number (`firefox-container-<n>`), made from its id so that it stays the same, and by
Firefox's names for colours. While an extension with that permission is enabled, container tabs stay on.

## Getting out of trouble

| Command | Does |
|---|---|
| `kite --no-plugins` | Runs no plugin in this session. Nothing stored changes |
| `kite --debug` | Shows tools for looking into Kite. For now: the lists Dangerous Sites checks against, and how an address is checked (Settings → Browsing) |
| The log | `logs/<profile>/kite.log` (`kite.prev.log`: the run before), and `last-crash.txt` after a crash |
| `kite --factory` | Saves the settings to `settings-before-factory.json` in the profile, plus an untouched copy in `settings-before-factory.original`, then starts with the defaults. Run before anything reads the settings, since they may be what's broken. Bookmarks, logins, extensions and sessions stay |

The saved `.json` can be imported in Settings → General. It leaves out what an import always does, such
as window positions and the download folder, and drops values of the wrong type. `.original` has
everything, byte for byte.

### Cookies sealed on disk

`privacy.sealCookies` (on by default), decided once at start (`sealed.rs`, `kite_core::sealed`).
With a key from KDE Wallet (folder `Kite`, entry "Kite Safe Storage", made when first needed),
QtWebEngine's profiles keep cookies in memory only (`NoPersistentCookies`, Main.qml). glue.cpp
`restoreSealedCookies` gives each profile its stored cookies as it is made and tells Kite every
change; a thread writes the stores that changed every 3 s, and `main` once more after the event
loop. QtWebEngine's own `Cookies` database is taken in and deleted at start. kweb gets the same key
(`kweb::set_storage_key`) and seals its jar. Without a key (no wallet, or it refused) both engines
keep cookies unsealed for that run, the sealed files are left, and the next start with the key puts
the two together; the first window says why sites have logged you out. No window is there before the
wallet has said whether it is: that is waited for 25 s if there are sealed cookies, else 3 s
(`KWallet::available_within`). Clearing goes to the sealed store at once (`sealed::clear`,
`remove_hosts`), since QtWebEngine's own telling of it may come after Kite has gone; without the key
the sealed files go as well. Tests never reach the real wallet: `KITE_TEST_WALLET=none`, or
`KITE_TEST_WALLET_BUS` for a stand-in on a private bus (`kwallet.rs`).

## Things that will bite you

| Trap | Why |
|---|---|
| Never put a `WebTab` directly in a `Repeater` | Script results then crash Qt, see [above](#the-main-qml-objects) |
| A page woken from being unloaded has no favicon helper | Reading its icon crashes, so `WebTab.faviconOut` keeps it off the favicon provider. Qt puts views back on it by itself, so saving an icon (`kite_cpp_save_favicon`) takes every other view off for the request |
| Settings: Apply saves before it empties `pending` | Emptying it makes the page read the settings again at once; read before they're saved, controls show the old values |
| Twinned `FormLayout`s line up a turn of the event loop late | So a settings page (`PageColumn`) is shown only once that's done, or its rows jump |
| QtWebEngine finds spelling dictionaries by file name | Distributions name them `en_US.bdic`; `util::resolve_spell_languages` turns "en-US" into that |
| Qt can't remove a request header, only empty it | Client hints are emptied when Kite poses as another browser, only the ones Chromium added |
| A page load keeps the headers of its first request through all its redirects | With the user agent for one site (Google's sign-in, YouTube, one chosen in Site Settings) it told the next site the wrong one, while its page said another. `Main.beginsAnew` has the load begin anew where the name changes, in tabs and pop-up windows, before anything is asked of the new address |
| YouTube stops videos for visitors it doesn't know if the browser isn't the one it says | QtWebEngine's user agent without "QtWebEngine/…" reads as Chrome's, and YouTube's check finds out that it isn't. YouTube's pages and all they load are given the full one (`ffi.rs`, `user_agent_for`; `js/identity.js`), `web.ownNameOnYouTube` |
| `frame.runJavaScript` needs a callback | Qt doesn't run it otherwise; pass `() => {}` |
| `Array.prototype.flatMap` doesn't exist in Qt's JavaScript | Use `reduce` and `concat` |
| A `.js` import named `Keys` hides the attached `Keys` | Pick another name for the import |
| QML type names are global to the module | Files of plugins shipped with Kite included, so a duplicate name clashes |
| A plugin's text renders as markup in Qt labels and dialog titles | `kite_core::plugins` refuses `<` in everything shown, because installed plugins come from anyone |
| A property can't be called `left`, `right`, `top` and so on | They're `FINAL` on `Item`, and the file fails to load |
| `kite_intercept` runs on the UI thread | Keep it fast |
| The UI thread waits for blocking `webRequest` listeners | Their pages' API calls normally come through it, so a listener that asked for a tab before answering would wait for itself. While a page has a question open, its calls go over the connection the question came by (`blocking.rs`, `Runtime::call_while_asked`) and are answered from that thread; what they do to windows and tabs follows once the UI thread is free |
| A QtWebEngine profile does nothing about cookies before its first page | In one with only unloaded tabs, what is set or deleted waits. `Main.wakeContainer` loads an empty page in it first |
| QtWebEngine doesn't tell of the cookies it has stored itself | Without KDE Wallet it keeps them in its own database and sends them to sites, but `loadAllCookies()` lists none. So `kite_known_cookies` reads the database as the profile is made, before QtWebEngine opens it |
| Blocking third-party cookies also denies those frames all storage | Chromium has one check for both, and Qt's cookie filter can't tell them apart. `src/js/third_party_storage.js` gives such frames `localStorage` and `sessionStorage` in memory only, so embedded players don't crash. IndexedDB and the Cache API stay refused |
| A redirect from the request interceptor never finishes on a page a service worker answers for | The tab stays blank. So page loads are decided first, in `WebTab.onNavigationRequested` through `ffi::page_load_redirect`, which rejects them and loads the new address. The interceptor keeps redirecting only what can't be loaded again, like form posts. Either way the tab says which one it is (`tabId` for extensions' `webRequest` listeners): a request doesn't |
| A page's Trusted Types policy binds content scripts too | QtWebEngine doesn't leave its script worlds out of `require-trusted-types-for 'script'` as Firefox and Chrome do, so `script.src = runtime.getURL(…)` and `innerHTML = …` throw on YouTube and the like. `js/trusted_types.js` lets an extension's own files through as script addresses, by a policy made in that world when first needed. Other strings stay refused, as does everything on a page that lists its policies (`trusted-types …`) |
| The AppImage only has the KDE plugins it was given | `build-appimage.sh` lists them, as it doesn't use the system's. Without `kio_file`, KDE's file dialog stays empty, and the scanner can't see what's only loaded at runtime |
| With a `.home` or `.config` folder beside the AppImage, the desktop's settings aren't in Kite's home | `kite_core::portable` puts the user's own folders first in `XDG_CONFIG_DIRS` and `XDG_DATA_DIRS`. Otherwise Plasma's Qt integration colors windows by the scheme's name, which it finds, and KColorScheme doesn't: dark text on a dark ground. Such a home has no `user-dirs.dirs` either, so the folder for downloads is `Downloads` in it (`settings.rs`), and yt-dlp is looked for in it (`ytdlp.rs`) |
| Only a shown tab may hold a certificate warning open | Chromium holds the site's other requests meanwhile (`WebTab.shownInPane`) |
| `web.url` is the page a tab is going to, not the one it shows | For a load Kite starts itself (a typed address, an address it cleaned of tracking parameters, an extension's `tabs.update`), it changes before the new page is there, while the old one still runs and still talks to Kite. A page can have Kite start such a load. So "which site is this" for anything a page asks for or is handed (saved logins and addresses, permissions kept per site, where an extension may run its script) goes by the loaded document: `WebTab.shownUrl()`, `ExtCall.documentOf(view)`, `Main.showsCheckedPage`. What is handed to a page says whose it is (`origin`), and the page's script checks that (`forms.js`) |
| What the web channel shows a page, the page can also write | Properties of a published object are the page's to set, and a property holding an object hands over that object. So `ExtBridge.channel`, the published one, has signals and functions and no property but a read-only `viewKind`; the view's key, tab and window are on `ExtBridge` itself, which the channel doesn't reach. A view registers `bridge.channel`, never `bridge` |
| A view of an extension's own stays on that extension's pages | Popup, sidebar, options and background views have the channel in the page's own world and may use the clipboard. Each refuses to go anywhere else (`ExtCall.staysHome`) and opens links to the web in a tab (`ExtCall.mayOpenFrom`), which is not done from inside `onNavigationRequested`: that crashes |
| An extension's file is found by its path decoded once | `ffi::extension_path`. That text is checked against `web_accessible_resources` and then looked up (`Extension::file`). Checked as written and looked up decoded, `page.html%3F.png` passed for a picture and served the page |
| Text that isn't Kite's own is drawn as markup unless told otherwise | A page's title, an address, an add-on's name: Qt's labels, tooltips and menu entries take text that looks like markup for markup, draw it, and fetch a picture it names themselves, past everything set for pages. A label gets `textFormat: Text.PlainText`. A tooltip, a menu entry and a message box can't be told, so their text goes through `plaintext.js` (`PlainText.plain`, `menuText`, `escaped`). A notification's text is escaped in `Main.showNotification` |
| `kite:config`, `kite:welcome` and the warning pages are origins of their own | Served with a sandbox header (`ffi::stands_alone`, `glue.cpp`), so no other `kite:` page can open one and read it (a copied start page could, and take the token that changes settings). A page served that way keeps nothing, loads nothing of Kite's and talks through the console: one that needs storage or Kite's other pages can't be |
| A `kite:` page is one origin with all the others | The ones not listed above. `kite:config` was one of them, and can change every setting. So no address from outside goes into a link or a reload on one without being checked to be the web's (`ffi::web_address`, `startpage::is_web`): a `javascript:` link would run as Kite's own page, and a `kite:` one be asked for by it. The warning pages, which web pages can lead to, run only their own script (`ffi::warning_policy`) |

## On disk

Everything is under `~/.local/share/kite/`, or `$KITE_DATA_DIR` if set:

```
profiles/<name>/
    settings.json     preferences
    browsedata.db     history, icons, search engines, site settings
    bookmarks.json    bookmark tree
    session.json      last session, closed tabs and windows
    sessions.json     sessions saved under a name
    profile.lock      held by the Kite that has the profile open
    avatar.png        the profile's picture, if it has one
    instance.sock     where that Kite takes URLs from others started on the profile
    downloads.json    download history
    adblock/          filter subscriptions
    extensions/       registry.json, storage.db and the unpacked extensions
    webengine/        Chromium's storage: local storage; cookies in Cookies.sealed (sealed.rs) or,
                      unsealed, Chromium's own Cookies database
    webengine-containers/<id>/   the same, a container's
    kweb/             kweb's: cookie jar (cookie_jar.json.sealed), local storage (kweb/containers/<id>/: a container's)
parental.json             parental controls: the parent password (hashed) and what each child may do
sitefilter/               the site filter's lists, for all child profiles
speech-models/            models that turn speech into text
profiles.json             the picker's choices: ask at startup, the profile picked last, the default profile's name
logs/<profile>/           kite.log, kite.prev.log, last-crash.txt (logs/private/ for --private)
native-messaging-hosts/   Kite's own native messaging manifests
plugins/<id>/             plugins installed from a file
```

QtWebEngine's disk caches are in Kite's cache folder (`~/.cache/kde/kite/`, as Qt names it),
one per profile: `profiles/<name>/QtWebEngine/default` and `…/container-<id>`. (QtWebEngine
names its default by the profile's `storageName` alone, which made all of Kite's profiles share
one cache; the old shared `QtWebEngine/default` and `container-*` are removed at start.)

## Building and testing

```sh
cargo build
cargo test --workspace
node --test crates/kite-core/src/webext/js/*.test.js crates/kite/qml/*.test.js crates/kite/plugins/*/*.test.js
```

Keep logic testable: the plain `.js` files next to the QML (`fuzzy.js`, `palette.js`, `tabtree.js`)
and Rust in `kite-core` are tested directly. Some tests also compare files with each other. For
example, `palette.test.js` fails if a checkbox in Settings is missing from the command palette, and
a test in `browser.rs` checks that every plugin is registered.

## Common changes

**A new setting**
1. Add its default in `defaults()` in `kite-core/src/settings.rs`.
2. Add its control to the right page in `qml/PreferencesWindow.qml`.
3. If it's a plain checkbox, add it to `TOGGLES` in `qml/palette.js` (a test enforces this). Other
   settings pages can go in `CHOICES`.
4. To react without a restart, add it to `liveKeys` in `Main.qml` and bind to
   `app.liveSettings["your.key"]`.

**A new action with a shortcut**
1. Add it to `coreActions` in `Main.qml`. Users can then rebind it, and it's in the palette.
2. Add a `case` to `BrowserWindow.runAction`.
3. Give it an icon in `ACTION_ICONS` in `palette.js` (a test enforces this).
4. Optionally, add it to the menus listed in [ui.md](ui.md). Menus don't pick up actions by themselves.

**A new `kite:` page**
Add a branch to `serve` in `ffi.rs`, with the page in `kite-core` where possible. Escape everything
that comes from outside, and check the initiator if loading it does anything. An address from
outside that becomes a link goes through `web_address` first; a page web content can reach gets a
policy like `warning_policy`.

**A new extension API**
Add the call to the `match` in `Runtime` in `webext/runtime.rs`, and to `js/api_core.js`. If Firefox
only offers it with a permission, check that: for a whole namespace in `namespace_permissions`, for
single calls with `self.require`. An address an extension hands over that Kite then loads or fetches
itself (a tab, a redirect, a popup, an icon, a sign-in window) is held to the web or the extension's
own files, and again at every redirect: Kite's own loads get what a page's would be refused. If it
needs the interface, return a `Ui` effect through `self.ui(...)` and add a `case` to the handler in
`Main.qml`.

**A new toolbar button**
Add it to `catalog` in `qml/ToolbarItems.qml`, and a `Component` for it in
`qml/NavigationToolbar.qml`.
