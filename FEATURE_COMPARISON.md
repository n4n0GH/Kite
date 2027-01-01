# Feature comparison: Kite, Chrome, Firefox

Desktop features, compared on Linux (Kite's only platform).

**Legend:** ✅ built in · ⚠️ partial, hidden or experimental, or only through an extension · ❌ no

The **Kite** column reflects Kite 1.1.18 (2027-01-01).
The **Chrome** and **Firefox** columns reflect their stable releases as known in mid-2026. Both
ship changes every four weeks, so check the newest versions before relying on a single row.

## Platform

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Rendering engine | QtWebEngine (Chromium 140); kweb (Servo, experimental, opt-in) | Blink (latest Chromium) | Gecko | Kite's QtWebEngine trails Chrome by several releases. kweb is Kite's own engine in Rust on Servo, per tab, off by default. |
| Operating systems | Linux | Windows, macOS, Linux, ChromeOS | Windows, macOS, Linux | |
| Mobile apps | ❌ | ✅ | ✅ | |
| Open source | ✅ | ⚠️ | ✅ | Chromium is open source; Chrome adds closed parts. |
| UI toolkit | Qt/Kirigami (KDE) | Custom (Views) | Custom (XUL/HTML) | |

## Tabs and windows

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Tab bar above the address bar | ✅ | ✅ | ✅ | |
| Tab bar below the address bar | ✅ | ❌ | ⚠️ | Firefox: only with userChrome.css. |
| Tab bar below the page | ✅ | ❌ | ⚠️ | Firefox: only with userChrome.css. |
| Vertical tabs, left side | ✅ | ⚠️ | ✅ | Chrome's vertical tabs are experimental. |
| Vertical tabs, right side | ✅ | ❌ | ✅ | |
| Vertical tabs that shrink to icons and open under the pointer | ✅ | ⚠️ | ✅ | Kite: an option; the page keeps its width. Chrome's vertical tabs are experimental. |
| Hide the tab bar with a single tab | ✅ | ❌ | ⚠️ | Firefox: only through userChrome.css. |
| Tab groups (name, colour, collapse) | ✅ | ✅ | ✅ | |
| Groups as a folder tree in vertical tabs | ✅ | ❌ | ❌ | IDE-style headers, indentation, guide lines. |
| Drag whole groups | ✅ | ✅ | ✅ | |
| Split view (two pages side by side) | ✅ | ✅ | ⚠️ | Recent in Chrome; Firefox's is new or in testing. |
| Split tab bar per pane | ✅ | ❌ | ❌ | Each pane gets its own strip of tabs. |
| "Open link in new split tab" | ✅ | ✅ | ⚠️ | |
| Drag a tab out to a window of its own | ✅ | ✅ | ✅ | Kite opens the page again in the new window. |
| Select several tabs (Ctrl/Shift+click) | ✅ | ✅ | ✅ | |
| Pinned tabs | ✅ | ✅ | ✅ | |
| Mute tab | ✅ | ✅ | ✅ | |
| Container tabs (separate cookies) | ✅ | ❌ | ⚠️ | Firefox: through Mozilla's Multi-Account Containers add-on. Chrome uses profiles instead. |
| Reopen closed tabs and windows | ✅ | ✅ | ✅ | |
| List all tabs / tab search | ✅ | ✅ | ✅ | Kite searches the tabs of all windows by title and address. |
| Tree-style nested tabs | ✅ | ❌ | ⚠️ | Kite: an option for vertical lists. Firefox: through an add-on. |
| Drop links, images or text on the tab bar | ✅ | ✅ | ✅ | Kite also shows a hidden tab bar while dragging. |
| Session restore | ✅ | ✅ | ✅ | Kite also keeps split view and tab groups. |
| Named sessions | ✅ | ❌ | ❌ | Chrome and Firefox need an extension. Kite also sends single tabs to a saved session. |
| Command palette (find any action or setting by typing) | ✅ | ⚠️ | ⚠️ | Kite: also switches settings. Chrome and Firefox: some actions from the address bar. |
| Search in settings | ✅ | ✅ | ✅ | Kite: also the choices and hints of each setting. |
| Unload inactive tabs (memory saver) | ✅ | ✅ | ✅ | Kite: after 10 minutes unseen by default (adjustable), or from the tab menu. |
| Picture-in-picture video | ⚠️ | ✅ | ✅ | Kite: address bar button, video menu, Ctrl+Shift+]. In kweb also for videos in frames and with the page API; in QtWebEngine neither. |
| Profiles | ✅ | ✅ | ✅ | Kite: a picker at startup and a Profiles menu; each runs in its own process. |
| Parental controls (child profiles) | ✅ | ⚠️ | ❌ | Kite: a child's profile blocks adult sites by lists, enforces safe search and takes a parent password to leave. Chrome: supervised accounts through Google's Family Link. Firefox: only follows the system's parental controls. |
| Private windows | ✅ | ✅ | ✅ | Kite's are purple, bars and title bar, unless switched off, and on KDE Plasma kept out of screenshots and screen recordings. |

## Address bar and navigation

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Suggestions from history and bookmarks | ✅ | ✅ | ✅ | |
| Search suggestions | ✅ | ✅ | ✅ | |
| Several search engines, shortcuts | ✅ | ✅ | ✅ | |
| Bookmark keywords | ✅ | ⚠️ | ✅ | Chrome uses site search shortcuts instead. |
| Site info popup with permissions | ✅ | ✅ | ✅ | |
| Page info window (technical details, media, all permissions, security) | ✅ | ❌ | ✅ | Chrome has the site popup and its settings page only. |
| A site as the handler of links like `mailto:` (asked once, the answer kept) | ✅ | ✅ | ✅ | |
| Per-site settings button in the address bar | ✅ | ❌ | ❌ | Kite's gear opens the site's own settings. |
| Per-site zoom | ✅ | ✅ | ✅ | |
| Smooth scrolling setting | ✅ | ⚠️ | ✅ | Chrome: behind a flag. |
| Overlay scrollbars | ✅ | ⚠️ | ✅ | Chrome: depends on the platform. Kite: Chromium's overlay style plus reveal near the edge. |

## Start page and customisation

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Start page with frequently visited sites | ✅ | ✅ | ✅ | Kite: tiles can be added, removed and reordered, or hidden. |
| Local HTML file as home page | ✅ | ⚠️ | ✅ | Chrome accepts a file: URL as the home page. |
| Local HTML file as new tab page | ✅ | ❌ | ❌ | Chrome and Firefox need an extension. |
| Start page copy kept in the browser, live reload on save | ✅ | ❌ | ❌ | |
| Customisable toolbar | ✅ | ⚠️ | ✅ | Chrome: pinning a few buttons only. |
| Customisable keyboard shortcuts | ✅ | ❌ | ⚠️ | Firefox: extension commands only. Kite: every browser action. |
| Classic menu bar | ✅ | ❌ | ✅ | Kite and Firefox show it briefly on Alt. |
| Bookmarks toolbar | ✅ | ✅ | ✅ | |
| Follows the desktop theme (KDE/Breeze) | ✅ | ⚠️ | ⚠️ | Chrome has a "GTK/Qt" theme option; Firefox follows GTK. |
| Browser themes | ❌ | ✅ | ✅ | Kite follows the KDE colour scheme instead. |
| Per-site forced dark mode | ✅ | ❌ | ❌ | Chrome and Firefox: only global or through extensions. |
| Per-site custom CSS | ✅ | ❌ | ⚠️ | Firefox: userContent.css, which isn't per site. |
| Per-site custom JavaScript | ✅ | ❌ | ❌ | Chrome and Firefox need a userscript extension. |
| Choose the languages pages are asked for | ✅ | ✅ | ✅ | Kite: your system's, or a list of your own in Settings. |

## Privacy and security

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Third-party cookies blocked by default | ✅ | ❌ | ✅ | Firefox partitions them (Total Cookie Protection). |
| Per-site cookie rules (allow, block, until close) | ✅ | ✅ | ✅ | |
| Clear data on exit | ✅ | ✅ | ✅ | |
| Cookies encrypted on disk | ✅ | ✅ | ❌ | Kite and Chrome on Linux: the key in the desktop's wallet. Firefox keeps them in plain text. |
| Global Privacy Control | ✅ | ❌ | ✅ | |
| Do Not Track | ✅ | ✅ | ⚠️ | Firefox removed the setting in favour of GPC. |
| Remove tracking parameters from URLs | ✅ | ❌ | ✅ | Firefox: in strict tracking protection. |
| Block link click pings | ✅ | ❌ | ✅ | Firefox doesn't send them by default. |
| Generic user agent (no engine token) | ✅ | ✅ | ✅ | Kite drops QtWebEngine's rare token, except on YouTube, which would stop videos for it. |
| Choose the user agent, for all sites or one | ✅ | ⚠️ | ⚠️ | Kite: common browsers or your own, in Settings and Site Settings; pages see the same, without client hints. Chrome: a command-line flag or an extension. Firefox: `about:config` for all sites, an extension per site. |
| Fingerprinting protection | ✅ | ⚠️ | ✅ | Kite: canvas/WebGL/audio noise and generic hardware, turned on per site. Firefox: known fingerprinters blocked, more in strict mode. Chrome: limited. |
| WebRTC local IP protection | ✅ | ⚠️ | ✅ | Chrome hides local IPs with mDNS; no setting. |
| HTTPS-only mode | ✅ | ✅ | ✅ | |
| DNS over HTTPS | ✅ | ✅ | ✅ | |
| Proxy settings in the browser | ✅ | ❌ | ✅ | Chrome uses the system's. Kite needs a restart. |
| DNS prefetching off by default | ✅ | ❌ | ❌ | |
| Site permissions (camera, location, …) | ✅ | ✅ | ✅ | |
| Screen Wake Lock permission | ✅ | ✅ | ✅ | |
| Certificate error pages | ✅ | ✅ | ✅ | |
| Safe Browsing (malware/phishing lists) | ✅ | ✅ | ✅ | Kite: opt-in; Google (own API key) or open lists checked locally |
| Sandboxed site processes | ✅ | ✅ | ✅ | All three isolate sites in separate processes. |

## Content blocking

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Built-in ad and tracker blocking | ✅ | ❌ | ⚠️ | Kite uses EasyList/EasyPrivacy. Chrome only blocks "abusive" ads; Firefox blocks trackers, not ads. |
| Per-site blocking switch | ✅ | ❌ | ✅ | |
| Custom filter rules | ✅ | ❌ | ❌ | |
| Full uBlock Origin (blocking webRequest) | ✅ | ❌ | ✅ | Chrome only allows uBlock Origin Lite (Manifest V3). |

## Extensions

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Extension store | addons.mozilla.org | Chrome Web Store | addons.mozilla.org | Kite installs Firefox add-ons. |
| Manifest V2 | ✅ | ❌ | ✅ | |
| Manifest V3 | ✅ | ✅ | ✅ | |
| API coverage | ⚠️ | ✅ | ✅ | Kite has 30+ namespaces but no `find`, `dns`, themes or `filterResponseData`. |
| Extensions in private windows | ⚠️ | ⚠️ | ⚠️ | All three: off by default, allowed per extension. |
| Unified extensions panel with pin/unpin | ✅ | ✅ | ✅ | |
| Extension sidebars | ✅ | ✅ | ✅ | |

## Bookmarks, history and downloads

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Bookmark manager | ✅ | ✅ | ✅ | Kite uses Falkon-compatible files. |
| History manager | ✅ | ✅ | ✅ | |
| Bookmarks and history sidebar | ✅ | ⚠️ | ✅ | Chrome's side panel has bookmarks and reading list. |
| Delete single pages from the history sidebar | ✅ | ❌ | ✅ | Chrome's history side panel varies by version. |
| Bookmark import and export | ✅ | ✅ | ✅ | Kite imports HTML (as Chrome and Firefox export it) or Falkon's bookmarks.json, and exports HTML. |
| Import straight from an installed browser | ⚠️ | ✅ | ✅ | Kite: bookmarks, on the welcome page of a new profile (`kite:welcome`); anything else needs an exported file. |
| Download manager | ✅ | ✅ | ✅ | Kite: a panel on the toolbar button and the list in the Library. |
| Go on with a download that broke off | ✅ | ✅ | ✅ | Kite: tried again by itself a few times (a setting), then "Try again" in the list; from where it broke off where the server allows, else from the start. |
| Ask before closing with downloads under way | ✅ | ✅ | ✅ | Kite: a setting, on by default. |
| Show a downloaded file in the file manager, selected | ✅ | ✅ | ✅ | |
| Hand downloads to an external download manager | ✅ | ⚠️ | ⚠️ | Kite: a program and its arguments, as in Falkon. Chrome and Firefox: through an extension. |
| Printing with the system dialog | ✅ | ⚠️ | ✅ | Chrome has its own print preview, with the system dialog a step away. |
| PDF documents shown in the tab | ✅ | ✅ | ✅ | Kite and Chrome: Chromium's viewer. Firefox: PDF.js. All three can download them instead. |
| Ask where to save | ✅ | ✅ | ✅ | |
| Reading list | ❌ | ✅ | ❌ | |

## Passwords and forms

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Password manager | ✅ | ✅ | ✅ | |
| Logins and form autofill in frames | ✅ | ✅ | ✅ | Kite: another site's frame only fills when picked. |
| KDE Wallet storage | ✅ | ✅ | ❌ | Kite shares logins with Falkon. |
| Master password / primary password | ✅ | ❌ | ✅ | |
| Password import/export (CSV) | ✅ | ✅ | ✅ | Kite also reads Bitwarden CSV and Falkon XML. |
| Password generator | ✅ | ✅ | ✅ | |
| Passkeys (WebAuthn) | ⚠️ | ✅ | ✅ | Kite: those kept in a password manager extension (checked with Bitwarden); none of its own, nor security keys. |
| Address and card autofill | ⚠️ | ✅ | ✅ | Kite: addresses and contact details (encrypted), no cards. |

## Accounts and services

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Sync between devices | ❌ | ✅ | ✅ | |
| Built-in translation | ⚠️ | ✅ | ✅ | Kite: selected text, on the device with Firefox's models (the Translate plugin, off by default); not whole pages. Firefox translates on the device. |
| Reader view | ✅ | ⚠️ | ✅ | Chrome has a reading mode side panel. Kite uses Firefox's extraction library. |
| Screenshots | ❌ | ⚠️ | ✅ | |
| AI assistant | ❌ | ✅ | ⚠️ | Firefox: a sidebar for a chosen chatbot. |
| Casting to TVs | ❌ | ✅ | ❌ | |
| Install sites as apps (PWA) | ❌ | ✅ | ⚠️ | |

## Developers

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Developer tools | ✅ | ✅ | ✅ | Kite has Chromium's DevTools; tabs shown by kweb have Kite's own: console with source maps, elements with a font viewer, network, storage, sources, performance, rulers, layout grids, guides, measuring over the page (as PixelSnap does) and device sizes. No script debugger in kweb's. |
| View page source | ✅ | ✅ | ✅ | |
| Console logging to a terminal | ✅ | ⚠️ | ⚠️ | Kite routes page and extension consoles to `RUST_LOG`. |
| Crash reports | ✅ | ✅ | ✅ | Kite keeps its log and the last crash on the computer and shows it after the crash; Chrome and Firefox send theirs to Google and Mozilla, if allowed. |

## Desktop integration (Linux / KDE)

| Feature | Kite | Chrome | Firefox | Notes |
|---|---|---|---|---|
| Native KDE look (Breeze, Kirigami) | ✅ | ❌ | ❌ | |
| KDE notifications | ✅ | ✅ | ✅ | |
| Screen kept on through the desktop's screensaver API | ✅ | ✅ | ✅ | |
| KDE file dialogs | ✅ | ⚠️ | ⚠️ | Chrome and Firefox: through the desktop portal. |

## Summary

**Where Kite goes further:**
- Tab bar anywhere: above, between, below, or vertical on either side.
- Split view with a tab strip for each side.
- Tab groups drawn as a file tree in vertical lists, and optional tree-style tabs without an add-on.
- Per-site dark mode, CSS, JavaScript and fingerprint protection.
- Built-in container tabs and built-in ad blocking.
- Full uBlock Origin on a Chromium engine, which Chrome itself no longer allows.
- Local start pages kept in the browser with live reload.
- Native KDE integration, including sharing KDE Wallet logins with Falkon.

**Where Kite lags:**
- Its engine trails Chrome (its own, kweb, is still experimental), and it runs only on Linux.
- No sync or card autofill, and translation of selected text only; passkeys only through a password manager extension.
- No browser themes.
- Its extension API coverage is narrower than Firefox's.
