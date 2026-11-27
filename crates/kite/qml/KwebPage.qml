import QtQuick
import org.kde.kite

// A tab's page when kweb shows it (Kite's own engine: crates/kweb, cpp/kwebview.h)
// instead of QtWebEngine. WebTab makes one when the tab is to be shown by kweb and
// hands it out as the tab's `view`, so it answers to what the interface asks of a
// WebEngineView. What kweb can't do yet says so instead of failing quietly.
KwebView {
    id: page

    // The WebTab.
    required property var wt
    anchors.fill: parent
    // (`dark` is left alone: told that the user prefers a dark look, Servo turns the
    // text of a page that sets no colours light and leaves its background white.)

    // ---- what a WebEngineView has and kweb doesn't yet ----
    readonly property bool recentlyAudible: false
    property bool audioMuted: false
    // (For what is fetched beside the page, such as Page Info's media: Kite's own profile.)
    readonly property var profile: wt.app.profileFor(false, "")
    readonly property var history: ({backItems: null, forwardItems: null})
    function notYet(what) { wt.window.toast("kweb can't " + what + " yet. Switch this tab to QtWebEngine for it (Ctrl+Shift+P, “engine”).", "dialog-information") }
    function findText(text) { if (text) notYet("find text in a page") }
    function save() { notYet("save pages") }
    function printToPdf() { notYet("print") }
    function goBackOrForward(offset) { if (offset < 0) goBack(); else if (offset > 0) goForward() }
    function fullScreenCancelled() { exitFullScreen() }
    function triggerWebAction(action) {
        switch (action) {
        // (WebEngineView's numbers: that type isn't known in this file.)
        case 0: goBack(); break
        case 1: goForward(); break
        case 3: case 10: reload(); break
        case 4: cut(); break
        case 5: copy(); break
        case 6: paste(); break
        default: notYet("do that")
        }
    }

    // ---- what the page does, for the tab ----
    onUrlChanged: {
        const u = url.toString()
        const host = Browser.hostOf(u)
        if (host !== wt.lastHost) {
            wt.lastHost = host
            wt.applySiteSettings()
        }
        wt.sendUpdate({url: u})
    }
    onTitleChanged: {
        wt.sendUpdate({title: title})
        if (!loading) Browser.updateTitle(url.toString(), title, false)
    }
    onIconChanged: wt.window.setTabProperty(wt.tabId, "icon", icon.toString())
    onLoadStarted: u => {
        wt.loadsStarted++
        wt.crashed = false
        wt.readerAvailable = false
        wt.window.setTabProperty(wt.tabId, "icon", Browser.cachedFavicon(u.toString()))
        wt.sendUpdate({status: "loading", url: u.toString()})
    }
    onLoadFinished: u => {
        Browser.recordVisit(u.toString(), title, false)
        wt.sendUpdate({status: "complete"})
        wt.focusPageAfterLoad()
        wt.window.pageLoaded(wt)
    }
    onLinkHovered: hoveredUrl => wt.hoveredLink = hoveredUrl.toString()
    onCrashedChanged: if (crashed) wt.crashed = true
    // What a page opens is a tab shown by kweb too. One nobody looks at opens its
    // tab in the background, as with QtWebEngine.
    onNewViewRequested: token => wt.window.openTab("", {kwebAdopt: token, background: !wt.shownInPane, index: wt.window.linkTabIndex(wt), openerTabId: wt.tabId, fromLink: true})
    onWindowCloseRequested: wt.close()
    onFullScreenRequested: on => {
        if (on && !wt.shownInPane) { exitFullScreen(); return }
        if (on) wt.window.enterContentFullScreen(wt)
        else wt.window.exitContentFullScreen(true)
    }
    onConsoleMessage: (level, message) => {
        const log = wt.app.pageConsole
        if (level === "error") console.error(log, message)
        else if (level === "warning") console.warn(log, message)
        else console.info(log, message)
    }
}
