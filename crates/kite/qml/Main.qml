import QtCore
import QtQuick
import QtQuick.Window
import QtWebEngine
import QtWebChannel
import org.kde.notification
import org.kde.kite
import "extcall.js" as ExtCall
import "plaintext.js" as PlainText
import "mediafile.js" as MediaFile

// Application controller (Falkon's MainApplication): owns the web profiles,
// browser windows, session management, downloads, notifications, extension
// background pages and the handling of extension UI requests.
QtObject {
    id: app

    default property list<QtObject> resources

    // (Prototypes made when QtWebEngine is started, ensureQt: making one starts its
    // engine and processes.)
    readonly property string mainStorageName: Browser.isPrivate() ? "" : "default"
    property Component _protoComp: Component { WebEngineProfilePrototype {
        storageName: app.mainStorageName
        persistentStoragePath: Browser.webEnginePath()
        // The disk cache, this profile's own (Browser.webEngineCachePath: QtWebEngine's
        // default is named by storageName alone, shared by all profiles).
        cachePath: Browser.isPrivate() ? "" : Browser.webEngineCachePath() + "/default"
        // Cookies in memory only when Kite keeps them sealed on disk (sealed.rs, glue.cpp
        // restoreSealedCookies).
        persistentCookiesPolicy: Browser.cookiesSealed() ? WebEngineProfile.NoPersistentCookies : WebEngineProfile.AllowPersistentCookies
        persistentPermissionsPolicy: WebEngineProfile.StoreOnDisk
    } }
    property Component _privateProtoComp: Component { WebEngineProfilePrototype {} }
    property WebEngineProfile profile: null
    // The private windows' profile. It ends with the last of them, and its cookies, storage
    // and cache with it, which are kept nowhere else: the next private window has a new one.
    property WebEngineProfile privateProfile: null
    // The same with what made it and its downloads, for reading without a change being told
    // (as `containerProfiles`).
    readonly property var _private: ({proto: null, profile: null, downloads: []})
    function makePrivateProfile() {
        _private.proto = _privateProtoComp.createObject(app)
        _private.profile = _private.proto.instance()
        _private.downloads = []
        privateProfile = _private.profile
        configureProfile(privateProfile, _private.downloads)
        if (_started) {
            Browser.hookMainProfiles()
            installUserScripts()
        }
        return privateProfile
    }
    function endPrivateProfile() {
        if (!_private.proto) return
        _pastPrivate.push(Object.assign({}, _private))
        _private.proto = null
        _private.profile = null
        _private.downloads = []
        privateProfile = null
        _pastPrivateGo.restart()
    }
    // (Once its pages are gone, which takes a moment. A download that goes on, or that may be
    // gone on with, is the profile's and would end with it.)
    readonly property var _pastPrivate: []
    property Timer _pastPrivateGo: Timer {
        interval: 10000
        onTriggered: {
            for (const past of app._pastPrivate.splice(0)) {
                const over = d => !d || d.state === WebEngineDownloadRequest.DownloadCompleted || d.state === WebEngineDownloadRequest.DownloadCancelled
                if (past.downloads.every(over)) past.proto.destroy()
                else app._pastPrivate.push(past)
            }
            if (app._pastPrivate.length) restart()
        }
    }

    // ---- container tabs ("privacy.containers") ------------------------------
    // Each container is a profile of its own (cookies, storage, cache,
    // permissions), created when its first tab opens. Not in private windows.
    readonly property bool containersEnabled: !!liveSettings["privacy.containers"] && !Browser.isPrivate()
    readonly property var containers: liveSettings["privacy.containerList"] || []
    function containerInfo(id) { return containers.find(c => c.id === id) || null }
    // id → WebEngineProfile (read by bootstrap.cpp to install network hooks).
    // Filled in place, without change notifications: tabs choose their
    // profile in a binding, which must not depend on this.
    readonly property var containerProfiles: ({})
    property Component _containerProto: Component {
        WebEngineProfilePrototype {
            persistentCookiesPolicy: Browser.cookiesSealed() ? WebEngineProfile.NoPersistentCookies : WebEngineProfile.AllowPersistentCookies
            persistentPermissionsPolicy: WebEngineProfile.StoreOnDisk
        }
    }
    function containerProfile(id) {
        if (containerProfiles[id]) return containerProfiles[id]
        // Next to the main profile's storage: <profile>/webengine-containers/<id>
        const proto = _containerProto.createObject(app, {storageName: "container-" + id, persistentStoragePath: Browser.webEnginePath() + "-containers/" + id,
                                                         cachePath: Browser.webEngineCachePath() + "/container-" + id})
        const p = proto.instance()
        containerProfiles[id] = p
        Browser.hookContainerProfiles()
        configureProfile(p)
        installUserScripts()
        return p
    }
    // The same for an extension that sets or deletes cookies in a container that has shown no
    // page yet (glue.cpp): a profile does nothing about cookies before its first one.
    property var _waking: ({})
    function wakeContainer(id) {
        const p = containerProfile(id)
        if (_waking[id]) return
        _waking[id] = _wakingPage.createObject(backgroundHost.contentItem, {profile: p, container: id, url: "about:blank"})
    }
    property Component _wakingPage: Component {
        WebEngineView {
            id: waking
            property string container
            onLoadingChanged: info => { if (info.status !== WebEngineView.LoadStartedStatus) waking.destroy(3000) }
            Component.onDestruction: delete app._waking[container]
        }
    }
    // The profile for a tab of a window (private, a container, or the main
    // one). Only looks it up: openTab() creates a container's profile first.
    function profileFor(privateMode, container) {
        ensureQt()
        if (privateMode) return _private.profile || makePrivateProfile()
        if (container && !containerProfiles[container] && containersEnabled) return containerProfile(container)
        return (container && containerProfiles[container]) || profile
    }
    // The profiles made so far (in kweb mode QtWebEngine's are made when first needed).
    function allProfiles() { return [profile, privateProfile].concat(Object.values(containerProfiles)).filter(p => !!p) }

    // ---- QtWebEngine, started when first needed ----
    // In kweb mode QtWebEngine isn't started until a page or view of its is wanted (a tab
    // showing a page QtWebEngine has to, an extension's background page or popup, a web
    // panel in the sidebar, saving media): starting it made three processes (about 60 MB)
    // that a kweb session never used. Without kweb it is started at once, as before.
    readonly property bool qtLate: Browser.kwebAvailable() && !!setting("engine.kweb")
    function ensureQt() {
        if (profile) return
        profile = _protoComp.createObject(app).instance()
        configureProfile(profile)
        // Objects containing web views need the profile to exist first.
        optionsDialog = _optionsComp.createObject(null, {profile: profile})
        optionsDialog.linkOpened.connect(url => openUrl(url, "tab"))
        if (_started) {
            // Made after start: hooked up now (at start, bootstrap.cpp does it), with the
            // scripts.
            Browser.hookMainProfiles()
            installUserScripts()
        }
    }
    property bool _started: false
    // QtWebEngine's cookies into kweb's jar (Browser.copyCookiesToKweb); `then(count)`.
    // QtWebEngine started for it first if it isn't: its cookies come in a moment later.
    function copyCookiesToKweb(then) {
        if (profile) { then(Browser.copyCookiesToKweb()); return }
        ensureQt()
        _copyLater.then = then
        _copyLater.restart()
    }
    property Timer _copyLater: Timer {
        interval: 2000
        property var then: null
        onTriggered: if (then) then(Browser.copyCookiesToKweb())
    }

    property var windows: []
    property var activeWindow: null
    property int nextTabId: 1
    property int nextWindowId: 1
    property bool quitting: false

    Component.onCompleted: {
        if (!qtLate) ensureQt()
    }

    function setting(key) { return JSON.parse(Browser.setting(key)) }

    // Optional features (crates/kite/plugins/, and those installed from a file).
    // What a plugin hasn't had set comes from its plugin.json.
    property var plugins: JSON.parse(Browser.plugins())
    function reloadPlugins() {
        plugins = JSON.parse(Browser.plugins())
        pluginActions = enabledPluginActions()
        installUserScripts()
    }
    // Deletes an installed plugin and what's stored for it in this profile.
    function removePlugin(plugin) {
        const error = Browser.removePlugin(plugin.id)
        if (error) return error
        reloadPlugins()
        return ""
    }
    // --no-plugins: all of them count as off, and what's stored stays as it is.
    readonly property bool pluginsDisabled: Browser.pluginsDisabled()
    function pluginEnabled(plugin) {
        if (pluginsDisabled) return false
        const on = setting("plugins." + plugin.id + ".enabled")
        // (One installed from a file: that very one. Another of its name, installed after it
        // was removed, isn't what the user turned on.)
        return on === null ? plugin.defaultEnabled : !!on && (setting("plugins." + plugin.id + ".installation") || "") === (plugin.installation || "")
    }
    function setPluginEnabled(plugin, on) {
        if (pluginsDisabled) return
        if (on && plugin.installed) Browser.setSetting("plugins." + plugin.id + ".installation", JSON.stringify(plugin.installation))
        Browser.setSetting("plugins." + plugin.id + ".enabled", JSON.stringify(on))
    }
    function pluginSetting(plugin, key) {
        const v = setting("plugins." + plugin.id + "." + key)
        return v === null ? plugin.settings[key] : v
    }
    function setPluginSetting(plugin, key, value) { Browser.setSetting("plugins." + plugin.id + "." + key, JSON.stringify(value)) }
    function pluginUrl(plugin, file) { return plugin.baseUrl + file }
    // A plugin's item for the whole browser (its window items reach it here), or null.
    function pluginAppItem(pluginId) {
        for (let i = 0; i < pluginApps.count; ++i) {
            const loader = pluginApps.objectAt(i)
            if (loader && loader.modelData.id === pluginId) return loader.item || null
        }
        return null
    }
    property Instantiator pluginApps: Instantiator {
        model: app.plugins.filter(p => p.app)
        delegate: Loader {
            id: pluginAppLoader
            required property var modelData
            function sync() {
                if (!app.pluginEnabled(modelData)) source = ""
                else if (!item) setSource(app.pluginUrl(modelData, modelData.app), {app: app, plugin: modelData})
            }
            Component.onCompleted: sync()
            property Connections settingWatch: Connections {
                target: Browser
                function onSettingChanged(key) { if (key === "plugins." + pluginAppLoader.modelData.id + ".enabled") pluginAppLoader.sync() }
            }
        }
    }
    // The page scripts of the plugins that are on. They get their plugin's settings,
    // and a way to tell the window: a console message with the secret, as forms in
    // frames do, which pages can neither see nor imitate. It reaches
    // BrowserWindow.pluginMessage.
    function pluginScripts() {
        const out = []
        for (const p of plugins) {
            if (!pluginEnabled(p)) continue
            const settings = {}
            for (const key of Object.keys(p.settings)) settings[key] = pluginSetting(p, key)
            p.pageScripts.forEach((s, i) => {
                if (s.setting && !settings[s.setting]) return
                const files = s.files.map(f => Browser.pluginFile(f).replace(".pragma library", "")).join("\n")
                // The page's own world gets neither: the page could read them there,
                // and would then be able to imitate the plugin's messages.
                // (With the plugin's own secret, which says whose message it is: not the one
                // Kite's own scripts share, which a plugin's script could read off this line.)
                const send = "const kitePluginSend = m => console.debug(" + JSON.stringify(Browser.pluginSecret(p.id)) + " + JSON.stringify({m}));"
                const given = s.worldId === 0 ? "" : "const KITE_PLUGIN_SETTINGS = " + JSON.stringify(settings) + ";\n" + send + "\n"
                out.push({name: "kite:plugin:" + p.id + ":" + i, worldId: s.worldId, runsOnSubFrames: s.runsOnSubFrames, injectionPoint: s.injectionPoint,
                          sourceCode: "(() => {\n" + given + files + "\n})();", engines: s.engines || ["qtwebengine", "kweb"]})
            })
        }
        return out
    }

    // ---- picture-in-picture (PipWindow.qml, plugins/pip/) ----
    // One at a time: the tab whose video is shown in the picture-in-picture
    // window. QtWebEngine's view moves into the window and back; a page kweb shows
    // stays, and hands over its video alone (openVideoWindow).
    property var pipTab: null
    readonly property var pipPlugin: plugins.find(p => p.id === "pip")
    readonly property bool pipAvailable: pluginActions.some(a => a.id === "pip.toggle")
    // Reader view (plugins/reader-view/; kite_core::reader shows its pages), while it's on.
    readonly property bool readerViewAvailable: pluginActions.some(a => a.id === "reader-view.toggle")
    onPipAvailableChanged: Browser.setKwebSmallWindow(pipAvailable)
    property PipWindow pipWindow: null
    property Component _pipComp: Component { PipWindow {} }
    // Show the video at (x, y) of the tab's page (CSS px; -1: its main video).
    function startPip(tab, x, y) {
        if (!tab || tab.unloaded) return
        if (pipTab === tab) { stopPip(true); return }
        const none = () => tab.window.toast("No video to show in picture-in-picture on this page", "dialog-information")
        if (tab.shownByKweb) { tab.view.showVideoApart(ok => { if (!ok) none() }); return }
        if (pipTab) stopPip(false)
        tab.view.runJavaScript("globalThis.__kitePip ? __kitePip.enter(" + (x === undefined ? -1 : x) + ", " + (y === undefined ? -1 : y) + ") : {ok: false}", 1, r => {
            if (!r || !r.ok) { none(); return }
            preparePip(tab, r.width, r.height)
            pipTab = tab
            tab.moveViewTo(pipWindow.area)
            showPip()
        })
    }
    // The window, for a video of this size: a quarter of the screen's width, the video's
    // shape, in the corner.
    function preparePip(tab, width, height) {
        if (!pipWindow) {
            pipWindow = _pipComp.createObject(null)
            pipWindow.backToTab.connect(() => app.stopPip(true))
            pipWindow.closeRequested.connect(() => app.stopPip(false, true))
        }
        const sw = tab.window.screen ? tab.window.screen.desktopAvailableWidth : 1920
        const sh = tab.window.screen ? tab.window.screen.desktopAvailableHeight : 1080
        const w = Math.round(Math.max(320, sw / 4))
        pipWindow.width = w
        pipWindow.height = Math.round(w * height / width)
        pipWindow.x = sw - pipWindow.width - 24
        pipWindow.y = sh - pipWindow.height - 24
        pipWindow.pageTitle = tab.title
    }
    function showPip() {
        pipWindow.show()
        pipWindow.raise()
        // Wayland doesn't let a window ask for any of this by itself.
        Browser.placePipWindow(pipWindow.title, pipWindow.minimumWidth, pluginSetting(pipPlugin, "allDesktops"))
    }
    // A page kweb shows has a video for the window: the page asked for it
    // (requestPictureInPicture), or the user (startPip, the video's menu).
    function openVideoWindow(tab, width, height) {
        if (!pipAvailable || width <= 0 || height <= 0) { tab.view.smallWindowRefused("Picture-in-picture is not available"); return }
        if (pipTab && pipTab !== tab) stopPip(false)
        if (pipTab !== tab) {
            preparePip(tab, width, height)
            pipTab = tab
            pipWindow.page = tab.view
            showPip()
        } else {
            // (Another video of the same page: the window stays where the user has it.)
            pipWindow.height = Math.round(pipWindow.width * height / width)
            pipWindow.pageTitle = tab.title
        }
        pipWindow.tellSize()
    }
    // The page has it back, or is gone.
    function videoWindowOver(tab) {
        if (pipTab !== tab || !pipWindow || !pipWindow.page) return
        pipTab = null
        pipWindow.page = null
        pipWindow.hide()
    }
    // `back`: show the tab again (the video keeps playing); `pause`: closed.
    function stopPip(back, pause) {
        const tab = pipTab
        if (!tab) return
        pipTab = null
        if (pipWindow && pipWindow.page) {
            const page = pipWindow.page
            pipWindow.page = null
            pipWindow.hide()
            page.smallWindowClosed(!!pause)
            if (back) tab.activate()
            return
        }
        tab.moveViewTo(null)
        tab.view.runJavaScript("globalThis.__kitePip && __kitePip.exit(" + (pause ? "true" : "false") + ")", 1)
        if (pipWindow) pipWindow.hide()
        if (back) tab.activate()
    }

    // ---- keyboard shortcuts (Settings → Shortcuts) ----
    // Every action with its default keys (portable key sequences); the user's
    // changes are in "shortcuts" (id → keys). BrowserWindow binds them.
    // Plugins' actions are there while they are on.
    readonly property var shortcutActions: coreActions.concat(pluginActions)
    property var pluginActions: enabledPluginActions()
    function enabledPluginActions() { return plugins.filter(p => pluginEnabled(p)).reduce((all, p) => all.concat(p.actions), []) }
    readonly property var coreActions: [
        {id: "newTab", group: "Tabs", name: "New tab", keys: ["Ctrl+T"]},
        {id: "closeTab", group: "Tabs", name: "Close tab", keys: ["Ctrl+W", "Ctrl+F4"]},
        {id: "reopenTab", group: "Tabs", name: "Reopen closed tab", keys: ["Ctrl+Shift+T"]},
        {id: "nextTab", group: "Tabs", name: "Next tab", keys: ["Ctrl+Tab", "Ctrl+PgDown"]},
        {id: "previousTab", group: "Tabs", name: "Previous tab", keys: ["Ctrl+Shift+Tab", "Ctrl+PgUp"]},
        {id: "tab1", group: "Tabs", name: "Switch to tab 1", keys: ["Alt+1"]},
        {id: "tab2", group: "Tabs", name: "Switch to tab 2", keys: ["Alt+2"]},
        {id: "tab3", group: "Tabs", name: "Switch to tab 3", keys: ["Alt+3"]},
        {id: "tab4", group: "Tabs", name: "Switch to tab 4", keys: ["Alt+4"]},
        {id: "tab5", group: "Tabs", name: "Switch to tab 5", keys: ["Alt+5"]},
        {id: "tab6", group: "Tabs", name: "Switch to tab 6", keys: ["Alt+6"]},
        {id: "tab7", group: "Tabs", name: "Switch to tab 7", keys: ["Alt+7"]},
        {id: "tab8", group: "Tabs", name: "Switch to tab 8", keys: ["Alt+8"]},
        {id: "tabLast", group: "Tabs", name: "Switch to the last tab", keys: ["Alt+9"]},
        {id: "muteTab", group: "Tabs", name: "Mute or unmute tab", keys: ["Ctrl+M"]},
        {id: "tabToOtherPane", group: "Tabs", name: "Move tab to split view", keys: []},
        {id: "tabSearch", group: "Tabs", name: "Search tabs", keys: ["Ctrl+Shift+E"]},
        {id: "newWindow", group: "Windows", name: "New window", keys: ["Ctrl+N"]},
        {id: "newPrivateWindow", group: "Windows", name: "New private window", keys: ["Ctrl+Shift+N"]},
        {id: "fullScreen", group: "Windows", name: "Full screen", keys: ["F11"]},
        {id: "quit", group: "Windows", name: "Quit Kite", keys: ["Ctrl+Q"]},
        {id: "focusAddress", group: "Navigation", name: "Go to the address bar", keys: ["Ctrl+L", "F6", "Alt+D"]},
        {id: "searchWeb", group: "Navigation", name: "Search the web", keys: ["Ctrl+K"]},
        {id: "back", group: "Navigation", name: "Back", keys: ["Alt+Left", "Back"]},
        {id: "forward", group: "Navigation", name: "Forward", keys: ["Alt+Right", "Forward"]},
        {id: "home", group: "Navigation", name: "Home page", keys: ["Alt+Home"]},
        {id: "reload", group: "Navigation", name: "Reload", keys: ["Ctrl+R", "F5"]},
        {id: "reloadBypass", group: "Navigation", name: "Reload, ignoring the cache", keys: ["Ctrl+Shift+R", "Ctrl+F5"]},
        {id: "find", group: "Page", name: "Find in page", keys: ["Ctrl+F"]},
        {id: "findNext", group: "Page", name: "Find next", keys: ["F3", "Ctrl+G"]},
        {id: "findPrevious", group: "Page", name: "Find previous", keys: ["Shift+F3", "Ctrl+Shift+G"]},
        {id: "zoomIn", group: "Page", name: "Zoom in", keys: ["Ctrl++", "Ctrl+="]},
        {id: "zoomOut", group: "Page", name: "Zoom out", keys: ["Ctrl+-"]},
        {id: "zoomReset", group: "Page", name: "Reset zoom", keys: ["Ctrl+0"]},
        {id: "viewSource", group: "Page", name: "View page source", keys: ["Ctrl+U"]},
        // (No keys of its own: Firefox's, Ctrl+I, is italics wherever a page has text to write.)
        {id: "pageInfo", group: "Page", name: "View page info", keys: []},
        {id: "print", group: "Page", name: "Print", keys: ["Ctrl+P"]},
        {id: "switchEngine", group: "Page", name: "Switch this tab's engine (kweb / QtWebEngine)", keys: []},
        {id: "copyCookiesToKweb", group: "Tools", name: "Copy QtWebEngine's cookies to kweb (logins included)", keys: []}, {id: "savePage", group: "Page", name: "Save page", keys: ["Ctrl+S"]},
        {id: "savePageAs", group: "Page", name: "Save page as…", keys: ["Ctrl+Shift+S"]},
        {id: "openFile", group: "Page", name: "Open file", keys: ["Ctrl+O"]},
        {id: "devTools", group: "Page", name: "Developer tools", keys: ["F12", "Ctrl+Shift+I"]},
        {id: "saveSession", group: "Windows", name: "Save current session", keys: []},
        {id: "manageSessions", group: "Windows", name: "Manage sessions", keys: []},
        {id: "commandPalette", group: "Tools", name: "Command palette", keys: ["Ctrl+Shift+P", "Ctrl+Alt+I"]},
        {id: "bookmarkPage", group: "Bookmarks and history", name: "Bookmark this page", keys: ["Ctrl+D"]},
        {id: "bookmarkAllTabs", group: "Bookmarks and history", name: "Bookmark all tabs", keys: ["Ctrl+Shift+D"]},
        {id: "bookmarksSidebar", group: "Bookmarks and history", name: "Bookmarks sidebar", keys: ["Ctrl+B"]},
        {id: "historySidebar", group: "Bookmarks and history", name: "History sidebar", keys: ["Ctrl+H"]},
        {id: "bookmarksLibrary", group: "Bookmarks and history", name: "Manage bookmarks", keys: ["Ctrl+Shift+O"]},
        {id: "historyLibrary", group: "Bookmarks and history", name: "Show all history", keys: ["Ctrl+Shift+H"]},
        {id: "clearHistory", group: "Bookmarks and history", name: "Clear recent history", keys: ["Ctrl+Shift+Del"]},
        {id: "downloads", group: "Tools", name: "Downloads", keys: ["Ctrl+Shift+Y", "Ctrl+J"]},
        {id: "addons", group: "Tools", name: "Extensions", keys: ["Ctrl+Shift+A"]},
        {id: "settings", group: "Tools", name: "Settings", keys: ["Ctrl+Shift+,", "Ctrl+,"]},
    ]
    // The keys of an action: the user's, or the defaults.
    function shortcutKeys(id, defaults) {
        const o = liveSettings["shortcuts"] || {}
        if (o[id] !== undefined) return o[id]
        if (defaults === undefined) {
            const a = shortcutActions.find(x => x.id === id)
            defaults = a ? a.keys : []
        }
        return freeKeys(id, defaults, o)
    }
    // Default keys without those the user (`changed`) gave to another action: a default that
    // a new version of Kite brings would else leave the same keys on two, and Qt then does
    // neither.
    function freeKeys(id, defaults, changed) {
        const theirs = shortcutActions.filter(a => a.id !== id && changed[a.id] !== undefined)
        return defaults.filter(k => !theirs.some(a => changed[a.id].includes(k)))
    }


    // Unloading inactive tabs ("tabs.unloadInactive"): tabs not shown for
    // "tabs.unloadAfterMinutes" are unloaded (WebTab.unload() keeps those
    // playing sound, holding unsent form input, … loaded).
    readonly property bool unloadInactive: !!liveSettings["tabs.unloadInactive"]
    // Memory that was freed goes back to the system a few seconds after something
    // that frees much of it: a panel slid away, the developer tools or a tab closed, a
    // page finished loading (Browser.trimMemory). Asked for often, done once it is quiet.
    function trimSoon() { _trimTimer.restart(); _trimLater.restart() }
    property Timer _trimTimer: Timer { interval: 4000; onTriggered: Browser.trimMemory() }
    // (And once more when the engine has had time to finish with the pages: a closed or
    // unloaded tab's threads free most of what they had only after some seconds.)
    property Timer _trimLater: Timer { interval: 30000; onTriggered: Browser.trimMemory() }
    property Timer _unloadTimer: Timer {
        interval: 30000; repeat: true; running: app.unloadInactive
        onTriggered: {
            const limit = Math.max(1, app.setting("tabs.unloadAfterMinutes")) * 60000
            const now = Date.now()
            for (const w of app.windows) for (const id in w.tabItems) {
                const t = w.tabItems[id]
                if (t && now - t.lastAccessed >= limit) t.unload()
            }
        }
    }

    // Settings apply live: web views and windows bind to `liveSettings`
    // (e.g. liveSettings["web.javascript"]) and profile settings are
    // re-applied, so a change in Preferences reaches open tabs and windows
    // right away.
    readonly property var liveKeys: ["web.javascript", "web.autoplay", "web.autoloadImages", "web.localStorage",
        "web.spatialNavigation", "web.smoothScrolling", "web.dnsPrefetch", "web.printBackgrounds", "web.pdfViewer", "appearance.forceDarkMode",
        "appearance.showBookmarksToolbar", "appearance.showStatusBar", "appearance.showMenuBar", "appearance.panelAnimations", "appearance.retroErrorScreens", "toolbar.items", "extensions.enabled", "extensions.unpinned", "tabs.position", "tabs.hideWhenSingle", "tabs.fillWidth", "tabs.styleDrawn", "tabs.tree", "tabs.autoCollapse", "shortcuts", "privacy.webrtcPublicOnly", "privacy.blockPings", "privacy.privateWindowColor", "privacy.privateWindowHideFromCapture", "privacy.containers", "privacy.containerList", "privacy.siteCookieRules", "privacy.antiFingerprinting", "tabs.unloadInactive", "general.homepageMode", "general.newTabPageMode", "startpage.home.file", "startpage.home.copy", "startpage.newtab.file", "startpage.newtab.copy"]
    readonly property var profileKeys: ["web.userAgent", "web.languages", "web.spellcheck", "web.spellcheckLanguages", "downloads.directory"]
    property var liveSettings: liveKeys.reduce((o, k) => { o[k] = setting(k); return o }, {})
    property Connections _settingsConn: Connections {
        target: Browser
        function onNotSaved(why) { app.toast(why, "dialog-error") }
        function onSettingChanged(key, json) {
            if (app.liveKeys.includes(key)) {
                const o = Object.assign({}, app.liveSettings)
                o[key] = JSON.parse(json)
                app.liveSettings = o
            }
            if (app.profileKeys.includes(key)) for (const p of app.allProfiles()) app.applyProfileSettings(p)
            if (["web.doNotTrack", "privacy.globalPrivacyControl", "privacy.antiFingerprinting", "web.googleSignIn", "web.ownNameOnYouTube", "web.localStorage", "web.userAgent", "web.unblockContextMenu", "web.unblockSelection"].includes(key)) app.installUserScripts()
            // (As the switch in Settings does; the welcome page's levels change it too.)
            if (key === "engine.kwebExtensions") app.installUserScripts()
            if (key === "adblock.subscriptions" || key === "adblock.customRules") adblockRebuild.restart()
            // (What their pages say they run in: the background pages are loaded again to read it.)
            if (key === "extensions.firefoxUserAgent") app.backgroundHost.restart()
            if (key.startsWith("plugins.")) {
                app.pluginActions = app.enabledPluginActions()
                app.installUserScripts()
            }
        }
    }

    // The blocker is built from its lists and rules again when they change, wherever that
    // was (Settings, a rule picked on a page, an import), once for all that changes together.
    property Timer adblockRebuild: Timer { interval: 200; onTriggered: Browser.reloadAdblock(false) }

    // Screen Wake Lock decisions per site for this session (WebTab).
    property var wakeLockSites: ({})
    function rememberWakeLock(key, allowed) { const o = Object.assign({}, wakeLockSites); o[key] = allowed; wakeLockSites = o }
    function forgetWakeLock(key) { const o = Object.assign({}, wakeLockSites); delete o[key]; wakeLockSites = o }
    // Web MIDI decisions in private windows, which aren't kept (others: site settings).
    property var midiPrivateSites: ({})
    signal midiChoiceChanged(string site)
    // Asked to forget a site's decisions, the ones kept for private windows too.
    function forgetMidi(site) {
        const o = Object.assign({}, midiPrivateSites)
        delete o[site]
        midiPrivateSites = o
        midiChoiceChanged(site)
    }
    function rememberMidi(site, key, value) {
        const o = Object.assign({}, midiPrivateSites)
        o[site] = Object.assign({}, o[site] || {})
        o[site][key] = value
        midiPrivateSites = o
    }

    // Qt's own user agent, restored when the setting is cleared.
    property string defaultUserAgent: ""
    function applyProfileSettings(p) {
        // The user agent (Settings → Browsing): Kite's default leaves out the
        // "QtWebEngine/6.x" QtWebEngine names, which few browsers send and so
        // would help identify the user: without it, it reads like Chrome.
        // "kite:qtwebengine" keeps it; "kite:servo" is about kweb's tabs alone; anything
        // else is another browser's.
        const ua = setting("web.userAgent") === "kite:servo" ? "" : setting("web.userAgent")
        p.httpUserAgent = ua === "kite:qtwebengine" ? defaultUserAgent : ua ? Browser.currentUserAgent(ua) : defaultUserAgent.replace(/ ?QtWebEngine\/[\d.]+/, "")
        // The languages pages are asked for (Settings → Browsing). QtWebEngine sends
        // no Accept-Language unless given one, which no browser does: sites behind a
        // bot check (bunny.net's, on xdaforums.com) then never let Kite in. Pages
        // read the same list as navigator.languages.
        p.httpAcceptLanguage = Browser.acceptLanguage()
        p.downloadPath = setting("downloads.directory")
        p.spellCheckEnabled = setting("web.spellcheck")
        // (As the dictionaries are named, e.g. en_US for "en-US"; util.rs.)
        p.spellCheckLanguages = JSON.parse(Browser.spellCheckLanguages())
    }

    // Whether a page load has to begin anew where it is redirected to, as Kite goes by another
    // name there than where it began (Google's sign-in, YouTube, a site given one of its own):
    // QtWebEngine keeps the headers of a load's first request to its end. (Nothing has been
    // asked of the new address yet.) `host`, who has the page, keeps the name it began with
    // ("": the profile's) and how often in a row it went elsewhere.
    function beginsAnew(host, request) {
        const name = Browser.pageUserAgent(request.url.toString())
        if (request.navigationType !== WebEngineNavigationRequest.RedirectNavigation || host.loadGoesBy === undefined) {
            host.loadGoesBy = name
            return false
        }
        if (name === host.loadGoesBy || request.hasFormData || host.redirectHops > 5) return false
        host.loadGoesBy = undefined
        host.redirectHops++
        return true
    }

    // (`privates`: of the private windows', the list its downloads go into.)
    function configureProfile(p, privates) {
        if (defaultUserAgent === "") {
            defaultUserAgent = p.httpUserAgent
            // What a site's "Kite, naming QtWebEngine" user agent stands for.
            Browser.setQtWebEngineUserAgent(defaultUserAgent)
        }
        applyProfileSettings(p)
        p.downloadRequested.connect(d => {
            if (privates) { _privateDownloads.push(d); privates.push(d) }
            onDownloadRequested(d)
        })
        p.presentNotification.connect(n => onWebNotification(n, !!privates))
    }

    // Called (queued) by the C++ bootstrap once the profiles are hooked up.
    function start() {
        _started = true
        installUserScripts()
        Browser.refreshAdblock()
        const urls = JSON.parse(Browser.initialUrls())
        const startup = setting("general.startup")
        const session = JSON.parse(Browser.lastSession())
        const crashed = Browser.crashedLastTime()
        Browser.setRunning(true)
        // (What downloads that failed left beside their files, if the last run crashed.)
        Browser.removeDownloadParts()
        // Nothing to wait for (no content-blocking extension still loading):
        // the first pages load right away, not on the timer's first tick,
        // which only comes once the windows are made and drawn.
        if (!networkReady && Extensions.networkReady()) networkReady = true
        // A new profile: the welcome page, by itself (also after quitting it
        // halfway). Addresses to open, as from a link in another app, mean
        // browsing has started: then it's skipped, with the default level. As it is in a
        // child's profile that may not change settings.
        if (Browser.welcomePending()) {
            if (urls.length === 0 && Browser.maySetSetting("adblock.enabled")) {
                newWindow({urls: ["kite:welcome"]})
                backgroundHost.reload()
                Browser.listenForStarts()
                return
            }
            Browser.welcomeAbandon()
        }
        if (!Browser.isPrivate() && (startup === "restore" || crashed) && session.length > 0) {
            for (const w of session) restoreWindow(w)
            if (urls.length) for (const u of urls) activeWindow.openTab(u, {background: false})
        } else {
            // "Open start page": the new tab page; "Open home page": the home page.
            const first = urls.length ? urls : [startup === "blank" ? "about:blank" : startup === "speeddial" ? newTabUrl() : homeUrl()]
            newWindow({urls: first})
        }
        backgroundHost.reload()
        const notice = Browser.startupNotice()
        // (Long enough to read a file's name, and to notice it after starting up.)
        if (notice && activeWindow) activeWindow.toast(notice, "dialog-information", 30000)
        // The last run crashed and left a report (crash.rs): once, unless turned off.
        if (Browser.takeNewCrashReport() && setting("general.crashReportNotice") && activeWindow)
            activeWindow.showCrashReport(false)
        // QtWebEngine may have put its own crash handler in front of Kite's while starting.
        Browser.checkCrashHandler()
        crashHandlerCheck.start()
        Browser.listenForStarts()
    }

    // Kite started again on this profile, as by a link clicked in another
    // application: {urls, newWindow, token}.
    function openFromOutside(request) {
        Browser.useActivationToken(request.token)
        // Not into a private window, from outside.
        const fits = w => !w.privateMode && !w.popupType
        const usable = activeWindow && fits(activeWindow) ? activeWindow : windows.find(fits)
        const w = usable && !request.newWindow ? usable : newWindow({urls: request.urls})
        if (w === usable) for (const u of request.urls) w.openTab(u, {background: false})
        WindowActivation.bringToFront(w)
    }
    property Connections _startsConn: Connections {
        target: Browser
        function onStartedAgain(request) { app.openFromOutside(JSON.parse(request)) }
        function onSiteNotice(id, notice) { app.siteNotice(id, notice !== "" ? JSON.parse(notice) : null) }
        // (Its worker opens a page, or the notification says which: the user clicked it.)
        function onServiceWorkerOpens(url, container, inPrivate) {
            Browser.useActivationToken(app.noticeToken)
            app.noticeToken = ""
            const w = app.browserWindowFor({privateMode: inPrivate})
            w.openTab(url, {container: container, background: false})
            WindowActivation.bringToFront(w)
        }
    }
    // A web link opened "with the system" by a part of Kite that knows of no tabs (the
    // links of the About window): a tab here (cpp/weblinks.h).
    property Connections _webLinksConn: Connections {
        target: WebLinks
        function onOpened(url) { app.openFromOutside({urls: [url], newWindow: false, token: ""}) }
    }

    // ---- windows ------------------------------------------------------------
    property Component windowComponent: Component { BrowserWindow {} }

    function newWindow(opts) {
        opts = opts || {}
        // A child's profile has no private windows: it gets an ordinary one.
        if (opts.privateMode && !Browser.isPrivate() && !parentalSession.allows.privateWindows) {
            opts = Object.assign({}, opts, {privateMode: false})
            Qt.callLater(() => toast("Private windows aren't available in this profile", "view-private"))
        }
        const w = windowComponent.createObject(null, {
            app: app,
            windowId: nextWindowId++,
            privateMode: !!opts.privateMode || Browser.isPrivate(),
            popupType: !!opts.popup,
        })
        windows = windows.concat([w])
        if (opts.geometry) { w.x = opts.geometry[0]; w.y = opts.geometry[1]; w.width = opts.geometry[2]; w.height = opts.geometry[3] }
        // (Before it is shown: a window an extension asked for at a size comes up at it.)
        if (opts.size) { if (opts.size[0] > 0) w.width = opts.size[0]; if (opts.size[1] > 0) w.height = opts.size[1] }
        Extensions.browserEvent("windowCreated", JSON.stringify({window: w.extInfo()}))
        // A private window's purple titlebar: Plasma reads the scheme as the window is shown.
        Browser.colorSchemeForNewWindows(w.purple)
        if (opts.maximized) w.showMaximized(); else w.show()
        Browser.colorSchemeForNewWindows(false)
        // A private window is kept out of screenshots and screen recordings (KDE; the
        // title bar's button shows it and turns it off again).
        if (w.privateMode && app.liveSettings["privacy.privateWindowHideFromCapture"] !== false) Browser.hideWindowFromCapture()
        const urls = opts.urls || []
        if (opts.tabs) {
            w.treeRestoring = true
            for (const t of opts.tabs) w.restoreTab(t, true)
            // (Split view: each pane's current tab too.)
            w.restorePanes(opts.saved || {current: opts.current})
        } else if (urls.length === 0 && !opts.empty) {
            w.openTab(newTabUrl(), {background: false, container: opts.container})
        }
        for (const u of urls) w.openTab(u, {background: false, container: opts.container})
        activeWindow = w
        return w
    }

    // The welcome page was left by browsing elsewhere: any other tab still showing
    // it goes to the start page, so it isn't kept, and restored, with the session.
    function leaveWelcome(except) {
        for (const w of windows)
            for (const id in w.tabItems) {
                const t = w.tabItems[id]
                if (t !== except && t.url.startsWith("kite:welcome")) t.load(newTabUrl())
            }
    }

    function restoreWindow(saved) {
        return newWindow({tabs: saved.tabs, current: saved.current, saved: saved, geometry: saved.geometry, maximized: saved.maximized})
    }

    // What was closed in private windows, which only they know, from `since` on (ms; 0: all).
    function forgetClosedInPrivate(since) {
        for (const w of windows) w.closedInPrivate = w.closedInPrivate.filter(t => t.closedAt < since)
    }

    // The windows a session is made of: no private ones, no popups of extensions.
    function sessionWindows() { return windows.filter(w => !w.privateMode && !w.popupType) }

    // ---- sessions kept under a name (SessionMenu.qml, SessionDialogs.qml) ------
    // The regular windows, as for the session restored at startup; answers with
    // an error message, or "".
    function saveNamedSession(name) {
        return Browser.saveNamedSession(name, JSON.stringify(sessionWindows().map(w => w.saveState())))
    }
    // Its windows beside the open ones, or instead of them (`replace`; private
    // windows stay, and the others go to Recently Closed as usual).
    function openNamedSession(name, replace) {
        const saved = JSON.parse(Browser.namedSession(name)).filter(w => w.tabs.length > 0)
        if (!saved.length) return
        const before = sessionWindows()
        for (const w of saved) restoreWindow(w)
        if (replace) for (const w of before) w.close()
    }

    // The small windows pages open for one page (window.open with a size, PopupWindow.qml). Kept
    // here and not by the tab that opened them: they stay when it is closed. With the last browser
    // window Kite quits, and they go too.
    property Component popupComponent: Component { PopupWindow {} }
    property var popups: []
    function openPopup(tab, profile, request) {
        popups = popups.concat([popupComponent.createObject(null, {app: app, profile: profile, request: request, opener: tab,
                                                                   privateMode: tab.window.privateMode, container: tab.container})])
    }
    // The browser window for what a popup opens: its opener's, as long as there is one.
    function windowForPopup(w) {
        const own = w.opener ? w.opener.window : null
        return own && windows.includes(own) ? own : browserWindowFor(w)
    }
    function popupClosed(w) {
        popups = popups.filter(x => x !== w)
        privateWindowClosed(w)
        Qt.callLater(() => w.destroy())
    }

    // The browser window for what a popup window (BrowserWindow.popupType) opens: the one last
    // used of its kind, or a new one.
    function browserWindowFor(popup) {
        const fits = w => !w.popupType && w.privateMode === popup.privateMode
        if (activeWindow && fits(activeWindow)) return activeWindow
        return windows.slice().reverse().find(fits) || newWindow({privateMode: popup.privateMode, empty: true})
    }

    // (The last private one, popup windows among them: what was kept for them is forgotten.)
    signal privateOver()
    function privateWindowClosed(w) {
        if (!w.privateMode || windows.concat(popups).some(x => x.privateMode)) return
        Browser.forgetPrivateDownloads()
        Browser.forgetPrivateAnswers()
        midiPrivateSites = ({})
        const kept = {}
        for (const key in wakeLockSites) if (!key.startsWith("private:")) kept[key] = wakeLockSites[key]
        wakeLockSites = kept
        _privateSaveAs = ({})
        privateOver()
        endPrivateProfile()
    }

    function windowClosed(w) {
        // Closing the last window quits Kite: it is the session to restore,
        // so save it while it is still listed (not as a closed window).
        // (An extension's popup windows aren't the session: with the last browser window
        // they go too.)
        const last = !quitting && !w.popupType && windows.filter(x => !x.popupType).length === 1
        // (With only private windows left open, too: nothing is saved over it until there is
        // another ordinary one, saveSession.)
        const lastOfSession = !quitting && !w.popupType && !w.privateMode && sessionWindows().length === 1
        if (last || lastOfSession) saveSession()
        windows = windows.filter(x => x !== w)
        Extensions.browserEvent("windowRemoved", JSON.stringify({windowId: w.windowId}))
        privateWindowClosed(w)
        if (!quitting && !last && !w.privateMode && !w.popupType) Browser.pushClosedWindow(JSON.stringify(w.saveState()))
        if (activeWindow === w) activeWindow = windows.length ? windows[windows.length - 1] : null
        if (last) quit(true)
        else if (!quitting) saveSession()
    }

    function windowActivated(w) {
        activeWindow = w
        Extensions.browserEvent("windowFocused", JSON.stringify({windowId: w.windowId}))
    }

    // ---- printing (cpp/print.cpp) --------------------------------------------
    // The dialog first, as the page is laid out for the paper chosen there.
    property var _printingTab: null
    property string _printPdf: ""
    // The question of the page that asked with window.print() and waits for its answer (kweb).
    property string _printAsked: ""
    // The page as a PDF, with margins. printToPdf takes none and leaves the page
    // edge to edge, into what printers can't reach, and Chromium ignores @page
    // margins for it. So the page gets padding while it is made, which "clone"
    // repeats on each sheet.
    function makePdf(tab, path, pageSize, landscape, margins) {
        const css = "@media print { html { padding: " + margins.map(m => m + "mm").join(" ") + " !important; box-decoration-break: clone !important; -webkit-box-decoration-break: clone !important; box-sizing: border-box !important; } }"
        const add = "(() => { const s = document.createElement('style'); s.id = '__kite_print_margins'; s.textContent = " + JSON.stringify(css) + "; const h = document.head || document.documentElement; h.insertBefore(s, h.firstChild); })()"
        tab.view.runJavaScript(add, 1, () => tab.view.printToPdf(path, pageSize, landscape ? WebEngineView.Landscape : WebEngineView.Portrait))
    }
    // The same of kweb, which takes the margins, and has a page say its own (@page). `paper`
    // is in millimetres; `toFile`: no printer's paper, so the page may have another size too.
    function makeKwebPdf(tab, path, paper, toFile, asked) {
        const px = mm => mm * 96 / 25.4
        tab.view.printToPdf(path, {width: px(paper.width), height: px(paper.height), margins: paper.margins.map(px), margins_chosen: !!paper.marginsChosen, pages: paper.pages || [],
                                   free_size: toFile, backgrounds: !!setting("web.printBackgrounds")}, asked || "")
    }
    // (A page saved without asking for paper: half-inch margins on A4.)
    function savePdf(tab, path) {
        const margins = [12.7, 12.7, 12.7, 12.7]
        if (tab.shownByKweb) makeKwebPdf(tab, path, {width: 210, height: 297, margins: margins}, true)
        else makePdf(tab, path, WebEngineView.A4, false, margins)
    }
    // The page being printed is gone (its tab closed, crashed or shown by the other engine):
    // its PDF never comes, and another page may be printed.
    function printingGone(tab) {
        if (_printingTab !== tab) return
        _printingTab = null
        _printAsked = ""
        if (_printPdf === "") return
        _printPdf = ""
        Browser.printCancel()
    }
    // The paper for it is chosen, and its PDF on the way.
    function preparesToPrint(tab) { return _printingTab === tab && _printPdf !== "" }
    function printTab(tab, asked) {
        if (!tab || _printingTab) {
            if (tab && asked) tab.view.answerDialog(asked, false, "", false)
            return
        }
        _printingTab = tab
        _printAsked = asked || ""
        Browser.printDialog(tab.title)
    }
    function pdfFinished(tab, path, ok) {
        if (!tab.shownByKweb) tab.view.runJavaScript("(() => { const s = document.getElementById('__kite_print_margins'); if (s) s.remove(); })()", 1)
        if (path === _printPdf && _printPdf !== "") {
            _printPdf = ""
            _printingTab = null
            if (ok) { Browser.printSubmit(); return }
            Browser.printCancel()
            tab.window.toast("The page could not be prepared for printing", "dialog-error")
            return
        }
        tab.window.toast(ok ? "Saved " + path : "Could not save " + path, ok ? "document-save" : "dialog-error")
    }
    property Connections _printConn: Connections {
        target: Browser
        function onPrintChosen(json) {
            const t = app._printingTab
            const asked = app._printAsked
            app._printAsked = ""
            if (!json || !t) {
                app._printingTab = null
                if (json) Browser.printCancel()
                else if (t && asked) t.view.answerDialog(asked, false, "", false)
                return
            }
            const c = JSON.parse(json)
            app._printPdf = c.path
            // (QtWebEngine writes no part of a page to a file.)
            if (c.pages.length && !t.shownByKweb) t.window.toast("A file gets all the pages", "document-print")
            if (t.shownByKweb) app.makeKwebPdf(t, c.path, c, false, asked)
            else app.makePdf(t, c.path, c.pageSize, c.landscape, c.margins)
        }
        function onPrintDone(ok, message) { if (app.activeWindow) app.activeWindow.toast(message, ok ? "document-print" : "dialog-error") }
    }

    // ---- home and new tab page ----------------------------------------------
    // Each is an address or a local HTML file ("general.homepageMode",
    // "general.newTabPageMode": "url" | "file"). A file is used in place
    // (file:) or as its copy in the profile (kite:startpage/<target>/);
    // targets are "home" and "newtab".
    function startPageUrl(target) {
        if (liveSettings["startpage." + target + ".copy"]) return "kite:startpage/" + target + "/"
        const f = liveSettings["startpage." + target + ".file"] || ""
        return f ? fileUrl(f) : ""
    }
    function startPageFile(target) {
        return liveSettings["startpage." + target + ".copy"] ? Browser.startPageCopyPath(target) : (liveSettings["startpage." + target + ".file"] || "")
    }
    function usesFile(target) {
        return liveSettings[target === "home" ? "general.homepageMode" : "general.newTabPageMode"] === "file" && startPageUrl(target) !== ""
    }
    // The address in a setting, as the address bar has it: "kde.org" is one as well. (Such a one
    // went to QtWebEngine as it is, with kweb on too, which opened it or an empty page.)
    // `going`: it is gone to now, not only compared with.
    function addressSet(key, going) {
        const text = String(setting(key) || "").trim()
        if (/^(https?:\/\/|kite:|about:|file:|moz-extension:)/i.test(text)) return text
        return going ? Browser.addressToLoad(text) : Browser.resolveInput(text)
    }
    function homeUrl() {
        return usesFile("home") ? startPageUrl("home") : addressSet("general.homepage", true)
    }
    function newTabUrl() { return _newTabUrl(false, true) }
    function isNewTabUrl(url) { return url === _newTabUrl(false, false) }
    function _newTabUrl(inPrivate, going) {
        const o = Extensions.newTabOverride(inPrivate)
        return o !== "" ? o : usesFile("newtab") ? startPageUrl("newtab") : addressSet("general.newTabPage", going)
    }
    // With only an extension allowed in private windows taking it over.
    function privateNewTabUrl() { return _newTabUrl(true, true) }
    // Whether `url` is a custom start page in use (tabs report file: URLs
    // decoded).
    function isStartPage(url) {
        if (!url) return false
        const plain = u => { try { return decodeURI(u.split("#")[0]) } catch (e) { return u.split("#")[0] } }
        return ["home", "newtab"].some(t => usesFile(t) && plain(url) === plain(startPageUrl(t)))
    }
    // Saving a start page file (e.g. in an editor) reloads the tabs showing it.
    property var _startPageModified: ({})
    property Timer _startPageWatch: Timer {
        interval: 1500
        repeat: true
        running: app.usesFile("home") || app.usesFile("newtab")
        onTriggered: {
            for (const target of ["home", "newtab"]) {
                if (!app.usesFile(target)) continue
                const m = Browser.fileModified(app.startPageFile(target))
                const before = app._startPageModified[target]
                app._startPageModified[target] = m
                if (before === undefined || m === before) continue
                const url = app.startPageUrl(target)
                const plain = u => { try { return decodeURI(u.split("#")[0]) } catch (e) { return u } }
                for (const w of app.windows) for (let i = 0; i < w.count; ++i) {
                    const t = w.tabAt(i)
                    if (t && t.pendingUrl === "" && plain(t.url) === plain(url)) t.view.reload()
                }
            }
        }
    }

    // For extension requests. Private windows exist only for extensions
    // allowed there (set by handleExtensionRequest).
    property bool _extSeesPrivate: false
    function _extWindows() { return _extSeesPrivate ? windows : windows.filter(w => !w.privateMode) }
    function findTab(tabId) {
        for (const w of _extWindows()) { const t = w.tabById(tabId); if (t) return t }
        return null
    }
    function findWindow(windowId) {
        return _extWindows().find(w => w.windowId === windowId) || null
    }
    function currentWindowFor(windowId) {
        const asked = windowId !== undefined && windowId >= 0 ? findWindow(windowId) : null
        if (asked) return asked
        const open = _extWindows()
        if (activeWindow && open.includes(activeWindow)) return activeWindow
        return open.length ? open[open.length - 1] : newWindow()
    }

    // (`win`: the window to use, else the active one; not an extension's popup.)
    function openUrl(url, where, win) {
        const w = win || (activeWindow && activeWindow.popupType ? browserWindowFor(activeWindow) : activeWindow) || newWindow({empty: true})
        if (where === "window") return newWindow({urls: [url], privateMode: w.privateMode})
        if (where === "current" && w.currentTab) { w.currentTab.load(url); return w.currentTab }
        return w.openTab(url, {background: where === "background"})
    }

    // Settings has changes not applied: asked about in `win` (the window being
    // closed; else the active one), and `then` once answered. True if it asks.
    function askBeforeQuit(then, win) {
        // Pages that ask before they are left come first; what follows asks with them done.
        if (askPages(windows, () => { if (!askBeforeQuit(then, win)) then() })) return true
        then = ((go, asked) => () => { const was = _pagesMayGo; _pagesMayGo = asked; go(); _pagesMayGo = was })(then, _pagesMayGo)
        // Downloads under way, which closing stops ("downloads.askOnQuit"): asked first.
        const coming = Object.keys(activeDownloads).length
        const w0 = win || activeWindow
        if (coming > 0 && !_downloadsMayStop && w0 && setting("downloads.askOnQuit")) {
            w0.askAboutDownloads(coming, () => { _downloadsMayStop = true; then(); _downloadsMayStop = false })
            return true
        }
        const prefs = _singletons["preferences"]
        if (!prefs || !prefs.hasUnsaved()) return false
        const w = win || activeWindow
        if (w && !prefs.askingAboutUnsaved) w.askAboutUnsavedSettings(prefs, then)
        else { prefs.show(); prefs.raise(); prefs.requestActivate() }
        return true
    }
    // Pages with something typed into them that would be lost ("beforeunload"): each is asked
    // in its tab, one after the other, and `then` carries on once all may go. Whether any is
    // asked. (kweb's: QtWebEngine's are closed without.)
    function askPages(list, then) {
        if (_pagesMayGo) return false
        const asking = []
        for (const w of list)
            for (let i = 0; i < w.count; i++) {
                const t = w.tabById(w.tabs.get(i).tabId)
                if (t && t.view && t.view.asksToLeave) asking.push({w: w, id: t.tabId})
            }
        if (asking.length === 0) return false
        const next = () => {
            const at = asking.shift()
            if (!at) { _pagesMayGo = true; then(); _pagesMayGo = false; return }
            // (It may have been closed meanwhile.)
            const t = windows.includes(at.w) ? at.w.tabById(at.id) : null
            if (!t || !t.view.asksToLeave) next()
            else t.view.askToLeave(ok => { if (ok) next() })
        }
        next()
        return true
    }
    // The pages have been asked, for the closing that follows at once.
    property bool _pagesMayGo: false
    // The user said closing may stop the downloads, for the closing that follows at once.
    property bool _downloadsMayStop: false
    function quit(sessionSaved) {
        if (quitting) return
        if (askBeforeQuit(() => quit(sessionSaved))) return
        quitting = true
        // (What failed downloads kept to go on from is of no use to the next run, but for
        // plugins', which can.)
        for (const id of Object.keys(failedDownloads)) if (!failedDownloads[id].by) dropFailedDownload(Number(id))
        if (!sessionSaved) saveSession()
        Browser.setRunning(false)
        Browser.deleteSessionCookies()
        if (setting("privacy.clearOnExit")) Browser.clearPrivateData(JSON.stringify({history: true, cookies: true, cache: true, downloads: true, closedTabs: true, atEnd: true}))
        for (const w of windows.concat(popups)) w.destroy()
        Qt.quit()
    }

    // ---- session --------------------------------------------------------------
    function saveSession() {
        if (Browser.isPrivate()) return
        const own = sessionWindows()
        if (own.length === 0 && windows.length > 0) return
        Browser.saveSession(JSON.stringify(own.map(w => w.saveState())))
    }
    // (Again once Chromium's processes are surely up.)
    property Timer crashHandlerCheck: Timer { interval: 10000; onTriggered: Browser.checkCrashHandler() }
    property Timer sessionTimer: Timer { interval: 15000; repeat: true; running: true; onTriggered: app.saveSession() }

    // ---- extensions -------------------------------------------------------------
    // Page scripts: extension content scripts and the extension bridge
    // (Extensions.userScripts) plus Kite's own. Only what changed is updated:
    // removing everything and inserting it again (on every extension script
    // change, e.g. uBlock Origin registering scriptlets while a page loads)
    // left a moment in which a page being created got no scripts at all.
    // Custom CSS and JavaScript of sites (Settings → Site Settings), as
    // scripts limited to the site's host. CSS goes in as the document is
    // created (no unstyled flash); JavaScript runs in the page's own world
    // once the DOM is ready, like a user script.
    // A seed per site for this session (fingerprint protection).
    readonly property int _fingerprintSalt: Math.floor(Math.random() * 0x7fffffff)
    function fingerprintSeed(host) {
        let h = _fingerprintSalt
        for (let i = 0; i < host.length; ++i) h = (Math.imul(h, 31) + host.charCodeAt(i)) >>> 0
        return h >>> 0
    }
    // (Custom CSS and JavaScript only while their plugin, plugins/site-code, is on.
    // What is stored stays when it is off.)
    readonly property var siteCodePlugin: plugins.find(p => p.id === "site-code") || null
    function siteCodeOn() { return !!siteCodePlugin && pluginEnabled(siteCodePlugin) }
    function siteScripts() {
        const out = []
        const code = siteCodeOn()
        for (const e of JSON.parse(Browser.allSiteSettings())) {
            const header = "// ==UserScript==\n// @match *://" + e.host + "/*\n// ==/UserScript==\n"
            if (code && e.settings.css)
                out.push({name: "kite:site-css:" + e.host, worldId: 1, runsOnSubFrames: false, injectionPoint: 0, sourceCode: header
                    + "(() => { const add = () => { const s = document.createElement('style'); s.dataset.kite = 'site-css'; s.textContent = " + JSON.stringify(e.settings.css) + "; document.documentElement.appendChild(s) };"
                    + " if (document.documentElement) add(); else new MutationObserver((_, o) => { if (document.documentElement) { o.disconnect(); add() } }).observe(document, {childList: true}) })();"})
            if (code && e.settings.js)
                out.push({name: "kite:site-js:" + e.host, worldId: 0, runsOnSubFrames: false, injectionPoint: 1, sourceCode: header + e.settings.js})
            // Always force light: before the page's scripts, in all its frames.
            if (e.settings.dark_mode === 2)
                out.push({name: "kite:site-light:" + e.host, worldId: 0, runsOnSubFrames: true, injectionPoint: 0, sourceCode: header + Browser.forceLightScript()})
            // Fingerprint protection: before the page's scripts, in all its
            // frames; the noise differs per site and per session.
            if (e.settings.fingerprint === 1 && setting("privacy.antiFingerprinting"))
                out.push({name: "kite:site-fp:" + e.host, worldId: 0, runsOnSubFrames: true, injectionPoint: 0, sourceCode: header + Browser.fingerprintScript(fingerprintSeed(e.host))})
            // A user agent of its own: its pages see the one its server is sent
            // (the request interceptor), in all its frames, before their scripts.
            const identity = e.settings.user_agent ? Browser.siteIdentityScript(e.host) : ""
            if (identity)
                out.push({name: "kite:site-ua:" + e.host, worldId: 0, runsOnSubFrames: true, injectionPoint: 0, sourceCode: header + identity})
        }
        return out
    }
    // A site's settings were changed (Settings, the site info popup): scripts
    // are rebuilt, open tabs of the site pick up zoom and dark mode.
    // (All of them, by an import.)
    function allSiteSettingsChanged() {
        installUserScripts()
        const hosts = new Set()
        for (const w of windows) for (let i = 0; i < w.count; ++i) hosts.add(Browser.hostOf(w.tabs.get(i).url))
        for (const host of hosts) if (host) siteSettingsEdited(host)
    }
    signal siteSettingsEdited(string host)
    function siteSettingsChanged(host) {
        installUserScripts()
        siteSettingsEdited(host)
    }
    function showSiteSettings(host) {
        const w = showPreferences("sites")
        w.openSite(host)
        return w
    }

    function installUserScripts() {
        const sites = siteScripts()
        const fromPlugins = pluginScripts()
        for (const p of allProfiles()) {
            // Like Firefox, extensions don't run in private windows unless allowed.
            const wanted = JSON.parse(Extensions.userScripts(p === privateProfile))
            // Logins and form autofill in a page's frames.
            wanted.push({name: "kite:frameForms", sourceCode: Browser.frameFormsScript(), worldId: 1, runsOnSubFrames: true, injectionPoint: 0})
            // (Test switch, KITE_TEST_NO_SHIMS=1: none of the four scripts below that change
            // the page's own functions: wake lock, pointer lock, Web MIDI, third-party storage.)
            const shims = !Browser.testSwitch("NO_SHIMS")
            // navigator.wakeLock (QtWebEngine refuses wake locks itself).
            if (shims) wanted.push({name: "kite:wakeLock", sourceCode: Browser.wakeLockScript(), worldId: 0, runsOnSubFrames: false, injectionPoint: 0})
            // element.requestPointerLock() (QtWebEngine refuses pointer lock itself):
            // the page's part and its relay to Kite, in every frame (games are often
            // in one).
            if (shims) wanted.push({name: "kite:pointerLock", sourceCode: Browser.pointerLockScript(), worldId: 0, runsOnSubFrames: true, injectionPoint: 0})
            wanted.push({name: "kite:pointerLockRelay", sourceCode: Browser.pointerLockRelayScript(), worldId: 1, runsOnSubFrames: true, injectionPoint: 0})
            // "Line wrap" in a page's source, which would kill the tab (QtWebEngine lacks
            // what the engine's own checkbox asks for).
            wanted.push({name: "kite:viewSource", sourceCode: Browser.viewSourceScript(), worldId: 1, runsOnSubFrames: false, injectionPoint: 0})
            // Kite's right-click menu on pages that keep it from the user.
            wanted.push({name: "kite:contextMenu", sourceCode: Browser.contextMenuScript(!!setting("web.unblockContextMenu")), worldId: 1, runsOnSubFrames: true, injectionPoint: 0})
            // And selecting and copying text.
            if (setting("web.unblockSelection"))
                wanted.push({name: "kite:textUnblock", sourceCode: Browser.textUnblockScript(), worldId: 1, runsOnSubFrames: true, injectionPoint: 0})
            // navigator.requestMIDIAccess (QtWebEngine refuses MIDI itself).
            if (shims) wanted.push({name: "kite:webMidi", sourceCode: Browser.webMidiScript(), worldId: 0, runsOnSubFrames: false, injectionPoint: 0})
            // Third-party frames are refused storage along with cookies, which crashes
            // players embedded from elsewhere. (Not if the user turned storage off.)
            if (setting("web.localStorage") && shims)
                wanted.push({name: "kite:thirdPartyStorage", sourceCode: Browser.thirdPartyStorageScript(), worldId: 0, runsOnSubFrames: true, injectionPoint: 0})
            // Overlay scrollbars also for pages styling their own.
            const scrollbars = Browser.scrollbarScript()
            if (scrollbars) wanted.push({name: "kite:scrollbars", sourceCode: scrollbars, worldId: 1, runsOnSubFrames: true, injectionPoint: 0})
            // The DNT header is added by the request interceptor; pages also
            // see the preference in navigator.doNotTrack.
            if (setting("web.doNotTrack"))
                wanted.push({name: "kite:doNotTrack", worldId: 0, runsOnSubFrames: true, injectionPoint: 0,
                             sourceCode: "Object.defineProperty(Navigator.prototype, 'doNotTrack', { get() { return '1'; }, configurable: true, enumerable: true });"})
            // Global Privacy Control (the Sec-GPC header is added by the
            // request interceptor).
            if (setting("privacy.globalPrivacyControl"))
                wanted.push({name: "kite:gpc", worldId: 0, runsOnSubFrames: true, injectionPoint: 0,
                             sourceCode: "Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', { get() { return true; }, configurable: true, enumerable: true });"})
            // (<a ping> beacons need no script: the engine sends them only when asked to,
            // WebTab.qml.)
            // Another browser's user agent chosen for all sites: pages see it too, in
            // all their frames, before their scripts (a site's own comes after it, so wins).
            // Without one, YouTube's pages see QtWebEngine's own name.
            const identity = Browser.globalIdentityScript()
            if (identity) wanted.push({name: "kite:ua", worldId: 0, runsOnSubFrames: true, injectionPoint: 0, sourceCode: identity})
            for (const s of sites) wanted.push(s)
            for (const s of fromPlugins) if (s.engines.includes("qtwebengine")) wanted.push(s)
            if (setting("web.googleSignIn"))
                wanted.push({name: "kite:googleSignIn", worldId: 0, runsOnSubFrames: true, injectionPoint: 0,
                             sourceCode: "// ==UserScript==\n// @match https://accounts.google.com/*\n// ==/UserScript==\n" + Browser.googleSignInScript()})
            for (const s of adblockScriptsOf(p)) wanted.push(s)
            updateScripts(p.userScripts, wanted)
        }
        installKwebScripts(sites, fromPlugins)
    }
    // The same for the pages kweb shows (KwebPage.qml), which takes one list for all of
    // them, private and container ones too.
    // What leans on QtWebEngine stays out: the bridge world and what talks through it
    // (wake lock, MIDI; forms have a script of their own), and what makes up for something
    // QtWebEngine lacks.
    // The content blocker's are not here: kweb asks for them as each document starts, a
    // frame's too (kwebview.rs, site_scripts).
    function installKwebScripts(sites, fromPlugins) {
        if (!Browser.kwebAvailable()) return
        const wanted = []
        if (setting("engine.kwebExtensions")) {
            // (In private windows' pages only those of extensions allowed there, as for
            // QtWebEngine's private profile.)
            const inPrivate = new Set(JSON.parse(Extensions.userScripts(true)).map(s => s.name))
            for (const s of JSON.parse(Extensions.userScripts(false)))
                if (s.name !== "kite:bridge") wanted.push(Object.assign({}, s, {inPrivate: inPrivate.has(s.name)}))
        }
        // Selecting and copying text on pages that keep it from the user, as above.
        if (setting("web.unblockSelection"))
            wanted.push({name: "kite:textUnblock", worldId: 1, runsOnSubFrames: true, injectionPoint: 0, sourceCode: Browser.textUnblockScript()})
        // Kite's right-click menu, as above: always with Shift, and where a page cancels it
        // without one of its own.
        wanted.push({name: "kite:contextMenu", worldId: 1, runsOnSubFrames: true, injectionPoint: 0, sourceCode: Browser.contextMenuScript(!!setting("web.unblockContextMenu"))})
        // Do Not Track and Global Privacy Control are kweb's own (navigator and headers),
        // not scripts: bot checks tell a scripted getter on navigator from a native one.
        Browser.setKwebSmallWindow(pipAvailable)
        Browser.setKwebPrivacySignals(setting("web.doNotTrack") === true, setting("privacy.globalPrivacyControl") === true)
        // Where the page is scrolled to, for the scroll bars Kite draws (KwebPage.qml).
        wanted.push({name: "kite:kwebScroll", worldId: 1, runsOnSubFrames: false, injectionPoint: 0, sourceCode: Browser.kwebScrollScript()})
        // Typed, unsent text, which keeps a tab from being unloaded.
        wanted.push({name: "kite:kwebKeep", worldId: 1, runsOnSubFrames: true, injectionPoint: 0, sourceCode: Browser.kwebKeepScript()})
        // Saved logins and addresses (KwebPage.qml, "forms"), in every frame.
        wanted.push({name: "kite:kwebForms", worldId: 1, runsOnSubFrames: true, injectionPoint: 0, sourceCode: Browser.kwebFormsScript()})
        for (const s of sites) if (!/^kite:site-(ua|fp):/.test(s.name)) wanted.push(s)
        // Fingerprint protection is kweb's own, not js/fingerprint.js (whose replaced
        // functions checks for tampering see): the sites and their seeds.
        const protectedSites = {}
        for (const s of sites) if (s.name.startsWith("kite:site-fp:")) {
            const host = s.name.slice("kite:site-fp:".length)
            protectedSites[host] = fingerprintSeed(host)
        }
        Browser.setKwebFingerprintSites(JSON.stringify(protectedSites))
        // (Only those for kweb: see the plugins' "engines".)
        for (const s of fromPlugins) if (s.engines.includes("kweb")) wanted.push(s)
        Browser.setKwebScripts(JSON.stringify(wanted))
    }
    // ---- the content blocker, per site (kite_core::adblock, js/adblock_content.js) ----
    // Scripts of the profile, made as a site is about to be loaded, so they're there as its
    // document is created: scriptlets have to run before the page's own scripts, and the
    // page's security policy doesn't apply to these. Not scripts of the view: QtWebEngine
    // only gives those to a new renderer once it has committed, too late for the first
    // document after moving to another site. @match keeps them from other sites' pages.
    readonly property int adblockSitesKept: 24
    property var adblockSites: ({})    // profile → host → {plan, scripts, used}
    property int adblockUses: 0
    // (For QtWebEngine's pages: kweb's are kwebview.rs, site_scripts.)
    function prepareAdblock(profile, url, inPrivate) {
        if (!/^https?:/i.test(url)) return
        const host = Browser.hostOf(url)
        if (!host) return
        const key = profile.storageName + (profile.offTheRecord ? ":private" : "")
        const sites = adblockSites[key] || (adblockSites[key] = {})
        // Asked each time: the lists get updated, and blocking is turned off for sites.
        const plan = Browser.adblockPagePlan(url, inPrivate)
        const known = sites[host]
        if (known && known.plan === plan) { known.used = ++adblockUses; return }
        if (known) forgetAdblockSite(profile, sites, host)
        if (plan === "") return
        const scripts = adblockScriptsFor(host, JSON.parse(plan))
        sites[host] = {plan: plan, scripts: scripts, used: ++adblockUses}
        for (const s of scripts) addScript(profile.userScripts, s)
        const hosts = Object.keys(sites)
        if (hosts.length > adblockSitesKept) {
            hosts.sort((a, b) => sites[a].used - sites[b].used)
            forgetAdblockSite(profile, sites, hosts[0])
        }
    }
    function forgetAdblockSite(profile, sites, host) {
        for (const s of sites[host].scripts) {
            for (const old of profile.userScripts.find(s.name)) profile.userScripts.remove(old)
        }
        delete sites[host]
    }
    function adblockScriptsFor(host, plan) {
        const header = "// ==UserScript==\n// @match *://" + host + "/*\n// ==/UserScript==\n"
        const out = []
        if (plan.script !== "") out.push({name: "kite:ab:page:" + host, worldId: 0, runsOnSubFrames: true, injectionPoint: 0, sourceCode: header + plan.script})
        // Nothing to hide here, and no generic rules to ask about (the lists turn those off for
        // some sites, such as github.com): no script, which would watch every change of the
        // page for nothing.
        if (plan.generichide && plan.hide.length === 0 && plan.procedural.length === 0 && plan.html.length === 0) return out
        const given = {host: host, secret: frameSecret, plan: {hide: plan.hide, procedural: plan.procedural, html: plan.html, generichide: plan.generichide, exceptions: plan.exceptions}}
        out.push({name: "kite:ab:cosmetic:" + host, worldId: 1, runsOnSubFrames: true, injectionPoint: 0, sourceCode: header + "(() => {\nconst KITE_AB = " + JSON.stringify(given) + ";\n" + Browser.adblockContentScript() + "\n})();"})
        return out
    }
    // A rule of the user's, kept with their others. `from`: where it came from, in a comment.
    signal customFiltersChanged(string added)
    function addCustomFilter(rule, from) {
        const rules = setting("adblock.customRules")
        if (rules.split("\n").some(l => l.trim() === rule)) return
        const comment = from ? "! " + new Date().toISOString().slice(0, 10) + " " + from + "\n" : ""
        const added = comment + rule + "\n"
        Browser.setSetting("adblock.customRules", JSON.stringify((rules && !rules.endsWith("\n") ? rules + "\n" : rules) + added))
        customFiltersChanged(added)
    }
    function adblockScriptsOf(profile) {
        const sites = adblockSites[profile.storageName + (profile.offTheRecord ? ":private" : "")] || {}
        let out = []
        for (const host in sites) out = out.concat(sites[host].scripts)
        return out
    }
    function addScript(collection, s) {
        const ws = WebEngine.script()
        ws.name = s.name
        ws.sourceCode = s.sourceCode
        ws.worldId = s.worldId
        ws.runsOnSubFrames = s.runsOnSubFrames
        ws.injectionPoint = s.injectionPoint === 0 ? WebEngineScript.DocumentCreation : s.injectionPoint === 1 ? WebEngineScript.DocumentReady : WebEngineScript.Deferred
        collection.insert(ws)
    }

    function updateScripts(collection, wanted) {
        const point = i => i === 0 ? WebEngineScript.DocumentCreation : i === 1 ? WebEngineScript.DocumentReady : WebEngineScript.Deferred
        const names = new Set(wanted.map(s => s.name))
        for (const old of collection.collection) {
            if (!names.has(old.name)) collection.remove(old)
        }
        for (const s of wanted) {
            const have = collection.find(s.name)
            const unchanged = have.length === 1 && have[0].sourceCode === s.sourceCode && have[0].worldId === s.worldId
                && have[0].runsOnSubFrames === s.runsOnSubFrames && have[0].injectionPoint === point(s.injectionPoint)
            if (unchanged) continue
            for (const old of have) collection.remove(old)
            const ws = WebEngine.script()
            ws.name = s.name
            ws.sourceCode = s.sourceCode
            ws.worldId = s.worldId
            ws.runsOnSubFrames = s.runsOnSubFrames
            ws.injectionPoint = point(s.injectionPoint)
            collection.insert(ws)
        }
    }

    property Connections _extConn: Connections {
        target: Extensions
        function onChanged(what) {
            if (what === "scripts") app.installUserScripts()
            if (what === "background") backgroundHost.reload()
            if (what === "history") Browser.historyChanged()
            if (what === "bookmarks") Browser.bookmarksChanged()
            if (what === "downloads") Browser.downloadsChanged()
            // (A setting an extension changed: the containers, or that they are on.)
            if (what.startsWith("privacy.")) Browser.settingWasChanged(what)
        }
        function onUiRequest(view, ctx, callId, ext, method, args) {
            let result
            try {
                result = app.handleExtensionRequest(view, ctx, callId, ext, method, JSON.parse(args))
            } catch (e) {
                Extensions.uiReply(view, ctx, callId, false, JSON.stringify(String(e.message || e)))
                return
            }
            // `undefined` means the handler replies asynchronously.
            if (result !== undefined) Extensions.uiReply(view, ctx, callId, true, JSON.stringify(result))
        }
        function onInstallPrompt(request, json) {
            dialog(_installComp).show(request, JSON.parse(json))
        }
        function onInstallStatus(json) {
            const s = JSON.parse(json)
            if (s.state === "downloading") app.toast(s.message)
            else if (s.state === "installed") app.toast(s.message, "dialog-ok")
            else if (s.state === "error") app.toast(s.message, "dialog-error")
        }
    }

    property Timer alarmTimer: Timer { interval: 1000; repeat: true; running: true; onTriggered: Extensions.tick() }

    // Console messages of web pages and extension pages, logged as
    // console::page / console::extension (see kite_log, RUST_LOG).
    property LoggingCategory pageConsole: LoggingCategory { name: "console.page"; defaultLogLevel: LoggingCategory.Debug }
    property LoggingCategory extensionConsole: LoggingCategory { name: "console.extension"; defaultLogLevel: LoggingCategory.Debug }
    // The same from private windows: the log gets their addresses scrambled (ffi.rs kite_log).
    property LoggingCategory privatePageConsole: LoggingCategory { name: "private.console.page"; defaultLogLevel: LoggingCategory.Debug }
    property LoggingCategory privateExtensionConsole: LoggingCategory { name: "private.console.extension"; defaultLogLevel: LoggingCategory.Debug }
    // Tabs' renderer processes ending (crashes, killed, out of memory): logged as kite::tabs.
    property LoggingCategory tabsLog: LoggingCategory { name: "kite.tabs"; defaultLogLevel: LoggingCategory.Debug }
    property LoggingCategory privateTabsLog: LoggingCategory { name: "private.kite.tabs"; defaultLogLevel: LoggingCategory.Debug }
    // What frames tell WebTab (it may hold a password): never logged.
    readonly property string frameSecret: Browser.frameSecret()
    function logConsole(extension, prefix, level, message, source, line, inPrivate) {
        if (message.startsWith(frameSecret) || Browser.pluginOfSecret(message) !== "") return
        const cat = inPrivate ? (extension ? privateExtensionConsole : privatePageConsole) : (extension ? extensionConsole : pageConsole)
        const text = (prefix ? "[" + prefix + "] " : "") + message + (source ? " (" + source + ":" + line + ")" : "")
        if (level === WebEngineView.ErrorMessageLevel) console.error(cat, text)
        else if (level === WebEngineView.WarningMessageLevel) console.warn(cat, text)
        else console.info(cat, text)
    }

    // kweb ended by a fault of its own, which it cannot be brought back from here: until Kite
    // is started again all pages are QtWebEngine's.
    property bool kwebEnded: false
    function kwebHasEnded(reason) {
        if (kwebEnded) return
        kwebEnded = true
        console.warn("kweb has ended: " + reason)
        const w = activeWindow || windows[0]
        if (w) w.toast("kweb has stopped working. Pages are shown with QtWebEngine until Kite is started again.", "dialog-warning", 20000)
    }
    // Web pages wait for content blockers (e.g. uBlock Origin) to load their
    // filters at startup, so the first pages aren't loaded unfiltered.
    property bool networkReady: false
    property Timer networkReadyTimer: Timer {
        interval: 50; repeat: true; running: !app.networkReady
        readonly property double started: Date.now()
        onTriggered: if (Extensions.networkReady() || Date.now() - started > 10000) app.networkReady = true
    }

    function tabOrThrow(id) {
        const t = findTab(id)
        if (!t) throw new Error("Invalid tab ID: " + id)
        return t
    }

    // Whether a tab shows the page an extension's permission was checked against
    // (`checkedUrl`; none: nothing to hold it to). The runtime knows a tab by the
    // address it is going to, which `view.url` is too, while the page before is still
    // the one shown: an extension allowed on one site could send any tab there and, in
    // that moment, run its script in the page being left or take its picture. So this
    // goes by the document the engine has loaded.
    function showsCheckedPage(t, checkedUrl) {
        if (checkedUrl === undefined || checkedUrl === null) return true
        const origin = u => { const m = String(u).match(/^[a-z][a-z0-9+.-]*:(\/\/[^\/?#]*)?/i); return m ? m[0].toLowerCase() : "" }
        return origin(ExtCall.documentOf(t.view)) === origin(checkedUrl)
    }

    // Executes extension API calls that need the GUI. Return a value to reply
    // immediately, or `undefined` and call Extensions.uiReply later.
    function handleExtensionRequest(view, ctx, callId, ext, method, a) {
        _extSeesPrivate = Extensions.runsInPrivate(ext)
        const reply = (ok, v) => Extensions.uiReply(view, ctx, callId, ok, JSON.stringify(v === undefined ? null : v))
        switch (method) {
        case "tabs.create": {
            const w = currentWindowFor(a.windowId)
            const t = w.openTab(a.url || newTabUrl(), {background: a.active === false, index: a.index, pinned: a.pinned, openerTabId: a.openerTabId, container: a.container,
                                                       lazy: a.discarded === true, title: a.discarded === true ? a.title : undefined})
            return t.extInfo()
        }
        case "tabs.update": {
            const t = tabOrThrow(a.tabId), p = a.props || {}
            if (p.url) t.load(p.url)
            if (p.active || p.highlighted) t.activate()
            if (p.pinned !== undefined) t.setPinned(p.pinned)
            if (p.muted !== undefined) t.soundMuted = !!p.muted
            return t.extInfo()
        }
        case "tabs.remove":
            for (const id of a.tabIds) { const t = findTab(id); if (t) t.close() }
            return null
        case "tabs.reload": { const t = tabOrThrow(a.tabId); t.reload(!!a.props && !!a.props.bypassCache); return null }
        case "tabs.discard": { for (const id of [].concat(a.tabId)) { const t = tabOrThrow(id); if (!t.visible) t.unload() } return null }
        case "tabs.goBack": tabOrThrow(a.tabId).goBack(); return null
        case "tabs.goForward": tabOrThrow(a.tabId).view.goForward(); return null
        case "tabs.duplicate": { const t = tabOrThrow(a.tabId); return t.window.openTab(t.url, {background: false, index: t.window.indexOfTab(t.tabId) + 1, pane: t.pane, container: t.container}).extInfo() }
        case "tabs.getZoom": return tabOrThrow(a.tabId).view.zoomFactor
        case "tabs.setZoom": { const t = tabOrThrow(a.tabId); if (a.zoom > 0) t.setZoom(a.zoom); else t.resetZoom(); return null }
        case "tabs.move": {
            const out = []
            const to = a.props.windowId !== undefined ? findWindow(a.props.windowId) : null
            if (a.props.windowId !== undefined && !to) throw new Error("Invalid window ID: " + a.props.windowId)
            // The first goes to the place named, the others follow it one by one, in each
            // window for itself (as in Firefox). `last`: where the one before is, by window.
            const last = {}
            for (const id of a.tabIds) {
                const t = tabOrThrow(id), w = to || t.window, here = w === t.window
                // (Not between private windows and others, as in Firefox.)
                if (w.privateMode !== t.window.privateMode) continue
                const from = here ? w.indexOfTab(id) : -1, before = last[w.windowId]
                const end = w.count - (here ? 1 : 0)
                const at = before === undefined ? (a.props.index < 0 ? end : Math.min(a.props.index, end)) : here && from <= before ? before : before + 1
                if (here) w.moveTab(from, w.clampToSection(from, at))
                const moved = here ? t : t.window.moveTabToWindow(id, w, at)
                last[w.windowId] = w.indexOfTab(id)
                out.push(moved.extInfo())
            }
            return out
        }
        case "tabs.print": { const t = tabOrThrow(a.tabId); t.window.printTab(t); return null }
        case "tabs.saveAsPDF": tabOrThrow(a.tabId).window.savePdf(); return "saved"
        // (The reader-view plugin's; as in Firefox, only for a page that looks like an article.)
        case "tabs.toggleReaderMode": {
            const t = tabOrThrow(a.tabId)
            const reader = t.window.pluginItem("reader-view")
            if (!reader) throw new Error("Reader mode is not available: the Reader View plugin is off")
            if (!t.isReader && (t.unloaded || !t.readerAvailable)) throw new Error("The specified tab cannot be placed into reader mode.")
            reader.toggle(t)
            return null
        }
        case "tabs.capture": {
            const t = tabOrThrow(a.tabId)
            if (!showsCheckedPage(t, a.checkedUrl)) throw new Error("Missing activeTab permission")
            t.view.grabToImage(r => {
                const fmt = (a.options && a.options.format === "jpeg") ? "jpg" : "png"
                const path = Browser.tempFile("capture-" + Date.now() + "." + fmt)
                r.saveToFile(path)
                reply(true, Browser.takeFileAsDataUrl(path))
            })
            return undefined
        }
        case "tabs.runInWorld": {
            const t = tabOrThrow(a.tabId)
            // (Into the very page the extension's script is in, where kweb shows it: the
            // address kweb has told so far may still be the one before.)
            const known = !!a.page && t.shownByKweb && t.view.hasContext(a.page)
            if (!(a.frames && a.frames.listed) && !known && !showsCheckedPage(t, a.checkedUrl)) throw new Error("Missing host permission for the tab")
            const inPage = (code, world, then) => known ? t.view.runInContext(a.page, code, world, then) : t.view.runJavaScript(code, world, then)
            // (What is for the page's world and the extension's own: the latter's beside it.)
            const beside = then => { if (a.isolated) then(a.isolated, a.ownWorld, () => {}) }
            // For all frames, or some that the extension has no content script in: those of the
            // tab's that it may reach.
            if (a.frames && a.frames.listed) {
                t.extFrames(a.ownWorld, (list, run) => {
                    const into = JSON.parse(Extensions.framesToInject(ext, t.tabId, JSON.stringify(list), JSON.stringify(a.frames.listed)))
                    if (into.error) { reply(false, into.error); return }
                    const out = []
                    let left = into.length
                    into.forEach((f, i) => {
                        if (a.isolated) run(list[f.at], a.isolated, a.ownWorld, () => {})
                        run(list[f.at], a.code, a.world, r => {
                            out[i] = {frameId: f.frameId, result: r === undefined ? null : r}
                            if (--left === 0) reply(true, a.scripting ? out : a.wrapResult ? out.map(o => o.result) : [])
                        })
                    })
                })
                return undefined
            }
            // For certain frames: each by the extension's content script in it.
            if (a.frames) {
                const out = []
                const heard = (frameId, r) => {
                    out.push({frameId: frameId, result: r === undefined ? null : r})
                    if (out.length === a.frames.length) reply(true, a.scripting ? out : a.wrapResult ? out.map(o => o.result) : [])
                }
                for (const f of a.frames) {
                    const run = f.ctx === "" ? inPage
                                             : (code, world, then) => t.runInContext(f.ctx, a.ownWorld, code, world, then)
                    beside(run)
                    run(a.code, a.world, r => heard(f.frameId, r))
                }
                return undefined
            }
            beside(inPage)
            inPage(a.code, a.world, r => {
                if (a.scripting) reply(true, [{frameId: 0, result: r === undefined ? null : r}])
                else reply(true, a.wrapResult ? [r === undefined ? null : r] : [])
            })
            return undefined
        }
        // (The extensions have heard of this page: runtime.rs, `go_on`.)
        case "tabs.goOn": for (const w of windows) { const t = w.tabById(a.tabId); if (t && t.shownByKweb) t.view.goOn(a.document, a.except) } return null
        case "tabs.frames": {
            const t = tabOrThrow(a.tabId)
            t.extFrames(a.ownWorld, list => {
                const told = JSON.parse(Extensions.framesTold(ext, t.tabId, JSON.stringify(list), JSON.stringify(a.frameId)))
                if (told.error) reply(false, told.error)
                else reply(true, told)
            })
            return undefined
        }
        case "windows.create": {
            const d = a[0] || {}
            if (d.incognito && !_extSeesPrivate) throw new Error("Extension does not have permission for incognito mode")
            const urls = d.url ? (Array.isArray(d.url) ? d.url : [d.url]) : []
            // (A tab moved to a window of its own: of the kind it comes from, as in Firefox.)
            const given = v => v !== undefined && v !== null
            const tab = given(d.tabId) ? tabOrThrow(d.tabId) : null
            if (tab && urls.length) throw new Error("`tabId` may not be used in conjunction with `url`")
            if (tab && given(d.incognito) && !!d.incognito !== tab.window.privateMode) throw new Error("`incognito` property must match the incognito state of tab")
            // A window of the extension's own (a popup, or what was once a panel): bare, for one
            // page (BrowserWindow.popupType).
            const popup = ["popup", "panel", "detached_panel"].includes(d.type) && (urls.length === 1 || !!tab)
            const w = newWindow({urls: urls, container: d.container, privateMode: tab ? tab.window.privateMode : d.incognito, empty: !!tab, popup: popup, size: [d.width || 0, d.height || 0]})
            if (tab) { tab.window.moveTabToWindow(tab.tabId, w, -1); w.setCurrentIndex(0) }
            if (d.left !== undefined) w.x = d.left
            if (d.top !== undefined) w.y = d.top
            if (d.state === "maximized") w.showMaximized()
            if (d.state === "fullscreen") w.goFullScreen()
            return w.extInfo(true)
        }
        case "windows.update": {
            const w = findWindow(a[0]); if (!w) throw new Error("Invalid window ID: " + a[0])
            const d = a[1] || {}
            if (d.focused) { w.raise(); w.requestActivate() }
            if (d.state === "minimized") w.showMinimized()
            if (d.state === "maximized") w.showMaximized()
            if (d.state === "normal") w.showNormal()
            if (d.state === "fullscreen") w.goFullScreen()
            if (d.width) w.width = d.width
            if (d.height) w.height = d.height
            if (d.left !== undefined) w.x = d.left
            if (d.top !== undefined) w.y = d.top
            return w.extInfo()
        }
        case "windows.remove": { const w = findWindow(a[0]); if (w) w.close(); return null }
        case "openOptions": {
            if (a.inTab) openUrl(a.url, "tab", currentWindowFor())
            else { ensureQt(); optionsDialog.open(a.url, a.name) }
            return null
        }
        // window.close() in an extension's own page: what shows it closes.
        case "view.close": {
            if (a.kind === "popup") for (const w of windows) w.closeExtensionPopup(ext)
            else if (a.kind === "options") { if (optionsDialog) optionsDialog.close() }
            else if (a.kind === "sidebar") { for (const w of windows) if (w.sidebarExtension === ext) w.showSidebar("") }
            else { const t = findTab(a.tabId); if (t && t.isExtensionPage) t.close() }
            return null
        }
        case "action.openPopup": {
            currentWindowFor().openExtensionPopup(ext)
            return null
        }
        case "sidebar.open": case "sidebar.toggle": case "sidebar.close": case "sidebar.isOpen": {
            // (No window it may see: none is made for the question.)
            if (_extWindows().length === 0 && (method === "sidebar.isOpen" || method === "sidebar.close")) return method === "sidebar.isOpen" ? false : null
            const w = currentWindowFor(), open = w.sidebarExtension === ext
            if (method === "sidebar.isOpen") return open
            if (method === "sidebar.open" || (method === "sidebar.toggle" && !open)) w.showSidebar("ext:" + ext)
            else if (open) w.showSidebar("")
            return null
        }
        case "notifications.create": {
            // (One of the same id takes the place of the one there is, which isn't said to be closed.)
            const key = ext + "\n" + a.id, before = _extNotices[key]
            delete _extNotices[key]
            if (before) before.close()
            // (With whose it is: it looks like Kite's own otherwise.)
            const shown = showNotification(a.options.title || a.name, (a.options.title ? a.name + "\n" : "") + (a.options.message || ""), a.options.iconUrl, () => {
                Extensions.browserEvent("notificationClicked", JSON.stringify({ext: ext, id: a.id}))
            }, () => {
                if (_extNotices[key] !== shown) return
                delete _extNotices[key]
                Extensions.browserEvent("notificationClosed", JSON.stringify({ext: ext, id: a.id, byUser: true}))
            })
            _extNotices[key] = shown
            return a.id
        }
        case "notifications.clear": {
            const shown = _extNotices[ext + "\n" + a.id]
            if (shown) shown.close()
            return !!shown
        }
        case "permissions.request":
            dialog(_permissionComp).ask(a, ok => {
                if (ok) Extensions.grantPermissions(ext, JSON.stringify(a.permissions))
                reply(true, ok)
            })
            return undefined
        // One that Kite does nothing with: said, so that nobody counts on it.
        case "permissions.refused":
            dialog(_permissionComp).ask(a, () => reply(true, false))
            return undefined
        case "management.uninstallSelf":
            Extensions.uninstall(ext)
            return null
        case "downloads.open": case "downloads.show": {
            // (The runtime has checked it is one the extension is told of, and for opening,
            // that it has the permission to.)
            const rec = JSON.parse(Browser.downloads()).find(r => r.id === a[0] && !r.private)
            if (rec && method === "downloads.show") showInFolder(rec.path)
            else if (rec) Qt.openUrlExternally(fileUrl(rec.path))
            return null
        }
        case "downloads.showDefaultFolder": Qt.openUrlExternally(fileUrl(setting("downloads.directory"))); return null
        case "downloads.pause": case "downloads.resume": case "downloads.cancel": {
            const d = activeDownloads[a[0]]
            if (d) { if (method === "downloads.pause") d.pause(); else if (method === "downloads.resume") d.resume(); else d.cancel() }
            // (One that failed and can be gone on with: resumed is fetched again.)
            else if (method === "downloads.resume" && failedDownloads[a[0]]) retryDownload(a[0])
            return null
        }
        case "search.search": {
            const url = Browser.searchUrl(a.engine || setting("general.searchEngine"), a.query || a.text || "")
            const where = a.disposition === "NEW_WINDOW" ? "window" : a.disposition === "CURRENT_TAB" ? "current" : "tab"
            if (a.tabId !== undefined) tabOrThrow(a.tabId).load(url); else openUrl(url, where, currentWindowFor())
            return null
        }
        // (`a`: the place among the closed tabs or windows, from the runtime.)
        case "sessions.restore": {
            if (a.window !== undefined) {
                const saved = JSON.parse(Browser.popClosedWindow(a.window))
                if (!saved) throw new Error("Could not restore object using ID")
                return {lastModified: a.lastModified, window: restoreWindow(saved).extInfo(true)}
            }
            const tab = JSON.parse(Browser.popClosedTab(a.tab))
            if (!tab || !tab.url) throw new Error("Could not restore object using ID")
            // (It was closed in an ordinary window, and goes on in one.)
            return {lastModified: a.lastModified, tab: browserWindowFor({privateMode: false}).restoreTab(tab).extInfo()}
        }
        case "clipboard.setImageData": return null
        case "identity.launchWebAuthFlow":
            ensureQt()
            // (With a parent, or it is JavaScript's to clear away while the user signs in.)
            _authComp.createObject(app, {profile: profile}).start(a, url => reply(true, url), err => reply(false, err))
            return undefined
        }
        throw new Error(method + " is not supported by Kite yet")
    }

    // Background pages: one hidden WebEngineView per extension.
    property Window backgroundHost: Window {
        id: bgWin
        visible: false
        width: 400; height: 300
        title: "Kite extension background pages"
        // Only what is new, or begun anew (after an update, say: `run`), is loaded: the pages
        // of the others hold what they are at, such as a password manager's open vault.
        function reload() {
            const list = JSON.parse(Extensions.backgroundPages())
            // (Extensions' background pages are QtWebEngine's.)
            if (list.length) app.ensureQt()
            const same = (a, b) => a.ext === b.ext && a.run === b.run && a.address === b.address
            for (let i = bgPages.count - 1; i >= 0; --i) if (!list.some(p => same(p, bgPages.get(i)))) bgPages.remove(i)
            for (const p of list) {
                let there = false
                for (let i = 0; i < bgPages.count; ++i) there = there || same(p, bgPages.get(i))
                if (!there) bgPages.append(p)
            }
        }
        function restart() { bgPages.clear(); reload() }
        ListModel { id: bgPages }
        Repeater {
            model: bgPages
            delegate: WebEngineView {
                // A local file may not read other local files (Chrome's default; Qt's is on).
                settings.localContentCanAccessFileUrls: false
                required property string ext
                required property int run
                required property string name
                required property string address
                width: 400; height: 300
                profile: app.profile
                url: address
                settings.localContentCanAccessRemoteUrls: true
                // (As in ExtensionPopup. A background page is never in front, so it copies and
                // reads the old way, execCommand, which only these two settings allow.)
                settings.javascriptCanAccessClipboard: true
                settings.javascriptCanPaste: Extensions.urlHasPermission(address, "clipboardRead")
                onPermissionRequested: permission => ExtCall.refuseClipboard(permission, WebEnginePermission.PermissionType.ClipboardReadWrite)
                webChannel: WebChannel { registeredObjects: [bgBridge.channel] }
                // (As in ExtensionPopup: a background page stays the extension's.)
                onNavigationRequested: request => { if (request.isMainFrame && !ExtCall.staysHome(request.url.toString(), address)) request.reject() }
                id: bgView
                ExtBridge {
                    // (By its run, as the page before may end only after this one is there.)
                    id: bgBridge; viewKey: "bg:" + bgView.ext + ":" + bgView.run; viewKind: "background"
                    onCalled: (token, ctx, method, args, callId) => Extensions.call(viewKey, tabId, windowId, ExtCall.documentOf(bgView), token, ctx, method, args, callId)
                }
                onJavaScriptConsoleMessage: (level, message, line, source) => app.logConsole(true, name, level, message, source, line)
                onRenderProcessTerminated: (status, code) => { console.warn("Background page of " + name + " crashed; reloading"); reload() }
            }
        }
    }

    // Where a page's next file picker opens ("browsing.fileFolder"): the home
    // folder, the last one's folder until Kite closes, or a folder of the user's
    // ("browsing.fileFolderPath"); home when that one's gone. Private windows
    // don't leave theirs behind.
    property string _lastFileFolder: ""
    function fileFolder() {
        const home = StandardPaths.writableLocation(StandardPaths.HomeLocation).toString()
        const mode = setting("browsing.fileFolder")
        if (mode === "last") return _lastFileFolder !== "" && Browser.folderExists(_lastFileFolder) ? _lastFileFolder : home
        const own = setting("browsing.fileFolderPath")
        // (A path in the setting; folderExists takes a file: URL.)
        if (mode === "custom" && own && Browser.folderExists(fileUrl(own))) return fileUrl(own)
        return home
    }
    function rememberFileFolder(folder, inPrivate) { if (!inPrivate) _lastFileFolder = folder }

    // ---- downloads --------------------------------------------------------------
    property var activeDownloads: ({})
    property var pendingDownloadNames: ({})
    // Downloads that failed and can be gone on with (startDownload), for as long as Kite
    // runs and they are in the list of downloads: id → {again(), drop(), by, why} (the last
    // two for a plugin's: its id, and what it said went wrong).
    property var failedDownloads: ({})
    // Those under way that broke off and are about to be tried again by themselves
    // ("downloads.autoRetry"): id → true. (A new object with each change, for what
    // shows it.)
    property var downloadsWaiting: ({})
    // A kweb page's download (KwebPage.onDownloadRequested), made here and not by the
    // page: one the page made stopped being followed when its tab closed, and stayed
    // "under way" in the list for good.
    property Component _kwebDownloadComponent: Component { KwebDownload {} }
    function newKwebDownload(properties) { return _kwebDownloadComponent.createObject(app, properties) }
    // For plugins: a download the plugin does itself, put into the list with all others
    // (PluginDownload.qml says what it has to have for that). `properties`: url,
    // downloadDirectory, downloadFileName, mimeType, how, recordId.
    property Component _pluginDownloadComponent: Component { PluginDownload {} }
    function addDownload(plugin, properties, inPrivate) {
        const d = _pluginDownloadComponent.createObject(app, Object.assign({app: app, by: plugin.id}, properties))
        if (inPrivate) _privateDownloads.push(d)
        startDownload(d)
        return d
    }
    property Component _downloadTimerComponent: Component { Timer { property var then; onTriggered: { const f = then; destroy(); f() } } }
    // Whether trying again by itself can help: not where the file could not be written
    // or the server refused (QtWebEngine's reasons; kweb's stand-in has the two it knows).
    function downloadWorthRetrying(download) {
        const R = WebEngineDownloadRequest
        return ![R.FileFailed, R.FileAccessDenied, R.FileNoSpace, R.FileNameTooLong, R.FileTooLarge, R.FileVirusInfected, R.FileBlocked,
                 R.FileSecurityCheckFailed, R.FileTooShort, R.FileHashMismatch, R.ServerBadContent, R.ServerUnauthorized, R.ServerCertProblem,
                 R.ServerForbidden].includes(download.interruptReason)
    }
    // A failed download fetched again (the panel's and the Library's "Try again", the
    // notification's): gone on with from where it broke off where that can be, as long
    // as Kite has run since; else (one of an earlier run) the address is downloaded
    // anew, under the same name if it is free.
    function retryDownload(id) {
        const failed = failedDownloads[id]
        const rec = failed ? null : JSON.parse(Browser.downloads()).find(r => r.id === id)
        // (Of the kind it was begun in: a private window's is fetched by no other, nor the
        // other way round.)
        const w = rec ? browserWindowFor({privateMode: !!rec.private}) : activeWindow || windows[0]
        // (A plugin's: by that plugin, or not at all. Its address is no file's.)
        const by = failed ? failed.by : rec ? rec.by : ""
        if (by && !pluginAppItem(by)) {
            const plugin = plugins.find(p => p.id === by)
            if (w) w.toast((plugin ? plugin.name : "The plugin this download is from") + " is turned off. To go on with this download, turn it on in Settings.", "dialog-warning")
            return
        }
        if (failed) { failed.again(); return }
        if (!rec || rec.state !== "interrupted" || !w) return
        if (by) {
            const at = rec.path.lastIndexOf("/")
            const d = addDownload({id: by}, {recordId: rec.id, how: rec.how || "", url: rec.url, mimeType: rec.mime, downloadDirectory: rec.path.substring(0, at), downloadFileName: rec.path.substring(at + 1)}, rec.private)
            pluginAppItem(by).resumeDownload(d)
            return
        }
        if (!/^https?:/i.test(rec.url)) { w.toast("That download can't be started again from here.", "dialog-warning"); return }
        Browser.removeDownload(id)
        pendingDownloadNames[rec.url] = rec.path.substring(rec.path.lastIndexOf("/") + 1)
        const tab = w.currentTab
        // (kweb's page saves an address whatever its type. Else the address is gone to in
        // a tab of its own behind the others, where what a server sends to be saved is
        // downloaded; the tab, empty then, closes as its download begins.)
        if (tab && tab.shownByKweb && tab.view.saveUrl) tab.view.saveUrl(rec.url, "", false)
        else _retryTabs.push(openUrl(rec.url, "background", w))
    }
    property var _retryTabs: []
    function closeRetryTab(download) {
        const tab = _retryTabs.find(t => t && t.view === download.view)
        if (!tab) return
        _retryTabs = _retryTabs.filter(t => t && t !== tab)
        Qt.callLater(() => { if (tab.window) tab.window.closeTabById(tab.tabId) })
    }
    // A failed download is let go of: nothing goes on with it, and what it kept of the
    // file goes.
    function dropFailedDownload(id) {
        const failed = failedDownloads[id]
        if (!failed) return
        delete failedDownloads[id]
        failed.drop()
    }
    // (Those taken off the list of downloads, there or in the Library.)
    property Connections _failedDownloadsConn: Connections {
        target: Browser
        function onDownloadsChanged() {
            const ids = Object.keys(app.failedDownloads)
            if (ids.length === 0) return
            const listed = new Set(JSON.parse(Browser.downloads()).map(r => r.id))
            for (const id of ids) if (!listed.has(Number(id))) app.dropFailedDownload(Number(id))
        }
    }

    // Downloads from private windows, until startDownload takes them.
    property var _privateDownloads: []
    // "Save … As" in a page's menu asks where to, whatever the setting says. Qt doesn't
    // say which download came from it, but it comes soon after. (If something else
    // came first, it's only a question too many.)
    property double askUntil: 0
    function askBeforeNextDownload() { askUntil = Date.now() + 60000 }
    // For plugins. Those that say they'll tell the user themselves put the download's
    // id in claimedDownloads when it begins.
    signal downloadBegan(int id, var download, bool inPrivate)
    signal downloadProgress(int id, var download)
    signal downloadPausedChanged(int id, var download)
    signal downloadEnded(int id, var download, string state)
    property var claimedDownloads: ({})
    function fileUrl(path) { return "file://" + encodeURI(path).replace(/[?#]/g, encodeURIComponent) }
    // Show in Folder: the file manager at the file's folder, with the file selected
    // (kite_core::filemanager). `token`: the activation token that came with a
    // notification's button, when that is where the request is from; else one is
    // asked for here, so the file manager's window may come to the front on Wayland.
    function showInFolder(path, token) { Browser.showInFolder(path, token || WindowActivation.token()) }
    property Connections _showInFolderConn: Connections {
        target: Browser
        // No file manager that takes a file to select: its folder, at least.
        function onShowInFolderFailed(path) { Qt.openUrlExternally(app.fileUrl(path.substring(0, path.lastIndexOf("/")) || "/")) }
    }
    // `nameless`: from a private window, whose file names stay out of the desktop's
    // notification history. (What the buttons open isn't told to it.)
    function notifyDownloadComplete(path, nameless) {
        if (!setting("downloads.notifications")) return
        const open = () => Qt.openUrlExternally(fileUrl(path))
        showNotification("Download complete", nameless ? "" : path.substring(path.lastIndexOf("/") + 1), "", open, null, [
            {label: "Open", run: open},
            {label: "Open Folder", run: token => showInFolder(path, token)},
        ], setting("downloads.notificationTimeout"))
    }
    // (`why`: of a plugin's, in its words.)
    function notifyDownloadFailed(id, path, nameless, why) {
        if (!setting("downloads.notifications")) return
        showNotification("Download failed", nameless ? "" : path.substring(path.lastIndexOf("/") + 1) + (why ? "\n" + why : ""), "", null, null, [
            {label: "Try Again", run: () => retryDownload(id)},
        ], setting("downloads.notificationTimeout"))
    }
    // A size for people: "3.4 MB"; "?" when it isn't known.
    function formatBytes(n) {
        if (n <= 0) return "?"
        const u = ["B", "KB", "MB", "GB", "TB"]; let i = 0
        while (n >= 1024 && i < u.length - 1) { n /= 1024; i++ }
        return n.toFixed(i ? 1 : 0) + " " + u[i]
    }
    // How far a download is, for people. (`request`: of activeDownloads.)
    function downloadProgressText(request) {
        if (request.note && !request.isPaused) return request.note
        return (request.isPaused ? "Paused — " : "") + formatBytes(request.receivedBytes) + (request.totalIsEstimate ? " of about " : " of ") + formatBytes(request.totalBytes)
    }
    // "Failed", and why where a plugin said so (of this run).
    function downloadFailedText(id) { const f = failedDownloads[id]; return "Failed" + (f && f.why ? " — " + f.why : "") }
    function onDownloadRequested(download) {
        const url = download.url.toString()
        closeRetryTab(download)
        // One for a file the Page Info window was asked to save (MediaSaver.qml)?
        // Then it goes where that was told to put it.
        const media = mediaSaver ? mediaSaver.claim(download) : null
        // Firefox add-ons: install instead of saving.
        // (From a site other than addons.mozilla.org only if the setting lets
        // sites offer add-ons; otherwise the file downloads like any other.)
        // (And from another site only in the tab that is being looked at: the question
        // that follows is over the window, whatever page is in front.)
        const shownTab = !!download.view && !!activeWindow && !!activeWindow.currentTab && activeWindow.currentTab.view === download.view
        if (!media && (url.endsWith(".xpi") || download.mimeType === "application/x-xpinstall") &&
            (/^https:\/\/addons\.mozilla\.org\//.test(url) || (setting("extensions.siteInstalls") && shownTab))) {
            download.cancel()
            Extensions.installFromUrl(url)
            return
        }
        // Dangerous-site protection: known malware isn't downloaded.
        const threat = Browser.safeBrowsingCheck(url)
        if (threat) {
            download.cancel()
            if (activeWindow) activeWindow.toast("Download blocked: " + Browser.hostOf(url) + " is listed for " + (threat === "phishing" ? "phishing" : threat === "unwanted" ? "unwanted software" : "malware"), "dialog-warning")
            return
        }
        // An external download manager ("downloads.external", like Falkon's): it
        // gets the address, Kite lets the download go. Not for what only Kite can
        // fetch (a saved page, blob: and data: addresses), nor from private
        // windows, as the program would keep its own record of the files.
        if (media) {
            download.downloadDirectory = media.path.substring(0, media.path.lastIndexOf("/"))
            download.downloadFileName = media.path.substring(media.path.lastIndexOf("/") + 1)
            startDownload(download)
            return
        }
        // A page saved where its dialog said (BrowserWindow's Save Page As): the
        // engine has the path and has begun, there is nothing left to decide.
        if (download.isSavePageDownload && download.state !== WebEngineDownloadRequest.DownloadRequested) {
            startDownload(download)
            return
        }
        // The file a tab shows, being saved (saveShownFile)?
        const shown = download.isSavePageDownload ? takeShownFileSave(download.view) : null
        if (setting("downloads.external") && /^https?:/i.test(url) && !download.isSavePageDownload && !_privateDownloads.includes(download)) {
            const handed = JSON.parse(Browser.startExternalDownload(url, download.suggestedFileName || download.downloadFileName))
            if (handed.name) {
                download.cancel()
                if (activeWindow) activeWindow.toast("Download sent to " + handed.name, "download")
                return
            }
            // (It couldn't start: Kite downloads the file itself.)
            if (activeWindow) activeWindow.toast("The external download manager couldn't take it: " + handed.error + ". Downloading in Kite instead.", "dialog-warning", 10000)
        }
        const inPrivate = _privateDownloads.includes(download)
        const asked = shown ? shown.ask : Date.now() < askUntil
        if (!shown) askUntil = 0
        const ask = asked || !!setting("downloads.askWhereToSave")
        // (A tab's file goes by Save Page As: asked about where that was last pointed.)
        const dir = shown && ask ? saveAsFolder(inPrivate) : setting("downloads.directory")
        const name = shown ? MediaFile.documentName(url, shown.type, download.suggestedFileName, download.savePageFormat !== WebEngineDownloadRequest.UnknownSaveFormat)
                           : pendingDownloadNames[url] || download.suggestedFileName || download.downloadFileName
        if (!shown) delete pendingDownloadNames[url]
        const path = Browser.uniqueDownloadPath(dir, name)
        download.downloadDirectory = path.substring(0, path.lastIndexOf("/"))
        download.downloadFileName = path.substring(path.lastIndexOf("/") + 1)
        if (ask) {
            askSaveAs({title: "Save File", folder: download.downloadDirectory, name: download.downloadFileName,
                answered: p => {
                    download.downloadDirectory = p.substring(0, p.lastIndexOf("/"))
                    download.downloadFileName = p.substring(p.lastIndexOf("/") + 1)
                    if (shown) rememberSaveAs(inPrivate, p)
                    startDownload(download)
                },
                cancelled: () => download.cancel()})
            return
        }
        if (shown && activeWindow) activeWindow.toast("Saving to " + path, "document-save")
        startDownload(download)
    }

    // Save Page As on a tab that shows a file in place of a page (a PDF document,
    // a picture, text; BrowserWindow.savePage). Of those the engine saves the
    // file itself, whichever format is asked for. Asked without a path it comes
    // to onDownloadRequested with the name it would give the file, which is then
    // put to the user as for "Save Link As" (`ask`), or saved in the downloads
    // folder. `type`: the document's.
    property var _shownFileSaves: []
    function saveShownFile(tab, type, ask) {
        _shownFileSaves = _shownFileSaves.filter(s => s.view !== tab.view).concat([{view: tab.view, type: type, ask: !!ask, until: Date.now() + 60000}])
        tab.view.save("", WebEngineDownloadRequest.SingleHtmlSaveFormat)
    }
    function takeShownFileSave(view) {
        const now = Date.now()
        const found = _shownFileSaves.find(s => s.view === view && now < s.until) || null
        _shownFileSaves = _shownFileSaves.filter(s => s.view !== view && now < s.until)
        return found
    }

    function startDownload(download) {
        const inPrivate = _privateDownloads.includes(download)
        _privateDownloads = _privateDownloads.filter(d => d !== download)
        // (A plugin's says whose it is, may go on in the place of one that failed in an
        // earlier run, and may end under another name than it began with.)
        const by = download.by || ""
        const pathNow = () => download.downloadDirectory + "/" + download.downloadFileName
        const id = Browser.downloadUpdate(JSON.stringify({id: by ? download.recordId : 0, private: inPrivate, url: download.url.toString(),
            path: pathNow(), mime: download.mimeType,
            total: download.totalBytes, received: 0, state: "in_progress", by: by, how: by ? download.how : ""}))
        if (by) download.recordId = id
        activeDownloads[id] = download
        download.accept()
        downloadBegan(id, download, inPrivate)
        download.isPausedChanged.connect(() => downloadPausedChanged(id, download))
        let last = 0
        download.receivedBytesChanged.connect(() => {
            const now = Date.now()
            if (now - last < 500) return
            last = now
            Browser.downloadUpdate(JSON.stringify({id: id, received: download.receivedBytes, total: download.totalBytes}))
            downloadProgress(id, download)
        })
        // What becomes of it. Complete or cancelled, it is over (`ended`). Interrupted, as
        // by a lost connection (which never counts as finished), it is tried again by
        // itself a few times ("downloads.autoRetry"; `tries` in a row that brought nothing
        // new, each after a longer wait), still under way to all that show it; then, or
        // without that setting, it has failed (`failed`), and is kept so that the user
        // can ask for it again (failedDownloads, retryDownload) until it leaves the list.
        const path = pathNow()
        const record = st => Browser.downloadUpdate(JSON.stringify(Object.assign({id: id, received: download.receivedBytes, total: download.totalBytes, state: st},
            by ? {path: pathNow(), mime: download.mimeType, how: download.how} : {})))
        const interrupted = () => download.state === WebEngineDownloadRequest.DownloadInterrupted
        const mayNotify = () => !claimedDownloads[id] && (!inPrivate || setting("privacy.privateNotifications"))
        let ended = false, failed = false, tries = 0, most = 0, timer = null
        const wait = (seconds, then) => {
            if (timer) timer.destroy()
            timer = _downloadTimerComponent.createObject(app, {interval: Math.max(0.1, seconds) * 1000, running: true, then: () => { timer = null; then() }})
        }
        const stopWaiting = () => {
            if (timer) { timer.destroy(); timer = null }
            if (downloadsWaiting[id]) { const w = Object.assign({}, downloadsWaiting); delete w[id]; downloadsWaiting = w }
        }
        // Over: complete, cancelled, or interrupted for good (QtWebEngine counts one it
        // cannot go on with as finished).
        const finish = () => {
            if (ended) return
            ended = true
            stopWaiting()
            const st = download.state === WebEngineDownloadRequest.DownloadCompleted ? "complete"
                     : download.state === WebEngineDownloadRequest.DownloadCancelled ? "cancelled" : "interrupted"
            record(st)
            delete activeDownloads[id]
            delete failedDownloads[id]
            // (One that had failed was told of as ended then.)
            if (!failed) downloadEnded(id, download, st)
            if (st === "complete" && mayNotify()) notifyDownloadComplete(by ? pathNow() : path, inPrivate)
            else if (st === "interrupted" && !failed && mayNotify()) notifyDownloadFailed(id, path, inPrivate)
            delete claimedDownloads[id]
        }
        const giveUp = () => {
            stopWaiting()
            failed = true
            const why = by ? download.interruptReasonString : ""
            // (Before the list hears of it, which shows why.)
            failedDownloads[id] = {again: again, drop: drop, by: by, why: why}
            record("interrupted")
            delete activeDownloads[id]
            downloadEnded(id, download, "interrupted")
            if (mayNotify()) notifyDownloadFailed(id, path, inPrivate, why)
            delete claimedDownloads[id]
        }
        const tryAgain = () => {
            stopWaiting()
            download.resume()
            // (kweb's and a plugin's say at once that they cannot be fetched again; QtWebEngine's
            // says nothing then and stays as it is, which is found out after a while.)
            if ((download.kwebId !== undefined || by) && interrupted()) { giveUp(); return }
            wait(20, () => { if (interrupted()) broke() })
        }
        const broke = () => {
            if (ended || failed) return
            if (download.isFinished) { finish(); return }
            if (timer) { timer.destroy(); timer = null }
            if (download.receivedBytes > most) { most = download.receivedBytes; tries = 0 }
            const delays = setting("downloads.autoRetryDelays") || []
            if (setting("downloads.autoRetry") && tries < delays.length && downloadWorthRetrying(download)) {
                const w = Object.assign({}, downloadsWaiting); w[id] = true; downloadsWaiting = w
                wait(delays[tries++], tryAgain)
                return
            }
            giveUp()
        }
        // The user asks for one that had failed.
        const again = () => {
            if (ended || !failed) return
            failed = false
            tries = 0
            delete failedDownloads[id]
            activeDownloads[id] = download
            record("in_progress")
            downloadBegan(id, download, inPrivate)
            if (activeWindow) activeWindow.downloadStarted(id)
            tryAgain()
        }
        // One that had failed leaves the list, or Kite closes: its request is called
        // off, which takes what it kept of the file with it. (Its record is not touched.)
        const drop = () => {
            if (ended) return
            ended = true
            stopWaiting()
            download.cancel()
        }
        download.isFinishedChanged.connect(() => { if (download.isFinished) finish() })
        download.stateChanged.connect(() => {
            if (interrupted()) broke()
            // (Fetched again, it shows itself: nothing to find out any more.)
            else if (download.state === WebEngineDownloadRequest.DownloadInProgress && timer && !downloadsWaiting[id]) { timer.destroy(); timer = null }
        })
        if (activeWindow) activeWindow.downloadStarted(id)
    }

    // Files for what a page shows (the Page Info window's Media list). `items`:
    // [{url, path, unique}], see MediaSaver.qml; `profile`: the page's, which
    // fetches them. Several at once are told of together, when all are there.
    property Component _mediaSaverComp: Component { MediaSaver {} }
    property var mediaSaver: null
    function saveMedia(profile, items) {
        if (!mediaSaver) {
            mediaSaver = _mediaSaverComp.createObject(app, {app: app})
            mediaSaver.finished.connect((saved, failed, folder, quiet) => {
                if (!quiet || !setting("downloads.notifications")) return
                const text = (saved === 1 ? "1 file" : saved + " files") + " in " + folder.substring(folder.lastIndexOf("/") + 1) + (failed > 0 ? "; " + failed + " couldn't be saved" : "")
                const open = () => Qt.openUrlExternally(fileUrl(folder))
                showNotification("Media saved", text, "", open, null, [{label: "Open Folder", run: open}], setting("downloads.notificationTimeout"))
            })
        }
        mediaSaver.save(profile, items)
    }

    // ---- notifications ------------------------------------------------------------
    function onWebNotification(n, inPrivate) {
        // (Pages aren't let ask for this either, see WebTab. One that was allowed before
        // the setting changed still gets here.)
        if (inPrivate && !setting("privacy.privateNotifications")) { n.close(); return }
        // (With the site it is from: it looks like Kite's own otherwise, or another site's.)
        const site = Browser.hostOf(n.origin.toString())
        showNotification(n.title, (site !== "" ? site + "\n" : "") + n.message, "", () => n.click(), () => n.close())
        n.show()
    }

    property Component notificationComponent: Component {
        Notification {
            componentName: "kite"
            eventId: "notification"
            iconName: "internet-web-browser"
            autoDelete: true
        }
    }
    property Component notificationActionComponent: Component { NotificationAction {} }
    // Closes a notification after a while (one sent as Persistent: the desktop
    // takes no timeout from a notification, only "close as usual" or "stay").
    property Component notificationCloserComponent: Component {
        Timer { property var notification; running: true; onTriggered: if (notification) notification.close() }
    }
    // `buttons`: a list of {label, run}; `run` is given the activation token the
    // desktop sent along with the click, or "" (for showInFolder). `timeoutSeconds`:
    // how long it stays (0 or none: as the desktop's settings say; -1: until it is seen to).
    // `iconUrl`: a picture's file, in place of Kite's icon. What is returned can be closed.
    property string noticeToken: ""   // (what the desktop gave with the click, to come to the front with)
    function showNotification(title, text, iconUrl, onClick, onClose, buttons, timeoutSeconds) {
        // (The desktop reads a notification's text as markup: a page's or a file's words
        // are shown as they are, not as links or pictures of its making.)
        const n = notificationComponent.createObject(app, {title: title, text: PlainText.escaped(text)})
        if (String(iconUrl || "").startsWith("/")) n.iconName = iconUrl
        if (timeoutSeconds < 0) n.flags = Notification.Persistent
        if (timeoutSeconds > 0) {
            n.flags = Notification.Persistent
            notificationCloserComponent.createObject(n, {notification: n, interval: timeoutSeconds * 1000})
        }
        if (onClick) {
            const action = notificationActionComponent.createObject(n, {label: "Open"})
            action.activated.connect(onClick)
            n.defaultAction = action
        }
        for (const b of buttons || []) {
            const action = notificationActionComponent.createObject(n, {label: b.label})
            action.activated.connect(() => b.run(n.xdgActivationToken || ""))
            n.actions.push(action)
        }
        if (onClose) n.closed.connect(onClose)
        n.sendEvent()
        return n
    }

    // Extensions' notifications that are there, by the extension and the id it gave them.
    property var _extNotices: ({})

    // The notifications of sites' service workers, which belong to no page: by their number,
    // until they are gone. (KwebPage.qml has those of pages.)
    property var _siteNotices: ({})
    function siteNotice(id, notice) {
        if (!notice) {
            const gone = _siteNotices[id]
            delete _siteNotices[id]
            if (gone) gone.close()
            return
        }
        const clicked = (token, button) => { app.noticeToken = token; Browser.siteNoticeIs(id, 0, button) }
        const shown = showNotification(notice.title, Browser.hostOf(notice.origin) + (notice.body !== "" ? "\n" + notice.body : ""), notice.icon || "",
            () => clicked(shown.xdgActivationToken || "", -1),
            () => { if (_siteNotices[id]) { delete _siteNotices[id]; Browser.siteNoticeIs(id, 1, -1) } },
            notice.buttons.map((label, i) => ({label: label, run: token => clicked(token, i)})), notice.stays ? -1 : 0)
        _siteNotices[id] = shown
    }

    function toast(message, icon) {
        if (activeWindow) activeWindow.toast(message, icon || "")
        else console.log(message)
    }

    // ---- dialogs (shared) --------------------------------------------------------------
    // Made the first time they're needed, then kept (not at startup, which
    // they'd slow for dialogs most sessions never show).
    property var _dialogs: new Map()
    function dialog(component) {
        let o = _dialogs.get(component)
        if (!o) { o = component.createObject(app); _dialogs.set(component, o) }
        return o
    }
    property Component _installComp: Component { InstallDialog {} }
    property Component _permissionComp: Component { PermissionDialog {} }
    // Widevine, Google's module for protected video, which Kite may not bring along: what
    // there is of it (crates/kite/src/widevine.rs, `state`), read when something first shows
    // it; and the sites whose offer to download it was put off until Kite closes.
    property var widevine: null
    property var _widevinePutOff: ({})
    function readWidevine() { widevine = JSON.parse(Browser.widevineState()) }
    property Connections _widevineWatch: Connections { target: Browser; function onWidevineChanged() { app.readWidevine() } }
    function mayOfferWidevine(host) {
        if (!setting("engine.offerWidevine") || !parentalSession.allows.settings || _widevinePutOff[host]) return false
        readWidevine()
        return widevine.offered !== "" || widevine.from !== ""
    }
    function putOffWidevine(host) { _widevinePutOff[host] = true }
    property Component _widevineComp: Component { WidevineDialog {} }
    function askWidevine() { dialog(_widevineComp).show() }
    // The models that turn speech into text for pages (crates/kite/src/dictation.rs, `state`),
    // read when something first shows them.
    property var speech: null
    function readSpeech() { speech = JSON.parse(Browser.speechState()) }
    property Connections _speechWatch: Connections { target: Browser; function onSpeechChanged() { app.readSpeech() } }
    property Component _masterPasswordComp: Component { MasterPasswordDialog {} }
    // Parental controls: what this profile may do right now ({child, unlocked,
    // allows}), and the dialog asking for the parent password.
    property var parentalSession: JSON.parse(Browser.parentalSession())
    property Connections _parentalFollower: Connections { target: Browser; function onParentalChanged() { app.parentalSession = JSON.parse(Browser.parentalSession()) } }
    // The parental controls were changed outside Kite and put back as Kite started:
    // said once, in the first window.
    property bool _restoredTold: false
    property Timer _restoredNotice: Timer {
        interval: 1500
        running: !!app.parentalSession.restored && !app._restoredTold && !!app.activeWindow
        onTriggered: { app._restoredTold = true; app.activeWindow.toast("Parental controls were changed outside Kite and have been put back", "object-locked", 12000) }
    }
    property Component _parentPasswordComp: Component { ParentPasswordDialog {} }
    function askParent(text, attempt, done) { dialog(_parentPasswordComp).ask(text, attempt, done) }
    // A "save as" question (SaveDialog.qml), made for the one time. `o`: {title, folder,
    // name, filters, filter (the index of the one to start with), window,
    // answered(path, filter), cancelled()}.
    property Component _saveComp: Component { SaveDialog {} }
    function askSaveAs(o) {
        const d = _saveComp.createObject(app, {title: o.title, answered: o.answered, cancelled: o.cancelled || null})
        const over = o.window || activeWindow
        if (over) d.parentWindow = over
        if (o.filters) d.nameFilters = o.filters
        if (o.filter) d.selectedNameFilter.index = o.filter
        d.currentFolder = fileUrl(o.folder)
        d.selectedFile = fileUrl(o.folder + "/" + o.name)
        d.open()
    }
    // Save Page As starts in the folder it was last pointed at, with the kind of file
    // picked then: both kept in the settings. What a private window picks is kept for
    // the session only.
    readonly property var saveFormats: ["complete", "html", "mhtml"]
    property var _privateSaveAs: ({})
    function saveAsFolder(inPrivate) {
        const last = (inPrivate && _privateSaveAs.folder) || setting("downloads.saveAsFolder")
        return last && Browser.folderExists(fileUrl(last)) ? last : setting("downloads.directory")
    }
    function saveAsFormat(inPrivate) { return Math.max(0, saveFormats.indexOf((inPrivate && _privateSaveAs.format) || setting("downloads.saveAsFormat"))) }
    function rememberSaveAs(inPrivate, path, format) {
        const folder = path.substring(0, path.lastIndexOf("/"))
        const kind = format === undefined ? undefined : saveFormats[format]
        if (inPrivate) { _privateSaveAs = {folder: folder, format: kind || _privateSaveAs.format}; return }
        if (folder !== setting("downloads.saveAsFolder")) Browser.setSetting("downloads.saveAsFolder", JSON.stringify(folder))
        if (kind && kind !== setting("downloads.saveAsFormat")) Browser.setSetting("downloads.saveAsFormat", JSON.stringify(kind))
    }
    function unlockPasswords(cb) { dialog(_masterPasswordComp).ask(cb || (() => {})) }
    property var optionsDialog: null
    property Component _optionsComp: Component { ExtensionOptionsDialog {} }
    property Component _authComp: Component { AuthFlow {} }

    property Component libraryComponent: Component { LibraryWindow {} }
    property Component blockedComponent: Component { BlockedRequestsWindow {} }
    property Component pageInfoComponent: Component { PageInfoWindow {} }
    property Component preferencesComponent: Component { PreferencesWindow {} }
    property Component addonsComponent: Component { AddonsWindow {} }
    property Component aboutComponent: Component { AboutWindow {} }
    property var _singletons: ({})
    function showSingleton(name, comp, props) {
        let w = _singletons[name]
        if (!w) {
            w = comp.createObject(null, Object.assign({app: app}, props || {}))
            _singletons[name] = w
            // (A window can refuse, with something to ask first.)
            w.closing.connect(close => { if (close.accepted) { delete _singletons[name]; w.destroy() } })
        } else if (props) {
            for (const k in props) w[k] = props[k]
        }
        w.show(); w.raise(); w.requestActivate()
        return w
    }
    function showLibrary(page) { return showSingleton("library", libraryComponent, {page: page || "history"}) }
    function showBlockedRequests(host, inPrivate) { return showSingleton("blocked", blockedComponent, {host: host, inPrivate: inPrivate}) }
    // What a tab's page is made of, and what its site may do; `section`: "general",
    // "media", "permissions" or "security". One window, for the tab asked about last.
    function showPageInfo(tab, section) { return showSingleton("pageInfo", pageInfoComponent, {tab: tab, section: section || "general"}) }
    // kite:certificate for an https address.
    function certificatePage(u) {
        const m = u.match(/^https:\/\/(?:[^\/?#@]*@)?(\[[^\]]+\]|[^:\/?#]+)(?::(\d+))?/i)
        return "kite:certificate?host=" + encodeURIComponent(m ? m[1].replace(/^\[|\]$/g, "") : "") + (m && m[2] ? "&port=" + m[2] : "")
    }
    // `text`: a text of the page to scroll to and mark (the command palette's settings).
    function showPreferences(page, text) {
        const w = showSingleton("preferences", preferencesComponent, text ? {} : {page: page || "general"})
        if (text) w.showSetting(page || "general", text)
        return w
    }
    // Privacy's "Clear Recent History": the menus and Ctrl+Shift+Del.
    function showClearHistory() { showPreferences("privacy").showClearHistory() }
    function showPluginSettings(plugin) { showPreferences("extensions").openPluginSettings(plugin) }
    function showAddons(page) { return showSingleton("addons", addonsComponent, {page: page || "installed"}) }
    function showAbout() { WebLinks.take(); return showSingleton("about", aboutComponent) }

}
