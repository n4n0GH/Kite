import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "plaintext.js" as PlainText
import "rowink.js" as RowInk

// Falkon's LocationBar: URL entry with history/bookmark completion and search
// suggestions, security indicator, bookmark star, content-blocker shield and
// extension page actions.
QQC2.TextField {
    id: field
    property var win
    PrivateColors { target: field; active: win.purple; palette: win.purpleColors.field }
    property var tab
    property bool editing: false
    property var completions: []
    property var suggestions: []
    property int selected: -1
    property var bookmark: null
    property var pageActions: win.toolbarActions.filter(a => a.kind === "pageAction")
    readonly property string extName: tab ? Extensions.extensionNameForUrl(tab.url) : ""

    function displayUrl(u) {
        if (!u || u === "about:blank" || win.app.isNewTabUrl(u) || u === "kite:start" || win.app.isStartPage(u)) return ""
        return Browser.shownUrl(String(u))
    }
    // An address longer than the field shows the site's name: a field set from code scrolls to
    // its end, where a page can write anything.
    SiteInView { id: siteInView; field: field; held: field.menuOpen }

    text: editing ? text : (tab ? displayUrl(tab.url) : "")
    placeholderText: "Search with " + win.app.setting("general.searchEngine") + " or enter address"
    leftPadding: securityButton.width + (win.privateMode ? privateIcon.width + Kirigami.Units.smallSpacing : 0) + Kirigami.Units.smallSpacing * 2
    rightPadding: trailing.implicitWidth + Kirigami.Units.smallSpacing * 2
    selectByMouse: true
    inputMethodHints: Qt.ImhUrlCharactersOnly | Qt.ImhNoPredictiveText

    function focusAndSelect() { forceActiveFocus(); selectAll(); editing = true }
    // (Not `text = "? "`: that ended the binding above, and the bar no longer followed the page.)
    function startSearch() { focusAndSelect(); clear(); insert(0, "? ") }

    // A double click selects all of it (of itself the field selects a word), a third one too.
    // (On the release, before the field hears of it: what a middle click pastes is copied then.)
    TapHandler {
        acceptedButtons: Qt.LeftButton
        onDoubleTapped: if (field.win.app.setting("general.doubleClickSelectsAll")) field.focusAndSelect()
    }

    // ---- the right-click menu (LocationBarMenu.qml), in place of the desktop style's ----
    // The style opens its own from a handler on the field, which doesn't hear of a press that
    // something above it took, and from the menu key.
    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.RightButton
        // (A little beside the pointer: no entry is under it then.)
        onPressed: mouse => field.openMenu(mouse.x + 1, mouse.y + 1)
    }
    Keys.onMenuPressed: openMenu(cursorRectangle.right, cursorRectangle.bottom)
    Component { id: menuComponent; LocationBarMenu {} }
    property bool menuOpen: false
    persistentSelection: menuOpen
    function openMenu(x, y) {
        menuOpen = true
        menuComponent.createObject(field, {field: field, selectionStart: selectionStart, selectionEnd: selectionEnd, wasActive: activeFocus}).popup(field, x, y)
    }
    // What is on the clipboard, as if it was typed over what is there and Return pressed.
    // (It's loaded at once: nothing is suggested for it, nor sent anywhere to be.)
    property bool goingAtOnce: false
    function pasteAndGo() {
        if (!canPaste) return
        selectAll()
        goingAtOnce = true
        paste()
        goingAtOnce = false
        go(Browser.withoutScript(text), "")
    }
    function clearAll() {
        editing = true
        popup.close()
        clear()
    }

    function refreshBookmark() { bookmark = tab && tab.url ? JSON.parse(Browser.bookmarkForUrl(tab.url)) : null }
    function refreshShield() { shieldAllowed = !!tab && Browser.adblockAllowed(Browser.hostOf(tab.url)) }
    onTabChanged: {
        refreshBookmark()
        refreshShield()
        // (What was being typed was for the tab before.)
        if (editing) { editing = false; popup.close() }
    }
    Connections { target: field.tab; ignoreUnknownSignals: true; function onUrlChanged() { field.refreshBookmark(); field.refreshShield() } }
    Connections { target: Browser; function onBookmarksChanged() { field.refreshBookmark() } }

    // The page's site, and whether it has settings of its own (Site
    // Settings: zoom, dark mode, cookies, fingerprinting, user agent, CSS, JavaScript).
    readonly property string siteHost: tab && /^https?:/i.test(tab.url) ? Browser.hostOf(tab.url) : ""
    property bool siteHasSettings: false
    function refreshSite() {
        const s = siteHost ? JSON.parse(Browser.siteSettings(siteHost)) : null
        siteHasSettings = !!s && (s.zoom > 0 || s.dark_mode > 0 || s.cookies > 0 || s.fingerprint > 0 || s.user_agent !== "" || s.css !== "" || s.js !== "")
    }
    onSiteHostChanged: refreshSite()
    Connections { target: field.win ? field.win.app : null; ignoreUnknownSignals: true; function onSiteSettingsEdited(host) { if (host === field.siteHost) field.refreshSite() } }

    function toggleBookmark() {
        if (!tab || !tab.url) return
        if (!bookmark) { Browser.addBookmark(tab.url, tab.title, JSON.parse(Browser.bookmarkRoots()).unsorted); refreshBookmark() }
        bookmarkPopup.open()
    }

    // (Not when a menu took the focus, such as the field's own right-click menu: that
    // would drop the selection it is about to copy, and what was typed. The menu gives
    // the focus back when it closes.)
    onActiveFocusChanged: {
        if (!activeFocus && focusReason !== Qt.PopupFocusReason) { editing = false; popup.close(); siteInView.show() }
    }
    // Qt shows the caret for an input method's event (a preedit) as well as for
    // the focus, but hides it only for the focus; it blinks only with the focus.
    // So an event that arrives after the page took the keyboard (IBus or Fcitx
    // through KWin, told late that the bar lost it) leaves a still caret in a
    // bar that isn't being typed in. Hidden again.
    onCursorVisibleChanged: if (cursorVisible && !activeFocus) cursorVisible = false
    onTextEdited: {
        editing = true
        selected = -1
        if (goingAtOnce) return
        const t = text.trim()
        if (t === "") { popup.close(); return }
        completions = JSON.parse(Browser.complete(t, win.privateMode))
        suggestions = []
        askForSuggestions.restart()
        popup.open()
    }
    // Once the typing pauses: each letter is a request to the search engine.
    Timer {
        id: askForSuggestions
        interval: 100
        // (What is typed in a private window stays here.)
        onTriggered: if (field.editing && !field.win.privateMode) Browser.requestSuggestions(field.text.trim())
    }
    Connections {
        target: Browser
        function onSuggestionsReady(q, json) { if (q === field.text.trim()) field.suggestions = JSON.parse(json) }
    }

    readonly property var rows: {
        const t = text.trim()
        const out = []
        if (t !== "") out.push({type: "go", title: t, url: ""})
        for (const c of completions) out.push(c)
        for (const s of suggestions) if (s !== t) out.push({type: "suggestion", title: s, url: ""})
        return out
    }

    function go(input, where) {
        const t = input.trim()
        if (t === "") return
        // Extension omnibox keywords
        const kw = JSON.parse(Extensions.omniboxKeywords(win.privateMode))
        const first = t.split(" ")[0]
        const k = kw.find(x => x.keyword === first)
        if (k && t.length > first.length) {
            Extensions.browserEvent("omniboxInputEntered", JSON.stringify({ext: k.ext, args: [t.substring(first.length + 1), "currentTab"]}))
        } else {
            const url = t.startsWith("? ") ? Browser.searchUrl(win.app.setting("general.searchEngine"), t.substring(2)) : Browser.addressToLoad(t)
            if (!url) return
            if (Browser.isExternalUrl(url)) win.openExternal(url)
            else if (where === "tab") win.openTab(url, {background: false})
            else if (tab) tab.load(url)
        }
        editing = false
        popup.close()
        if (tab) tab.focusPage()
    }

    // What Enter goes to: the row marked in the list, while that is open, else what is typed.
    function chosen() {
        const r = popup.opened && selected >= 0 ? rows[selected] : null
        return r && r.url ? r.url : r && r.type === "suggestion" ? "? " + r.title : text
    }
    onAccepted: go(chosen(), "")
    // (While the list is open Escape is for it, not for the find bar's shortcut.)
    Keys.onShortcutOverride: event => { if (event.key === Qt.Key_Escape && popup.visible) event.accepted = true }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Down && popup.opened) { selected = Math.min(rows.length - 1, selected + 1); event.accepted = true }
        else if (event.key === Qt.Key_Up && popup.opened) { selected = Math.max(-1, selected - 1); event.accepted = true }
        else if (event.key === Qt.Key_Escape) { editing = false; popup.close(); if (tab) tab.focusPage(); event.accepted = true }
        else if (event.key === Qt.Key_V && event.modifiers === (Qt.ControlModifier | Qt.ShiftModifier)) { pasteAndGo(); event.accepted = true }
        else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && (event.modifiers & Qt.AltModifier)) { go(chosen(), "tab"); event.accepted = true }
        else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && (event.modifiers & Qt.ControlModifier)) {
            // Ctrl+Enter: add www. and .com like Falkon
            const t = chosen().trim()
            go(t !== text.trim() || t.includes(".") ? t : "www." + t + ".com", "")
            event.accepted = true
        }
    }

    // Security / site info indicator
    KiteToolButton {
        id: securityButton
        anchors { left: parent.left; verticalCenter: parent.verticalCenter; leftMargin: 2 }
        height: parent.height - 4; width: height
        padding: 0
        flat: true
        icon.name: !field.tab ? "globe" : field.extName !== "" ? "kite-extension" : field.tab.isSecure ? "security-high" : field.tab.url.startsWith("http:") || field.tab.certPassedOver ? "security-low" : "globe"
        onClicked: siteInfo.open()
        QQC2.ToolTip.text: field.extName !== "" ? PlainText.tipText("Extension (" + field.extName + ")") : field.tab && field.tab.isSecure ? "Connection is secure" : "Connection is not secure"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    // Always there in a private window, whatever the page or tab bar.
    Kirigami.Icon {
        id: privateIcon
        visible: field.win.privateMode
        anchors { left: securityButton.right; leftMargin: Kirigami.Units.smallSpacing; verticalCenter: parent.verticalCenter }
        width: Kirigami.Units.iconSizes.smallMedium
        height: width
        source: "view-private"
        Accessible.name: "Private window"
        HoverHandler { id: privateHover }
        QQC2.ToolTip.text: "Private window: pages stay out of your history"
        QQC2.ToolTip.visible: privateHover.hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    property bool shieldAllowed: false
    // The content blocker is turned off, or on again, for the tab's site.
    function allowHere(allow) {
        Browser.adblockAllow(Browser.hostOf(tab.url), allow)
        refreshShield()
        tab.view.reload()
    }
    RowLayout {
        id: trailing
        anchors { right: parent.right; verticalCenter: parent.verticalCenter; rightMargin: 2 }
        spacing: 0
        height: parent.height - 4
        Repeater {
            model: field.pageActions
            delegate: KiteToolButton {
                required property var modelData
                Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
                padding: 2
                icon.source: modelData.icon || ""
                icon.name: modelData.icon ? "" : "kite-extension"
                picture: !!modelData.icon
                onClicked: modelData.popup ? field.win.openPageActionPopup(modelData, this) : Extensions.actionClicked(modelData.ext, "pageAction", field.tab.tabId)
                // (Its title may be any text, a page's too: never markup.)
                Accessible.name: modelData.title || ""
                QQC2.ToolTip.text: PlainText.tipText(modelData.title || ""); QQC2.ToolTip.visible: hovered
            }
        }
        // Plugins' buttons (BrowserWindow.pluginLocationButtons).
        Repeater {
            model: field.editing ? [] : field.win.pluginLocationButtons
            delegate: KiteToolButton {
                id: pluginButton
                required property var modelData
                Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
                padding: 2
                icon.name: modelData.icon || "kite-extension"
                // (`text` and `highlighted` can be functions, for what changes while it's shown.)
                readonly property string label: typeof modelData.text === "function" ? modelData.text() : modelData.text || ""
                readonly property bool lit: typeof modelData.highlighted === "function" ? modelData.highlighted() : !!modelData.highlighted
                iconTint: lit ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
                onClicked: modelData.run(pluginButton)
                Accessible.name: label
                QQC2.ToolTip.text: PlainText.tipText(label); QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
        // Reader view, for pages that look like articles (and to leave it).
        KiteToolButton {
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: field.win.app.readerViewAvailable && field.tab && (field.tab.readerAvailable || field.tab.isReader) && !field.editing
            icon.name: "view-readermode"
            iconTint: field.tab && field.tab.isReader ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
            onClicked: field.win.runAction("reader-view.toggle")
            QQC2.ToolTip.text: (field.tab && field.tab.isReader ? "Close reader view" : "Reader view")
                + " (" + field.win.app.shortcutKeys("reader-view.toggle").map(k => Browser.keySequenceDisplay(k)).join(", ") + ")"
            QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        // Picture-in-picture, for pages with a video (Main.qml startPip).
        KiteToolButton {
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: field.win.app.pipAvailable && field.tab && (field.tab.hasVideo || field.tab.inPip) && !field.editing
            icon.name: field.tab && field.tab.inPip ? "kite-pip-exit" : "kite-pip"
            // (The small window is often the active one, and this window's highlight then pale.)
            iconTint: field.tab && field.tab.inPip ? RowInk.ink(Kirigami.Theme.highlightColor, Kirigami.Theme.backgroundColor, [Kirigami.Theme.textColor], RowInk.ENOUGH_GRAPHICS) : Kirigami.Theme.textColor
            onClicked: field.win.app.startPip(field.tab)
            QQC2.ToolTip.text: (field.tab && field.tab.inPip ? "Back from picture-in-picture" : "Picture-in-picture")
                + " (" + field.win.app.shortcutKeys("pip.toggle").map(k => Browser.keySequenceDisplay(k)).join(", ") + ")"
            QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        // The camera or the microphone is open for the page: for as long as that is so.
        KiteToolButton {
            id: capturingButton
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: !!field.tab && field.tab.capturing !== ""
            icon.name: field.tab && field.tab.capturing === "microphone" ? "audio-input-microphone" : "camera-web"
            iconTint: Kirigami.Theme.negativeTextColor
            onClicked: capturingMenu.popup(capturingButton, 0, capturingButton.height)
            QQC2.ToolTip.text: field.tab ? "This page is using " + field.tab.capturingText : ""
            QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            QQC2.Menu {
                id: capturingMenu
                QQC2.MenuItem {
                    text: field.tab ? "Stop Using " + field.tab.capturingText.replace(/\b(c|m)/g, l => l.toUpperCase()) : ""
                    icon.name: "media-playback-stop"
                    onTriggered: field.tab.view.stopCapturing()
                }
            }
        }
        KiteToolButton {
            id: keyButton
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: field.tab && (field.tab.loginForm || field.tab.frameLoginForm) && (field.tab.logins.length > 0 || Passwords.locked)
            icon.name: Passwords.locked ? "object-locked" : "dialog-password"
            onClicked: keyMenu.popup(keyButton, 0, keyButton.height)
            QQC2.ToolTip.text: Passwords.locked ? "Saved logins are locked" : "Saved logins for this site"; QQC2.ToolTip.visible: hovered
            QQC2.Menu {
                id: keyMenu
                Instantiator {
                    model: field.tab ? field.tab.logins : []
                    delegate: QQC2.MenuItem {
                        required property var modelData
                        // (From a frame of another site: which one it is for.)
                        text: PlainText.menuText((modelData.username || "(no username)") + (modelData.frameHost ? " — " + modelData.frameHost : ""))
                        icon.name: "user-identity"
                        onTriggered: field.tab.fillLogin(modelData.id, modelData.frameId)
                    }
                    onObjectAdded: (i, o) => keyMenu.insertItem(i, o)
                    onObjectRemoved: (i, o) => keyMenu.removeItem(o)
                }
                QQC2.MenuItem {
                    visible: Passwords.locked
                    height: visible ? implicitHeight : 0
                    text: "Unlock Saved Logins…"; icon.name: "object-unlocked"
                    onTriggered: field.win.app.unlockPasswords(ok => { if (ok) field.tab.refreshLogins() })
                }
                QQC2.MenuSeparator {}
                QQC2.MenuItem { text: "Manage Passwords…"; icon.name: "configure"; onTriggered: field.win.app.showPreferences("passwords") }
            }
        }
        KiteToolButton {
            id: shieldButton
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            // Content-blocking extensions (uBlock Origin, ...) have their own button.
            visible: field.tab && field.tab.url.startsWith("http") && Browser.contentBlocker(field.win.privateMode) === ""
            // (Not a lock: that's the connection's, beside the address.) In the red of
            // Breeze's quit icon (its ColorScheme-NegativeText) once something was blocked
            // on the site, as the text otherwise, and dimmed with blocking off there.
            icon.name: "cards-block-symbolic"
            iconTint: field.shieldAllowed ? Kirigami.Theme.disabledTextColor : blockedHere > 0 ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
            property int blockedHere: 0
            function countBlocked() { blockedHere = field.tab ? Browser.adblockBlockedOn(Browser.hostOf(field.tab.url), field.win.privateMode) : 0 }
            // (Requests are blocked as the page goes on loading, and long after.)
            Timer { interval: 1000; repeat: true; triggeredOnStart: true; running: shieldButton.visible && field.win.active; onTriggered: shieldButton.countBlocked() }
            Connections { target: field; function onTabChanged() { shieldButton.countBlocked() } }
            onClicked: shieldMenu.popup()
            QQC2.ToolTip.text: "Content blocker"; QQC2.ToolTip.visible: hovered
            QQC2.Menu {
                id: shieldMenu
                QQC2.MenuItem {
                    text: (shieldButton.blockedHere === 1 ? "1 request" : shieldButton.blockedHere + " requests") + " blocked on this site…"
                    icon.name: "view-list-details"
                    onTriggered: field.win.app.showBlockedRequests(Browser.hostOf(field.tab.url), field.win.privateMode)
                }
                QQC2.MenuItem {
                    text: field.shieldAllowed ? "Enable blocking on this site" : "Disable blocking on this site"
                    onTriggered: field.allowHere(!field.shieldAllowed)
                }
                QQC2.MenuItem { text: "Content Blocker Settings…"; onTriggered: field.win.app.showPreferences("adblock") }
            }
        }
        QQC2.Label {
            // (Shown when it's not the default zoom, Settings → Appearance.)
            visible: field.tab && Math.abs(field.tab.view.zoomFactor * 100 - field.win.app.setting("appearance.defaultZoom")) > 0.5
            text: field.tab ? Math.round(field.tab.view.zoomFactor * 100) + "%" : ""
            font: Kirigami.Theme.smallFont
            TapHandler { onTapped: field.tab.resetZoom() }
        }
        QQC2.Label {
            // The page is shown by Kite's own engine instead of QtWebEngine. A click switches back.
            visible: !!field.tab && field.tab.shownByKweb
            text: "kweb"
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.positiveTextColor
            TapHandler { onTapped: field.tab.switchEngine() }
            HoverHandler { id: kwebHover }
            QQC2.ToolTip.text: "Shown by kweb, Kite's own engine (experimental). Click to show this tab with QtWebEngine."
            QQC2.ToolTip.visible: kwebHover.hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        // Site Settings of this site (adds them if it has none yet).
        KiteToolButton {
            id: siteSettingsButton
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: field.siteHost !== "" && !field.editing
            // Breeze's "configure" toggles, shipped with Kite (icons/) as a
            // plain shape painted in the colour below: highlighted like the
            // bookmark star while the site has settings.
            // (Drawn at the toolbar icon size, like the star beside it, not
            // stretched to the button.)
            contentItem: Item {
                Kirigami.Icon {
                    anchors.centerIn: parent
                    width: Kirigami.Units.iconSizes.smallMedium
                    height: width
                    source: Qt.resolvedUrl("../icons/site-settings.svg")
                    isMask: true
                    color: siteSettingsButton.inkFor(field.siteHasSettings ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor)
                }
            }
            onClicked: field.win.app.showSiteSettings(field.siteHost)
            QQC2.ToolTip.text: (field.siteHasSettings ? "Edit settings for " : "Add settings for ") + field.siteHost; QQC2.ToolTip.visible: hovered
        }
        KiteToolButton {
            Layout.preferredHeight: trailing.height; Layout.preferredWidth: trailing.height
            padding: 2
            visible: field.tab && field.tab.url !== "" && !field.editing
            icon.name: field.bookmark ? "bookmarks-bookmarked" : "bookmark-new"
            iconTint: field.bookmark ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
            onClicked: field.toggleBookmark()
            QQC2.ToolTip.text: field.bookmark ? "Edit this bookmark (Ctrl+D)" : "Bookmark this page (Ctrl+D)"; QQC2.ToolTip.visible: hovered
        }
    }

    // Loading progress along the bottom edge
    Rectangle {
        anchors { left: parent.left; bottom: parent.bottom; margins: 1 }
        height: 2
        width: field.tab && field.tab.loading ? (parent.width - 2) * field.tab.view.loadProgress / 100 : 0
        color: Kirigami.Theme.highlightColor
        visible: width > 0
    }

    QQC2.Popup {
        id: popup
        y: field.height
        width: field.width
        padding: 1
        focus: false
        // (Escape is the field's, above. With CloseOnEscape Qt would keep all of the window's
        // shortcuts, such as Ctrl+T, from working for as long as the list is there.)
        closePolicy: QQC2.Popup.CloseOnPressOutsideParent
        contentItem: ListView {
            implicitHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 22)
            model: field.rows
            clip: true
            currentIndex: field.selected
            delegate: QQC2.ItemDelegate {
                id: row
                required property var modelData
                required property int index
                width: ListView.view.width
                highlighted: index === field.selected
                // Text and icons that read on the selection colour or the hover
                // tint the style paints under the row (see rowink.js).
                readonly property color ink: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.textColor, highlighted || down, hovered)
                readonly property color linkInk: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.linkColor, highlighted || down, hovered)
                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing
                    Kirigami.Icon {
                        Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Layout.preferredWidth
                        source: modelData.type === "bookmark" ? "bookmarks" : modelData.type === "history" ? "document-open-recent" : "search"
                        color: row.ink
                        selected: row.highlighted || row.down
                    }
                    // The address first: it's what's being typed.
                    QQC2.Label {
                        text: modelData.url ? Browser.displayUrl(modelData.url) : modelData.type === "go" ? Browser.isExternalUrl(modelData.title) && modelData.title.includes("://") ? "Open " + modelData.title + " in another app" : (Browser.resolveInput(modelData.title).startsWith("http") && !modelData.title.includes(" ") && modelData.title.includes(".") ? "Go to " + modelData.title : "Search for “" + modelData.title + "”")
                            : modelData.title
                        textFormat: Text.PlainText
                        color: modelData.url ? row.linkInk : row.ink
                        elide: modelData.url ? Text.ElideMiddle : Text.ElideRight
                        // Takes the rest of the row unless a title follows it (which
                        // then does). With nothing able to grow, the layout would
                        // spread the spare width over the cells and shift the
                        // text differently in each row.
                        Layout.fillWidth: !titleLabel.visible
                        Layout.maximumWidth: titleLabel.visible ? field.width * 0.6 : -1
                    }
                    QQC2.Label {
                        id: titleLabel
                        visible: modelData.url !== "" && !!modelData.title
                        text: "— " + modelData.title
                        textFormat: Text.PlainText
                        color: row.ink
                        opacity: 0.7
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                onClicked: {
                    if (modelData.url) field.go(modelData.url, "")
                    else if (modelData.type === "suggestion") field.go("? " + modelData.title, "")
                    else field.go(modelData.title, "")
                }
            }
        }
    }

    QQC2.Popup {
        id: bookmarkPopup
        x: field.width - width
        y: field.height
        width: Kirigami.Units.gridUnit * 20
        // The one it was opened for: the tab may go elsewhere meanwhile.
        property var of: null
        onOpened: {
            of = field.bookmark
            nameField.text = of ? of.title : ""
            folders.model = JSON.parse(Browser.bookmarkFolders())
            folders.currentIndex = Math.max(0, folders.model.findIndex(f => f.id === (of ? of.parent : "")))
            nameField.forceActiveFocus()
        }
        contentItem: ColumnLayout {
            Kirigami.Heading { level: 4; text: "Edit Bookmark" }
            Kirigami.FormLayout {
                Layout.fillWidth: true
                QQC2.TextField { id: nameField; Kirigami.FormData.label: "Name:"; Layout.fillWidth: true }
                QQC2.ComboBox {
                    id: folders
                    Kirigami.FormData.label: "Folder:"
                    Layout.fillWidth: true
                    textRole: "title"
                    // ListView.view is null for rows the ComboBox creates to measure them.
                    delegate: QQC2.ItemDelegate { required property var modelData; width: ListView.view ? ListView.view.width : implicitWidth; text: PlainText.plain("    ".repeat(modelData.depth) + modelData.title) }
                }
            }
            RowLayout {
                QQC2.Button { text: "Remove"; icon.name: "edit-delete"; onClicked: { if (bookmarkPopup.of) Browser.removeBookmark(bookmarkPopup.of.id); bookmarkPopup.close() } }
                Item { Layout.fillWidth: true }
                QQC2.Button {
                    text: "Done"; icon.name: "dialog-ok"
                    onClicked: {
                        const b = bookmarkPopup.of, f = folders.model[folders.currentIndex]
                        if (b) {
                            Browser.updateBookmark(b.id, JSON.stringify({title: nameField.text}))
                            if (f && f.id !== b.parent) Browser.moveBookmark(b.id, f.id, -1)
                        }
                        bookmarkPopup.close()
                    }
                }
            }
        }
    }

    QQC2.Popup {
        id: siteInfo
        y: field.height
        width: Kirigami.Units.gridUnit * 20
        property var site: ({})
        // Filled before the popup shows (onOpened runs after it has appeared).
        onAboutToShow: { site = JSON.parse(Browser.siteSettings(Browser.hostOf(field.tab.url))); loadPermissions() }

        // The site's permissions that are allowed or in use right now (all of
        // them, to change: the Page Info window; what they are: WebTab's
        // sitePermissions).
        property var permissions: []
        property bool hasPermissions: false
        function loadPermissions() {
            const t = field.tab
            const all = t ? t.sitePermissions() : []
            hasPermissions = all.length > 0
            permissions = all.filter(p => t.permissionShown(p))
        }
        contentItem: ColumnLayout {
            Kirigami.Heading { level: 4; textFormat: Text.PlainText; text: field.extName !== "" ? field.extName : Browser.hostOf(field.tab ? field.tab.url : ""); elide: Text.ElideRight; Layout.fillWidth: true }
            QQC2.Label {
                Layout.fillWidth: true; wrapMode: Text.Wrap
                text: field.extName !== "" ? "This page is provided by an extension." : field.tab && field.tab.isSecure ? "Your connection to this site is encrypted." : field.tab && field.tab.certPassedOver ? "You went on although this site's certificate is not in order. The connection is encrypted, but nobody vouches for who is at the other end." : "Your connection to this site is not encrypted. Information you submit could be viewed by others."
            }
            RowLayout {
                Layout.fillWidth: true
                // The site's certificates, in a tab of their own.
                QQC2.Button {
                    text: "View Certificate"
                    icon.name: "certificate-server"
                    visible: field.extName === "" && field.tab && /^https:/i.test(field.tab.url)
                    onClicked: { field.win.openTab(field.win.app.certificatePage(field.tab.url), {background: false, afterCurrent: true}); siteInfo.close() }
                }
                // What the page is made of, and all the site may be allowed (PageInfoWindow.qml).
                QQC2.Button {
                    text: "Page Info…"
                    icon.name: "documentinfo"
                    visible: !!field.tab
                    onClicked: { field.win.app.showPageInfo(field.tab, "general"); siteInfo.close() }
                }
                Item { Layout.fillWidth: true }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            QQC2.CheckBox {
                visible: Browser.contentBlocker(field.win.privateMode) === ""
                text: "Block ads and trackers on this site"
                checked: !field.shieldAllowed
                onToggled: field.allowHere(!checked)
            }
            Kirigami.Separator { Layout.fillWidth: true; visible: siteInfo.hasPermissions }
            Kirigami.Heading { level: 5; text: "Permissions"; visible: siteInfo.hasPermissions }
            Repeater {
                model: siteInfo.permissions
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    Kirigami.Icon { source: modelData.icon; Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Layout.preferredWidth }
                    QQC2.Label { text: modelData.name; Layout.fillWidth: true; elide: Text.ElideRight }
                    QQC2.Label { text: field.tab ? field.tab.permissionNote(modelData) : ""; visible: text !== ""; font: Kirigami.Theme.smallFont; opacity: 0.75 }
                    QQC2.ComboBox {
                        model: modelData.choices || ["Ask", "Allow", "Block"]
                        currentIndex: field.tab.permissionState(modelData)
                        onActivated: i => field.tab.setPermissionState(modelData, i)
                    }
                }
            }
            QQC2.Label {
                Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75
                visible: siteInfo.hasPermissions && siteInfo.permissions.length === 0
                text: "This site isn't allowed anything it would have to ask for."
            }
            // Every permission there is, to allow or block ahead of being asked.
            QQC2.Button {
                text: "All Permissions…"
                icon.name: "dialog-object-properties"
                visible: siteInfo.hasPermissions
                onClicked: { field.win.app.showPageInfo(field.tab, "permissions"); siteInfo.close() }
            }
            Kirigami.Separator { Layout.fillWidth: true; visible: siteInfo.hasPermissions }
            QQC2.Button { text: "Clear zoom setting"; visible: siteInfo.site.zoom > 0; onClicked: { const h = Browser.hostOf(field.tab.url); Browser.setSiteSetting(h, "zoom", -1); field.win.app.siteSettingsChanged(h); siteInfo.close() } }
            // Keeps the site's custom CSS and JavaScript (written by the user).
            QQC2.Button { text: "Clear site settings and permissions"; icon.name: "edit-clear-history"; onClicked: { const h = Browser.hostOf(field.tab.url); Browser.resetSiteSettings(h); field.win.app.forgetMidi(h); field.win.app.siteSettingsChanged(h); for (const p of field.tab.sitePermissions()) field.tab.setPermissionState(p, 0); siteInfo.close(); field.win.toast("Site settings cleared", "edit-clear-history") } }
        }
    }
}
