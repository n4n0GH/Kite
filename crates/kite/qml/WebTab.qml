import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import QtWebEngine
import QtWebChannel
import org.kde.kirigami as Kirigami
import org.kde.kite
import "extcall.js" as ExtCall
import "plaintext.js" as PlainText
import "postscreen.js" as Post
import "devicesizes.js" as DeviceSizes

// A browser wt (Falkon's WebTab + WebView + WebPage).
Item {
    id: wt

    required property int tabId
    // Container tab id ("" = none); fixed for the tab's life (its profile).
    required property string container
    // Split view pane: 0 = left, 1 = right (BrowserWindow).
    required property int pane
    property int tabIndex: 0
    property var window
    property var app
    // The page as its engine shows it: QtWebEngine's view, or kweb's while that shows
    // the tab (see "kweb" below). Both answer to the same names.
    readonly property var view: kwebLoader.item || web
    // QtWebEngine's view (made when wanted, qtWanted), or `noWeb` in its place.
    readonly property var web: qtLoader.item || noWeb
    // Whether the tab has QtWebEngine's view: from the start unless kweb is to show its
    // pages; made when a page goes to QtWebEngine (load), let go when kweb takes over.
    // (Set once as the tab is made, not bound to wantsKweb: switching the tab's engine
    // goes through load(), which makes the profile before the view.)
    property bool qtWanted: false
    function makeQtView() {
        // (Its profile made first, QtWebEngine started with it if it wasn't: made from
        // within the view's binding, that binding would change what it reads.)
        app.profileFor(window.privateMode, container)
        qtWanted = true
    }
    // QtWebEngine's view let go once kweb has the tab: not at once, as replies to
    // runJavaScript calls of the page it had (Kite's own pages ask often) can still be on
    // their way, and one arriving for a view gone takes Kite down (QtWebEngine 6.10,
    // WebContentsAdapter::didRunJavaScript). Its page is about:blank by then.
    Timer {
        id: qtRelease
        interval: 4000
        onTriggered: {
            if (!wt.shownByKweb || !qtLoader.item) return
            if (qtLoader.item.loading) { restart(); return }
            wt.qtWanted = false
        }
    }
    // In place of QtWebEngine's view while the tab has none: what is asked of a view,
    // answered as an empty one would (no page, nothing to go back to), so menus,
    // shortcuts and plugins asking a tab waiting for kweb get nowhere, without errors.
    QtObject {
        id: noWeb
        property url url: ""
        property string title: ""
        property url icon: ""
        property bool loading: false
        property int loadProgress: 0
        property bool canGoBack: false
        property bool canGoForward: false
        property real zoomFactor: 1
        property bool audioMuted: false
        property bool recentlyAudible: false
        property bool activeFocus: false
        property bool visible: false
        property int width: 0
        property int height: 0
        property var mainFrame: null
        property var history: null
        property int lifecycleState: WebEngineView.LifecycleState.Active
        // (Null while QtWebEngine isn't started: a tab of kweb's doesn't start it.)
        readonly property var profile: wt.window.privateMode ? wt.app.privateProfile : (wt.app.containerProfiles[wt.container] || wt.app.profile)
        readonly property point pointer: Qt.point(-1, -1)
        readonly property bool pointerInside: false
        function runJavaScript(code, world, then) {}
        function forceActiveFocus() {}
        function reload() {}
        function reloadAndBypassCache() {}
        function stop() {}
        function goBack() {}
        function goForward() {}
        function goBackOrForward(i) {}
        function triggerWebAction(a) {}
        function findText(t, f, then) { if (typeof f === "function") f({numberOfMatches: 0, activeMatch: 0}); else if (then) then({numberOfMatches: 0, activeMatch: 0}) }
        function printToPdf() {}
        function save() {}
        function fullScreenCancelled() {}
        function grabToImage() { return false }
    }
    property string pendingUrl: ""
    // A web page load held until app.networkReady.
    property string heldUrl: ""
    property int openerTabId: -1
    property bool pinned: false
    property string hoveredLink: ""
    // Where the pointer is over the page (view coordinates), for the link
    // preview to keep out of its way: of the view that shows the page (the
    // QtWebEngine view is hidden while kweb shows the tab, and its watch saw nothing).
    readonly property point pointer: kwebLoader.item ? kwebLoader.item.pointer : qtLoader.item ? qtLoader.item.pointer : Qt.point(-1, -1)
    readonly property bool pointerInside: kwebLoader.item ? kwebLoader.item.pointerInside : qtLoader.item ? qtLoader.item.pointerInside : false
    // (Reader view: the page the article is from, for everything but the view
    // itself: the address bar, bookmarks, the saved session, extensions.)
    // (A page kweb opened in this tab that is still on its way, its server not having
    // answered: the address it is going to, so the tab says more than "New Tab". One
    // that already shows a page keeps that page's address until the next one comes.)
    readonly property string _viewUrl: {
        const u = view.url.toString()
        const to = view.navigatingUrl ? view.navigatingUrl.toString() : ""
        return (u === "" || u === "about:blank") && to !== "" ? to : u
    }
    property string url: heldUrl !== "" ? heldUrl : pendingUrl !== "" ? pendingUrl : sourceOf(_viewUrl)
    // Tabs that haven't loaded yet (restored ones load when first activated)
    // show the title and icon they had before.
    property string title: view.title !== "" ? view.title : ((pendingUrl !== "" || heldUrl !== "") && _restoredTitle !== "" ? _restoredTitle : (url === "" || url === "about:blank" ? "New Tab" : url))
    property string _restoredTitle: ""
    property string _restoredIcon: ""
    function restoreLook(savedTitle, savedUrl) {
        _restoredTitle = savedTitle || ""
        _restoredIcon = Browser.cachedFavicon(savedUrl || "")
        if (_restoredIcon !== "") window.setTabProperty(tabId, "icon", _restoredIcon)
    }
    property bool loading: view.loading
    property string status: view.loading ? "loading" : "complete"
    property var lastAccessed: Date.now()
    property string lastHost: ""
    property bool crashed: false
    // What is known of the crash ({kweb, reason, how, at}), and of a page load that
    // failed ({kweb, url, shown, reason, code, at, waitedMs}; null when none did): for
    // the start-up screen that says so (PostScreen.qml, "appearance.retroErrorScreens").
    property var crashInfo: null
    property var loadError: null
    // There is no https where Kite tried it, and before the user is asked about http it is
    // looked where that leads (`goInstead`): {asks: the page that asks, shown: the address}.
    property var askingHttp: null
    // When the page shown, or on its way, began to load (ms).
    property double loadStartedAt: 0
    function copyLoadError() {
        const e = loadError
        copyErrorReport("a page could not be loaded", [["Engine", e.kweb ? "kweb" : "QtWebEngine"], ["Cause", e.reason + (e.code ? " (" + e.code + ")" : "")]], false)
    }
    // A report of what went wrong here, for whoever looks into it, onto the clipboard
    // (errorreport.rs): `facts` are pairs of a label and what it says.
    function copyErrorReport(title, facts, crash) {
        Browser.copyText(Browser.errorReport(JSON.stringify({
            title: title, crash: !!crash, tab: tabId, platform: Qt.platform.pluginName,
            facts: [["Address", crash || !loadError ? String(url) : loadError.url]].concat(facts),
            console: view.consoleLines || []
        })))
    }
    property var pendingPermissions: []
    // The page would play protected video and there is no Widevine: {origin, host} for the
    // bar that offers to download it, or null.
    property var widevineFor: null
    function offerWidevine(origin) {
        const host = Browser.hostOf(url)
        if (widevineFor === null && app.mayOfferWidevine(host)) widevineFor = {origin: promptOrigin(origin), host: host}
    }
    // The page would turn speech into text and there is no model for it: {origin, ids (who
    // waits), models, allowed, again (it has been told no, and the user tries once more)} for
    // the bar that asks whether they may be downloaded (SpeechModelBar.qml), or null.
    property var speechFor: null
    // What the user had done in the page when they said "Not Now": until they do something
    // there again, a page that goes on asking is answered no.
    property int _speechRefusedAt: -1
    function wantSpeechModels(id, models) {
        app.readSpeech()
        if (!app.parentalSession.allows.settings) {
            Browser.refuseSpeechModels(id)
            window.toast("Speech to text needs a model that isn't on this computer, and this profile may not download it.", "audio-input-microphone", 8000)
            return
        }
        if (view.userActs() === _speechRefusedAt) { Browser.refuseSpeechModels(id); return }
        const of = app.speech.models.filter(m => models.includes(m.id))
        const asked = speechFor && !speechFor.allowed ? speechFor : null
        // (One that is being downloaded has been said yes to: for another tab, say.)
        speechFor = {origin: promptOrigin(originOf(pageUrl())), ids: (asked ? asked.ids : []).concat([id]),
            models: asked ? asked.models.concat(models.filter(m => !asked.models.includes(m))) : models, allowed: false, again: false}
        if (!asked && of.every(m => m.running || m.whole)) allowSpeechModels()
    }
    function allowSpeechModels() {
        for (const id of speechFor.ids) Browser.allowSpeechModels(id, speechFor.models.join(" "))
        app.readSpeech()
        speechFor = Object.assign({}, speechFor, {allowed: true})
    }
    function refuseSpeechModels() {
        _speechRefusedAt = view.userActs()
        for (const id of speechFor.ids) Browser.refuseSpeechModels(id)
        speechFor = null
    }
    // Nobody waits any more: the question goes. (A download the user wanted goes on.)
    function dropSpeechWish(id) {
        Browser.forgetSpeechModels(id)
        if (!speechFor || speechFor.allowed) return
        const ids = speechFor.ids.filter(other => other !== id)
        speechFor = ids.length > 0 ? Object.assign({}, speechFor, {ids: ids}) : null
    }
    property var certError: null
    property string certFingerprint: ""
    // Only a tab being shown holds a certificate warning open: while one waits for an
    // answer, Chromium keeps every other tab's requests to that site waiting too, so a
    // warning in a tab behind would leave the shown one hanging. A tab that isn't shown
    // says no for now, and asks again when it is.
    property string certRetryUrl: ""
    readonly property bool shownInPane: window && window.paneTab.includes(tabId)
    onShownInPaneChanged: {
        // (Next to the active pane's tab, it's on view without being activated.)
        if (shownInPane) wake()
        if (shownInPane && heldAuth) { const r = heldAuth; heldAuth = null; askAuthentication(r) }
        if (!shownInPane && certError) {
            certRetryUrl = certError.url.toString()
            certError.rejectCertificate()
            certError = null
        } else if (shownInPane && certRetryUrl !== "") {
            const u = certRetryUrl
            certRetryUrl = ""
            load(u)
        }
    }
    // kweb did not load a page for the server's certificate: the same warning as for
    // QtWebEngine's. Nothing waits for the answer; going on loads the page again.
    function kwebCertificateFailed(url, fingerprint, description, overridable) {
        if (!shownInPane) { certRetryUrl = url; return }
        certFingerprint = fingerprint
        certError = {
            kweb: true, url: url, description: description, overridable: overridable,
            rejectCertificate: () => {},
            acceptCertificate: () => { Browser.acceptKwebCertificate(Browser.hostOf(url), fingerprint); Qt.callLater(() => wt.load(url)) }
        }
    }
    // Password manager
    property var logins: []
    property bool loginForm: false
    property var savePrompt: null

    // Form autofill
    property var addressPrompt: null
    function answerAddressPrompt(choice) {
        const p = addressPrompt
        addressPrompt = null
        if (p) FormFill.answer(p.request, choice)
    }
    // The page this tab shows, as the engine has it. `web.url` is already the address of
    // a page Kite has only begun to load, while the one before still runs and still
    // talks to Kite: whatever is decided by "which site is this" for something a page
    // asked for, or is handed to a page, goes by this. (A page can have Kite start such
    // a load itself: an address whose tracking parameters Kite removes, say.)
    function shownUrl() { return ExtCall.documentOf(web) }
    // The same of the page that is shown, whichever engine shows it.
    function pageUrl() { return ExtCall.documentOf(view) }
    // The documents of a page kweb shows that have a login form (KwebPage.formSaid): the
    // page's own, and frames' by the engine's name for each.
    property var kwebLogin: null        // {document, url}
    property var kwebLoginFrames: ({})  // document → url
    function kwebFormsGone(document) {
        if (document !== undefined) {
            if (!(document in kwebLoginFrames)) return
            const left = Object.assign({}, kwebLoginFrames)
            delete left[document]
            kwebLoginFrames = left
        } else {
            kwebLogin = null
            kwebLoginFrames = ({})
            loginForm = false
            closeAutofill()
        }
        frameLoginForm = Object.keys(kwebLoginFrames).length > 0
        refreshLogins()
    }
    function kwebLoginForm(document, url, top, emptyPassword) {
        if (top) { kwebLogin = {document: document, url: url}; loginForm = true }
        else { kwebLoginFrames = Object.assign({}, kwebLoginFrames, {[document]: url}); frameLoginForm = true }
        refreshLogins()
        // (By itself only over https, and in a frame only one of the page's own site: see
        // autofillHere and loginFrames.)
        const own = logins.find(l => top ? l.frameId === undefined : l.frameId === document && !l.frameHost)
        if (emptyPassword && own && Passwords.autofillEnabled() && url.startsWith("https://") && pageUrl().startsWith("https://"))
            fillLogin(own.id, own.frameId)
    }
    function refreshLogins() {
        if (shownByKweb) {
            const list = kwebLogin ? JSON.parse(Passwords.logins(kwebLogin.url)) : []
            const top = originOf(pageUrl())
            for (const id in kwebLoginFrames) {
                const url = kwebLoginFrames[id]
                for (const l of JSON.parse(Passwords.logins(url))) list.push(Object.assign({}, l, {frameId: id, frameHost: originOf(url) === top ? "" : Browser.hostOf(url)}))
            }
            logins = list
            return
        }
        const list = loginForm ? JSON.parse(Passwords.logins(shownUrl())) : []
        const top = originOf(shownUrl())
        for (const id in loginFrames) {
            const f = loginFrames[id]
            if (!f.isValid) continue
            const url = f.url.toString()
            // (A frame of another site is named, not to be mistaken for this one.)
            for (const l of JSON.parse(Passwords.logins(url))) list.push(Object.assign({}, l, {frameId: id, frameHost: originOf(url) === top ? "" : Browser.hostOf(url)}))
        }
        logins = list
    }
    // (`frameId`: for a login form in that frame.)
    // Filling as a page loads, without a click: only over https. Logins are
    // stored by host alone (Falkon's format), so one saved on https://site
    // would otherwise go into http://site too, where anyone on the network
    // can add a script that reads it. On http a login is filled when picked.
    function autofillHere() {
        return Passwords.autofillEnabled() && shownUrl().startsWith("https://")
    }

    function fillLogin(id, frameId) {
        if (shownByKweb) {
            const url = frameId === undefined ? kwebLogin && kwebLogin.url : kwebLoginFrames[frameId]
            if (url) view.fillLogin(frameId === undefined ? kwebLogin.document : frameId, url, id)
            return
        }
        if (frameId === undefined) {
            // (The page checks the login is for it: see forms.js.)
            const data = Passwords.fillData(shownUrl(), id)
            if (data !== "null") bridge.fillLogin(data)
            return
        }
        const f = loginFrames[frameId]
        if (!f || !f.isValid) return
        const data = Passwords.fillData(f.url.toString(), id)
        if (data !== "null") frameDown(f, "fillLogin", data)
    }

    // ---- forms in frames (webext/js/frame_transport.js) ----
    // A frame's address comes from Qt, never from the frame or the page. Logins
    // are filled by themselves only in frames of the page's own site: one of
    // another site could be hidden, or placed where it fools the user, so that
    // takes picking it from the key menu.
    property var loginFrames: ({})      // frame id → frame with a login form
    property bool frameLoginForm: false
    property var _knownFrames: ({})     // frame id → frame
    function originOf(u) { const m = /^(https?:\/\/[^/?#]+)/i.exec(u); return m ? m[1].toLowerCase() : "" }
    function allFrames(frame, out) {
        for (const c of frame.children) { out.push(c); allFrames(c, out) }
        return out
    }
    // Find the frame by asking each for the id its script chose.
    function withFrame(id, then) {
        const known = _knownFrames[id]
        if (known && known.isValid) { then(known); return }
        for (const f of allFrames(web.mainFrame, [])) {
            f.runJavaScript("globalThis.__kiteFrameId", 1, r => {
                if (r !== id || _knownFrames[id]) return
                _knownFrames[id] = f
                then(f)
            })
        }
    }
    // Run code in the isolated world of the page and all its frames, for plugins;
    // `each(frame, result)` with what each answers. (Qt's frames don't run it
    // without a callback.)
    // Returns how many frames were asked; `each` also hears which answer is the top frame's.
    function runInFrames(code, each) {
        // (kweb answers for the page itself; its frames run the code unheard.)
        if (shownByKweb) {
            view.runInFrames(code, 1, r => { if (each) each(view.mainFrame, r, true) })
            return 1
        }
        // (A tab not loaded has no page to run it in.)
        if (!web.mainFrame || unloaded) return 0
        const frames = [web.mainFrame].concat(allFrames(web.mainFrame, []))
        frames.forEach((frame, at) => frame.runJavaScript(code, 1, r => { if (each) each(frame, r, at === 0) }))
        return frames.length
    }
    // Run code where a plugin's message came from: `document` is the message's own. kweb's
    // messages have it, and only so is a frame of another site's reached there; without,
    // the code runs in all frames, as QtWebEngine reaches them all.
    function runInDocument(document, code) {
        if (document && shownByKweb) view.runInDocument(code, 1, document)
        else runInFrames(code)
    }
    // The documents of the tab for an extension, the page's first (Runtime.frames_in says
    // what is in each), and `run(one of them, code, world, then)`.
    function extFrames(ownWorld, then) {
        if (shownByKweb) {
            view.listFrames(list => then(list ? Array.from(list) : [], (f, code, world, done) => view.runInDocument(code, world, f.document, done)))
            return
        }
        const frames = [], list = []
        const add = (frame, parentAt) => {
            const at = frames.length
            frames.push(frame)
            list.push({url: frame.url.toString(), parentAt: parentAt})
            for (const c of frame.children) add(c, at)
        }
        if (web.mainFrame && !unloaded) add(web.mainFrame, null)
        const run = (f, code, world, done) => { const frame = frames[list.indexOf(f)]; if (frame.isValid) frame.runJavaScript(code, world, done); else done(undefined) }
        let left = list.length
        if (left === 0) then(list, run)
        for (const f of list) run(f, "globalThis.__kiteCtx", ownWorld, r => { if (typeof r === "string") f.ctx = r; if (--left === 0) then(list, run) })
    }
    // Runs code in the document that one of an extension's content scripts is in, a frame's
    // as may be: the script is known by `ctx` (content_transport.js) and runs in
    // `ownWorld`. `then` hears the outcome, also where there is no such document any more.
    property var _contextFrames: ({})
    function runInContext(ctx, ownWorld, code, world, then) {
        if (shownByKweb) {
            if (!view.runInContext(ctx, code, world, then)) then(undefined)
            return
        }
        if (!web.mainFrame || unloaded) { then(undefined); return }
        const known = _contextFrames[ctx]
        if (known && known.isValid) { known.runJavaScript(code, world, then); return }
        // (The frames that are gone: forgotten.)
        for (const c in _contextFrames) if (!_contextFrames[c].isValid) delete _contextFrames[c]
        const frames = allFrames(web.mainFrame, [])
        let left = frames.length, found = false
        if (left === 0) { then(undefined); return }
        for (const f of frames) {
            f.runJavaScript("globalThis.__kiteCtx", ownWorld, r => {
                left--
                if (r === ctx && !found) { found = true; _contextFrames[ctx] = f; f.runJavaScript(code, world, then) }
                else if (left === 0 && !found) then(undefined)
            })
        }
    }
    // `then`, if given, gets what the code comes to.
    function runInMainFrame(code, then) {
        // (Qt's frames don't run it without a callback.)
        const answer = then || (() => {})
        if (shownByKweb) view.runJavaScript(code, 1, answer)
        else if (web.mainFrame && !unloaded) web.mainFrame.runJavaScript(code, 1, answer)
    }
    function frameDown(frame, name, arg) {
        const call = "globalThis.__kiteFrameDown && __kiteFrameDown(" + JSON.stringify(name) + ", " + JSON.stringify(arg) + ", " + JSON.stringify(originOf(frame.url.toString())) + ")"
        // (Qt's frames don't run it without a callback.)
        frame.runJavaScript(call, 1, () => {})
    }
    // Where a frame is in the page: its element there, if the top frame can
    // tell which that is. Nested ones and doubtful cases go by the pointer.
    function frameOffset(frame, then) {
        const list = "JSON.stringify(Array.from(document.querySelectorAll('iframe, frame')).map(e => { const r = e.getBoundingClientRect(); return {src: e.src, x: r.left + e.clientLeft, y: r.top + e.clientTop, w: e.clientWidth, h: e.clientHeight} }))"
        web.runJavaScript(list, 1, json => {
            const all = JSON.parse(json || "[]")
            let hits = all.filter(e => e.src === frame.url.toString())
            if (hits.length !== 1) hits = all.filter(e => e.w === frame.size.width && e.h === frame.size.height)
            then(hits.length === 1 ? hits[0] : null)
        })
    }
    // ---- the content blocker (Main.prepareAdblock) ----
    // (`tick`: for a binding to ask again.)
    function canBlockElements(tick) {
        return /^https?:/i.test(url) && app.setting("adblock.enabled") && Browser.contentBlocker(window.privateMode) === "" && !Browser.adblockAllowed(Browser.hostOf(url))
    }
    // (Its rule is for the page that is left.)
    function endElementPicker() { if (_elementPicker && _elementPicker.visible) _elementPicker.visible = false }
    function blockElement(x, y) {
        if (!_elementPicker) _elementPicker = elementPickerComponent.createObject(viewHolder, {tab: wt})
        _elementPicker.start(x, y)
    }
    // A frame's classes and ids, and what generic rules hide among them. (`document`: the
    // one that asks, in a page kweb shows.)
    function adblockFound(json, document) {
        const f = JSON.parse(json).f
        const selectors = Browser.adblockGeneric(json)
        if (selectors === "[]") return
        runInDocument(document, "globalThis.__kiteAbFill && __kiteAbFill(" + JSON.stringify(f) + ", " + selectors + ")")
    }

    function frameMessage(text) {
        const msg = JSON.parse(text)
        withFrame(msg.f, frame => {
            if (!frame.isValid) return
            const url = frame.url.toString()
            const arg = msg.a[0]
            switch (msg.m) {
            case "loginFormFound": {
                const all = Object.assign({}, loginFrames)
                all[msg.f] = frame
                loginFrames = all
                frameLoginForm = true
                refreshLogins()
                const own = logins.find(l => l.frameId === msg.f && !l.frameHost)
                if (arg && own && originOf(url) === originOf(shownUrl()) && autofillHere()) fillLogin(own.id, msg.f)
                break
            }
            case "formSubmitted": {
                const r = JSON.parse(Passwords.formSubmitted(url, wt.window.privateMode, arg))
                if (r) savePrompt = r
                break
            }
            case "autofillSubmit": {
                const r = JSON.parse(FormFill.formSubmitted(url, wt.window.privateMode, arg))
                if (r) addressPrompt = r
                break
            }
            case "autofillFocus":
                frameOffset(frame, at => {
                    const f = JSON.parse(arg)
                    f.url = url
                    if (at) { f.x += at.x; f.y += at.y }
                    else {
                        const zoom = web.zoomFactor || 1
                        f.x = pointer.x / zoom; f.y = pointer.y / zoom; f.w = 0; f.h = 0
                    }
                    frameBridge.frame = frame
                    showAutofill(frameBridge, f)
                })
                break
            case "autofillBlur": closeAutofill(); break
            case "autofillKey": autofillKey(arg); break
            case "formDirty": formDirty = arg; break
            }
        })
    }
    // What the suggestions call on the top frame's bridge, for a frame.
    QtObject {
        id: frameBridge
        property var frame
        function autofillMenu(open) { if (frame && frame.isValid) wt.frameDown(frame, "autofillMenu", open) }
        function fillAddress(json) { if (frame && frame.isValid) wt.frameDown(frame, "fillAddress", json) }
        function fillPassword(password) { if (frame && frame.isValid) wt.frameDown(frame, "fillPassword", password) }
    }
    function answerSavePrompt(choice) {
        const p = savePrompt
        savePrompt = null
        if (!p) return
        const finish = () => { const err = Passwords.answer(p.request, choice); if (err) wt.window.toast(err, "dialog-error"); else refreshLogins() }
        if (choice === "save" && Passwords.locked) wt.app.unlockPasswords(ok => { if (ok) finish(); else Passwords.answer(p.request, "dismiss") })
        else finish()
    }
    readonly property bool isExtensionPage: url.startsWith("moz-extension:")
    // (kweb) The page came from a server whose certificate is not in order, and the user went
    // on all the same: encrypted, but to whom nobody says.
    property bool certPassedOver: false
    readonly property bool isSecure: (url.startsWith("https:") && !certPassedOver) || url.startsWith("kite:") || isExtensionPage
    signal activated()
    Connections {
        target: wt.app
        function onNetworkReadyChanged() { if (wt.heldUrl !== "" && wt.app.networkReady) wt.load(wt.heldUrl) }
    }

    // (kweb's page asks before it is left, for an address QtWebEngine shows as well; kweb's
    // own view sees to the others.)
    property bool _mayLeave: false
    function load(u) {
        u = asKiteSays(u)
        const page = kwebLoader.item
        if (page && page.asksToLeave && !_mayLeave && !kwebShows(u)) {
            page.askToLeave(ok => { if (!ok) return; _mayLeave = true; load(u); _mayLeave = false })
            return
        }
        redirectHops = 0
        pendingUrl = ""
        if (!app.networkReady && /^(https?|wss?):/i.test(u)) { heldUrl = u; return }
        heldUrl = ""
        crashed = false
        loadError = null
        askingHttp = null
        certError = null
        // (Reader view's page too, and Kite's start page and an empty page: kweb serves them,
        // kwebview.rs kite_page. A new tab or window then doesn't start QtWebEngine.)
        if (kwebShows(u)) { showWithKweb(u); return }
        leaveKweb(u)
        makeQtView()
        const shown = web.url.toString()
        if (shown !== "" && shown.replace(/#.*/, "") !== u.replace(/#.*/, "")) urlBefore = sourceOf(shown)
        web.url = u
    }
    // What extensions are told the tab shows between being sent somewhere and going there:
    // still the page before, as in Firefox. (The view has the new address at once, even if an
    // extension then stops it. Multi-Account Containers looks whether it was an empty tab.)
    property string urlBefore: ""

    // Where to go as there is no secure connection (Browser.insteadOfHttps).
    function goInstead(to) {
        if (Browser.lookWhereHttpLeads(to)) askingHttp = {asks: to, shown: String(url)}
        // (Not from inside the engine's handler.)
        else Qt.callLater(() => load(to))
    }

    // ---- kweb ----
    // Kite's own web engine (crates/kweb, on Servo), beside QtWebEngine. A tab is shown
    // by one of them at a time: by kweb if the tab is to be ("engine.kweb", or switched
    // by hand) and the address is a web page's. Kite's own pages, extensions' pages and
    // other files than a start page of the user's own stay with QtWebEngine.
    // Private windows' and container tabs' pages have their own cookies, storage and
    // cache in kweb too (KwebPage.qml).
    //
    // While kweb shows the tab, QtWebEngine's view is empty and hidden, and after a moment
    // gone (qtRelease). Each engine has its own history; Back from a page of QtWebEngine's
    // leads to the one kweb showed before it (cameFromKweb), not further.
    readonly property bool kwebAllowed: !app.kwebEnded && Browser.kwebAvailable()
    property bool wantsKweb: kwebAllowed && !!app.setting("engine.kweb")
    // The engine the user chose for this tab ("kweb", "qtwebengine"; "" for as set): kept with
    // it. (Not told by wantsKweb: a tab stays with its engine when the setting changes, and
    // follows it at the next start.)
    property string engineByHand: ""
    function chooseEngine(kweb) {
        wantsKweb = kweb
        engineByHand = kweb === !!app.setting("engine.kweb") ? "" : kweb ? "kweb" : "qtwebengine"
    }
    readonly property bool shownByKweb: kwebLoader.item !== null
    function showWithKweb(u, adopt) {
        if (web.url.toString() !== "" && web.url.toString() !== "about:blank") web.url = "about:blank"
        u = u.replace(/^kite:startpage\//, "kite://startpage/")
        // QtWebEngine's view goes, emptied first and once quiet (qtRelease).
        if (qtLoader.item) qtRelease.restart()
        cameFromKweb = ""
        if (kwebLoader.item) { kwebLoader.item.url = u; return }
        // (A new view begins with the device chosen, if one is: told of it later, the page
        // would be loaded twice.)
        if (adopt) { kwebLoader.setSource("KwebPage.qml", {wt: wt, adopt: adopt}); Qt.callLater(tellDevice); return }
        deviceTold = deviceUserAgent + "|" + deviceTouch
        kwebLoader.setSource("KwebPage.qml", {wt: wt, deviceUserAgent: deviceUserAgent, touchScreen: deviceTouch, url: u})
    }
    // (The page is remembered for going back to: each engine has a history of its own. Not
    // one that never came, a site whose warning is what is gone to.)
    function leaveKweb(to) {
        const page = kwebLoader.item
        if (!page) return
        const shown = page.url.toString(), warns = /^kite:(blocked|dangerous|https-only)\?(?:.*&)?url=([^&]*)/.exec(to || "")
        const ofIt = warns && sameButForHttps(decodeURIComponent(warns[2].replace(/\+/g, " ")), shown)
        // (For want of https it did go there, and failed: the page before that one.)
        const from = !ofIt ? shown : warns[1] === "https-only" ? page.pageBefore() : ""
        cameFromKweb = wantsKweb && from !== "about:blank" ? from : ""
        dropSignIn()
        kwebLoader.setSource("")
        // (The next one hasn't been told of a device yet.)
        deviceTold = "|false"
        // (What its page had goes with it, unsaid.)
        pageGone()
    }
    // The page's process ended, or its view: what it had in use is let go of, and nothing
    // it was asked for will come.
    function pageGone() {
        setWakeLock(false)
        stopMidi()
        releasePointerLock()
        endElementPicker()
        app.printingGone(wt)
        if (window.fullScreenTab === wt) window.exitContentFullScreen(true)
        pendingPermissions = []
        externalPrompt = ""
    }
    // kweb's engine is gone (Main.kwebHasEnded): the page is loaded again by QtWebEngine, at
    // once in a tab that is shown, else as it is gone to.
    function leaveEndedKweb() {
        if (!shownByKweb) return
        const u = url
        restoreLook(title, u)
        pendingUrl = u
        formDirty = false
        leaveKweb()
        cameFromKweb = ""
        if (shownInPane) wake()
    }
    // The page kweb showed before QtWebEngine took the tab over for a page of Kite's or an
    // extension's, "" if there is none: Back from that page leads there.
    property string cameFromKweb: ""
    property bool _goingBack: false
    readonly property bool canGoBack: view.canGoBack || cameFromKweb !== ""
    function goBack() {
        if (shownByKweb || cameFromKweb === "") { view.goBack(); return }
        // (Its first page is the empty one it waited with: then kweb's, `onUrlChanged`.)
        if (web.canGoBack) { _goingBack = true; web.goBack() }
        else load(cameFromKweb)
    }
    function sameButForHttps(a, b) { return a.replace(/^https?:/, "") === b.replace(/^https?:/, "") }
    // How far back QtWebEngine has a page other than the one that has no https (`http`), 0 for
    // none. One step back would be that one: it would fail again, and lead here again.
    function stepsPastFailed(http) {
        const list = web.history.backItems
        let steps = 0
        for (let i = 0; i < list.rowCount(); i++) {
            const at = list.index(i, 0), u = String(list.data(at, Qt.UserRole)), offset = list.data(at, Qt.UserRole + 2)
            if (!sameButForHttps(u, http) && !u.startsWith("kite:https-only?") && (steps === 0 || offset > steps)) steps = offset
        }
        return steps
    }
    // "Go back" on a warning page of Kite's. With nothing before it, the tab was opened for
    // the page it warns of.
    function goBackFromWarning() {
        const failed = /^kite:https-only\?(?:.*&)?url=([^&]*)/.exec(web.url.toString())
        const steps = failed && cameFromKweb === "" ? stepsPastFailed(decodeURIComponent(failed[1].replace(/\+/g, " "))) : -1
        if (steps < -1) web.goBackOrForward(steps)
        else if (canGoBack && steps !== 0) goBack()
        else if (openerTabId >= 0 && window.indexOfTab(openerTabId) >= 0) close()
        else load(app.newTabUrl())
    }
    function kwebShows(u) { return wantsKweb && kwebAllowed && (/^https?:/i.test(u) || u.startsWith("kite:reader?") || kwebShowsOwnPage(u) || kwebShowsStartPage(u)) }
    // A start page of the user's own: a file, or the copy that Kite keeps (kwebview.rs START_PAGE).
    function kwebShowsStartPage(u) { return /^kite:startpage\//.test(u) || (u.startsWith("file:") && app.isStartPage(u)) }
    function kwebShowsOwnPage(u) {
        return u === "about:blank" || /^kite:(start|newtab|home|speeddial)([?#]|$)/i.test(u)
    }
    // The other engine for this tab, from now on, with the page it shows.
    function switchEngine() {
        if (!kwebAllowed) {
            window.toast("kweb isn't available in this profile.", "dialog-information")
            return
        }
        // (A page that asks before it is left: the engine stays if the user does.)
        if (view.asksToLeave && !_mayLeave) {
            view.askToLeave(ok => { if (!ok) return; _mayLeave = true; switchEngine(); _mayLeave = false })
            return
        }
        const u = url
        chooseEngine(!wantsKweb)
        if (/^https?:/i.test(u)) load(u)
        window.toast("This tab's pages are now shown by " + (wantsKweb ? "kweb" : "QtWebEngine") + ".", "dialog-information")
    }

    // ---- addresses for other programs ----
    // A link to smb://server/share and the like could make the file manager
    // connect wherever the page wants, sending the user's login, so a click
    // on one asks first. (Pages doing it without a click get nowhere.)
    property string externalPrompt: ""

    // ---- reader view (the reader-view plugin; kite_core::reader shows its pages) ----
    // An article at a kite:reader address is one step in the tab's history (Back
    // returns to the page). Everything but the view itself sees the page it came from.
    readonly property bool isReader: view.url.toString().startsWith("kite:reader?")
    // Where plugins put what they show over the page (the view and Kite's own overlays are in it).
    readonly property alias pageArea: viewHolder
    // Whether the page looks like an article (the plugin tells; the address bar offers it).
    property bool readerAvailable: false
    function sourceOf(u) { return u.startsWith("kite:reader?") ? (Browser.readerSource(u) || u) : asKiteSays(u) }
    // (kweb has the copies of start pages under an address with a host: kwebview.rs START_PAGE.)
    function asKiteSays(u) { return u.replace(/^kite:\/\/startpage\//, "kite:startpage/") }
    function canRead() { return isReader || /^https?:/i.test(url) }
    // Whether its page is another page's source (which has no source of its own to show).
    readonly property bool showsSource: /^view-source:/i.test(String(url))
    function showSiteIcon() { window.setTabProperty(tabId, "icon", Browser.cachedFavicon(sourceOf(web.url.toString()))) }

    // ---- same-document navigations (pushState / fragment) ----
    // Recorded once it's sure: a page asked for (a typed address, a link Kite opens)
    // changes the address before loading starts, and would be recorded with the title of
    // the page before (and keep it, if it redirects). So the document itself is asked:
    // while another page is only on its way, it is still at its own address. Nor may a
    // load have started meanwhile: that page is recorded when it's loaded.
    // (`v`: the view whose address changed; `loads`: `loadsStarted` as it did.)
    property int loadsStarted: 0
    function sameDocumentNavigated(v, u, loads) {
        const still = () => v === view && loads === loadsStarted && !v.loading && v.url.toString() === u
        if (!still()) return
        v.runJavaScript("location.href", 1, href => {
            if (href !== u || !still()) return
            // (A page that kweb had kept, and told of as such: KwebPage.qml, shownAgain.)
            if (shownByKweb && u === _lastCommitted) return
            navEvent(u.split("#")[0] === _lastCommitted.split("#")[0] ? "onReferenceFragmentUpdated" : "onHistoryStateUpdated", {transitionType: "link", transitionQualifiers: []})
            _lastCommitted = u
            Browser.recordVisit(u, v.title, window.privateMode)
        })
    }

    // ---- a page's coming, as either engine tells of it (the view below, KwebPage.qml) ----
    // Extensions hear that the tab goes to a page,
    function pageAsked(u) { navEvent("onBeforeNavigate", {url: u, parentFrameId: -1}) }
    // and that this one is there. (`more`: what kweb says of it, for the extensions' runtime.)
    function pageCommitted(u, more) {
        navEvent("onCommitted", Object.assign({url: u, transitionType: "link", transitionQualifiers: []}, more || {}))
        _lastCommitted = u
    }
    // It is there, in place of the one before. (Not so for a link to a download.)
    // (`anew`: and extensions haven't been told of it yet.)
    function pageCame(anew) { if (window.indexOfTab(tabId) >= 0) Extensions.browserEvent("pageCame", JSON.stringify({tabId: tabId, anew: !!anew})) }
    // It begins to load: what belonged to the page before is over.
    function pageStarted(u) {
        loadsStarted++
        loadStartedAt = Date.now()
        crashed = false
        loadError = null
        askingHttp = null
        readerAvailable = false
        // (A link it was asked about comes through here too.)
        if (!Browser.isExternalUrl(u)) externalPrompt = ""
        // Browsing before the welcome page is finished: it's left
        // there, with the default level and nothing imported.
        if (/^https?:/i.test(u) && Browser.welcomePending()) { Browser.welcomeAbandon(); app.leaveWelcome(wt) }
        // A wake lock prompt belongs to the page being left, as kweb's questions do, and any
        // other to its site: none stays up over another site's page.
        const over = p => p.wakeLock || p.siteAnswer || (p.originUrl !== undefined && originOf(p.originUrl) !== originOf(u))
        if (pendingPermissions.some(over)) pendingPermissions = pendingPermissions.filter(p => !over(p))
        leftForMidi(u)
        endElementPicker()
    }
    // It is there.
    function pageFinished(u, title) {
        navEvent("onDOMContentLoaded", {url: u})
        navEvent("onCompleted", {url: u})
        Browser.recordVisit(u, title, window.privateMode)
        sendUpdate({status: "complete"})
        focusPageAfterLoad()
        window.pageLoaded(wt)
    }
    // It could not be loaded.
    function pageFailed(u, why) {
        navEvent("onErrorOccurred", {url: u, error: why})
        sendUpdate({status: "complete"})
        focusPageAfterLoad()
    }

    // ---- picture-in-picture (Main.qml startPip) ----
    // The page has a video to offer (plugins/pip/), and the page is in the
    // picture-in-picture window.
    property bool hasVideo: false
    readonly property bool inPip: app.pipTab === wt
    // Move the page into `item` (the picture-in-picture window), or back
    // (null).
    function moveViewTo(item) { if (qtLoader.item) qtLoader.item.parent = item ? item : qtLoader }

    // ---- unloading inactive tabs ("tabs.unloadInactive") ----
    // An unloaded tab keeps its place, title, icon and history; Chromium
    // drops the page itself and reloads it when the tab is shown again.
    readonly property bool discarded: web.lifecycleState === WebEngineView.LifecycleState.Discarded
    readonly property bool unloaded: discarded || pendingUrl !== ""
    onUnloadedChanged: window.setTabProperty(tabId, "unloaded", unloaded)
    // An unloaded view has no page to take its icon from: it leaves Qt's
    // favicon provider (which would crash reading it) and the tab shows the
    // cached icon until the page is back.
    onDiscardedChanged: {
        if (!discarded) return
        // (Its extension pages and content scripts are gone with the page, unannounced.)
        Extensions.viewClosed(bridge.viewKey)
        Browser.faviconTrack(web.objectName, false)
        faviconOut = true
        const c = Browser.cachedFavicon(url)
        if (c !== "") window.setTabProperty(tabId, "icon", c)
    }
    // Out of Qt's favicon provider for good, once unloaded: the page it gets when it
    // wakes up has no favicon helper (Qt only makes one with the view), and reading
    // its icon crashes. It doesn't report new icons either, so after each load the
    // page fetches its icon for the tab (iconFromPage).
    property bool faviconOut: false
    property var fetchedIcon: ({page: "", png: ""})
    // The tab shows the icon Kite saved for the site when there is one: the
    // tab strip doesn't load an icon from the web by its address.
    function outIcon(address) {
        if (fetchedIcon.page === url && fetchedIcon.png !== "") return fetchedIcon.png
        const saved = /^https?:/.test(url) ? Browser.cachedFavicon(url) : ""
        // (The engine's icon address, or none: never the site's own address for it, which
        // the tab strip would fetch itself, past the page's network settings.)
        return saved !== "" ? saved : /^image:/.test(String(address)) ? address : ""
    }
    // After each load, the page itself fetches its icon (through Chromium: the
    // proxy, secure DNS and cache settings hold) in Kite's script world, and
    // hands it over as a 64 px PNG to show and keep. (An icon on another site
    // that doesn't allow that leaves the saved one, if any.)
    readonly property string fetchIconScript: `(() => { const w = window; w.__kiteIcon = null;
        const link = [...document.querySelectorAll('link[rel~=\"icon\"]')].find(l => l.href) || [...document.querySelectorAll('link[rel=\"apple-touch-icon\"]')].find(l => l.href);
        const href = link ? link.href : location.origin + '/favicon.ico';
        const done = v => { w.__kiteIcon = v || ''; };
        const draw = img => { const c = document.createElement('canvas'); c.width = c.height = 64; c.getContext('2d').drawImage(img, 0, 0, 64, 64); return c.toDataURL('image/png'); };
        if (!/^(https?:|data:image\\/)/.test(href)) return done('');
        fetch(href, {cache: 'force-cache', credentials: 'same-origin'}).then(r => r.ok ? r.blob() : Promise.reject()).then(b => {
            if (b.size > 1048576) return done('');
            return createImageBitmap(b).then(draw, () => new Promise(ok => { const u = URL.createObjectURL(b), i = new Image();
                i.onload = () => { URL.revokeObjectURL(u); try { ok(draw(i)) } catch (e) { ok('') } }; i.onerror = () => { URL.revokeObjectURL(u); ok('') }; i.src = u; })).then(done);
        }).catch(() => done(''));
    })()`
    function iconFromPage() {
        const page = web.url.toString()
        if (isReader || !/^https?:/.test(page)) return
        web.runJavaScript(fetchIconScript, 1)
        iconPoll.page = page
        iconPoll.tries = 0
        iconPoll.restart()
    }
    Timer {
        id: iconPoll
        property string page
        property int tries
        interval: 250; repeat: true
        onTriggered: {
            if (web.url.toString() !== page || ++tries > 40) { stop(); return }
            web.runJavaScript("window.__kiteIcon", 1, v => {
                if (v === null || v === undefined || web.url.toString() !== iconPoll.page || !iconPoll.running) return
                iconPoll.stop()
                const png = /^data:image\/png;base64,/.test(String(v)) ? String(v) : ""
                if (png !== "") wt.fetchedIcon = {page: wt.url, png: png}
                if (png !== "" && !window.privateMode) Browser.saveFetchedFavicon(iconPoll.page, png)
                window.setTabProperty(tabId, "icon", png !== "" ? png : outIcon(""))
            })
        }
    }
    // Text typed into the page that wasn't submitted (it would be lost).
    property bool formDirty: false
    // Shown tabs (the current one, both panes in split view) stay loaded.
    onVisibleChanged: if (!visible) { lastAccessed = Date.now(); releasePointerLock() }
    // Why the tab must stay loaded ("" when it can be unloaded).
    function keepLoadedReason() {
        if (visible || inPip) return "shown"
        if (pendingUrl !== "" || heldUrl !== "" || discarded) return "not loaded"
        // (`view`: kweb's page where it shows the tab, which says it of its own: KwebPage.qml.)
        if (view.recentlyAudible && !view.audioMuted) return "playing sound"
        if (wakeLockHeld) return "keeping the screen on"
        if (view.loading) return "loading"
        if (formDirty) return "unsent form input"
        // (kweb's: it would be answered no, unseen.)
        if (view.dialogOpen || pendingPermissions.length || heldAuth) return "a question of the page's"
        if (capturing !== "") return "using " + capturingText
        if (midiSite !== "") return "using MIDI devices"
        if (devTools.active && !devToolsClosing) return "developer tools open"
        if (pinned && wt.app.setting("tabs.unloadKeepPinned")) return "pinned"
        if (url === "" || url.startsWith("kite:") || url === "about:blank" || isReader) return "browser page"
        return ""
    }
    function unload() {
        if (keepLoadedReason() !== "") return false
        if (shownByKweb) {
            // kweb's page goes, and the tab waits for its address as a restored tab
            // does, with the title and icon it had: shown again, it loads anew (wake).
            // What Chromium keeps of a discarded page and kweb can't yet is lost: the
            // way back and forward, and how far the page was scrolled.
            const u = url
            restoreLook(title, u)
            pendingUrl = u
            formDirty = false
            leaveKweb()
            cameFromKweb = ""
            app.trimSoon()
            return true
        }
        web.lifecycleState = WebEngineView.LifecycleState.Discarded
        return discarded
    }

    onActivated: {
        lastAccessed = Date.now()
        wake()
        // (A page's link has no address until its page starts arriving. The
        // bar doesn't show the one asked for before that: the opener can still
        // write into the empty tab, under an address that isn't its own.)
        if ((url === "" && !openedByPage) || app.isNewTabUrl(url)) focusLocationBar()
        else focusPage()
    }
    property bool openedByPage: false
    // (Of a tab that waits for its page, that is the page to load.)
    function reload(bypassCache) {
        if (pendingUrl !== "") wake()
        else if (bypassCache) view.reloadAndBypassCache()
        else view.reload()
    }
    // "Mute Tab": of the tab, whichever engine shows it.
    property bool soundMuted: false
    onSoundMutedChanged: { window.setTabProperty(tabId, "muted", soundMuted); sendUpdate({mutedInfo: {muted: soundMuted}}) }
    // Redirects in a row (extensions could keep sending a page back and forth).
    property int redirectHops: 0
    property var loadGoesBy: undefined // (app.beginsAnew)
    // Load what it's waiting to load, now that it's being looked at.
    function wake() {
        if (pendingUrl !== "") { const u = pendingUrl; load(u) }
        web.lifecycleState = WebEngineView.LifecycleState.Active
    }

    // A page that finished loading in the shown tab takes the keyboard (so
    // arrow keys and Space scroll it right away), unless something else is
    // being typed into: the address bar, the find bar, a field in a dialog.
    // Clicked buttons (reload, bookmarks, the toolbar) don't keep it.
    function focusPageAfterLoad() {
        if (window.currentTab !== wt || !window.active) return
        // Already focused (e.g. after Enter in the address bar): only bring
        // the input method in line with the loaded page.
        // (Typing in the console while the page reloads.)
        if (devToolsFocused) return
        if (view.activeFocus) { focusPage(); return }
        if (url === "" || app.isNewTabUrl(url) || app.isStartPage(url)) return
        const f = window.activeFocusItem
        if (f && (f.cursorPosition !== undefined || f.editable === true)) return
        focusPage()
    }

    // Give the page the keyboard. With an input method (IBus, Fcitx), Qt
    // doesn't always tell it that the text field it was serving (e.g. the
    // address bar) lost focus: it keeps turning keys into typed text, which a
    // page without a focused field drops, so key bindings (Vimium's j/k)
    // never see them. Asking Qt to re-check, once the focus has moved,
    // switches the input method off for the page (as a click or Tab would).
    function focusPage() {
        pageFocusAsked = true
        // (The start-up screen of a crashed or failed page takes the keys in its place.)
        if (postScreen.item) postScreen.item.takeFocus()
        else view.forceActiveFocus()
        pageFocusAsked = false
        syncInputMethod()
    }
    // (Also as the keyboard comes back to the page by itself: from a dialog or
    // a menu that closed, which don't ask focusPage.)
    function syncInputMethod() {
        Qt.callLater(() => { if (web.activeFocus) { Qt.inputMethod.reset(); Qt.inputMethod.update(Qt.ImQueryAll) } })
    }

    function activate() { window.setCurrentIndex(window.indexOfTab(tabId)); WindowActivation.bringToFront(window) }
    function close() { window.closeTabById(tabId) }
    function focusLocationBar() {
        Qt.callLater(() => { if (window.currentTab === wt) window.focusLocationBarNow() })
        window.keepFocusOnLocationBar(wt)
    }

    function setPinned(p) {
        // Pinned tabs aren't in groups (leaving one can move the tab).
        if (p) { window.removeFromGroup(tabId, true); window.detachFromTree(tabId) }
        const i = window.indexOfTab(tabId)
        pinned = p
        window.setTabProperty(tabId, "pinned", p)
        // pinned tabs live at the start of the strip
        let target = 0
        for (let j = 0; j < window.count; ++j) if (j !== i && window.tabModel_get(j).pinned) target++
        if (!p) target = Math.max(0, target)
        if (target !== i) window.moveTab(i, Math.min(target, window.count - 1))
        sendUpdate({pinned: p})
    }

    // Per-site zoom and dark mode (Site Settings) for the current host.
    property int siteDarkMode: 0
    // The site's own choice of what plays of itself, 0: like other sites ("web.autoplay").
    property int siteAutoplay: 0
    function applySiteSettings() {
        const s = JSON.parse(Browser.siteSettings(lastHost))
        siteDarkMode = s.dark_mode || 0
        siteAutoplay = Browser.siteAnswer(lastHost, "autoplay", !!(window && window.privateMode))
        view.zoomFactor = s.zoom > 0 ? s.zoom / 100 : app.setting("appearance.defaultZoom") / 100
    }
    Connections {
        target: wt.app
        function onSiteSettingsEdited(host) { if (host === wt.lastHost) wt.applySiteSettings() }
    }

    function zoomStep(dir) {
        const steps = [0.3, 0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0]
        let i = steps.findIndex(s => s >= view.zoomFactor - 0.001)
        if (i < 0) i = steps.length - 1
        setZoom(steps[Math.max(0, Math.min(steps.length - 1, i + dir))])
    }
    // Back to the default zoom (Settings → Appearance), which is no site's own.
    function resetZoom() { setZoom(app.setting("appearance.defaultZoom") / 100) }
    function setZoom(z) {
        view.zoomFactor = z
        // (Private windows don't store it: it stays with this tab and page.)
        const host = window.privateMode ? "" : Browser.hostOf(url)
        if (host) {
            // The default zoom isn't stored as the site's: none is (and a site
            // with nothing else of its own is forgotten, browser.rs).
            const percent = Math.round(z * 100)
            Browser.setSiteSetting(host, "zoom", percent === app.setting("appearance.defaultZoom") ? -1 : percent)
            // Other tabs of the site follow; the address bar updates.
            app.siteSettingsEdited(host)
        }
    }

    function saveState() {
        return Object.assign({url: url, title: title, pinned: pinned, zoom: view.zoomFactor, muted: soundMuted, engine: engineByHand, container: container, pane: pane, group: window.groupOf(tabId)}, window.treeState(tabId))
    }

    readonly property string cookieStoreId: Browser.cookieStoreId(container)
    function extInfo() {
        return {
            id: tabId, index: window.indexOfTab(tabId), windowId: window.windowId, active: window.currentTab === wt,
            highlighted: window.currentTab === wt, pinned: pinned, url: urlBefore !== "" ? urlBefore : url, title: title,
            favIconUrl: view.icon.toString().replace(/^image:\/\/favicon\//, "").replace(/^(?!https?:|data:).*$/, ""),
            status: status, incognito: window.privateMode, audible: view.recentlyAudible, discarded: unloaded,
            mutedInfo: {muted: soundMuted}, width: view.width, height: view.height, lastAccessed: lastAccessed,
            openerTabId: openerTabId >= 0 ? openerTabId : undefined, hidden: false, isArticle: readerAvailable, isInReaderMode: isReader,
            cookieStoreId: window.privateMode ? "firefox-private" : cookieStoreId,
        }
    }

    function sendUpdate(changes) {
        // (Closed, or gone on in another window: that is the tab extensions know by this id.)
        if (window.indexOfTab(tabId) < 0) return
        Extensions.browserEvent("tabUpdated", JSON.stringify({tab: extInfo(), changes: changes}))
        if (window.currentTab === wt) window.refreshToolbar()
    }

    function navEvent(ev, extra) {
        if (window.indexOfTab(tabId) < 0) return
        Extensions.browserEvent("navigation", JSON.stringify(Object.assign({event: ev, tabId: tabId, url: url, frameId: 0}, extra || {})))
    }

    // ---- developer tools: docked beside the page, or in a window of their own ----
    // One view all along, moved between those, so what's open in it stays.
    property string devToolsPlace: "right"
    property real devToolsWidth: 0
    property real devToolsHeight: 0
    readonly property string devToolsDocked: devTools.active && devToolsPlace !== "window" && !window.contentFullScreen ? devToolsPlace : ""
    // Room for the page and for the tools, however small the window is.
    readonly property real devToolsSpace: {
        const whole = devToolsDocked === "bottom" ? tabBody.height : tabBody.width
        const wanted = devToolsDocked === "bottom" ? devToolsHeight : devToolsWidth
        const least = Kirigami.Units.gridUnit * 12
        return Math.max(Math.min(least, whole / 2), Math.min(wanted, whole - least))
    }
    // Docked tools slide in from their edge when opened, at the size they'll have (not
    // squeezed into the growing slot: they are loading just then), the page giving way
    // as they come, and out again when closed. How much of them is in: 0 to 1.
    property real devToolsShown: 1
    readonly property real devToolsShownSpace: devToolsSpace * devToolsShown
    // Closed, and on their way out: gone when the slide ends.
    property bool devToolsClosing: false
    // What the page leaves them. On their way out it has its whole room back at once and
    // they leave over it: a page growing along would trail a strip it hasn't drawn yet.
    readonly property real devToolsPageSpace: devToolsClosing ? 0 : devToolsShownSpace
    NumberAnimation {
        id: devToolsSlide
        target: wt; property: "devToolsShown"
        duration: wt.app.liveSettings["appearance.panelAnimations"] ? Kirigami.Units.longDuration : 0
        onFinished: if (wt.devToolsClosing) wt.devToolsGone()
    }
    function slideDevTools(to) {
        devToolsSlide.stop()
        devToolsSlide.to = to
        devToolsSlide.easing.type = to ? Easing.OutCubic : Easing.InCubic
        devToolsSlide.start()
    }
    readonly property bool devToolsFocused: devTools.item !== null && devTools.item.view.activeFocus
    // A page being loaded takes the keyboard by itself, in QtWebEngine, as its view gets
    // replaced, however the load came about and before anything says it started. Typing
    // in the tools while it reloads goes on, so they get it back: when they've only just
    // lost it to the page, without a click there, or Kite asking.
    property real devToolsLostFocusAt: 0
    property bool pageFocusAsked: false
    function devToolsFocusTaken() {
        const now = Date.now()
        return devTools.item !== null && !devToolsClosing && !pageFocusAsked && now - devToolsLostFocusAt < 100 && now - window.lastPointerPress > 500
    }
    function showDevTools() {
        if (!devTools.active) {
            devToolsPlace = app.setting("devtools.place")
            devToolsWidth = app.setting("devtools.width")
            devToolsHeight = app.setting("devtools.height")
            devToolsShown = 0
            devTools.active = true
            if (devToolsDocked !== "" && devToolsSlide.duration > 0) slideDevTools(1)
            else devToolsShown = 1
        } else if (devToolsClosing) {
            // Asked for again while on their way out: back in.
            devToolsClosing = false
            devTools.item.attach()
            if (devToolsSlide.duration > 0) slideDevTools(1)
            else { devToolsSlide.stop(); devToolsShown = 1 }
        }
        devTools.item.present()
    }
    // ---- device sizes (kweb's developer tools) ----
    // The page shown at a device's size, for seeing how a layout answers to it: its
    // view is given that size (so the page's width, height and media queries are the
    // device's), that pixel ratio and that screen, and is fitted into the tab, smaller
    // where it has to be (KwebDevDevice.qml has the bar and the handles). On from a
    // button of the tools, while they are open and kweb shows the tab. The size last
    // used is a setting ("devtools.deviceSize").
    property bool deviceMode: false
    property var deviceSize: DeviceSizes.parse(app.setting("devtools.deviceSize"))
    readonly property bool deviceShown: deviceMode && shownByKweb
    // (`keep`: remembered for the next time; not while an edge is being dragged.)
    function setDeviceSize(size, keep) {
        deviceSize = {w: DeviceSizes.clampSide(size.w), h: DeviceSizes.clampSide(size.h), dpr: DeviceSizes.clampRatio(size.dpr),
                      ua: DeviceSizes.agentOf(size.ua), touch: !!size.touch}
        if (keep) Browser.setSetting("devtools.deviceSize", JSON.stringify(DeviceSizes.format(deviceSize)))
    }
    onDeviceModeChanged: if (deviceMode) deviceSize = DeviceSizes.parse(app.setting("devtools.deviceSize"))
    // The device's user agent (its own browser's; "": Kite's) and whether it has a touch
    // screen, which the page's view takes up with the next page it loads: so the page
    // is loaded again when either changes (entering and leaving the device sizes too).
    readonly property string deviceUserAgent: deviceShown ? DeviceSizes.userAgent(deviceSize.ua, Date.now()) : ""
    readonly property bool deviceTouch: deviceShown && !!deviceSize.touch
    property string deviceTold: "|false"
    function tellDevice() {
        const v = view
        if (!shownByKweb || !v) return
        const now = deviceUserAgent + "|" + deviceTouch
        if (now === deviceTold) return
        deviceTold = now
        v.deviceUserAgent = deviceUserAgent
        v.touchScreen = deviceTouch
        v.reload()
    }
    onDeviceUserAgentChanged: Qt.callLater(tellDevice)
    onDeviceTouchChanged: Qt.callLater(tellDevice)

    function closeDevTools() {
        if (!devTools.active || devToolsClosing) return
        const focused = devToolsFocused
        if (devToolsDocked !== "" && devToolsSlide.duration > 0) {
            devToolsClosing = true
            // (Let go of the page first: tools attached to a page being resized have it
            // show its size in a corner.)
            devTools.item.detach()
            slideDevTools(0)
        } else {
            devToolsGone()
        }
        if (focused) focusPage()
    }
    function devToolsGone() {
        // (The device sizes are the tools': over with them.)
        deviceMode = false
        devToolsSlide.stop()
        devToolsClosing = false
        devTools.active = false
        devToolsShown = 1
        app.trimSoon()
    }
    function toggleDevTools() {
        if (devTools.active && !devToolsClosing) closeDevTools()
        else showDevTools()
    }
    function setDevToolsPlace(place) {
        if (devToolsClosing) return
        devToolsSlide.stop()
        devToolsShown = 1
        devToolsPlace = place
        Browser.setSetting("devtools.place", JSON.stringify(place))
        devTools.item.settle()
        devTools.item.present()
    }
    // (What it ended up as, not how far past the limit it was dragged.)
    function rememberDevToolsSize() {
        if (devToolsDocked === "right") {
            devToolsWidth = devToolsSpace
            Browser.setSetting("devtools.width", JSON.stringify(Math.round(devToolsWidth)))
        } else {
            devToolsHeight = devToolsSpace
            Browser.setSetting("devtools.height", JSON.stringify(Math.round(devToolsHeight)))
        }
    }
    // The element the context menu was opened on. (Developer tools first: until
    // they're attached to the page, there's nothing to select it in.)
    // (`x`, `y`: where that was, in the view. Chromium's tools know it themselves. A
    // page kweb shows has Kite's own tools, KwebDevTools.qml: their script notes the
    // element there before they open and make the page narrower, and they ask it after.)
    function inspectElement(x, y) {
        if (shownByKweb) {
            const zoom = view.zoomFactor || 1
            if (x !== undefined) view.runJavaScript(Browser.kwebDevToolsScript() + "\n;__kdt.mark(" + (x / zoom) + "," + (y / zoom) + ")", 2)
            showDevTools()
            if (x !== undefined) devTools.item.view.inspectMarked()
            return
        }
        showDevTools()
        web.triggerWebAction(WebEngineView.InspectElement)
    }

    Component.onCompleted: {
        if (!wantsKweb) makeQtView()
        window.registerTab(wt)
    }
    // Its row is gone: it's no longer a tab, and its view goes once this turn is over.
    function retire() { leave(); destroy() }
    property bool retired: false
    function leave() {
        if (retired) return
        retired = true
        if (app.pipTab === wt) app.stopPip(false)
        setWakeLock(false)
        stopMidi()
        app.printingGone(wt)
        window.unregisterTab(wt)
    }
    Component.onDestruction: leave()

    onUrlChanged: {
        window.setTabProperty(tabId, "url", url)
        // (A page shown that is not the one whose load failed, with no load to say so:
        // a step back to a page the engine had kept. Its start-up screen goes.)
        if (loadError !== null && String(url) !== loadError.shown) loadError = null
        if (askingHttp !== null && String(url) !== askingHttp.shown) askingHttp = null
        if (widevineFor !== null && Browser.hostOf(url) !== widevineFor.host) widevineFor = null
    }
    onTitleChanged: window.setTabProperty(tabId, "title", title)
    onLoadingChanged: { window.setTabProperty(tabId, "loading", loading); if (!loading) app.trimSoon() }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Site permission requests (geolocation, camera, notifications, ...)
        Repeater {
            model: wt.pendingPermissions
            delegate: Kirigami.InlineMessage {
                required property var modelData
                required property int index
                Layout.fillWidth: true
                visible: true
                type: Kirigami.MessageType.Information
                icon.name: "dialog-question"
                text: "<b>" + wt.escapeHtml(modelData.origin) + "</b> wants to " + wt.permissionText(modelData.permission.permissionType)
                actions: [
                    Kirigami.Action { text: "Allow"; icon.name: "dialog-ok-apply"; onTriggered: { modelData.permission.grant(); wt.dropPermission(index) } },
                    Kirigami.Action { text: "Block"; icon.name: "dialog-cancel"; onTriggered: { modelData.permission.deny(); wt.dropPermission(index) } }
                ]
            }
        }

        Loader {
            Layout.fillWidth: true
            active: wt.externalPrompt !== ""
            visible: active
            sourceComponent: Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: true
                type: Kirigami.MessageType.Warning
                icon.name: "document-open-remote"
                text: "This page wants to open <b>" + Browser.shownUrl(wt.externalPrompt).replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</b> in another app."
                actions: [
                    Kirigami.Action { text: "Open"; icon.name: "document-open"; onTriggered: { const u = wt.externalPrompt; wt.externalPrompt = ""; wt.window.openExternal(u) } },
                    Kirigami.Action { text: "Cancel"; icon.name: "dialog-cancel"; onTriggered: wt.externalPrompt = "" }
                ]
            }
        }

        Loader {
            Layout.fillWidth: true
            active: wt.widevineFor !== null && wt.shownByKweb
            visible: active
            sourceComponent: WidevineBar { tab: wt }
        }

        Loader {
            Layout.fillWidth: true
            active: wt.speechFor !== null && wt.shownByKweb
            visible: active
            sourceComponent: SpeechModelBar { tab: wt }
        }

        Loader {
            Layout.fillWidth: true
            active: wt.addressPrompt !== null
            visible: active
            sourceComponent: Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: true
                type: Kirigami.MessageType.Information
                icon.name: "user-identity"
                text: !wt.addressPrompt ? "" : (wt.addressPrompt.action === "update" ? "Update the saved address <b>" : "Save the address <b>") + wt.addressPrompt.label.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</b> for filling in forms?"
                actions: [
                    Kirigami.Action { text: wt.addressPrompt && wt.addressPrompt.action === "update" ? "Update" : "Save"; icon.name: "document-save"; onTriggered: wt.answerAddressPrompt("save") },
                    Kirigami.Action { text: "Not Now"; onTriggered: wt.answerAddressPrompt("dismiss") }
                ]
            }
        }

        Loader {
            Layout.fillWidth: true
            active: wt.savePrompt !== null
            visible: active
            sourceComponent: Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: true
                type: Kirigami.MessageType.Information
                icon.name: "dialog-password"
                text: !wt.savePrompt ? "" : (wt.savePrompt.action === "update"
                    ? "Update the saved password for <b>" + wt.escapeHtml(wt.savePrompt.username) + "</b> on " + wt.escapeHtml(wt.savePrompt.host) + "?"
                    : "Save the login" + (wt.savePrompt.username ? " for <b>" + wt.escapeHtml(wt.savePrompt.username) + "</b>" : "") + " on " + wt.escapeHtml(wt.savePrompt.host) + "?")
                actions: [
                    Kirigami.Action { text: wt.savePrompt && wt.savePrompt.action === "update" ? "Update" : "Save"; icon.name: "document-save"; onTriggered: wt.answerSavePrompt("save") },
                    Kirigami.Action { text: "Never for This Site"; icon.name: "dialog-cancel"; visible: !wt.savePrompt || wt.savePrompt.action === "save"; onTriggered: wt.answerSavePrompt("never") },
                    Kirigami.Action { text: "Not Now"; onTriggered: wt.answerSavePrompt("dismiss") }
                ]
            }
        }

        Item {
            id: tabBody
            Layout.fillWidth: true
            Layout.fillHeight: true

        Item {
            id: viewHolder
            width: wt.devToolsDocked === "right" ? parent.width - wt.devToolsPageSpace : parent.width
            height: wt.devToolsDocked === "bottom" ? parent.height - wt.devToolsPageSpace : parent.height

            Loader {
                anchors.fill: parent
                active: wt.inPip && !wt.shownByKweb
                sourceComponent: Item {
                    Kirigami.PlaceholderMessage {
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 4
                        icon.name: "kite-pip"
                        text: "Playing in picture-in-picture"
                        helpfulAction: Kirigami.Action { text: "Back to Tab"; icon.name: "kite-pip-exit"; onTriggered: wt.app.stopPip(true) }
                    }
                }
            }

            // What is around the page while it is shown at a device's size.
            Rectangle {
                anchors.fill: parent
                visible: wt.deviceShown
                color: Qt.darker(Kirigami.Theme.backgroundColor, Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark ? 1.6 : 1.25)
            }
            // The page while kweb shows the tab (KwebPage.qml; showWithKweb fills it).
            // By its file's name: the type is only there in a Kite built with kweb.
            // It fills the tab's page area, or has a device's size and is fitted into
            // the area under the device bar (made smaller, never larger).
            Loader {
                id: kwebLoader
                readonly property var placed: wt.deviceShown && deviceLoader.item
                    ? DeviceSizes.fit(wt.deviceSize, viewHolder.width, viewHolder.height - deviceLoader.item.barHeight, Kirigami.Units.gridUnit)
                    : null
                x: placed ? placed.x : 0
                y: placed ? deviceLoader.item.barHeight + placed.y : 0
                width: placed ? wt.deviceSize.w : viewHolder.width
                height: placed ? wt.deviceSize.h : viewHolder.height
                scale: placed ? placed.scale : 1
                transformOrigin: Item.TopLeft
            }
            // (The device's pixel ratio and screen, for the page to be told of.)
            Binding { target: kwebLoader.item; when: kwebLoader.item !== null; property: "pixelRatio"; value: kwebLoader.placed ? wt.deviceSize.dpr : 0 }
            Binding { target: kwebLoader.item; when: kwebLoader.item !== null; property: "emulatedScreen"; value: kwebLoader.placed ? Qt.size(wt.deviceSize.w, wt.deviceSize.h) : Qt.size(0, 0) }
            // The device bar and the handles, over the page area (by its file's name,
            // as above).
            Loader {
                id: deviceLoader
                anchors.fill: parent
                z: 10
                active: wt.deviceShown
                source: active ? "KwebDevDevice.qml" : ""
                onLoaded: { item.wt = wt; item.placed = Qt.binding(() => kwebLoader.placed) }
            }

            // QtWebEngine's view: made when the tab needs it (Kite's own pages, extensions'
            // pages, files, kweb off), let go once kweb shows the tab (qtWanted). Without it
            // the tab has `noWeb` in its place: a kweb tab keeps no hidden QtWebEngine page,
            // nor the renderer it needs.
            Loader {
                id: qtLoader
                anchors.fill: parent
                active: wt.qtWanted
                sourceComponent: WebEngineView {
                // A local file may not read other local files (Chrome's default; Qt's is on).
                settings.localContentCanAccessFileUrls: false
                id: web
                visible: !wt.shownByKweb
                // (bootstrap.cpp: mouse gestures, on tabs' pages only.)
                readonly property bool kiteTabPage: true
                objectName: "kite-web-" + wt.tabId
                anchors.fill: parent
                // Passive: the page still gets every hover event.
                HoverHandler { id: pointerWatch }
                readonly property point pointer: pointerWatch.point.position
                readonly property bool pointerInside: pointerWatch.hovered
                profile: wt.app.profileFor(wt.window.privateMode, wt.container)
                // Split view: clicking into a pane makes it the active one.
                onActiveFocusChanged: {
                    if (activeFocus && wt.devToolsFocusTaken()) {
                        devTools.item.view.forceActiveFocus()
                        return
                    }
                    if (activeFocus && wt.window.split) wt.window.activatePane(wt.pane)
                    if (activeFocus) wt.syncInputMethod()
                }
                webChannel: channel
                webChannelWorld: wt.isExtensionPage ? 0 : 1
                lifecycleState: WebEngineView.LifecycleState.Active
                backgroundColor: Kirigami.Theme.backgroundColor

                settings.javascriptEnabled: wt.app.liveSettings["web.javascript"]
                settings.autoLoadImages: wt.app.liveSettings["web.autoloadImages"]
                // (The engine only knows two ways: what is muted plays all the same.)
                settings.playbackRequiresUserGesture: !wt.isExtensionPage && (wt.siteAutoplay ? wt.siteAutoplay !== 1 : wt.app.liveSettings["web.autoplay"] !== "all")
                settings.localStorageEnabled: wt.app.liveSettings["web.localStorage"]
                settings.spatialNavigationEnabled: wt.app.liveSettings["web.spatialNavigation"]
                // Animated (smooth) scrolling with the mouse wheel and keys.
                settings.scrollAnimatorEnabled: wt.app.liveSettings["web.smoothScrolling"]
                settings.dnsPrefetchEnabled: wt.app.liveSettings["web.dnsPrefetch"]
                // WebRTC only uses (and so reveals) public network addresses.
                settings.webRTCPublicInterfacesOnly: !!wt.app.liveSettings["privacy.webrtcPublicOnly"]
                // <a ping> beacons, sent as a link is clicked: only when the user lets them.
                // (Other views never send them: the engine doesn't unless told to.)
                settings.hyperlinkAuditingEnabled: wt.app.liveSettings["privacy.blockPings"] === false
                settings.printElementBackgrounds: wt.app.liveSettings["web.printBackgrounds"]
                settings.fullScreenSupportEnabled: true
                // (Only the shown tab: one loading behind it mustn't take the keyboard.)
                settings.focusOnNavigationEnabled: wt.window && wt.window.currentTab === wt
                settings.screenCaptureEnabled: true
                settings.javascriptCanOpenWindows: true
                // The site's own choice (Site Settings), else the global one.
                settings.forceDarkMode: wt.siteDarkMode === 1 || (wt.siteDarkMode === 0 && wt.app.liveSettings["appearance.forceDarkMode"])
                // PDF documents shown in the tab, by the engine's own viewer, or
                // downloaded. (The viewer counts as a plugin to the engine, the only
                // kind there still is.)
                settings.pdfViewerEnabled: !!wt.app.liveSettings["web.pdfViewer"]
                settings.pluginsEnabled: !!wt.app.liveSettings["web.pdfViewer"]
                settings.localContentCanAccessRemoteUrls: wt.isExtensionPage
                // An extension's page in a tab (or in a window it opened for itself) writes to
                // the clipboard as its popup does. Reading is asked for: onPermissionRequested.
                settings.javascriptCanAccessClipboard: wt.isExtensionPage

                onUrlChanged: {
                    wt.formDirty = false
                    wt.hasVideo = false
                    const u = url.toString()
                    if (wt._goingBack) {
                        wt._goingBack = false
                        const before = wt.cameFromKweb
                        if (before !== "" && (u === "" || u === "about:blank")) Qt.callLater(() => wt.load(before))
                    }
                    const host = Browser.hostOf(wt.sourceOf(u))
                    if (host !== wt.lastHost) {
                        wt.lastHost = host
                        wt.applySiteSettings()
                    }
                    // (A same-document navigation, perhaps: wt.sameDocumentNavigated.)
                    if (!loading) Qt.callLater(wt.sameDocumentNavigated, web, u, wt.loadsStarted)
                    if (wt.urlBefore === "") { wt.pageCame(); wt.sendUpdate({url: wt.sourceOf(u)}) }
                    // (The icon may have gone before the address changed.)
                    if (u.startsWith("kite:reader?")) wt.showSiteIcon()
                }
                onTitleChanged: {
                    wt.sendUpdate({title: title})
                    if (!loading) Browser.updateTitle(url.toString(), title, wt.window.privateMode)
                }
                onIconChanged: {
                    // Qt puts the view back in its favicon provider's list when its
                    // icon changes; an unloaded one (no favicon helper) must stay out.
                    if (wt.faviconOut) Browser.faviconTrack(web.objectName, false)
                    const s = wt.faviconOut ? icon.toString().replace(/^image:\/\/favicon\//, "") : icon.toString()
                    // (Reader view: a kite: page has none; the site's is kept.)
                    if (wt.isReader) { wt.showSiteIcon(); return }
                    // (Drawn through Kite's own provider, never Qt's: bootstrap.cpp, KiteFaviconProvider.)
                    wt.window.setTabProperty(wt.tabId, "icon", wt.faviconOut ? wt.outIcon(s) : s.replace(/^image:\/\/favicon\//, "image://kitefavicon/"))
                    wt.sendUpdate({favIconUrl: s.startsWith("image://favicon/") ? s.substring(16) : s})
                    // Remember it for the speed dial (not from private windows).
                    if (s.startsWith("image://favicon/") && !wt.window.privateMode && /^https?:/.test(url.toString())) Browser.saveFavicon(url.toString(), s, web.objectName)
                }
                onRecentlyAudibleChanged: () => { wt.window.setTabProperty(wt.tabId, "audible", web.recentlyAudible); wt.sendUpdate({audible: web.recentlyAudible}) }
                audioMuted: wt.soundMuted
                onAudioMutedChanged: () => wt.soundMuted = web.audioMuted

                onLoadingChanged: info => {
                    const u = info.url.toString()
                    wt.urlBefore = ""
                    // (Not on failing: a rejected load counts as that.)
                    if (info.status === WebEngineView.LoadSucceededStatus) { wt.redirectHops = 0; wt.loadGoesBy = undefined }
                    switch (info.status) {
                    case WebEngineView.LoadStartedStatus:
                        wt.pageStarted(u)
                        wt.releasePointerLock()
                        wt.loginForm = false
                        wt.heldAuth = null
                        wt.frameLoginForm = false
                        wt.loginFrames = ({})
                        wt._knownFrames = ({})
                        wt.logins = []
                        wt.pageAsked(u)
                        wt.pageCommitted(u)
                        // (An address asked for is the view's at once. A link's once its page comes.)
                        if (url.toString() === u) wt.pageCame()
                        wt.sendUpdate({status: "loading", url: u})
                        break
                    case WebEngineView.LoadSucceededStatus:
                        if (wt.faviconOut) wt.iconFromPage()
                        wt.pageFinished(u, title)
                        break
                    case WebEngineView.LoadFailedStatus:
                        wt.pageFailed(u, info.errorString)
                        // Kite made https of this address (HTTPS-only, or a name
                        // typed alone) and there is no secure connection: http
                        // instead, asked or not.
                        const instead = info.errorDomain !== WebEngineView.CertificateErrorDomain && Post.httpMayHelp(info.errorString, info.errorCode)
                                      ? Browser.insteadOfHttps(u) : ""
                        if (instead) wt.goInstead(instead)
                        // What the start-up screen says of it (PostScreen.qml). Only of
                        // what the network failed at (Chromium's numbers for those are
                        // below zero): an answer the server did give counts as failed
                        // here too when its status says so (a 403 with a page of the
                        // site's own, its number as the code), and that page is to be
                        // seen. Not of a bad certificate (the page above this one asks
                        // about it), or a load that Kite or the user called off or refused.
                        else if (info.errorDomain !== WebEngineView.CertificateErrorDomain && info.errorCode < 0
                                 && [-3, -20, -22, -27].indexOf(info.errorCode) < 0 && /^(https?|ftp):/i.test(u))
                            wt.loadError = {kweb: false, url: u, shown: String(wt.url), reason: info.errorString, code: info.errorCode, at: Date.now(), waitedMs: wt.loadStartedAt > 0 ? Date.now() - wt.loadStartedAt : -1}
                        break
                    case WebEngineView.LoadStoppedStatus:
                        wt.sendUpdate({status: "complete"})
                        break
                    }
                }

                onLinkHovered: hoveredUrl => wt.hoveredLink = hoveredUrl.toString()

                // "Continue to the HTTP site" on the HTTPS-only page: allowed
                // for this session, then loaded (Chromium won't redirect from
                // a kite: page to plain http).
                // (Also the link to the other site it leads to, and "Continue anyway" on the
                // dangerous-site warning.)
                onNavigationRequested: request => {
                    const u = request.url.toString()
                    wt.app.prepareAdblock(web.profile, u, wt.window.privateMode)
                    // A link of a kind a site was allowed to open (mailto:, say)
                    // goes to that site: see onRegisterProtocolHandlerRequested.
                    const handler = wt.linkHandlerFor(u)
                    if (handler !== "" && (request.isMainFrame || request.navigationType === WebEngineNavigationRequest.LinkClickedNavigation)) {
                        request.reject()
                        // Not from inside this handler (that re-enters Chromium).
                        Qt.callLater(() => { web.url = handler })
                        return
                    }
                    if (Browser.isExternalUrl(u)) {
                        request.reject()
                        if (request.navigationType === WebEngineNavigationRequest.LinkClickedNavigation) wt.externalPrompt = u
                        return
                    }
                    // "Go back" on a warning page of Kite's.
                    if (u === "kite:back") {
                        request.reject()
                        if (request.isMainFrame && /^kite:(blocked|dangerous|https-only)\?/.test(web.url.toString())) Qt.callLater(wt.goBackFromWarning)
                        return
                    }
                    // "Allow this site…" on the page of a site blocked in a child's
                    // profile: with the parent password, it's allowed from then on.
                    if (u.startsWith("kite:blocked-allow?")) {
                        request.reject()
                        if (!request.isMainFrame || !/^kite:blocked\?/.test(web.url.toString())) return
                        let target = ""
                        Qt.callLater(() => wt.app.askParent("Allowing this site in this profile takes the parent password.", password => {
                            const r = JSON.parse(Browser.parentalAllowSite(u, password))
                            target = r.url || ""
                            return r.url ? "" : (r.error || "This site can't be allowed from here.")
                        }, () => { if (target !== "") wt.load(target) }))
                        return
                    }
                    if (!/^kite:(dangerous-allow|https-allow|https-go)\?/.test(u)) {
                        // Where it should go instead: a redirect has to happen here, as
                        // the interceptor's never finishes on a page a service worker
                        // answers for. (Going back to a page, or posting a form, it
                        // stays the interceptor's: those can't simply be loaded again.
                        // It is still told which tab the load is in, for extensions.)
                        if (!request.isMainFrame) return
                        const here = !(request.hasFormData || request.navigationType === WebEngineNavigationRequest.BackForwardNavigation || wt.redirectHops > 5)
                        if (wt.app.beginsAnew(wt, request)) {
                            request.reject()
                            Qt.callLater(() => { web.url = u })
                            return
                        }
                        const to = Browser.pageLoadRedirect(u, wt.window.privateMode, wt.tabId, here)
                        if (to === "") return
                        request.reject()
                        // (An extension stopped it: what is shown stays, as in Firefox.)
                        if (to === "block") { wt.urlBefore = ""; return }
                        wt.redirectHops++
                        Qt.callLater(() => { web.url = to })
                        return
                    }
                    request.reject()
                    // Only the warning page's own link counts: it carries a key
                    // web pages can't know, and the warning is the tab's page.
                    if (!request.isMainFrame || !/^kite:(dangerous|https-only)\?/.test(web.url.toString())) return
                    const target = Browser.allowFromWarning(u)
                    if (target === "") return
                    // Not from inside this handler (that re-enters Chromium). (Through the
                    // tab: a tab kweb shows goes back to kweb.)
                    Qt.callLater(() => { wt.load(target) })
                }

                onFileDialogRequested: request => {
                    request.accepted = true
                    pageFileDialogComponent.createObject(wt, {request: request, parentWindow: wt.window, app: wt.app, site: Browser.hostOf(wt.shownUrl())})
                }
                onNewWindowRequested: request => {
                    // (A link a site was allowed to open: that site's page, in the new tab.)
                    const handler = wt.linkHandlerFor(request.requestedUrl.toString())
                    if (handler !== "") {
                        if (request.userInitiated) wt.window.openTab(handler, {background: request.destination === WebEngineNewWindowRequest.InNewBackgroundTab && !wt.app.setting("tabs.switchToNewTabFromLink"), index: wt.window.linkTabIndex(wt), openerTabId: wt.tabId, fromLink: true, container: wt.container})
                        return
                    }
                    // (No tab for a link to another program: as above.)
                    if (Browser.isExternalUrl(request.requestedUrl.toString())) {
                        if (request.userInitiated) wt.externalPrompt = request.requestedUrl.toString()
                        return
                    }
                    const dest = request.destination
                    const popup = dest === WebEngineNewWindowRequest.InNewDialog || dest === WebEngineNewWindowRequest.InNewWindow
                    // A page nobody is looking at doesn't put itself in front: what a tab in the
                    // background opens is a tab in the background too, not the one shown next
                    // and not a window over the others.
                    const unseen = !wt.shownInPane
                    if (popup && !unseen && !wt.app.setting("tabs.openPopupsInTabs")) {
                        wt.app.openPopup(wt, web.profile, request)
                        return
                    }
                    const bg = dest === WebEngineNewWindowRequest.InNewBackgroundTab
                    // (From a page of Kite's or an extension's, to one kweb shows: kweb's.)
                    const to = request.requestedUrl.toString(), own = wt.kwebShows(to)
                    wt.window.openTab(own ? to : "", {request: own ? undefined : request, background: unseen || (bg && !wt.app.setting("tabs.switchToNewTabFromLink")), index: wt.window.linkTabIndex(wt), openerTabId: wt.tabId, fromLink: true, container: wt.container})
                }

                onWindowCloseRequested: wt.close()

                onFullScreenRequested: request => {
                    // (Only the page that is shown fills the screen: one in the background
                    // would take the window's bars away from around another page.)
                    if (request.toggleOn && !wt.shownInPane) { request.reject(); return }
                    request.accept()
                    if (request.toggleOn) wt.window.enterContentFullScreen(wt)
                    else if (wt.window.fullScreenTab === wt) wt.window.exitContentFullScreen(true)
                }

                onPermissionRequested: permission => {
                    // An extension's own page reads the clipboard if its manifest asks to, as in its popup.
                    if (permission.permissionType === WebEnginePermission.PermissionType.ClipboardReadWrite && Extensions.urlHasPermission(permission.origin.toString(), "clipboardRead")) {
                        permission.grant()
                        return
                    }
                    if (permission.permissionType === WebEnginePermission.PermissionType.Notifications && wt.window.privateMode && !wt.app.setting("privacy.privateNotifications")) {
                        permission.deny()
                        return
                    }
                    // (Kite's own answer, which a page of kweb's may have had.)
                    const what = permission.permissionType === WebEnginePermission.PermissionType.Geolocation ? "geolocation" : permission.permissionType === WebEnginePermission.PermissionType.Notifications ? "notifications" : ""
                    const site = Browser.hostOf(permission.origin.toString())
                    const kept = what === "" || site === "" ? 0 : Browser.siteAnswer(site, what, wt.window.privateMode)
                    if (kept) { if (kept === 1) permission.grant(); else permission.deny(); return }
                    // One bar for one question, and not a pile of them: asked again while it
                    // is still up, or after four others, it waits (unanswered, it can be asked
                    // again later). Each bar pushes the page down, which a page could use to
                    // put "Allow" under a click it is expecting.
                    const asked = wt.pendingPermissions.some(p => p.permission && p.originUrl === permission.origin.toString() && p.permission.permissionType === permission.permissionType)
                    if (asked || wt.pendingPermissions.length >= 4) return
                    const asks = what === "" || site === "" ? permission : {
                        permissionType: permission.permissionType,
                        grant: () => { Browser.keepSiteAnswer(site, what, wt.window.privateMode, 1); permission.grant() },
                        deny: () => { Browser.keepSiteAnswer(site, what, wt.window.privateMode, 2); permission.deny() },
                    }
                    wt.pendingPermissions = wt.pendingPermissions.concat([{permission: asks, origin: wt.promptOrigin(permission.origin.toString()), originUrl: permission.origin.toString()}])
                }

                onCertificateError: error => {
                    // Accepted for good earlier (Settings → Privacy → Certificate Exceptions).
                    const fingerprint = Browser.certFingerprint(error)
                    if (error.overridable && Browser.certAccepted(Browser.hostOf(error.url.toString()), fingerprint)) {
                        error.acceptCertificate()
                        return
                    }
                    // Like Firefox and Chrome, only the page itself gets the
                    // interstitial; subresources with bad certificates (e.g. a
                    // favicon from a self-signed router) just fail to load.
                    if (!error.isMainFrame) { error.rejectCertificate(); return }
                    if (!wt.shownInPane) {
                        error.rejectCertificate()
                        wt.certRetryUrl = error.url.toString()
                        return
                    }
                    error.defer()
                    wt.certFingerprint = fingerprint
                    wt.certError = error
                }

                // A site asking to open links of a kind (mailto:, magnet:, web+…):
                // asked in the permission bar, never granted unasked, as the
                // site would then get every such link, from any page. The answer
                // is kept with the site's settings, and it is Kite that takes
                // such links to the site (linkHandlerTarget, in
                // onNavigationRequested). QtWebEngine forgets both an allowed and
                // a blocked site when Kite closes, so it is told no every time.
                // (Which also has it pass over the same request until then: a
                // site set back to "Ask" asks again once Kite was restarted.)
                onRegisterProtocolHandlerRequested: request => {
                    request.reject()
                    wt.askLinkHandler(request.scheme, request.origin.toString())
                }

                onAuthenticationDialogRequested: request => {
                    request.accepted = true
                    wt.askAuthentication(request)
                }

                onContextMenuRequested: request => {
                    request.accepted = true
                    wt.pageContextMenu().show(request)
                }

                // (window.print() in a page, or one of its frames: the whole page.)
                onPrintRequested: wt.window.printTab(wt)
                onPrintRequestedByFrame: frame => wt.window.printTab(wt)
                onPdfPrintingFinished: (path, ok) => wt.app.pdfFinished(wt, path, ok)

                onFindTextFinished: result => wt.window.findResult(result.numberOfMatches, result.activeMatch)

                onRenderProcessTerminated: (status, code) => {
                    if (status !== WebEngineView.NormalTerminationStatus) {
                        const how = status === WebEngineView.CrashedTerminationStatus ? "crashed" : status === WebEngineView.KilledTerminationStatus ? "was killed" : "ended abnormally"
                        wt.crashInfo = {kweb: false, reason: "exit code " + code, how: how, at: Date.now()}
                        wt.crashed = true
                        console.warn(wt.window.privateMode ? wt.app.privateTabsLog : wt.app.tabsLog, "tab " + wt.tabId + ": its renderer process " + how + " (exit code " + code + ") on " + web.url)
                    }
                    wt.pageGone()
                    // (Its extension pages and content scripts are gone with it, unannounced.)
                    Extensions.viewClosed(bridge.viewKey)
                }

                // Extension content scripts (userscript:kite:<id>:...) count as extension output.
                onJavaScriptConsoleMessage: (level, message, line, source) => {
                    // A change from kite:config. (Browser checks its token: another
                    // page's message could arrive just after going there.)
                    if (wt.shownUrl().startsWith("kite:config") && message.startsWith("kite-config:")) {
                        const answer = Browser.configCommand(message.substring(12))
                        if (answer !== "null") web.runJavaScript("__kiteConfigDone(" + answer + ")")
                        return
                    }
                    // The welcome page's choices (Browser checks its token too).
                    if (wt.shownUrl().startsWith("kite:welcome") && message.startsWith("kite-welcome:")) {
                        const answer = Browser.welcomeCommand(message.substring(13))
                        if (answer === "null") return
                        // (By whichever engine shows it, and not from inside this one's handler.)
                        if (JSON.parse(answer).go) { Qt.callLater(() => wt.load(wt.app.newTabUrl())); return }
                        if (answer.includes('"imported":"') && !answer.includes('"imported":""')) wt.window.toast(JSON.parse(answer).imported, "bookmarks", 8000)
                        web.runJavaScript("__kiteWelcomeDone(" + answer + ")")
                        return
                    }
                    // A plugin's page script, known by the secret it was given (Main.pluginScripts).
                    if (message.startsWith("kiteplugin")) {
                        const plugin = Browser.pluginOfSecret(message)
                        if (plugin !== "") {
                            let said = null
                            try { said = JSON.parse(message.substring(message.indexOf(":") + 1)) } catch (e) {}
                            if (said) wt.window.pluginMessage(wt, {plugin: plugin, m: said.m})
                            return
                        }
                    }
                    if (message.startsWith(wt.app.frameSecret)) {
                        const text = message.substring(wt.app.frameSecret.length)
                        if (text.startsWith("ab:")) wt.adblockFound(text.substring(3))
                        else if (text.startsWith("pl:")) wt.pointerLockMessage(text.substring(3))
                        // (js/context_menu.js; only for the tab being looked at.)
                        else if (text === "cm:") { if (wt.visible) Browser.replayContextClick() }
                        else wt.frameMessage(text)
                        return
                    }
                    wt.app.logConsole(wt.isExtensionPage || source.startsWith("userscript:kite:"), "tab " + wt.tabId, level, message, source, line, wt.window.privateMode)
                }
                }
            }

            // Certificate error interstitial
            Loader {
                anchors.fill: parent
                active: wt.certError !== null
                sourceComponent: Rectangle {
                    anchors.fill: parent
                    color: Kirigami.Theme.backgroundColor
                    // (kweb has a page of its own under it, which takes nothing.)
                    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; hoverEnabled: true; onWheel: wheel => wheel.accepted = true }
                    ColumnLayout {
                        anchors.centerIn: parent
                        width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 36)
                        spacing: Kirigami.Units.largeSpacing
                        Kirigami.Icon { source: "security-low"; Layout.preferredWidth: Kirigami.Units.iconSizes.huge; Layout.preferredHeight: Layout.preferredWidth; Layout.alignment: Qt.AlignHCenter }
                        Kirigami.Heading { text: "Warning: Potential Security Risk Ahead"; Layout.fillWidth: true; wrapMode: Text.Wrap; horizontalAlignment: Text.AlignHCenter }
                        QQC2.Label {
                            Layout.fillWidth: true; wrapMode: Text.Wrap
                            text: wt.certError ? ("Kite detected a potential security threat and did not continue to <b>" + Browser.hostOf(wt.certError.url.toString()) + "</b>.<br><br>" + PlainText.escaped(wt.certError.description)) : ""
                        }
                        QQC2.Label {
                            visible: wt.certFingerprint !== ""
                            Layout.fillWidth: true
                            wrapMode: Text.WrapAnywhere
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                            text: "Certificate fingerprint (SHA-256): " + wt.certFingerprint
                        }
                        RowLayout {
                            Layout.alignment: Qt.AlignHCenter
                            QQC2.Button { text: "Go Back (Recommended)"; icon.name: "go-previous"; onClicked: { wt.certError.rejectCertificate(); wt.certError = null; if (wt.view.canGoBack) wt.view.goBack() } }
                            QQC2.Button {
                                text: "Accept the Risk and Continue"; visible: wt.certError && wt.certError.overridable
                                onClicked: { const e = wt.certError; e.acceptCertificate(); wt.certError = null }
                            }
                            // For good, for this certificate; another one on this site gets
                            // this warning again. (A private window leaves nothing behind.)
                            QQC2.Button {
                                text: "Always Accept This Certificate"
                                visible: wt.certError && wt.certError.overridable && !wt.window.privateMode && wt.certFingerprint !== ""
                                onClicked: {
                                    Browser.addCertException(Browser.hostOf(wt.certError.url.toString()), wt.certFingerprint, wt.certError.description)
                                    wt.certError.acceptCertificate()
                                    wt.certError = null
                                }
                            }
                        }
                        CopyReportButton {
                            onCopy: wt.copyErrorReport("a certificate was refused", [["Refused for", wt.certError.url.toString()], ["Cause", wt.certError.description],
                                ["Can be accepted", wt.certError.overridable ? "Yes" : "No"], ["Fingerprint (SHA-256)", wt.certFingerprint || "Not known"], ["Engine", wt.certError.kweb ? "kweb" : "QtWebEngine"]], false)
                        }
                    }
                }
            }

            // A crashed tab or a page that could not be loaded: a start-up screen of
            // the 1990s that says what is known and takes a few words (PostScreen.qml).
            // Opaque, as the message below: the engine's own page for either is under it.
            Loader {
                id: postScreen
                anchors.fill: parent
                active: !!wt.app.liveSettings["appearance.retroErrorScreens"] && (wt.crashed || wt.loadError !== null)
                sourceComponent: PostScreen {
                    tab: wt
                    kind: wt.crashed ? "crash" : "load"
                    what: wt.crashed ? (wt.crashInfo || {kweb: wt.view !== web, reason: "", how: "", at: Date.now()}) : wt.loadError
                }
                onLoaded: {
                    // The keys are the screen's where they would be the page's (as in
                    // focusPageAfterLoad): not while something is being typed elsewhere.
                    const f = wt.window.activeFocusItem
                    if (wt.window.currentTab === wt && wt.window.active && !(f && (f.cursorPosition !== undefined || f.editable === true))) item.takeFocus()
                }
            }

            // While it is looked where an http address leads: a moment, as a rule. Opaque, as
            // the message below: the engine's own page for the failed load is under it.
            Loader {
                anchors.fill: parent
                active: wt.askingHttp !== null
                sourceComponent: Rectangle {
                    Kirigami.Theme.colorSet: Kirigami.Theme.View
                    Kirigami.Theme.inherit: false
                    color: Kirigami.Theme.backgroundColor
                    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; hoverEnabled: true; onWheel: wheel => wheel.accepted = true }
                    Connections {
                        target: Browser
                        function onHttpLeadsTo(asks, to) {
                            if (wt.askingHttp === null || asks !== wt.askingHttp.asks) return
                            // (Not from in here: this goes as the load begins.)
                            Qt.callLater(() => { if (wt.askingHttp !== null && wt.askingHttp.asks === asks) wt.load(to) })
                        }
                    }
                    Timer { id: slow; interval: 600; running: true }
                    Kirigami.LoadingPlaceholder {
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 4
                        visible: !slow.running
                        text: "No secure connection available"
                        explanation: "Looking where the address leads…"
                    }
                }
            }

            // Crashed wt overlay
            Loader {
                anchors.fill: parent
                active: wt.crashed && !postScreen.active
                // (Opaque: kweb puts a page of its own in a crashed one's place, Servo's
                // "Servo crashed!" with a backtrace, which is nothing to show.)
                sourceComponent: Rectangle {
                    Kirigami.Theme.colorSet: Kirigami.Theme.View
                    Kirigami.Theme.inherit: false
                    color: Kirigami.Theme.backgroundColor
                    // (Nothing under it takes the pointer.)
                    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; hoverEnabled: true; onWheel: wheel => wheel.accepted = true }
                    Kirigami.PlaceholderMessage {
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 4
                        icon.name: "tab-close-other"
                        text: "This tab has crashed"
                        explanation: "The page's process stopped unexpectedly."
                        helpfulAction: Kirigami.Action { text: "Reload"; icon.name: "view-refresh"; onTriggered: { wt.crashed = false; wt.view.reload() } }
                        CopyReportButton {
                            onCopy: {
                                const c = wt.crashInfo || {}
                                wt.copyErrorReport("a tab crashed", [["Engine", c.kweb ? "kweb" : "QtWebEngine"], ["Cause", [c.how, c.reason].filter(s => s).join(", ") || "Not known"]], true)
                            }
                        }
                    }
                }
            }
        }

        // Developer tools docked beside the page.
        Item {
            id: devToolsSlot
            visible: wt.devToolsDocked !== ""
            x: wt.devToolsDocked === "right" ? parent.width - width : 0
            y: wt.devToolsDocked === "bottom" ? parent.height - height : 0
            width: wt.devToolsDocked === "right" ? wt.devToolsShownSpace : parent.width
            height: wt.devToolsDocked === "bottom" ? wt.devToolsShownSpace : parent.height
            clip: wt.devToolsShown < 1
            // The tools are in here, whole, while the slot grows to show them.
            Item {
                id: devToolsHolder
                width: wt.devToolsDocked === "right" ? wt.devToolsSpace : parent.width
                height: wt.devToolsDocked === "bottom" ? wt.devToolsSpace : parent.height
            }
            Kirigami.Separator {
                width: wt.devToolsDocked === "right" ? implicitWidth : parent.width
                height: wt.devToolsDocked === "right" ? parent.height : implicitHeight
                z: 1
            }
        }
        MouseArea {
            visible: wt.devToolsDocked !== ""
            z: 2
            readonly property bool side: wt.devToolsDocked === "right"
            x: side ? devToolsSlot.x - 3 : 0
            y: side ? 0 : devToolsSlot.y - 3
            width: side ? 7 : parent.width
            height: side ? parent.height : 7
            preventStealing: true
            cursorShape: side ? Qt.SplitHCursor : Qt.SplitVCursor
            onPositionChanged: mouse => {
                if (!pressed) return
                const at = mapToItem(tabBody, mouse.x, mouse.y)
                if (side) wt.devToolsWidth = tabBody.width - at.x
                else wt.devToolsHeight = tabBody.height - at.y
            }
            onReleased: wt.rememberDevToolsSize()
        }
        }
    }

    property string _lastCommitted: ""

    // Who is asking, as the prompt names it: the host for an https site on its
    // usual port, otherwise its scheme and port too (http://example.com is not
    // the https site, and its answer shouldn't look like it was).
    function promptOrigin(u) {
        const shown = Browser.shownUrl(String(u)), m = shown.match(/^([a-z][a-z0-9+.-]*):\/\/([^\/?#]*)/i)
        if (!m) return shown
        return m[1].toLowerCase() === "https" && !/:\d+$/.test(m[2]) ? m[2] : m[1].toLowerCase() + "://" + m[2]
    }

    function escapeHtml(t) { return String(t).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;") }

    function permissionText(type) {
        if (type === "wakeLock") return "keep your screen on"
        if (type === "geolocation") return "know your location"
        if (type === "notifications") return "show notifications"
        if (type === "camera") return "use your camera"
        if (type === "microphone") return "use your microphone"
        if (type === "cameraAndMicrophone") return "use your camera and microphone"
        if (String(type).startsWith("protocolHandler:")) return "open all " + String(type).slice(16).replace(/[^a-z0-9+.-]/gi, "") + ": links, from any site"
        if (type === "midi") return "use your MIDI devices"
        if (type === "midiSysex") return "fully control your MIDI devices, which can change their settings and firmware (SysEx)"
        const names = {}
        try {
            names[WebEnginePermission.PermissionType.Geolocation] = "know your location"
            names[WebEnginePermission.PermissionType.Notifications] = "show notifications"
            names[WebEnginePermission.PermissionType.MediaAudioCapture] = "use your microphone"
            names[WebEnginePermission.PermissionType.MediaVideoCapture] = "use your camera"
            names[WebEnginePermission.PermissionType.MediaAudioVideoCapture] = "use your camera and microphone"
            names[WebEnginePermission.PermissionType.MouseLock] = "hide your mouse pointer"
            names[WebEnginePermission.PermissionType.DesktopVideoCapture] = "share your screen"
            names[WebEnginePermission.PermissionType.DesktopAudioVideoCapture] = "share your screen and audio"
            names[WebEnginePermission.PermissionType.ClipboardReadWrite] = "access the clipboard"
            names[WebEnginePermission.PermissionType.LocalFontsAccess] = "access your local fonts"
        } catch (e) {}
        return names[type] || "use a browser feature"
    }
    function dropPermission(i) { const l = pendingPermissions.slice(); l.splice(i, 1); pendingPermissions = l }

    // Links a site asked to open (onRegisterProtocolHandlerRequested): the
    // answer, kept with the site's settings; and where such a link goes, "" if
    // no site was allowed it. Private windows have no such sites.
    function answerLinkHandler(scheme, url, decision) {
        Browser.setLinkHandler(scheme, url, decision)
        app.siteSettingsEdited(Browser.hostOf(url))
    }
    function linkHandlerFor(u) { return window.privateMode ? "" : Browser.linkHandlerTarget(u) }
    // A site asks to open links of a kind (`url` has "%s" for the link), for either engine:
    // asked in the bar once, then as answered.
    function askLinkHandler(scheme, url) {
        if (window.privateMode || !app.setting("privacy.protocolHandlers")) return
        const known = (JSON.parse(Browser.siteSettings(Browser.hostOf(url))).handlers || {})[scheme]
        if (known) {
            // (Its address for such links may be another by now.)
            if (known.decision === 1) Browser.setLinkHandler(scheme, url, 1)
            return
        }
        if (pendingPermissions.some(p => p.protocolHandler === scheme)) return
        pendingPermissions = pendingPermissions.concat([{origin: promptOrigin(url), originUrl: url, protocolHandler: scheme, permission: {
            permissionType: "protocolHandler:" + scheme,
            grant: () => answerLinkHandler(scheme, url, 1),
            deny: () => answerLinkHandler(scheme, url, 2),
        }}])
    }

    // ---- Site permissions (the Page Info window; the address bar's site popup
    // shows the ones allowed or in use) ----
    // The kinds QtWebEngine stores per origin, Kite's own session decision for
    // keeping the screen on (Wake Lock), Web MIDI, and what the site was told
    // when it asked to open links of a kind (mailto:…). Camera, microphone and
    // screen sharing are asked for every time. None for a page that is no site's.
    function sitePermissions() {
        const m = isExtensionPage ? null : url.match(/^https?:\/\/[^/?#]+/i)
        if (!m) return []
        const P = WebEnginePermission.PermissionType
        const kinds = [
            {type: P.Geolocation, name: "Location", icon: "mark-location", what: "geolocation"},
            {type: P.Notifications, name: "Notifications", icon: "notifications", what: "notifications"},
            {type: P.ClipboardReadWrite, name: "Clipboard", icon: "edit-paste"},
            {type: P.LocalFontsAccess, name: "Local fonts", icon: "preferences-desktop-font"},
        ]
        // (QtWebEngine's answers, kept in its profile: none while it isn't started.)
        // (Location and notifications are kept by Kite, for both engines; what QtWebEngine
        // was answered before that counts where Kite has no answer.)
        const site = Browser.hostOf(url)
        const list = kinds.filter(k => k.what || web.profile).map(k => ({name: k.name, icon: k.icon, what: k.what, site: site, perm: web.profile ? web.profile.queryPermission(m[0], k.type) : null}))
        list.push({name: "Keep screen on", icon: "video-display", wakeLock: true, key: (window.privateMode ? "private:" : "") + site})
        list.push({name: "MIDI devices", icon: "audio-midi", midi: true, sysex: false, site: site})
        list.push({name: "Full control of MIDI devices", icon: "audio-midi", midi: true, sysex: true, site: site})
        list.push({name: "Autoplay", icon: "media-playback-start", what: "autoplay", site: site,
            choices: ["Like other sites", "Allow sound and video", "Block sound", "Block sound and video"]})
        const handlers = window.privateMode ? {} : JSON.parse(Browser.siteSettings(site)).handlers || {}
        for (const scheme of Object.keys(handlers).sort()) list.push({name: "Open all " + scheme + ": links", icon: "insert-link", handler: true, scheme: scheme, url: handlers[scheme].url})
        return list
    }
    // 0 = ask, 1 = allow, 2 = block
    function permissionState(p) {
        if (p.wakeLock) { const d = app.wakeLockSites[p.key]; return d === undefined ? 0 : d ? 1 : 2 }
        if (p.midi) return midiChoice(p.site, p.sysex)
        if (p.handler) { const h = (JSON.parse(Browser.siteSettings(Browser.hostOf(p.url))).handlers || {})[p.scheme]; return h ? h.decision : 0 }
        const kept = p.what ? Browser.siteAnswer(p.site, p.what, window.privateMode) : 0
        if (kept || !p.perm) return kept
        const S = WebEnginePermission.State
        return p.perm.state === S.Granted ? 1 : p.perm.state === S.Denied ? 2 : 0
    }
    function setPermissionState(p, i) {
        if (p.wakeLock) { if (i === 0) app.forgetWakeLock(p.key); else app.rememberWakeLock(p.key, i === 1); return }
        if (p.midi) { setMidiChoice(p.site, p.sysex, i); return }
        if (p.handler) { answerLinkHandler(p.scheme, p.url, i); return }
        if (p.what) Browser.keepSiteAnswer(p.site, p.what, window.privateMode, i)
        if (p.what === "autoplay") app.siteSettingsEdited(p.site)
        if (!p.perm) return
        if (i === 1) p.perm.grant(); else if (i === 2) p.perm.deny(); else p.perm.reset()
    }
    // Whether it is worth a line in the site's popup (LocationBar), and what there is to say.
    function permissionShown(p) { return p.what === "autoplay" ? permissionState(p) !== 0 || permissionNote(p) !== "" : permissionState(p) === 1 || permissionInUse(p) }
    function permissionNote(p) {
        if (p.what === "autoplay") return shownByKweb && view.autoplayBlocked === true ? "Blocked here" : ""
        return permissionInUse(p) ? "In use" : ""
    }
    // Whether the page makes use of it right now, as far as Kite is the one to know.
    function permissionInUse(p) {
        if (p.wakeLock) return wakeLockHeld
        if (p.midi) return midiSite !== "" && (!p.sysex || midiSysex)
        if (p.what === "geolocation") return shownByKweb && view.locating === true
        return false
    }

    // Where the user is, notifications: a page of kweb's asks (only one the user has not
    // answered before: the engine knows those, kwebview.rs `site_permission`). `answer` takes
    // whether it may, once the answer is kept, which is where the engine looks from then on.
    function requestSiteAnswer(what, answer) {
        const u = pageUrl(), site = Browser.hostOf(u)
        if (site === "" || !secureHere()) { answer(false); return }
        // (What QtWebEngine was answered, when it was asked.)
        if (web.profile) {
            const P = WebEnginePermission.PermissionType, S = WebEnginePermission.State
            const before = web.profile.queryPermission(originOf(u), what === "geolocation" ? P.Geolocation : P.Notifications).state
            if (before === S.Granted || before === S.Denied) {
                Browser.keepSiteAnswer(site, what, window.privateMode, before === S.Granted ? 1 : 2)
                answer(before === S.Granted)
                return
            }
        }
        const open = pendingPermissions.find(p => p.siteAnswer === what)
        if (open) { open.answers.push(answer); return }
        if (pendingPermissions.length >= 4) { answer(false); return }
        const entry = {origin: promptOrigin(originOf(u)), siteAnswer: what, answers: [answer]}
        const settle = granted => { Browser.keepSiteAnswer(site, what, window.privateMode, granted ? 1 : 2); entry.answers.forEach(a => a(granted)) }
        entry.permission = {permissionType: what, grant: () => settle(true), deny: () => settle(false)}
        pendingPermissions = pendingPermissions.concat([entry])
    }

    // The camera and the microphone, for a page of kweb's: asked about for each page anew, and
    // not kept, as QtWebEngine's are. The engine says when a question is no longer open
    // (`withdrawCapture`): it may come before the news that its page is loading.
    function requestCapture(id, what, answer) {
        const open = pendingPermissions.find(p => p.capture === what)
        if (open) { open.answers.push(answer); open.ids.push(id); return }
        if (pendingPermissions.length >= 4) { answer(false); return }
        const answers = [answer], settle = granted => answers.forEach(a => a(granted))
        pendingPermissions = pendingPermissions.concat([{origin: promptOrigin(originOf(pageUrl())), capture: what, ids: [id], answers,
            permission: {permissionType: what, grant: () => settle(true), deny: () => settle(false)}}])
    }
    function withdrawCapture(id) {
        const open = pendingPermissions.find(p => p.capture && p.ids.includes(id))
        if (!open) return
        const at = open.ids.indexOf(id)
        open.ids.splice(at, 1)
        open.answers.splice(at, 1)
        if (open.ids.length === 0) pendingPermissions = pendingPermissions.filter(p => p !== open)
    }
    // What the page has open now ("camera", "microphone", "both", "").
    readonly property string capturing: shownByKweb && view.capturing ? view.capturing : ""
    onCapturingChanged: window.setTabProperty(tabId, "capturing", capturing)
    readonly property string capturingText: ({camera: "the camera", microphone: "the microphone", both: "the camera and the microphone"})[capturing] || ""

    // Screen Wake Lock (crates/kite/src/js/wakelock.js): prompt in the
    // permission bar, remember the answer per site for the session, keep the
    // screen on while the page holds a lock.
    property bool wakeLockHeld: false
    function setWakeLock(on) {
        if (on === wakeLockHeld) return
        wakeLockHeld = on
        Browser.setWakeLock(tabId, on, window.privateMode ? "" : Browser.hostOf(pageUrl()))
    }
    // (kweb says by itself when the page has one and when no longer: `setWakeLock`. Who asks
    // is a number of its bridge's, or a function that takes the answer.)
    function answerWakeLock(ids, granted) {
        if (granted && !shownByKweb) setWakeLock(true)
        for (const id of ids) { if (typeof id === "function") id(granted); else bridge.wakeLockAnswer(id, granted) }
    }
    function requestWakeLock(id) {
        if (!secureHere()) { answerWakeLock([id], false); return }
        const site = Browser.hostOf(pageUrl()) || pageUrl()
        const key = (window.privateMode ? "private:" : "") + site
        const decided = app.wakeLockSites[key]
        if (decided !== undefined) { answerWakeLock([id], decided); return }
        const open = pendingPermissions.find(p => p.wakeLock)
        if (open) { open.ids.push(id); return }
        const entry = {origin: site, wakeLock: true, ids: [id]}
        entry.permission = {
            permissionType: "wakeLock",
            grant: () => { app.rememberWakeLock(key, true); answerWakeLock(entry.ids, true) },
            deny: () => { app.rememberWakeLock(key, false); answerWakeLock(entry.ids, false) },
        }
        pendingPermissions = pendingPermissions.concat([entry])
    }

    // ---- Pointer lock (js/pointerlock.js and its relay, cpp/pointerlock.cpp) ----
    // A page (or one of its frames) asks on a click; Kite has the compositor hold
    // the pointer and passes on how the mouse moves. It lets go on Esc, when the
    // window loses focus, the tab is hidden or the page goes elsewhere.
    property var plFrame: null      // the frame holding (or asking for) the lock
    property string plFrameId: ""   // its relay's id
    property int plRequest: 0       // the request being answered
    property bool plLocked: false
    property bool plQuiet: false    // the lock ends by the page's asking for another, which it knows of
    function plDown(frame, m, a) {
        if (!frame || !frame.isValid) return
        // (Qt's frames don't run it without a callback.)
        frame.runJavaScript("globalThis.__kitePlDown && __kitePlDown(" + JSON.stringify(m) + ", " + JSON.stringify(a) + ")", 1, () => {})
    }
    // A frame by the id its relay chose (the top one too).
    function withPlFrame(id, then) {
        if (!web.mainFrame || unloaded) return
        if (plFrame && plFrame.isValid && plFrameId === id) { then(plFrame); return }
        for (const f of [web.mainFrame].concat(allFrames(web.mainFrame, []))) {
            const frame = f
            frame.runJavaScript("globalThis.__kitePlId", 1, r => { if (r === id) then(frame) })
        }
    }
    function pointerLockMessage(text) {
        let msg
        try { msg = JSON.parse(text) } catch (e) { return }
        if (msg.m === "unlock") {
            if (PointerLock.owner === wt && plFrameId === msg.f) PointerLock.unlock()
            return
        }
        if (msg.m !== "lock" || !msg.a || typeof msg.a.id !== "number") return
        withPlFrame(msg.f, frame => {
            // (A page that holds it asks again, with another option or from another frame.)
            const before = plLocked ? plFrame : null
            plQuiet = true
            const why = askPointerLock(!!msg.a.unadjusted)
            plQuiet = false
            if (before && !plLocked && (why || before !== frame)) plDown(before, "lost", {})
            if (why) { plDown(frame, "answer", {id: msg.a.id, error: why}); return }
            plFrame = frame
            plFrameId = msg.f
            plRequest = msg.a.id
            plLocked = false
        })
    }
    // "" when it was asked for (onLocked or onUnlocked follows), else why not.
    function askPointerLock(unadjusted) {
        if (!app.setting("web.pointerLock")) return "Locking the mouse pointer is turned off in Kite's settings."
        if (!visible || !window.active) return "The page isn't shown in the active window."
        // (Ends a lock held before, which is told it's lost.)
        return PointerLock.lock(window, wt, unadjusted)
    }
    function releasePointerLock() { if (PointerLock.owner === wt) PointerLock.unlock() }
    Connections {
        target: PointerLock
        function onLocked(owner) {
            if (owner !== wt) return
            wt.plLocked = true
            if (wt.shownByKweb) wt.view.pointerHeld()
            else wt.plDown(wt.plFrame, "answer", {id: wt.plRequest, error: ""})
            wt.window.toast("Press Esc to get the mouse pointer back", "input-mouse", 3000)
        }
        function onUnlocked(owner, why) {
            if (owner !== wt) return
            if (wt.plQuiet) {}
            else if (wt.shownByKweb) wt.view.pointerFree(why || "The pointer lock request was cancelled.")
            else {
                if (!wt.plLocked) wt.plDown(wt.plFrame, "answer", {id: wt.plRequest, error: why || "The pointer lock request was cancelled."})
                // (Also of the lock it had before that request.)
                wt.plDown(wt.plFrame, "lost", {})
            }
            wt.plFrame = null
            wt.plFrameId = ""
            wt.plLocked = false
        }
        function onMoved(dx, dy) {
            if (PointerLock.owner !== wt || !wt.plLocked) return
            if (wt.shownByKweb) { const by = wt.view.zoomFactor || 1; wt.view.pointerMoved(dx / by, dy / by); return }
            if (!wt.plFrame || !wt.plFrame.isValid) { PointerLock.unlock(); return }
            // (In the page's CSS pixels.)
            const zoom = web.zoomFactor || 1
            wt.plDown(wt.plFrame, "move", [dx / zoom, dy / zoom])
        }
    }

    // ---- Web MIDI (crates/kite/src/js/webmidi.js, kite_core::midi) ----
    // What Kite says to the page: through the bridge to js/webmidi.js for QtWebEngine's pages;
    // to kweb's own Web MIDI in Kite's world of the page (servo-script dom/midi).
    function midiToPage(name, json) {
        if (shownByKweb) view.runJavaScript("__kwebMidi(" + JSON.stringify(name) + ", " + JSON.stringify(json) + ")", 1, () => {})
        else bridge.midiToPage(name, json)
    }
    property string midiSite: ""       // whose session this tab has
    property bool midiSysex: false
    property var midiPorts: []
    // (A kweb tab's page is its view's: `web` is QtWebEngine's.)
    function midiSiteNow() { const u = shownByKweb ? pageUrl() : shownUrl(); return Browser.hostOf(u) || u }
    // MIDI and wake locks are for secure pages only. The page's own script checks
    // too, but a page can skip that; and as answers are kept per host, an http page
    // would otherwise get what was allowed for the https site of the same name.
    function secureHere() {
        const u = pageUrl()
        return /^(https|file):/i.test(u) || /^http:\/\/(localhost|127\.\d+\.\d+\.\d+|\[::1\])(:\d+)?(\/|$)/i.test(u)
    }
    // 0 = ask, 1 = allow, 2 = block; of plain access, or with SysEx too.
    function midiChoice(site, sysex) {
        const s = window.privateMode ? (app.midiPrivateSites[site] || {}) : JSON.parse(Browser.siteSettings(site))
        if (sysex) return s.midi === 2 ? 2 : (s.midi_sysex || 0)
        if (s.midi_sysex === 1) return 1
        return s.midi || 0
    }
    function setMidiChoice(site, sysex, value) {
        if (window.privateMode) app.rememberMidi(site, sysex ? "midi_sysex" : "midi", value)
        else Browser.setSiteSetting(site, sysex ? "midiSysex" : "midi", value)
        app.midiChoiceChanged(site)
    }
    function recheckMidi(site) { if (site === midiSite && midiChoice(site, midiSysex) !== 1) stopMidi() }
    function stopMidi() {
        if (midiSite === "") return
        Browser.midiStop(tabId)
        midiSite = ""
        midiSysex = false
        midiPorts = []
        midiToPage("kite-midi-event", JSON.stringify({event: "ports", ports: []}))
    }
    // A session is for one site. Moving within it, as in a single-page app, doesn't end it.
    function leftForMidi(url) {
        if (pendingPermissions.some(p => p.midi)) pendingPermissions = pendingPermissions.filter(p => !p.midi)
        if (midiSite !== "" && (Browser.hostOf(url) || url) !== midiSite) stopMidi()
    }
    // (`site`: who asked. The page of another one is told nothing, and gets nothing.)
    function answerMidi(site, requests, granted) {
        if (site !== midiSiteNow()) return
        if (!granted) {
            for (const r of requests) midiToPage("kite-midi-answer", JSON.stringify({id: r.id, granted: false}))
            return
        }
        const sysex = requests.some(r => r.sysex)
        if (midiSite === "") {
            const ports = Browser.midiStart(tabId, site, sysex)
            if (ports === "") {
                for (const r of requests) midiToPage("kite-midi-answer", JSON.stringify({id: r.id, granted: true, error: "MIDI devices aren't available on this system"}))
                return
            }
            midiPorts = JSON.parse(ports)
            midiSite = site
            midiSysex = sysex
        } else if (sysex && !midiSysex) {
            Browser.midiCommand(tabId, JSON.stringify({op: "allowSysex"}))
            midiSysex = true
        }
        for (const r of requests) midiToPage("kite-midi-answer", JSON.stringify({id: r.id, granted: true, ports: midiPorts}))
    }
    function requestMidi(json) {
        let r
        try { r = JSON.parse(json) } catch (e) { return }
        if (!Number.isInteger(r.id)) return
        const sysex = r.sysex === true
        const request = {id: r.id, sysex: sysex}
        const site = midiSiteNow()
        if (!secureHere()) { answerMidi(site, [request], false); return }
        const choice = midiChoice(site, sysex)
        if (choice !== 0) { answerMidi(site, [request], choice === 1); return }
        const open = pendingPermissions.find(p => p.midi && p.sysex === sysex && p.origin === site)
        if (open) { open.requests.push(request); return }
        const entry = {origin: site, midi: true, sysex: sysex, requests: [request]}
        entry.permission = {
            permissionType: sysex ? "midiSysex" : "midi",
            grant: () => { setMidiChoice(site, sysex, 1); answerMidi(site, entry.requests, true) },
            deny: () => { setMidiChoice(site, sysex, 2); answerMidi(site, entry.requests, false) },
        }
        pendingPermissions = pendingPermissions.concat([entry])
    }
    function queryMidi(json) {
        let r
        try { r = JSON.parse(json) } catch (e) { return }
        if (!Number.isInteger(r.id)) return
        midiToPage("kite-midi-state", JSON.stringify({id: r.id, state: secureHere() ? ["prompt", "granted", "denied"][midiChoice(midiSiteNow(), r.sysex === true)] : "denied"}))
    }
    function midiOp(json) {
        if (midiSite === "") return
        // (It got here from a page of the site the session is for, or it ends.)
        if (midiSiteNow() !== midiSite || !secureHere()) { stopMidi(); return }
        let r
        try { r = JSON.parse(json) } catch (e) { return }
        if (r.op === "stop") stopMidi()
        // SysEx permission is only ever given above.
        else if (r.op === "open" || r.op === "close" || r.op === "send") Browser.midiCommand(tabId, json)
    }
    // Taken back while in use: it ends now, not at the next visit, in every tab of the site.
    Connections {
        target: wt.app
        enabled: wt.midiSite !== ""
        function onMidiChoiceChanged(site) { wt.recheckMidi(site) }
        function onSiteSettingsEdited(site) { wt.recheckMidi(site) }
    }
    Connections {
        target: Browser
        enabled: wt.midiSite !== ""
        function onMidiEvent(tab, json) {
            if (tab !== wt.tabId || wt.midiSite === "") return
            const e = JSON.parse(json)
            if (e.event === "ports") wt.midiPorts = e.ports
            midiToPage("kite-midi-event", json)
        }
    }

    // (For KwebPage, whose pages reach the extensions through the same bridge.)
    readonly property alias extBridge: bridge
    WebChannel { id: channel; registeredObjects: [bridge.channel] }
    ExtBridge {
        id: bridge
        viewKey: "tab:" + wt.tabId; tabId: wt.tabId; windowId: wt.window.windowId; viewKind: "tab"
        onCalled: (token, ctx, method, args, callId) => Extensions.call(viewKey, tabId, windowId, ExtCall.documentOf(web), token, ctx, method, args, callId)
        inPrivate: wt.window.privateMode
        onPasswordFormSubmitted: json => {
            const r = JSON.parse(Passwords.formSubmitted(wt.shownUrl(), wt.window.privateMode, json))
            if (r) wt.savePrompt = r
        }
        onAutofillFocused: json => wt.showAutofill(bridge, JSON.parse(json))
        onAutofillBlurred: wt.closeAutofill()
        onAutofillKeyPressed: key => wt.autofillKey(key)
        onAutofillSubmitted: json => {
            const r = JSON.parse(FormFill.formSubmitted(wt.shownUrl(), wt.window.privateMode, json))
            if (r) wt.addressPrompt = r
        }
        onWakeLockRequested: id => wt.requestWakeLock(id)
        onWakeLockReleased: wt.setWakeLock(false)
        onMidiRequested: json => wt.requestMidi(json)
        onMidiQueried: json => wt.queryMidi(json)
        onMidiOpRequested: json => wt.midiOp(json)
        onFormEdited: dirty => wt.formDirty = dirty
        onLoginFormDetected: emptyPassword => {
            wt.loginForm = true
            wt.refreshLogins()
            const own = wt.logins.find(l => l.frameId === undefined)
            if (emptyPassword && own && wt.autofillHere()) wt.fillLogin(own.id)
        }
    }
    Connections { target: Passwords; function onChanged() { wt.refreshLogins() } }

    // Made for a tab when it first needs them, not with every tab. Built up
    // front, the page's menu, these popups, the prompt bars and the pages for
    // a crash or a bad certificate (the Loaders above) were most of what an
    // open tab cost in Kite's own process: about 10 MiB each, for things most
    // tabs never show.
    property var _contextMenu: null
    property var _autofillPopup: null
    property var _authDialog: null
    property var _elementPicker: null
    Component { id: contextMenuComponent; PageContextMenu {} }
    Component { id: authDialogComponent; AuthDialog {} }
    Component { id: elementPickerComponent; ElementPicker {} }
    Component {
        id: autofillComponent
        AutofillPopup {
            id: autofillPopup
            onPickedAddress: id => {
                if (autofillPopup.bridge.fillAddressOf) { autofillPopup.bridge.fillAddressOf(id); return }
                const data = FormFill.fillData((autofillPopup.field && autofillPopup.field.url) || wt.shownUrl(), id)
                if (data !== "null") autofillPopup.bridge.fillAddress(data)
            }
            onPickedPassword: password => autofillPopup.bridge.fillPassword(password)
            onManage: wt.app.showPreferences("browsing")
        }
    }
    function pageContextMenu() {
        if (!_contextMenu) _contextMenu = contextMenuComponent.createObject(wt, {tab: wt})
        return _contextMenu
    }
    // Under a form field, for `fieldBridge` (the page's, or a frame's): shown, or told what was typed.
    function showAutofill(fieldBridge, field) {
        if (!_autofillPopup) _autofillPopup = autofillComponent.createObject(wt, {tab: wt, view: view, bridge: fieldBridge})
        // (The tab's other engine may have shown the page before.)
        if (_autofillPopup.view !== view) { _autofillPopup.close(); _autofillPopup.view = view }
        _autofillPopup.bridge = fieldBridge
        _autofillPopup.show(field)
    }
    function closeAutofill() { if (_autofillPopup) _autofillPopup.close() }
    function autofillKey(key) { if (_autofillPopup) _autofillPopup.key(key) }
    // A site (or proxy) asking for a name and password. Over the tab it is for: asked
    // from a tab in the background, the dialog would come up over whatever page is
    // looked at, as if that one had asked. It waits until its tab is shown.
    property var heldAuth: null
    function askAuthentication(request) {
        if (!shownInPane) {
            if (heldAuth && heldAuth !== request) heldAuth.dialogReject()
            heldAuth = request
            return
        }
        if (!_authDialog) _authDialog = authDialogComponent.createObject(wt, {tab: wt})
        _authDialog.ask(request)
    }
    // The page that needs it goes: the answer is no.
    function dropSignIn() {
        if (heldAuth) { const r = heldAuth; heldAuth = null; r.dialogReject() }
        if (_authDialog && _authDialog.request) { const r = _authDialog.request; authenticationGone(r); r.dialogReject() }
    }
    // Nobody waits for it any more (kweb: the tab has gone elsewhere, or loads again).
    function authenticationGone(request) {
        if (heldAuth === request) heldAuth = null
        if (_authDialog && _authDialog.request === request) { _authDialog.request = null; _authDialog.close() }
    }

    Loader {
        id: devTools
        active: false
        onLoaded: item.settle()
        sourceComponent: Item {
            id: tools
            // Chromium's tools, or Kite's own while kweb shows the tab (kwebTools below).
            readonly property var view: kwebTools.item || qtTools.item
            anchors.fill: parent
            // Where the tab says, which can't be a binding: the loader sets the parent too.
            function settle() { parent = wt.devToolsPlace === "window" ? toolsWindow.contentItem : devToolsHolder }
            // (While they slide out, and should they be asked back in meanwhile.)
            property bool attached: true
            function detach() { attached = false }
            function attach() { attached = true }
            function present() {
                if (wt.devToolsPlace === "window") { toolsWindow.show(); toolsWindow.raise(); toolsWindow.requestActivate() }
                if (kwebTools.item) kwebTools.item.takeFocus()
                else if (qtTools.item) qtTools.item.forceActiveFocus()
            }
            Window {
                id: toolsWindow
                // (Not kept above the browser, as it otherwise would be.)
                transientParent: null
                visible: wt.devToolsPlace === "window"
                width: 1000; height: 700
                minimumWidth: 480; minimumHeight: 300
                title: "Developer Tools — " + wt.title
                onClosing: close => { close.accepted = false; Qt.callLater(wt.closeDevTools) }
            }
            ColumnLayout {
                anchors.fill: parent
                spacing: 0
                QQC2.ToolBar {
                    Layout.fillWidth: true
                    position: QQC2.ToolBar.Header
                    // (Kite's own tools, for a page kweb shows, have these buttons in
                    // the bar of their parts: KwebDevTools.qml.)
                    visible: !kwebTools.item
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label {
                            Layout.fillWidth: true
                            Layout.leftMargin: Kirigami.Units.smallSpacing
                            text: "Developer Tools"
                            elide: Text.ElideRight
                        }
                        Repeater {
                            model: [
                                {place: "right", text: "Dock to Right", icon: "view-split-left-right"},
                                {place: "bottom", text: "Dock to Bottom", icon: "view-split-top-bottom"},
                                {place: "window", text: "Open in a Window", icon: "window-new"},
                            ]
                            delegate: KiteToolButton {
                                required property var modelData
                                icon.name: modelData.icon
                                text: modelData.text
                                display: QQC2.AbstractButton.IconOnly
                                down: wt.devToolsPlace === modelData.place
                                onClicked: wt.setDevToolsPlace(modelData.place)
                                QQC2.ToolTip.text: text
                                QQC2.ToolTip.visible: hovered
                                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            }
                        }
                        KiteToolButton {
                            icon.name: "window-close"
                            text: "Close Developer Tools"
                            display: QQC2.AbstractButton.IconOnly
                            // (In a window of their own, the window's close button does that.)
                            visible: wt.devToolsPlace !== "window"
                            onClicked: wt.closeDevTools()
                            QQC2.ToolTip.text: text
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }
                    }
                }
                // Chromium's tools, made only while QtWebEngine shows the tab (they have
                // nothing to say of a page kweb shows, and making them would start
                // QtWebEngine). Their profile is made first and then kept: made inside the
                // view's binding, it changed what the binding read (a binding loop).
                Connections {
                    target: wt
                    function onShownByKwebChanged() { qtTools.want() }
                }
                Loader {
                    id: qtTools
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: active
                    property var toolsProfile: null
                    function want() {
                        if (!wt.shownByKweb && !toolsProfile)
                            toolsProfile = wt.app.profileFor(wt.window.privateMode, wt.container)
                    }
                    Component.onCompleted: want()
                    active: !wt.shownByKweb && toolsProfile !== null
                    sourceComponent: WebEngineView {
                        // A local file may not read other local files (Chrome's default; Qt's is on).
                        settings.localContentCanAccessFileUrls: false
                        id: toolsView
                        profile: qtTools.toolsProfile
                        inspectedView: tools.attached && !wt.shownByKweb ? web : null
                        backgroundColor: Kirigami.Theme.backgroundColor
                        // Split view: clicking into a tab's tools makes its pane the active one.
                        onActiveFocusChanged: {
                            if (!activeFocus) wt.devToolsLostFocusAt = Date.now()
                            else if (wt.window.split) wt.window.activatePane(wt.pane)
                        }
                        // (Its own close button, beside its tabs.)
                        onWindowCloseRequested: Qt.callLater(wt.closeDevTools)
                        // The view is black until the tools have something to draw, which
                        // would be what slides in.
                        Rectangle {
                            anchors.fill: parent
                            color: Kirigami.Theme.backgroundColor
                            visible: toolsView.loadProgress === 0
                        }
                    }
                }
                // The tools of a page kweb shows: Kite's own (KwebDevTools.qml), in the
                // place of Chromium's for as long as kweb shows the tab. By the file's
                // name: the type is only there in a Kite built with kweb.
                Loader {
                    id: kwebTools
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: item !== null
                    function fit() {
                        if (wt.shownByKweb && !item) setSource("KwebDevTools.qml", {wt: wt})
                        else if (!wt.shownByKweb && item) setSource("")
                    }
                    Component.onCompleted: fit()
                    Connections { target: wt; function onShownByKwebChanged() { kwebTools.fit() } }
                }
            }
        }
    }

    Component {
        id: pageFileDialogComponent
        PageFileDialog {}
    }
}
