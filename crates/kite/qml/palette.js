.pragma library
// What the command palette (CommandPalette.qml) knows about, apart from the
// shortcut actions. palette.test.js keeps this in step with the Settings window:
// a checkbox added there and not here fails it.

// What a setting's search score counts for, against an action's.
const SETTING_WEIGHT = 0.5

// Every checkbox in Settings that plainly switches a setting: the palette
// switches it too. `text` is the checkbox's own label.
const TOGGLES = [
    {page: "general", text: "Show site tiles (sites you visit often and ones you add)", key: "speeddial.showTiles"},
    {page: "general", text: "Search when input isn't an address", key: "general.searchFromLocationBar"},
    {page: "general", text: "Show search suggestions", key: "general.showSearchSuggestions"},
    {page: "general", text: "Show the report after Kite crashes", key: "general.crashReportNotice"},
    {page: "appearance", text: "Show bookmarks toolbar", key: "appearance.showBookmarksToolbar"},
    {page: "appearance", text: "Show menu bar (or tap Alt to show it briefly)", key: "appearance.showMenuBar"},
    {page: "appearance", text: "Show link targets when hovering links", key: "appearance.showStatusBar"},
    {page: "appearance", text: "Slide the sidebar and docked developer tools in and out", key: "appearance.panelAnimations"},
    {page: "appearance", text: "Show crashed tabs and failed page loads as a 1990s start-up screen", key: "appearance.retroErrorScreens"},
    {page: "appearance", text: "Force dark mode on websites", key: "appearance.forceDarkMode"},
    {page: "appearance", text: "Overlay scrollbars (thin, widen on hover, hide when idle)", key: "appearance.overlayScrollbars", restart: true},
    {page: "tabs", text: "Hide the tab bar when only one tab is open", key: "tabs.hideWhenSingle"},
    {page: "tabs", text: "Stretch tabs across the whole tab bar", key: "tabs.fillWidth"},
    {page: "tabs", text: "Let the application style draw tabs", key: "tabs.styleDrawn"},
    {page: "tabs", text: "Tree-style tabs in vertical lists", key: "tabs.tree"},
    {page: "tabs", text: "Open new tabs after the current tab", key: "tabs.newTabAfterActive"},
    {page: "tabs", text: "Switch to tabs opened from links", key: "tabs.switchToNewTabFromLink"},
    {page: "tabs", text: "Open popup windows in tabs", key: "tabs.openPopupsInTabs"},
    {page: "tabs", text: "Return to the tab a closed tab was opened from", key: "tabs.selectOpenerOnClose"},
    {page: "tabs", text: "Close window when the last tab is closed", key: "tabs.closeWindowWithLastTab"},
    {page: "tabs", text: "Keep tabs open here when they are sent to a session", key: "tabs.keepWhenSentToSession"},
    {page: "browsing", text: "Enable JavaScript", key: "web.javascript"},
    {page: "browsing", text: "Load images automatically", key: "web.autoloadImages"},
    {page: "browsing", text: "Allow local storage", key: "web.localStorage"},
    {page: "browsing", text: "Let pages lock the mouse pointer when you click in them (games)", key: "web.pointerLock"},
    {page: "browsing", text: "Don't let pages block the right-click menu", key: "web.unblockContextMenu"},
    {page: "browsing", text: "Don't let pages block selecting and copying text", key: "web.unblockSelection"},
    {page: "browsing", text: "Smooth scrolling", key: "web.smoothScrolling"},
    {page: "browsing", text: "Spatial navigation (arrow keys between links)", key: "web.spatialNavigation"},
    {page: "browsing", text: "Print backgrounds", key: "web.printBackgrounds"},
    {page: "browsing", prefix: "PDF documents", text: "Show in the tab", key: "web.pdfViewer"},
    {page: "engine", prefix: "Engine", text: "Show web pages with kweb (experimental)", key: "engine.kweb"},
    {page: "engine", prefix: "kweb", text: "Run each site's pages in a sandboxed process of their own", key: "engine.kwebProcesses"},
    {page: "engine", prefix: "kweb", text: "Follow the older rules that the Acid3 test checks", key: "engine.kwebAcid3Rules"},
    {page: "engine", prefix: "kweb", text: "Use kweb's own name on YouTube", key: "engine.kwebOwnNameOnYouTube"},
    {page: "engine", prefix: "kweb", text: "Let extensions run their scripts in pages", key: "engine.kwebExtensions"},
    {page: "engine", prefix: "kweb", text: "Paint pages with the graphics card", key: "engine.kwebGpu"},
    {page: "engine", prefix: "kweb", text: "Draw buttons, fields and check boxes as the desktop does", key: "engine.kwebDesktopControls"},
    {page: "engine", prefix: "kweb", text: "Use the desktop's accent colour for buttons, fields and check boxes", key: "engine.kwebDesktopAccent"},
    {page: "browsing", text: "Check spelling while typing", key: "web.spellcheck"},
    {page: "tabs", text: "Unload tabs that haven't been shown for a while", key: "tabs.unloadInactive"},
    {page: "tabs", text: "Keep pinned tabs loaded", key: "tabs.unloadKeepPinned"},
    {page: "tabs", text: "Let go of a video's player when it has been paused for a while", key: "tabs.releaseIdleVideos"},
    {page: "tabs", prefix: "Animated pictures", text: "Keep their frames once played, for less processor use", key: "tabs.keepAnimationFrames"},
    {page: "engine", prefix: "kweb", text: "Let go of a site's pages when the tab has gone to another site", key: "engine.kwebReleaseLeftSites"},
    {page: "engine", prefix: "kweb", text: "Give pages that ask for it precise clocks and shared memory", key: "engine.kwebCrossOriginIsolation"},
    {page: "engine", prefix: "kweb", text: "Move pages at most 60 frames a second", key: "engine.kwebFrameRate60"},
    {page: "engine", prefix: "kweb", text: "Decode video with the graphics card", key: "engine.kwebHardwareVideo"},
    {page: "engine", prefix: "kweb", text: "Play video protected by Widevine (DRM)", key: "engine.kwebWidevine"},
    {page: "engine", prefix: "kweb", text: "Offer to download Widevine when a page asks for it", key: "engine.offerWidevine"},
    {page: "browsing", text: "Fill in forms with saved addresses", key: "browsing.formFill"},
    {page: "browsing", text: "Offer to save addresses typed into forms", key: "browsing.formFillSave"},
    {page: "privacy", text: "Remember browsing history", key: "privacy.saveHistory"},
    {page: "privacy", text: "Clear history, cookies and cache when Kite closes", key: "privacy.clearOnExit"},
    {page: "privacy", text: "Keep cookies encrypted, with the key in KDE Wallet", key: "privacy.sealCookies"},
    {page: "privacy", prefix: "Private windows", text: "Show often visited sites on the start page", key: "privacy.privateHistoryTiles"},
    {page: "privacy", prefix: "Private windows", text: "Suggest pages from the history in the address bar", key: "privacy.privateHistorySuggestions"},
    {page: "privacy", prefix: "Private windows", text: "Show notifications from pages and downloads", key: "privacy.privateNotifications"},
    {page: "privacy", prefix: "Private windows", text: "Purple chrome", key: "privacy.privateWindowColor"},
    {page: "privacy", prefix: "Private windows", text: "Hide from screenshots and screen recordings", key: "privacy.privateWindowHideFromCapture"},
    {page: "privacy", text: "Use per-site cookie rules", key: "privacy.siteCookieRules"},
    {page: "privacy", text: "Send Global Privacy Control", key: "privacy.globalPrivacyControl"},
    {page: "privacy", text: "Send “Do Not Track”", key: "web.doNotTrack"},
    {page: "privacy", text: "Remove tracking parameters from addresses", key: "privacy.stripTrackingParams"},
    {page: "privacy", text: "Block link click pings", key: "privacy.blockPings"},
    {page: "privacy", text: "Tell sites which page linked to them (referrer)", key: "privacy.sendReferer"},
    {page: "privacy", text: "Let sites ask to open links like mailto: and magnet:", key: "privacy.protocolHandlers"},
    {page: "privacy", text: "Appear as Firefox when signing in to Google", key: "web.googleSignIn"},
    {page: "privacy", text: "Let pages connect to other browsers directly (WebRTC)", key: "privacy.webrtc"},
    {page: "privacy", text: "Hide local network addresses from WebRTC", key: "privacy.webrtcPublicOnly"},
    {page: "privacy", text: "Allow fingerprint protection", key: "privacy.antiFingerprinting"},
    {page: "privacy", text: "HTTPS-only mode", key: "privacy.httpsOnly"},
    {page: "privacy", text: "Look up the addresses of links in advance (DNS prefetching)", key: "web.dnsPrefetch"},
    {page: "privacy", text: "Use container tabs", key: "privacy.containers"},
    {page: "passwords", text: "Offer to save passwords", key: "passwords.save"},
    {page: "passwords", text: "Fill logins automatically over https", key: "passwords.autofill"},
    {page: "passwords", text: "Suggest strong passwords", key: "passwords.generator"},
    {page: "passwords", text: "Include symbols", key: "passwords.generatorSymbols"},
    {page: "browsing", text: "Block ads and trackers", key: "adblock.enabled"},
    {page: "downloads", text: "Always ask where to save files", key: "downloads.askWhereToSave"},
    {page: "downloads", text: "Show a notification when a download finishes or fails", key: "downloads.notifications"},
    {page: "downloads", text: "Try a download that breaks off again automatically", key: "downloads.autoRetry"},
    {page: "downloads", prefix: "Closing Kite", text: "Ask first while downloads are under way", key: "downloads.askOnQuit"},
    {page: "downloads", text: "Use an external download manager", key: "downloads.external"},
    {page: "extensions", text: "Enable WebExtensions", key: "extensions.enabled"},
    {page: "extensions", text: "Identify as Firefox on addons.mozilla.org", key: "extensions.amoSpoofFirefox"},
    {page: "extensions", text: "Let other sites offer add-ons to install", key: "extensions.siteInstalls"},
    {page: "extensions", text: "Tell extensions that they run in Firefox", key: "extensions.firefoxUserAgent"},
]

// Settings that take more than a switch: these open their page.
const CHOICES = [
    {page: "general", text: "When Kite starts"},
    {page: "general", text: "Home page"},
    {page: "general", text: "New tab page"},
    {page: "general", text: "Default search engine"},
    {page: "appearance", text: "Show home button"},
    {page: "appearance", text: "Default zoom"},
    {page: "tabs", text: "Tab bar position"},
    {page: "tabs", text: "Where tabs from links open"},
    {page: "appearance", text: "Customize toolbar"},
    {page: "browsing", text: "Mouse wheel scroll distance"},
    {page: "browsing", text: "Spelling languages"},
    {page: "browsing", text: "User agent"},
    {page: "browsing", text: "Saved addresses"},
    {page: "browsing", text: "Dangerous site protection"},
    {page: "search", text: "Manage search engines"},
    {page: "privacy", text: "Cookies"},
    {page: "privacy", text: "Secure DNS (DNS over HTTPS)"},
    {page: "privacy", text: "Proxy"},
    {page: "privacy", text: "Manage containers"},
    {page: "privacy", text: "Clear recent history"},
    {page: "passwords", text: "Manage passwords"},
    {page: "passwords", text: "Password generator length"},
    {page: "passwords", text: "Where logins are stored (KDE Wallet, master password)"},
    {page: "adblock", text: "Filter lists and custom rules"},
    {page: "downloads", text: "Download folder"},
    {page: "privacy", text: "Manage cookies"},
    {page: "privacy", text: "Manage certificate exceptions"},
    {page: "sites", text: "Site settings"},
    {page: "extensions", text: "Extension settings"},
    {page: "shortcuts", text: "Keyboard shortcuts"},
]

// The pages of Settings that stay open in a child's profile whose settings are locked
// (parental controls): what makes the browser one's own. The settings on them are
// open in browser.rs (may_change_setting) too.
const CHILD_PAGES = ["appearance", "tabs", "sites", "shortcuts"]
// And the ones open in part there: on Plugins & Extensions, the settings of plugins
// that are on (each control on it follows what the profile may do).
const CHILD_PAGES_IN_PART = ["extensions"]

const PAGE_TITLES = {
    general: "General", appearance: "Appearance", tabs: "Tabs", browsing: "Browsing", engine: "Web Engine", search: "Search Engines", privacy: "Privacy",
    passwords: "Passwords", adblock: "Content Blocking", downloads: "Downloads", sites: "Site Settings",
    extensions: "Plugins & Extensions", shortcuts: "Shortcuts",
}

// Icons for the shortcut actions (Main.qml's shortcutActions).
const ACTION_ICONS = {
    newTab: "tab-new", closeTab: "tab-close", reopenTab: "edit-undo", nextTab: "go-next", previousTab: "go-previous", muteTab: "audio-volume-muted", tabToOtherPane: "view-split-left-right",
    saveSession: "document-save", manageSessions: "configure", tabSearch: "search", commandPalette: "search", newWindow: "window-new", newPrivateWindow: "view-private", fullScreen: "view-fullscreen", quit: "application-exit",
    focusAddress: "go-jump-locationbar", searchWeb: "search", back: "go-previous", forward: "go-next", home: "go-home", reload: "view-refresh",
    reloadBypass: "view-refresh", find: "edit-find", findNext: "go-down-search", findPrevious: "go-up-search", zoomIn: "zoom-in", zoomOut: "zoom-out",
    zoomReset: "zoom-original", viewSource: "text-html", pageInfo: "documentinfo", print: "document-print", switchEngine: "preferences-system-windows-effect-flipswitch", copyCookiesToKweb: "edit-copy", savePage: "document-save", savePageAs: "document-save-as", openFile: "document-open", devTools: "utilities-terminal",
    bookmarkPage: "bookmark-new", bookmarkAllTabs: "bookmarks", bookmarksSidebar: "view-sidetree",
    historySidebar: "view-sidetree", bookmarksLibrary: "bookmarks-organize", historyLibrary: "document-open-recent", downloads: "download", addons: "kite-extension", settings: "settings-configure",
}
