<p align="center">
  <img src=".readme/kite.svg" alt="Kite logo" width="120">
</p>

# Kite

A KDE web browser written in Rust, modelled on [Falkon](https://invent.kde.org/network/falkon),
with **native support for Firefox WebExtensions** installed straight from
[addons.mozilla.org](https://addons.mozilla.org).

<p align="center">
  <img src=".readme/startpage.png" alt="Kite on Plasma, showing its empty start page" width="900">
</p>

How Kite compares with Chrome and Firefox: [FEATURE_COMPARISON.md](FEATURE_COMPARISON.md).

## Installing

```sh
flatpak install --user https://n4n0gh.github.io/Kite/kite.flatpakref
```

or open <https://n4n0gh.github.io/Kite/> and choose *Install Kite*. Installed this way, Kite is updated
together with your other applications. Each [release](https://github.com/n4n0GH/Kite/releases) also
carries `kite.flatpak` as a single file to download, which updates from the same place, and an
AppImage that needs no Flatpak (see [AppImage](#appimage) below). Each keeps its profiles apart: the
Flatpak's are in `~/.var/app/io.github.n4n0gh.kite/data/kite`, the AppImage's in `~/.local/share/kite`.

**Updating the AppImage with little data.** Between two releases mostly Kite's own program changes, about a
fifth of the file. `appimageupdatetool`, from
[AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate/releases), fetches only that (some 70 MB
instead of more than 300; more when Qt or other libraries are newer too) and keeps the file's name:

```sh
./appimageupdatetool-x86_64.AppImage -O -r /path/to/Kite.AppImage
```

`-O` replaces the file, `-r` removes the old one afterwards. Some programs that look after AppImages, Gear
Lever for one, find the new version but download all of it.

Discover and other software centres show Kite's icon and what an update changes when the repository is
one they list. An install from before that was arranged (December 2026), or from the `kite.flatpak`
file, has it as `kite-origin`, which they pass over: `flatpak remote-modify --user --enumerate kite-origin`
changes that (without `--user` for a system-wide install).

Inside Flatpak's sandbox, a few things are off unless you allow them with Flatseal or `flatpak override`:
native messaging hosts (KeePassXC's, say), importing from other browsers' profiles, Web MIDI
(`--device=all`), and what KWin has to be asked for (`--talk-name=org.kde.KWin`): placing the
picture-in-picture window on Wayland, and keeping private windows out of screen recordings.

The sandbox can't load the application styles installed on your system, only its own: Breeze and Hello
(built in). With any other style, the Flatpak draws with Breeze. It may read your Kvantum theme, for
when Flathub's Kvantum style (`org.kde.KStyle.Kvantum`) is built for the KDE 6.11 runtime Kite uses;
in December 2026 it goes up to 6.10.

## Features

* **Tabs:** the tab bar above or below the address bar, below the page, or as a vertical
  list on either side (hidden with a single tab if wanted; a vertical list can shrink to its
  tabs' icons and open over the page while the pointer is on it); pinned tabs, scroll arrows and
  wheel scrolling, drag to reorder, links/images/text dropped on the bar open in new tabs.
  A tab opened from a link goes beside the tab it came from, and closing it goes back there;
  the tabs are Kite's own or drawn by the application style (Settings → Tabs).
* **kweb, Kite's own web engine (experimental, off by default):** built in Rust on
  [Servo](https://servo.org), beside QtWebEngine. Turned on in Settings → Web Engine, or for one tab
  from the command palette ("Switch this tab's engine"); the address bar shows which engine has the
  page. Each site's pages run in a sandboxed process of their own. It takes Kite's settings, content
  blocking, extensions (those that block requests, such as uBlock Origin, too), plugins, private
  windows and containers, saved logins, printing, spell checking and permission questions, shows
  protected video (Widevine) and does calls (WebRTC), turns speech into text on this computer, can
  be read with a screen reader (Orca), runs sites' service workers (pages that work offline,
  notifications and push messages), and has
  its own PDF viewer, WebGL, media controls and developer tools (console with source maps, elements
  with a font viewer, network, storage, sources, performance, rulers and grids, measuring over the
  page as PixelSnap does, device sizes). Sites it can't show yet can be left to QtWebEngine. The two
  keep cookies apart; "Copy QtWebEngine's cookies to kweb" (command palette, or Settings → Privacy →
  Cookies) logs kweb in to what QtWebEngine is logged in to. What works and what doesn't:
  [docs/kweb.md](docs/kweb.md).
* **Tree-style tabs (optional, for vertical lists):** links open as children of their tab,
  shown nested with guide lines; trees collapse, move and close as a whole, and dragging a tab
  sideways changes its level (Settings or right-click the tab bar).
* **Tab search:** the tab bar's list button or Ctrl+Shift+E searches the open tabs of all
  windows by title and address (private and normal windows aren't mixed).
* **Command palette:** Ctrl+Shift+P or Ctrl+Alt+I finds any action or setting by typing, with
  fuzzy matching: runs actions, switches settings right there, opens the page of those that take more.
* **Tab groups:** named and coloured, collapsible; shown as a group tab on horizontal bars
  and as a file tree in vertical lists; dragged as a whole. Ctrl/Shift+click selects
  several tabs for the tab menu.
* **Split view:** two pages side by side, resizable, each with its own tabs (the tab bar
  splits with them); "Open Link in New Split Tab". A tab goes to the other side from its menu,
  or dragged onto that side's tabs or its page.
* **Tabs to a window of their own:** drag a tab away from the tab bar, or out of the window, and
  let go; with it go its group or, in a tree, the tabs under it. Or "Move to New Window" in its menu.
* **Toolbar and menus:** customizable toolbar, optional classic menu bar (Alt shows it),
  bookmarks toolbar, an extensions panel with pin/unpin.
* **Address bar:** its right-click menu has Paste and Go (Ctrl+Shift+V) and Clear All, as Falkon's,
  and a double click selects the whole address (or a word: Settings → General).
* **Clear Recent History:** Ctrl+Shift+Del, or the menus; it starts out as you last used it.
* **Keyboard shortcuts:** every Kite action can get its own keys (Settings → Shortcuts),
  with conflict warnings and reset to the defaults. Extensions keep the keys they declare.
* **Printing:** the system's print dialog (printer, paper, margins, copies, pages, duplex), with
  the page laid out for the paper chosen and sent to CUPS as a PDF; also from pages' own print
  buttons. It offers the paper of your locale and half-inch margins, whatever the driver's defaults.
  Or save the page as a PDF without printing.
* **Sessions:** open windows and tabs saved under a name, with their groups, trees, containers and
  split view, to open beside what is open or switch to (Sessions menu, or the command palette).
  A tab's menu sends it, or the tabs selected, to a saved session or a new one, and a group's
  menu the whole group: they close here and open again with that session.
* **Plugins:** optional features built into Kite, to switch on and off (Settings → Plugins &
  Extensions, or the command palette). On from the start: Reader View, Picture-in-Picture, Site Code and
  Plasma Integration. Off until you want them: mouse gestures, with the button to choose and strokes of your own to record; and Vim keys,
  to scroll, follow links by typing their labels, open addresses and handle tabs from the keyboard;
  and Video Download, a button in the address bar on YouTube videos and on posts on X (Twitter) that saves the videos with
  [yt-dlp](https://github.com/yt-dlp/yt-dlp) (when it's installed), in the quality you choose, as
  downloads like any other: with progress, pause, and going on after a lost connection or a restart;
  and Translate, "Translate Selection" in the page's context menu, translated on your computer
  with Firefox's translation models (downloaded from Mozilla once per pair of languages).
* **Profiles:** each with its own bookmarks, history, logins and extensions; a picker at startup when
  there are several, where they can be renamed (the default one too) and given a picture, and a
  Profiles menu to open another or manage them (`--profile` still works).
* **Parental controls:** a profile can be a child's. It blocks adult sites by community-kept lists
  (about 550,000 sites, updated by themselves), holds Google, YouTube, Bing, DuckDuckGo and Ecosia to
  safe search that can't be switched off, has no private windows, and can't install extensions or
  plugins, change settings or delete history unless allowed. Leaving it for another profile takes the
  parent password. Set in Settings → Parental Controls; it works inside Kite, and a child's own
  system account is what holds beyond that ([docs/parental-controls.md](docs/parental-controls.md)).
* **Plasma Integration:** control what's playing with Plasma's media controls and media
  keys (MPRIS; Kite downloads the picture for it, so the desktop never goes online for
  it), follow, pause and open downloads in the notification area, find tabs,
  bookmarks and history from KRunner, share with KDE's share menu (the Web Share API), and
  send pages and links to devices with KDE Connect. Private windows are left out by default.
  KRunner needs restarting once to find Kite (`systemctl --user restart plasma-krunner`), and
  the application launcher a new login.
* **Picture-in-picture:** a page's video in a small window above others (address bar
  button, the video's context menu or Ctrl+Shift+]). In kweb the window has the video alone,
  with its own controls, and pages' own buttons for it work. QtWebEngine has none, so there
  the page moves into the window and shows only the video.
* **Reader view:** an article without the rest of the page (address bar button, the View menu
  or Ctrl+Alt+R), with its own text size, line length, font and colours; a plugin, on by
  default; see below.
* **Memory saver:** tabs not shown for 10 minutes (Firefox's threshold; adjustable in
  Settings → Tabs) are unloaded and reload when shown again; tabs playing sound, with
  unsent form input or keeping the screen on stay loaded. Also from the tab menu (on the
  tab being looked at too, which is left for its neighbour first; the menu says why a
  tab can't be unloaded) and `tabs.discard()`. A tab kweb shows comes back without its
  back/forward history and scroll position.
* **Home and new tab page:** an address or a local HTML file, used in place or kept as a copy
  in the profile (`kite:startpage/…`); saving the file reloads it.
* **Settings search:** a field above the Settings sidebar (Ctrl+F) narrows the pages to those
  that mention what you type and opens one at the first match; the command palette finds the
  same settings.
* **Site settings:** per-site zoom, forced dark mode, custom CSS and JavaScript (a plugin, on by
  default, so it can be turned off), autoplay, cookie rules, fingerprint protection and user agent,
  from Settings or the address bar. A zoom back at the default isn't kept as a site's own.
* **Autoplay:** videos and music with sound don't start until you click or type in the page (muted
  ones do); Settings → Browsing allows everything or nothing instead, and a site can have its own choice.
* **Links for a site:** a site that asks to open links of a kind (a webmail for `mailto:`, say) is
  allowed or blocked once, and that is kept: such links then go to it, until you change the answer
  in Page Info.
* **Page info:** a window with a page's technical details (type, encoding, size, meta tags), its
  pictures and media with a preview, to save one by one or all at once, every permission its site
  can be given, and its connection,
  history and cookies. The address bar's site popup lists only what the site is allowed or is using.
* **Honest addresses:** a site whose name only looks like another's, in letters of another script, is
  shown by its true name (`xn--…`), and of a name too long for the address bar its end is shown, which
  says whose site it is.
* **Cookies and certificates:** stored cookies to look through and remove, by site; certificate
  exceptions to accept one certificate for good, and to take that back (Settings → Privacy). In
  kweb, certificates that were withdrawn (after their key was stolen, say) are refused, by the list
  Firefox uses, looked up on your computer.
* **Privacy:** third-party cookies blocked by default (a site whose sign-in window you used
  excepted), Global Privacy Control, tracking parameters removed from addresses, link pings dropped,
  a common user agent (or another browser's, for all sites or one, with matching page properties and
  no client hints), WebRTC limited to public addresses, HTTPS-only mode, DNS over HTTPS, a proxy
  (SOCKS5/HTTP), container tabs (whose data can be cleared one by one), per-site cookie rules and
  fingerprint protection; each can be switched separately. Cookies are kept encrypted on disk, with
  the key in KDE Wallet, and each profile has a cache of its own.
* **Dangerous-site warnings (opt-in, off by default):** pages and downloads checked against
  Google Safe Browsing (with your own API key; only hash prefixes leave the computer) or the
  open malware-filter phishing/URLhaus lists (checked entirely locally). With `kite --debug`, the
  stored entries can be browsed and an address's check explained (Settings → Browsing).
* **Content blocking:** built in, without an extension's memory: Brave's engine with EasyList,
  EasyPrivacy and uBlock Origin's lists and scriptlets (`crates/kite-core/resources/`, GPLv3, from
  [uBlock Origin](https://github.com/gorhill/uBlock); `packaging/update-adblock-resources.py` refreshes
  them). Paused while an extension such as uBlock Origin does the blocking.
* **Passwords:** see below.
* **Downloads:** a panel on the toolbar button with the downloads under way, to pause or cancel,
  and the ones that ended since you last looked (the dot on the button), to open, show in their
  folder or remove; the full list in the Library; Show in Folder opens the file manager with the file selected;
  notifications when one finishes, with a timeout of your choice; or an external download manager (like Falkon's: a program and its
  arguments, `%d` for the address), which private windows and saved pages leave out.
* **PDF documents:** shown in the tab by the engine's own viewer, with its page list, search,
  printing and saving; or downloaded instead, if you turn that off (Settings → Browsing).
* **Settings:** laid out like System Settings, with changes waiting for Apply (or Cancel) at the
  bottom; leaving a page with changes asks first. A search field (Ctrl+F) finds settings, their
  choices and hints, plugins' and Parental Controls' too. Spell checking uses the system's
  dictionaries (Hunspell's for kweb, QtWebEngine's own kind for QtWebEngine, which the AppImage
  makes from Hunspell's where the system has none), listed in Settings → Browsing; a right click on
  a marked word offers others for it.
* **Languages for pages:** sites are asked for pages in your system's languages, as other browsers
  ask (`Accept-Language`, and `navigator.languages` for the page); or in the ones you list, the
  one you'd like most first (Settings → Browsing).
* **Crashed tabs and failed loads** show a start-up screen like a PC's of the 1990s after its
  self-test: what is known of the fault, and an `A:\>` prompt that reloads, goes back or elsewhere,
  copies the report, and hides a game of Zork I (Settings → Appearance → Errors turns it off for the
  plain message).
  *Copy Report* there (or Ctrl+C), and *Copy Details* on the certificate warning, put a report
  for whoever looks into it on the clipboard: what failed, Kite's version, the engines and the
  system, what the page's console and Kite's log said last, and after a crash where it was.
* **Crash reports:** a log of warnings and errors and a report of the last crash, kept on the
  computer (`~/.local/share/kite/logs/<profile>/`) and shown after a crash, with the system's
  backtrace from `coredumpctl` where there is one. Once a private window has been opened, every
  address in both is scrambled until Kite is closed, ordinary windows' too: much of what the
  engines log can't be told to be of one window.
* **Desktop:** Kirigami/Breeze UI following the KDE colour scheme and icon theme, KDE
  notifications, Chromium's overlay scrollbars shown when the pointer nears the edge, Screen
  Wake Lock through the desktop's screensaver inhibition.
* **Web MIDI:** MIDI devices for sites you allow, through ALSA's sequencer (QtWebEngine has no MIDI
  of its own; kweb's is the engine's own, on the same devices and answers). SysEx, which can change a
  device's settings and firmware, is a permission of its own. Top-level pages only.

## Building

Requirements: Rust (rustup), Qt ≥ 6.9 with QtWebEngine (Core + Quick runtime), Kirigami (KF6),
qqc2-desktop-style. QtWebEngineQuick *development* headers are optional. For kweb (Kite's own engine,
built by default): clang, cmake, Python, gperf and GStreamer's development files.

```sh
crates/kweb/servo-patches/prepare.sh      # once: kweb's Servo crates, pdf.js, parakeet.cpp (docs/kweb.md, Building)
cargo build --release
./target/release/kite [URL...]            # --profile NAME, --private, --debug
cargo test --workspace && node --test crates/kite-core/src/webext/js/*.test.js crates/kite/qml/*.test.js crates/kite/plugins/*/*.test.js
```

Developer tools:

```sh
cargo run -p kite-core --example amo-install -- darkreader          # install an add-on headlessly
cargo run -p kite-core --example dnr-check -- <ext-dir> <url>       # evaluate DNR rulesets
```

### AppImage

```sh
packaging/appimage/build-appimage.sh            # release build + bundle → dist/Kite-<version>-<arch>.AppImage
packaging/appimage/build-appimage.sh --no-build # bundle the existing target/release/kite
packaging/appimage/build-appimage.sh --pgo      # built with a profile, as the releases are: twice as long to build, a little faster
```

The script first asks what to do with the result: keep it as a standalone file in `dist/`, or install
it for your user, without root. `--standalone` and `--install` answer in advance, and without a
terminal it stays standalone.

Installing copies the AppImage to `~/.local/bin/kite` (`KITE_INSTALL_PATH` picks another path) and adds
`~/.local/share/applications/io.github.n4n0gh.kite.desktop` and
`~/.local/share/icons/hicolor/scalable/apps/io.github.n4n0gh.kite.svg`. Kite is then in the application menu,
and can be chosen as the default browser in the system settings. To uninstall, delete those three files.

If a Kite AppImage is already installed, the choice is to update it instead: it's looked for in
`~/.local/bin`, `~/bin`, `~/Applications`, `~/AppImages` and `~/.appimages`, and through your desktop
files, so one integrated by AppImageLauncher is found. Each one is replaced where it is, keeping its
file name, even if that has the old version in it. Copies elsewhere, like the ones in `dist/`, are left alone.

To install an AppImage you already have, without building:

```sh
packaging/appimage/install-appimage.sh dist/Kite-<version>-<arch>.AppImage
```

Bundles Qt, QtWebEngine and the KDE QML modules Kite uses (including the `org.kde.desktop` style,
Kirigami's desktop platform plugin and the Wayland client plugins) with
[linuxdeploy](https://github.com/linuxdeploy/linuxdeploy) and linuxdeploy-plugin-qt. Both are
downloaded into `target/appimage-tools` on first use; set `LINUXDEPLOY` / `LINUXDEPLOY_PLUGIN_QT`
to use your own copies, and `QMAKE` to pick the Qt to bundle. The AppImage's own icon (`.DirIcon`) is
a PNG made from the SVG with `rsvg-convert` or Inkscape; with neither installed the build says so and
leaves it out.

The AppImage says where a newer one is found (`gh-releases-zsync`, this project's newest release on
GitHub, pre-releases left out), so [AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate)
and similar tools can update it. They fetch it through `dist/Kite-<version>-<arch>.AppImage.zsync`,
which the build writes and a release has to carry beside the AppImage. `LDAI_UPDATE_INFORMATION` sets
another place, and leaves it out when empty.

The AppImage also carries the build system's glibc and what's tied to it, in `usr/glibc`, and runs on
those on systems with an older glibc. Everywhere else it uses the system's, as its graphics drivers
can need a newer one. Graphics, X11 and sound libraries always come from the system. `KITE_OWN_GLIBC=1`
or `0` forces either way, for testing.

An AppImage needs FUSE to open itself. Where there is none (it says "Cannot mount AppImage"), it can
run unpacked instead:

```sh
APPIMAGE_EXTRACT_AND_RUN=1 ./Kite-<version>-x86_64.AppImage
```

The unpacked files, some 900 MB, stay in `/tmp`, or where `TMPDIR` says, for the next start.

To take Kite along with all it keeps, make a folder beside the AppImage, named as the file is with
`.home` at the end (`Kite-<version>-x86_64.AppImage.home`): profiles, settings and downloads go in there
instead of your home folder. Kite still looks as your desktop does. For the Video Download plugin, put
`yt-dlp` (and `ffmpeg`, and `deno` for YouTube) into that folder and make them executable: Kite looks
there first, then for the installed ones.

### Flatpak

```sh
flatpak-builder --user --install --install-deps-from=flathub --force-clean build-flatpak flatpak/io.github.n4n0gh.kite.yml
flatpak run io.github.n4n0gh.kite
```

The manifest, `flatpak/io.github.n4n0gh.kite.yml`, builds on the KDE runtime and Flathub's QtWebEngine base app
(the runtime has no QtWebEngine of its own), with Rust from the SDK's extension. The build is offline:
`flatpak/cargo-sources.json` lists every crate, and has to be made again after `Cargo.lock` changes,
with `flatpak/update-cargo-sources.py`. yt-dlp, for the Video Download plugin, is bundled, as nothing
outside the sandbox can be run. The Hello application style is built in, pinned to a release of Hello:
`flatpak/update-hello.py` moves it to Hello's latest.

Publishing a release on GitHub runs `.github/workflows/flatpak.yml`: it builds the Flatpak, attaches
`kite.flatpak` to the release, and publishes the repository that installed copies update from to
GitHub Pages, with `flatpak/make-site.sh`. The repository is signed with the GPG
private key in the secret `FLATPAK_GPG_PRIVATE_KEY`; without it the release's Flatpak isn't published.

It also runs `.github/workflows/appimage.yml`, which builds the AppImage with the script above in an
openSUSE Tumbleweed container and attaches it to the release with its `.zsync` file. ffmpeg there is
Packman's, as on the desktop the AppImages used to be made on, so that they play the same video. The
script bundles what the system has and says nothing about what it hasn't, so the workflow looks for one
of each kind of thing in the result, starts it, and keeps a list of the AppImage's files as an artifact
of the run, for comparing one build with another.

Every push to master and every pull request runs `.github/workflows/ci.yml`: the test command above in
the same Tumbleweed container, rustfmt on Kite's Rust code (`rustfmt.toml`), and `cargo audit`, which
checks `Cargo.lock` against RustSec's advisories (also weekly, as advisories come out without a push).

## Architecture

Developer documentation is in [docs/](docs/README.md): the architecture in detail, where each part
of the interface is defined, and how to write and install native plugins, with an example. For a
short version that doesn't expect you to know Rust or QML, start with
[Kite in plain words](docs/in-plain-words.md).

```
crates/kite-core   pure Rust, unit-tested, no Qt
  history, bookmarks (Falkon bookmarks.json format), browsedata.db (Falkon schema),
  sessions, search engines + location-bar logic, site settings, downloads, settings,
  adblock (Brave's engine, EasyList/EasyPrivacy, cached compiled engine),
  privacy (tracking-parameter stripping, HTTPS-only upgrades), startpage (custom start pages),
  safebrowsing (Google Update API v4 + open lists)
  parental (child profiles, the parent password, the site filter and its lists)
  webext/  amo (AMO API client, sha256-verified downloads), xpi, registry,
           manifest (MV2+MV3), i18n, match patterns, storage, dnr,
           runtime (the WebExtension API backend), scripts + js/ (browser.* API)
crates/kite-bus    the way to the D-Bus buses, also through the bus proxies of older Flatpaks
crates/kweb        Kite's own engine, on Servo, with its patches (docs/kweb.md)
crates/kweb-*      its parts: sound and video, calls, camera, printing, spelling, the sandbox …
crates/kite        the application
  src/  cxx-qt QML singletons `Browser` and `Extensions`, C ABI for the glue
  cpp/  thin C++: QtWebEngine init, moz-extension:/kite: scheme handlers,
        request interceptor, cookie store hooks and filter, DNS over HTTPS,
        input filter (menu bar on Alt, drags over the window, scrollbar reveal)
  src/js/  page scripts (Screen Wake Lock and Web MIDI shims, scrollbar styling, fingerprint protection)
  icons/   Kite's own icons (a fallback icon theme in the resources)
  qml/  UI: windows, tabs and tab groups, split view, location bar, menus, library,
        downloads, preferences, extensions window (Kirigami / Breeze)
```

### How WebExtensions work

QtWebEngine's built-in Chromium extension support only covers a handful of APIs
(no `tabs`, `windows`, `menus`, `browserAction`, …), so Kite implements the
platform itself, with Firefox semantics:

* Extensions are served from `moz-extension://<random-uuid>/`; HTML pages get the
  API injected; `web_accessible_resources` are enforced against the requesting origin.
* Background scripts run in a hidden DOM page (Firefox-style event page, also for MV3).
* Each extension's content scripts run in **their own isolated world**; Chromium does
  the `matches`/`run_at` scheduling natively. Files share one global scope as in Firefox.
* A privileged bridge world in each tab owns the QWebChannel and relays calls; each
  extension talks to it over DOM events named with a secret per-session token, so
  neither the page nor other extensions can see or forge its traffic. The token also
  authenticates every call in the Rust runtime.
* `browser.*` and `chrome.*` both return promises, and both take a callback instead (with `lastError`), as in Firefox.
* Cross-origin `fetch`/XHR from extension pages to permitted hosts bypass CORS
  (performed natively), like Firefox.
* `declarativeNetRequest` rules are evaluated in the request interceptor; blocking
  `webRequest.onBeforeRequest` listeners are asked too and can cancel or redirect.
* Content scripts in iframes reach the runtime through the extension's own origin
  (the bridge only lives in the top frame).
* A script or style sheet for a certain frame (`frameId`, `frameIds`) goes into that frame,
  if the extension has a content script there.

Supported namespaces: runtime, extension, i18n, storage (local/sync/session/managed),
tabs, windows, browserAction/action/pageAction, sidebarAction, menus/contextMenus,
scripting, contentScripts, alarms, permissions, management, commands, cookies,
webNavigation, webRequest (incl. blocking onBeforeRequest), declarativeNetRequest, history, bookmarks,
downloads, notifications, topSites, sessions, search, idle, theme, omnibox,
browsingData, identity, dom, contextualIdentities, plus read-only privacy/proxy/browserSettings stubs.

Verified with unmodified AMO add-ons: **Dark Reader** (background, storage, tabs,
content scripts, popup UI), **uBlock Origin** (blocking webRequest, scriptlets in the
page's main world, popup), **uBlock Origin Lite** (DNR blocking incl. surrogate
redirects), **Vimium** (content scripts in every frame), **Firefox Multi-Account Containers**
(containers made, changed and removed, sites that always open in one, hiding and moving their tabs).

## Password manager

Port of Falkon's AutoFill: login forms are detected (including script-driven
and late-rendered ones) in the privileged bridge world, Kite offers to save or
update, and fills saved logins automatically or from the key icon in the
location bar. HTTP authentication can be remembered too.

* **Storage:** **KDE Wallet** over D-Bus, using Falkon's `FalkonPasswords` folder
  so both browsers share logins (where a profile that never chose keeps them, when
  there is a wallet), encrypted with a master password (Argon2id +
  XChaCha20-Poly1305; key only in memory, and there kept out of swap and core dumps where
  the system allows it), or Falkon's plain `autofill` table
  (Falkon-compatible; the default only without a wallet). Switching storage moves
  saved logins along.
* **Cookies on disk:** sealed (Settings → Privacy → Cookies, on by default), with a
  random key kept in KDE Wallet (folder `Kite`, "Kite Safe Storage"), as Chrome on
  Linux keeps its own: a copy of the profile logs no one in without the wallet. In
  both engines; QtWebEngine keeps cookies in memory and Kite writes them, kweb seals
  its cookie jar and HTTP-auth cache. Like Chrome's, it doesn't stop a program run by
  the user, which can ask the open wallet as Kite does.
* **Password generator:** sign-up and change-password fields offer a strong random
  password (length and symbols configurable; look-alike characters left out), filled
  into the confirmation field too; also in the login editor.

## Form autofill

Addresses, names, emails and phone numbers (Settings → Browsing → Forms, on by
default). Fields are recognised by their `autocomplete` tokens or, failing that, by
name/label; focusing one shows the saved entries under it (arrow keys and Enter
work while the page keeps focus), and picking one fills the visible fields of that
form, including country drop-downs. Addresses typed into submitted forms can be
saved or update an existing entry; never from private windows.

* **Storage:** each entry sealed whole with XChaCha20-Poly1305 in `browsedata.db`;
  the random key is kept in KDE Wallet (folder `Kite`) or, without KDE Wallet, in an
  owner-only `formfill.key` file in the profile.
* **Safety:** credentials are only released for the host of the tab's actual URL
  (taken from the view, never from page JavaScript), only to http(s) pages, never
  to extension pages; nothing is saved from private windows.
* **Frames:** login and address forms inside iframes work too, for the frame's own site (as Qt
  reports it). Logins fill by themselves only in frames of the page's site; for another site's
  frame, which could be hidden or misleading, they wait to be picked from the key menu, which
  names that site.
* **In kweb's pages:** Kite's scripts are not walled off from the page there, so none of them is given
  a login or an address: they say which fields there are, and the engine fills in those that can be seen.
* **Import/export:** Firefox/Chrome/Bitwarden CSV and Falkon XML; exports are 0600.

## Private windows

Their pages stay out of history, the saved session, closed tabs, the favicon cache and site
settings (zoom applies to the tab only). What is typed in the address bar isn't sent for search
suggestions. Downloads are listed until the last private window closes, never saved to the list
(the files themselves stay). What their sites store, and what is kept of a video while it plays,
is in the computer's memory and never written to a disk; the same goes for the whole profile of
`kite --private`. Their start page and address bar show only the tiles and bookmarks
you added, unless Settings → Privacy says to show pages from the history there too. Reopen Closed Tab
brings back what was closed in the same private window, for as long as that is open. Only extensions
allowed there run or see anything (below). Things
done on purpose are kept: bookmarks, site settings and
content blocker exceptions. A private window's bars and title bar are purple, to tell it from the
others (Settings → Privacy turns that off). On KDE Plasma (KWin 6.4 or later) private windows are
kept out of screenshots and screen recordings, as the title bar's "Hide from Screencast" does
(Settings → Privacy → Private Windows).

## Reader view

The page's article is extracted with Mozilla's
[Readability](https://github.com/mozilla/readability) (`crates/kite/plugins/reader-view/readability/`,
Apache-2.0) in an isolated world, and shown at a `kite:reader` address, one step in the tab's
history. The address bar, bookmarks, the saved session and extensions go on seeing the page's
own address; a restored session reopens the page itself.

* **Safety:** `kite:` is a privileged origin, so the article is sanitised in Rust (ammonia, with
  an allow list: no scripts, styles, frames or forms; links and images on the web only), and the
  page's Content-Security-Policy forbids scripts as well. Articles stay in memory under random
  ids, so a web page can't link to one and pass it off as another site's.
* **Left out:** videos and other embedded content, and images given as `data:` addresses. Images
  are requested without a referrer, so sites refusing those won't show theirs.

## First launch

A new profile starts on `kite:welcome`. It offers to import bookmarks from another browser on the
computer, lets you choose a search engine (DuckDuckGo, Google, Startpage or Ecosia), then asks how
private Kite should be, from Low to Extreme with High as the default. Each level only sets ordinary
settings, which can all be changed later in Settings; from High up, the search engines' addresses
also lose the parameters that tell them a search comes from Kite (`t=kite`, `client=kite`). Starting to browse
before it's finished skips it with the default level. Quitting halfway brings it back next time,
and it can be opened again at `kite:welcome`. Profiles from before 0.8.0 don't get it.

## Advanced settings

`kite:config` lists every setting and lets you change it, including those Settings has no control for
(like Firefox's `about:config`). Nothing checks that a value makes sense, so the page warns you first. If
Kite stops working, `kite --factory` saves your settings to a file in the profile and starts with the
defaults. To bring them back, import that file in Settings → General. Bookmarks, logins and
extensions aren't touched. `kite --no-plugins` runs no plugins for a session, to rule them out.
`kite --debug` shows tools for looking into Kite: for now, the lists Dangerous Sites checks
against.

## Known limitations

* Blocking `webRequest` listeners are only asked about `onBeforeRequest`, and must answer
  within 250 ms (Qt's request interceptor is synchronous; on pages kweb shows, within
  two seconds); header changes from blocking
  `onBeforeSendHeaders`/`onHeadersReceived` listeners aren't applied.
* `webRequest.filterResponseData`, `runtime.getBackgroundPage`, `find`, `dns`, `tabGroups` and
  themes are not implemented.
* The containers (`contextualIdentities`) API works on Kite's own container tabs, in Kite's
  colours; the icons extensions choose are shown by extensions only. A tab an extension moves to
  another window is loaded again there. The `cookies` API sees and changes the cookies of
  both engines as if there were one, in containers too, but not those of private windows;
  `cookies.onChanged` doesn't tell of QtWebEngine's in containers. `browsingData` keeps to one
  container or certain sites (`cookieStoreId`, `hostnames`) for cookies, and to one container for
  site storage, and to a time range (`since`) for history and downloads; asked to do that with
  anything else, or to clear passwords or service workers by themselves, it refuses.
* Extensions can't set a proxy (`proxy`), for a container or at all. Kite refuses an extension that
  asks for that permission and says why; one that requires it can be installed, with a note that its
  proxy does nothing. A proxy for all of Kite is in Settings → Privacy.
* Native messaging (`runtime.connectNative`, `runtime.sendNativeMessage`) works as in Firefox, for
  extensions with the `nativeMessaging` permission, from their pages rather than content scripts.
  It uses Firefox's host manifests, so a password manager set up for Firefox also works in Kite.
  They're looked for in `~/.local/share/kite/native-messaging-hosts/`, then
  `~/.mozilla/native-messaging-hosts/`, `/usr/lib64/mozilla/native-messaging-hosts/` and
  `/usr/lib/mozilla/native-messaging-hosts/`; the first one found decides, and it has to name the
  extension in `allowed_extensions`. Extensions get the same answer whatever the reason a host
  can't be used, and the reason goes in the log. Whether a program accepts Kite is its own decision:
  some check which browser is calling.
* Extensions are off in private windows by default (like Firefox): they don't run there and can't
  see their tabs or requests, and the built-in content blocker stands in for uBlock Origin. Each
  can be allowed in its details in the Extensions window. Taking that back leaves its content
  scripts in open private pages until they are reloaded, cut off from the extension.
* Form autofill: no card autofill. In frames nested inside frames, suggestions open at the pointer.
* Printing goes through CUPS' `lp` (`lpr` where that is missing, as in the Flatpak). In QtWebEngine a frame's print button prints the whole page (in kweb the frame).
* Picture-in-picture in QtWebEngine: videos inside frames (embedded players) are not offered,
  and pages' own picture-in-picture buttons (`requestPictureInPicture()`) don't work; in kweb
  both do. On Wayland its window only stays on top under KDE Plasma, which is asked to keep it
  there.
* Google refuses to sign in browsers it doesn't know, so on `accounts.google.com` alone Kite appears as
  Firefox (Settings → Privacy, on by default). YouTube stops videos after a while for visitors who are not
  signed in if a browser isn't the one it says it is, so there Kite goes by its engine's own name
  (Settings → Privacy for QtWebEngine, Settings → Web Engine for kweb, both on by default).
* kweb is experimental: some sites refuse it or show it wrongly. QtWebEngine stays the default.
* Push messages (kweb) come through the desktop's own service, UnifiedPush: on Plasma, choose one in
  System Settings → Push Notifications. Without it sites are told that it can't be done. What comes
  while Kite is closed is shown when it starts again. Sites whose servers send only to Google's,
  Mozilla's, Apple's or Microsoft's push hosts don't reach Kite, unless Mozilla's is the one chosen there.
* WebGPU (kweb) is off unless turned on in Settings → Web Engine: it hands more of the graphics
  driver to pages than WebGL does.
* Translation (the Translate plugin) is of selected text only, not whole pages, and needs a
  processor with AVX2.
* Not available: sync (settings and bookmarks can be exported to files to carry over), card autofill,
  browser themes. Passkeys (WebAuthn) work when a password manager extension keeps them (checked with Bitwarden);
  Kite has no passkeys of its own and no dialog for security keys.
* Proxy changes, overlay scrollbars and the Chromium flags behind them apply after a restart.
* KIO integration is left out on purpose: addresses
  like `smb://` and `sftp://` open in the app the desktop has for them (the file manager), which
  does more with them. Typed ones open directly; a page's links ask first.
