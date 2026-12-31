import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtWebEngine
import QtWebChannel
import org.kde.kirigami as Kirigami
import org.kde.kite
import "extcall.js" as ExtCall
import "plaintext.js" as PlainText

// Falkon's SideBar: bookmarks, history, or an extension's sidebar_action panel.
QQC2.Pane {
    id: root
    property var win
    property string mode: ""
    function loadExtSidebars() { return JSON.parse(Extensions.sidebars(!!win && win.privateMode)) }
    property var extSidebars: loadExtSidebars()
    Connections { target: Extensions; function onChanged(w) { if (w === "extensions" || w === "actions") root.extSidebars = root.loadExtSidebars() } }
    padding: 0

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            QQC2.ComboBox {
                id: picker
                Layout.fillWidth: true
                model: [{key: "bookmarks", title: "Bookmarks"}, {key: "history", title: "History"}].concat(root.extSidebars.map(s => ({key: "ext:" + s.ext, title: s.title})))
                textRole: "title"
                currentIndex: Math.max(0, model.findIndex(m => m.key === root.mode))
                onActivated: i => root.win.sidebar = model[i].key
            }
            KiteToolButton { icon.name: "window-close"; onClicked: root.win.sidebar = "" }
        }
        Kirigami.SearchField {
            id: search
            // (Ctrl+F stays the window's: Find in Page. With both, neither did anything.)
            focusSequences: []
            visible: !root.mode.startsWith("ext:")
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            onTextChanged: list.reload()
        }
        ListView {
            id: list
            visible: !root.mode.startsWith("ext:")
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: listBar }
            // Rows stop short of the scrollbar while there is one (their hover and × beside it).
            readonly property real rowWidth: width - (listBar.size < 1 ? listBar.width : 0)
            property var rows: []
            // The folders gone into, the one shown last (none: the roots).
            property var path: []
            readonly property string folder: path.length ? path[path.length - 1] : ""
            model: rows
            function reload() {
                if (root.mode === "history") {
                    rows = JSON.parse(Browser.history(search.text, 0, 0, 300)).map(h => ({type: "url", id: h.id, title: Browser.displayUrl(h.url), pageTitle: h.title, url: h.url, sub: new Date(h.date).toLocaleString(Qt.locale(), Locale.ShortFormat)}))
                } else if (root.mode === "bookmarks") {
                    if (search.text !== "") { rows = JSON.parse(Browser.searchBookmarks(search.text)); return }
                    if (folder === "") rows = JSON.parse(Browser.bookmarkRoots()).roots
                    else rows = [{type: "up", title: ".."}].concat(JSON.parse(Browser.bookmarkTree(folder)))
                } else {
                    // (Closed: nothing is kept of what it listed.)
                    rows = []
                }
            }
            Connections { target: root; function onModeChanged() { list.path = []; list.reload() } }
            Connections { target: Browser; function onBookmarksChanged() { list.reload() } function onHistoryChanged() {
                if (root.mode !== "history") return
                // (Deleting pages one after another keeps the list where it is.)
                const y = list.contentY
                list.reload()
                list.forceLayout()
                list.contentY = Math.max(list.originY, Math.min(y, list.originY + Math.max(0, list.contentHeight - list.height)))
            } }
            Component.onCompleted: reload()
            delegate: QQC2.ItemDelegate {
                id: row
                required property var modelData
                readonly property bool deletable: root.mode === "history" && modelData.id !== undefined
                width: list.rowWidth
                // (Not `height: visible ? … : 0`: `visible` is false for every row while
                // the sidebar is hidden or not shown yet, the list then takes all rows
                // to be of no height and makes every one of them to fill itself: 300
                // rows of history were made at once, some 60 MB, and kept while hidden.)
                readonly property bool separator: modelData.type === "separator"
                visible: !separator
                height: separator ? 0 : implicitHeight
                icon.name: modelData.type === "folder" ? "folder-bookmark" : modelData.type === "up" ? "go-up" : root.mode === "history" ? "document-open-recent" : "text-html"
                text: modelData.title || modelData.url || ""
                QQC2.ToolTip.text: PlainText.tipText(Browser.shownUrl(modelData.url || ""))
                QQC2.ToolTip.visible: hovered && !!modelData.url
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: {
                    if (modelData.type === "folder") { list.path = list.path.concat([modelData.id]); list.reload() }
                    else if (modelData.type === "up") { list.path = list.path.slice(0, -1); list.reload() }
                    else if (root.win.currentTab) root.win.currentTab.load(modelData.url)
                }
                TapHandler { acceptedButtons: Qt.MiddleButton; onTapped: if (modelData.url) root.win.openTab(modelData.url, {background: true}) }
                HoverHandler { id: rowHover }
                // Laid out with the × in it, so it lines up with the text, which
                // stops short of it, without touching the row's padding (the
                // theme's highlight follows that). Its place is kept when hidden.
                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing * 2
                    Kirigami.Icon {
                        source: row.icon.name
                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                        Layout.preferredHeight: Layout.preferredWidth
                    }
                    ColumnLayout {
                        spacing: 0
                        Layout.fillWidth: true
                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: row.text
                            elide: root.mode === "history" ? Text.ElideMiddle : Text.ElideRight
                            Layout.fillWidth: true
                        }
                        QQC2.Label {
                            visible: !!row.modelData.pageTitle
                            textFormat: Text.PlainText
                            text: row.modelData.pageTitle || ""
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                    }
                    CloseButton {
                        visible: row.deletable && root.win.app.parentalSession.allows.clearHistory
                        opacity: rowHover.hovered ? 1 : 0
                        enabled: rowHover.hovered
                        text: "Delete from History"
                        Layout.preferredWidth: implicitWidth
                        Layout.preferredHeight: implicitHeight
                        onClicked: Browser.deleteHistory(JSON.stringify([row.modelData.id]))
                    }
                }
            }
        }
        Loader {
            Layout.fillWidth: true
            Layout.fillHeight: true
            active: root.mode.startsWith("ext:")
            // (Hidden, it would still take half the height from the list above.)
            visible: active
            sourceComponent: WebEngineView {
                // A local file may not read other local files (Chrome's default; Qt's is on).
                settings.localContentCanAccessFileUrls: false
                id: panel
                readonly property var info: root.extSidebars.find(s => "ext:" + s.ext === root.mode) || null
                profile: root.win.app.profileFor(false, "")
                url: info ? info.panel : "about:blank"
                webChannel: WebChannel { registeredObjects: [sbBridge.channel] }
                settings.localContentCanAccessRemoteUrls: true
                // (As in ExtensionPopup.)
                settings.javascriptCanAccessClipboard: true
                settings.javascriptCanPaste: !!info && Extensions.urlHasPermission(info.panel, "clipboardRead")
                onPermissionRequested: permission => ExtCall.refuseClipboard(permission, WebEnginePermission.PermissionType.ClipboardReadWrite)
                onNewWindowRequested: request => { if (ExtCall.mayOpenFrom(request.requestedUrl.toString(), info ? info.panel : "")) root.win.openTab(request.requestedUrl.toString(), {background: false}) }
                // (As in ExtensionPopup: the panel stays the extension's, a link to the web opens in a tab.)
                onNavigationRequested: request => {
                    const to = request.url.toString(), home = info ? info.panel : ""
                    if (request.isMainFrame && !ExtCall.staysHome(to, home)) {
                        request.reject()
                        // (Not from inside this handler: that re-enters Chromium.)
                        if (ExtCall.mayOpenFrom(to, home)) Qt.callLater(() => root.win.openTab(to, {background: false}))
                    }
                }
                ExtBridge {
                    id: sbBridge; viewKey: "sidebar:" + root.win.windowId + ":" + (panel.info ? panel.info.ext : ""); viewKind: "sidebar"; windowId: root.win.windowId; tabId: root.win.currentTab ? root.win.currentTab.tabId : -1
                    onCalled: (token, ctx, method, args, callId) => Extensions.call(viewKey, tabId, windowId, ExtCall.documentOf(panel), token, ctx, method, args, callId)
                }
            }
        }
    }
}
