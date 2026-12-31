import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import org.kde.kite
import "plaintext.js" as PlainText
import "rowink.js" as RowInk

// Falkon's BrowsingLibrary: History, Bookmarks and Downloads.
ManagerWindow {
    id: w
    property string page: "history"
    title: "Library — Kite"
    width: Kirigami.Units.gridUnit * 52
    height: Kirigami.Units.gridUnit * 36
    // Narrower than this, what can't shrink (a row's buttons, a bar's fields) wouldn't fit, and
    // would be drawn past the window's edge and under the list's scrollbar. Everything else
    // in a row or a bar gives way: text is shortened, and BarButtons lose their text.
    // (More with the sidebar's names showing: the window grows when they're brought out.)
    minimumWidth: Kirigami.Units.gridUnit * (globalDrawer.collapsed ? 28 : 34)
    minimumHeight: Kirigami.Units.gridUnit * 16
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.ToolBar
    function pageComponent() { return page === "bookmarks" ? bookmarksPage : page === "downloads" ? downloadsPage : historyPage }
    pageStack.initialPage: pageComponent()
    // (Not for the page it's opened with, which comes before there is one to replace.)
    onPageChanged: if (pageStack.depth > 0) pageStack.replace(pageComponent())

    function openUrl(u, bg) { app.openUrl(u, bg ? "background" : "tab") }

    // A button in a page's bar. While the page is too narrow for the whole bar (compact), it's
    // only its icon, with its text as the tooltip.
    component BarButton: QQC2.Button {
        property bool compact: false
        display: compact ? QQC2.AbstractButton.IconOnly : QQC2.AbstractButton.TextBesideIcon
        QQC2.ToolTip.text: text; QQC2.ToolTip.visible: compact && hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    globalDrawer: Kirigami.GlobalDrawer {
        modal: false
        collapsible: true
        collapsed: true
        showHeaderWhenCollapsed: true
        actions: [
            Kirigami.Action { text: "History"; icon.name: "document-open-recent"; checked: w.page === "history"; onTriggered: w.page = "history" },
            Kirigami.Action { text: "Bookmarks"; icon.name: "bookmarks"; checked: w.page === "bookmarks"; onTriggered: w.page = "bookmarks" },
            Kirigami.Action { text: "Downloads"; icon.name: "download"; checked: w.page === "downloads"; onTriggered: w.page = "downloads" }
        ]
    }

    Component {
        id: historyPage
        Kirigami.ScrollablePage {
            id: hp
            title: "History"
            property var rows: []
            property var selected: ({})
            function reload() {
                const now = Date.now()
                const day = 86400000
                let start = 0
                if (range.currentIndex === 1) start = new Date().setHours(0, 0, 0, 0)
                else if (range.currentIndex === 2) start = now - 7 * day
                else if (range.currentIndex === 3) start = now - 30 * day
                // (Every page visited comes by here: what is marked stays so, and the list where
                // it is.)
                const at = list.contentY - list.originY
                rows = JSON.parse(Browser.history(search.text, start, 0, 2000))
                const still = {}
                for (const r of rows) if (selected[r.id]) still[r.id] = selected[r.id]
                selected = still
                list.forceLayout()
                list.contentY = list.originY + Math.max(0, Math.min(at, list.contentHeight - list.height))
            }
            Component.onCompleted: reload()
            Connections { target: Browser; function onHistoryChanged() { hp.reload() } }
            header: QQC2.ToolBar {
                RowLayout {
                    id: historyBar
                    anchors.fill: parent
                    readonly property bool compact: hp.width < Kirigami.Units.gridUnit * 32
                    Kirigami.SearchField { id: search; Layout.fillWidth: true; Layout.minimumWidth: Kirigami.Units.gridUnit * 5; onTextChanged: hp.reload() }
                    QQC2.ComboBox { id: range; model: ["All time", "Today", "Last 7 days", "Last 30 days"]; onActivated: hp.reload() }
                    BarButton { compact: historyBar.compact; text: "Delete Selected"; icon.name: "edit-delete"; enabled: Object.keys(hp.selected).length > 0 && w.app.parentalSession.allows.clearHistory; onClicked: Browser.deleteHistory(JSON.stringify(Object.keys(hp.selected).map(Number))) }
                    BarButton { compact: historyBar.compact; text: "Clear All History…"; icon.name: "edit-clear-history"; enabled: w.app.parentalSession.allows.clearHistory; onClicked: confirmClear.open() }
                }
            }
            Kirigami.PromptDialog {
                id: confirmClear
                title: "Clear All History"
                subtitle: "This removes every page from your browsing history. This cannot be undone."
                standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
                onAccepted: Browser.clearHistory()
            }
            ListView {
                id: list
                model: hp.rows
                section.property: "day"
                section.delegate: Kirigami.ListSectionHeader { required property string section; width: ListView.view.width; text: section }
                Kirigami.PlaceholderMessage { anchors.centerIn: parent; visible: hp.rows.length === 0; text: "No history"; icon.name: "document-open-recent" }
                delegate: QQC2.ItemDelegate {
                    id: histRow
                    required property var modelData
                    readonly property string day: new Date(modelData.date).toLocaleDateString(Qt.locale(), Locale.LongFormat)
                    width: ListView.view.width
                    highlighted: !!hp.selected[modelData.id]
                    // Readable on the selection colour and the hover tint (rowink.js).
                    readonly property color ink: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.textColor, highlighted || down, hovered)
                    readonly property color linkInk: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.linkColor, highlighted || down, hovered)
                    contentItem: RowLayout {
                        QQC2.CheckBox { Accessible.name: "Select"; checked: !!hp.selected[modelData.id]; onToggled: { const s = Object.assign({}, hp.selected); if (checked) s[modelData.id] = true; else delete s[modelData.id]; hp.selected = s } }
                        ColumnLayout {
                            spacing: 0
                            Layout.fillWidth: true
                            QQC2.Label { textFormat: Text.PlainText; text: Browser.displayUrl(modelData.url); color: histRow.linkInk; elide: Text.ElideMiddle; Layout.fillWidth: true }
                            QQC2.Label { visible: !!modelData.title; text: modelData.title; textFormat: Text.PlainText; color: histRow.ink; opacity: 0.7; elide: Text.ElideRight; font: Kirigami.Theme.smallFont; Layout.fillWidth: true }
                        }
                        QQC2.Label { text: new Date(modelData.date).toLocaleString(Qt.locale(), Locale.ShortFormat) + "  ·  " + modelData.count + "×"; color: histRow.ink; opacity: 0.7 }
                    }
                    onClicked: w.openUrl(modelData.url, false)
                    TapHandler { acceptedButtons: Qt.MiddleButton; onTapped: w.openUrl(modelData.url, true) }
                }
            }
        }
    }

    Component {
        id: bookmarksPage
        Kirigami.ScrollablePage {
            id: bp
            title: "Bookmarks"
            property var roots: JSON.parse(Browser.bookmarkRoots())
            property string folder: roots.toolbar
            property var path: [{id: roots.toolbar, title: "Bookmarks Toolbar"}]
            property var rows: []
            property var editing: null
            function reload() {
                rows = search.text !== "" ? JSON.parse(Browser.searchBookmarks(search.text)) : JSON.parse(Browser.bookmarkTree(folder))
            }
            function enter(id, title, reset) {
                folder = id
                path = reset ? [{id: id, title: title}] : path.concat([{id: id, title: title}])
                reload()
            }
            // Back to a folder on the way here. (Here and not in the path's button: a new path
            // replaces the button, and what it was doing ends with it.)
            function backTo(index) {
                const way = path.slice(0, index + 1)
                folder = way[index].id
                path = way
                reload()
            }
            Component.onCompleted: reload()
            Connections { target: Browser; function onBookmarksChanged() { bp.reload() } }
            header: ColumnLayout {
                spacing: 0
                QQC2.ToolBar {
                    Layout.fillWidth: true
                    RowLayout {
                        id: bookmarksBar
                        anchors.fill: parent
                        readonly property bool compact: bp.width < Kirigami.Units.gridUnit * 41
                        QQC2.ComboBox {
                            model: bp.roots.roots
                            textRole: "title"
                            onActivated: i => bp.enter(bp.roots.roots[i].id, bp.roots.roots[i].title, true)
                        }
                        Kirigami.SearchField { id: search; Layout.fillWidth: true; Layout.minimumWidth: Kirigami.Units.gridUnit * 5; onTextChanged: bp.reload() }
                        BarButton { compact: bookmarksBar.compact; text: "New Folder"; icon.name: "folder-new"; onClicked: { newFolder.text = ""; folderDialog.open() } }
                        BarButton { compact: bookmarksBar.compact; text: "Separator"; icon.name: "distribute-vertical-center"; onClicked: Browser.addSeparator(bp.folder) }
                        BarButton {
                            id: importButton
                            compact: bookmarksBar.compact
                            text: "Import…"
                            icon.name: "document-import"
                            onClicked: importMenu.popup(importButton, 0, importButton.height)
                            QQC2.Menu {
                                id: importMenu
                                QQC2.MenuItem { text: "From Another Browser…"; icon.name: "internet-web-browser"; onTriggered: browserImport.start() }
                                QQC2.MenuItem { text: "From a File…"; icon.name: "document-open"; onTriggered: importDialog.open() }
                            }
                        }
                        BarButton { compact: bookmarksBar.compact; text: "Export…"; icon.name: "document-export"; onClicked: exportDialog.open() }
                    }
                }
                // The way to the folder shown. Deep in, it's longer than the window: it then shows
                // its end, and the wheel or a drag brings back its start. (As a row of its own
                // width it would widen the whole header, and push the bar's buttons out.)
                ListView {
                    id: pathRow
                    Layout.fillWidth: true
                    Layout.margins: Kirigami.Units.smallSpacing
                    visible: search.text === ""
                    orientation: ListView.Horizontal
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    spacing: Kirigami.Units.smallSpacing
                    model: bp.path
                    function showEnd() { if (contentWidth > width) positionViewAtEnd() }
                    onContentWidthChanged: showEnd()
                    onWidthChanged: showEnd()
                    delegate: KiteToolButton {
                        required property var modelData; required property int index
                        text: modelData.title
                        icon.name: index === 0 ? "bookmarks" : "go-next"
                        onClicked: bp.backTo(index)
                        // (A horizontal list has no height of its own.)
                        Component.onCompleted: pathRow.implicitHeight = Math.max(pathRow.implicitHeight, implicitHeight)
                    }
                    WheelHandler {
                        onWheel: e => pathRow.contentX = Math.max(pathRow.originX, Math.min(pathRow.originX + pathRow.contentWidth - pathRow.width, pathRow.contentX - (e.angleDelta.y || e.angleDelta.x)))
                    }
                }
            }
            // The browsers found on this machine, each profile by itself.
            Kirigami.Dialog {
                id: browserImport
                title: "Import Bookmarks from Another Browser"
                padding: Kirigami.Units.largeSpacing
                standardButtons: Kirigami.Dialog.NoButton
                property var sources: []
                property int chosen: 0
                function start() {
                    sources = JSON.parse(Browser.bookmarkSources())
                    chosen = 0
                    open()
                }
                customFooterActions: [
                    Kirigami.Action {
                        text: "Import"
                        icon.name: "document-import"
                        enabled: browserImport.sources.length > 0
                        onTriggered: {
                            const source = browserImport.sources[browserImport.chosen].source
                            browserImport.close()
                            w.showPassiveNotification(Browser.importBookmarksFrom(JSON.stringify(source)), 6000)
                        }
                    },
                    Kirigami.Action { text: "Cancel"; icon.name: "dialog-cancel"; onTriggered: browserImport.close() }
                ]
                ColumnLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 24
                    QQC2.Label {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: browserImport.sources.length
                            ? "They go into a new folder in the Bookmarks Menu. Those you already have stay out, so you can do this again later."
                            : "No other browsers found on this computer. If yours exports bookmarks to a file, you can import that instead."
                    }
                    Repeater {
                        model: browserImport.sources
                        delegate: QQC2.RadioButton {
                            required property var modelData
                            required property int index
                            text: modelData.label
                            checked: browserImport.chosen === index
                            onToggled: browserImport.chosen = index
                        }
                    }
                }
            }
            FileDialog { id: importDialog; title: "Import Bookmarks (HTML or Falkon bookmarks.json)"; nameFilters: ["Bookmarks (*.html *.htm *.json)"]; onAccepted: w.showPassiveNotification(Browser.importBookmarks(selectedFile.toString()), 6000) }
            FileDialog { id: exportDialog; title: "Export Bookmarks"; fileMode: FileDialog.SaveFile; nameFilters: ["HTML (*.html)"]; currentFile: w.app.fileUrl(w.app.setting("downloads.directory") + "/bookmarks.html"); onAccepted: w.showPassiveNotification(Browser.exportBookmarks(selectedFile.toString()), 6000) }
            Kirigami.PromptDialog {
                id: removeFolderDialog
                property var folder: null
                title: folder ? "Remove “" + folder.title + "”?" : ""
                subtitle: folder ? "It has " + folder.children + (folder.children === 1 ? " entry" : " entries") + ", which go with it. This cannot be undone." : ""
                standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
                onAccepted: Browser.removeBookmark(folder.id)
            }
            // Where a bookmark or a folder can go: not into itself, nor what is in it.
            function foldersFor(id) {
                const out = []
                let within = -1
                for (const f of JSON.parse(Browser.bookmarkFolders())) {
                    if (within >= 0 && f.depth > within) continue
                    within = f.id === id ? f.depth : -1
                    if (within < 0) out.push(f)
                }
                return out
            }
            Kirigami.PromptDialog {
                id: folderDialog
                title: "New Folder"
                standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
                QQC2.TextField { id: newFolder; placeholderText: "Folder name" }
                onAccepted: if (newFolder.text) Browser.addFolder(bp.folder, newFolder.text)
            }
            Kirigami.Dialog {
                id: editDialog
                title: "Edit Bookmark"
                standardButtons: Kirigami.Dialog.Save | Kirigami.Dialog.Cancel
                padding: Kirigami.Units.largeSpacing
                Kirigami.FormLayout {
                    QQC2.TextField { id: eTitle; Kirigami.FormData.label: "Name:"; Layout.preferredWidth: Kirigami.Units.gridUnit * 20 }
                    QQC2.TextField { id: eUrl; Kirigami.FormData.label: "Address:"; visible: bp.editing && bp.editing.type === "url" }
                    QQC2.TextField { id: eKeyword; Kirigami.FormData.label: "Keyword:"; visible: bp.editing && bp.editing.type === "url"; placeholderText: "Type this in the location bar to open the bookmark" }
                    QQC2.TextField { id: eDesc; Kirigami.FormData.label: "Description:"; visible: bp.editing && bp.editing.type === "url" }
                }
                onAccepted: Browser.updateBookmark(bp.editing.id, JSON.stringify({title: eTitle.text, url: bp.editing.type === "url" ? eUrl.text : undefined, keyword: eKeyword.text, description: eDesc.text}))
            }
            ListView {
                model: bp.rows
                Kirigami.PlaceholderMessage { anchors.centerIn: parent; visible: bp.rows.length === 0; text: "This folder is empty"; icon.name: "bookmarks" }
                moveDisplaced: Transition { NumberAnimation { properties: "y"; duration: Kirigami.Units.shortDuration } }
                delegate: QQC2.ItemDelegate {
                    id: row
                    required property var modelData
                    required property int index
                    width: ListView.view.width
                    icon.name: modelData.type === "folder" ? "folder-bookmark" : modelData.type === "separator" ? "" : "text-html"
                    // Readable on the hover tint and while pressed (rowink.js).
                    readonly property color ink: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.textColor, highlighted || down, hovered)
                    readonly property color linkInk: RowInk.rowInk(Kirigami.Theme, Kirigami.Theme.linkColor, highlighted || down, hovered)
                    contentItem: RowLayout {
                        Kirigami.Icon { source: row.icon.name; visible: row.icon.name !== ""; color: row.ink; selected: row.highlighted || row.down; Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Layout.preferredWidth }
                        Kirigami.Separator { visible: row.modelData.type === "separator"; Layout.fillWidth: true }
                        ColumnLayout {
                            visible: row.modelData.type !== "separator"
                            spacing: 0
                            Layout.fillWidth: true
                            QQC2.Label { textFormat: Text.PlainText; text: row.modelData.title + (row.modelData.type === "folder" ? "  (" + row.modelData.children + ")" : ""); color: row.ink; elide: Text.ElideRight; Layout.fillWidth: true }
                            QQC2.Label { textFormat: Text.PlainText; visible: !!row.modelData.url; text: Browser.shownUrl(row.modelData.url || "") + (row.modelData.keyword ? "   ⌨ " + row.modelData.keyword : ""); color: row.linkInk; elide: Text.ElideMiddle; font: Kirigami.Theme.smallFont; Layout.fillWidth: true }
                        }
                        SettingsRowButton { text: "Move up"; icon.name: "go-up"; visible: row.index > 0 && search.text === ""; onClicked: Browser.moveBookmark(row.modelData.id, bp.folder, row.index - 1) }
                        SettingsRowButton { text: "Move down"; icon.name: "go-down"; visible: row.index < bp.rows.length - 1 && search.text === ""; onClicked: Browser.moveBookmark(row.modelData.id, bp.folder, row.index + 2) }
                        SettingsRowButton {
                            text: "Edit"
                            icon.name: "document-edit"; visible: row.modelData.type !== "separator"
                            onClicked: { bp.editing = row.modelData; eTitle.text = row.modelData.title; eUrl.text = row.modelData.url || ""; eKeyword.text = row.modelData.keyword || ""; eDesc.text = row.modelData.description || ""; editDialog.open() }
                        }
                        SettingsRowButton {
                            text: "Move to a folder"
                            icon.name: "folder-move"; visible: row.modelData.type !== "separator"
                            onClicked: { moveMenu.folders = bp.foldersFor(row.modelData.id); moveMenu.popup() }
                            QQC2.Menu {
                                id: moveMenu
                                property var folders: []
                                title: "Move to"
                                Instantiator {
                                    model: moveMenu.folders
                                    delegate: QQC2.MenuItem { required property var modelData; text: PlainText.menuText("   ".repeat(modelData.depth) + modelData.title); onTriggered: Browser.moveBookmark(row.modelData.id, modelData.id, -1) }
                                    onObjectAdded: (i, o) => moveMenu.insertItem(i, o)
                                    onObjectRemoved: (i, o) => moveMenu.removeItem(o)
                                }
                            }
                        }
                        SettingsRowButton {
                            text: "Remove"
                            icon.name: "edit-delete"
                            onClicked: {
                                if (row.modelData.type !== "folder" || !row.modelData.children) { Browser.removeBookmark(row.modelData.id); return }
                                removeFolderDialog.folder = row.modelData
                                removeFolderDialog.open()
                            }
                        }
                    }
                    onClicked: {
                        if (modelData.type === "folder") bp.enter(modelData.id, modelData.title, false)
                        else if (modelData.type === "url") w.openUrl(modelData.url, false)
                    }
                    TapHandler { acceptedButtons: Qt.MiddleButton; onTapped: if (row.modelData.url) w.openUrl(row.modelData.url, true) }
                }
            }
        }
    }

    // Falkon's DownloadManager. (Those under way are also in the toolbar's panel, DownloadsButton.)
    Component {
        id: downloadsPage
        Kirigami.ScrollablePage {
            id: dp
            title: "Downloads"
            // The list is made anew only when something in it comes, goes or becomes another
            // thing, not with every bit that arrives: the rows would be new ones each time,
            // and a press on a button of theirs lost. Those under way follow the download
            // itself (`request`, of Main.activeDownloads), as in the toolbar's panel.
            property var items: []
            property string _shape: ""
            function reload() {
                const now = JSON.parse(Browser.downloads())
                const shape = JSON.stringify(now.map(i => i.state === "in_progress" ? [i.id, i.path] : [i.id, i.path, i.state, i.total]))
                if (shape === _shape) return
                _shape = shape
                items = now
            }
            Component.onCompleted: reload()
            Connections { target: Browser; function onDownloadsChanged() { dp.reload() } }
            // (Counted, as activeDownloads is changed in place: a download is in the list
            // before it is there.)
            property int _begun: 0
            Connections { target: w.app; function onDownloadBegan() { dp._begun++ } }
            actions: [
                Kirigami.Action { text: "Open Folder"; icon.name: "folder-open"; onTriggered: Qt.openUrlExternally(w.app.fileUrl(w.app.setting("downloads.directory"))) },
                Kirigami.Action { text: "Clear List"; icon.name: "edit-clear-list"; enabled: dp.items.some(i => i.state !== "in_progress"); onTriggered: Browser.clearDownloads() }
            ]
            ListView {
                model: dp.items
                Kirigami.PlaceholderMessage { anchors.centerIn: parent; visible: dp.items.length === 0; icon.name: "download"; text: "No downloads" }
                delegate: QQC2.ItemDelegate {
                    id: row
                    required property var modelData
                    readonly property var request: { dp._begun; return modelData.state === "in_progress" && w.app.activeDownloads[modelData.id] || null }
                    // Broken off, and about to be tried again (Main.downloadsWaiting).
                    readonly property bool waiting: !!request && !!w.app.downloadsWaiting[modelData.id]
                    readonly property real received: request ? request.receivedBytes : modelData.received
                    readonly property real total: request ? request.totalBytes : modelData.total
                    width: ListView.view.width
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.largeSpacing
                        Kirigami.Icon { source: modelData.mime ? modelData.mime.replace("/", "-") : "unknown"; fallback: "unknown"; Layout.preferredWidth: Kirigami.Units.iconSizes.medium; Layout.preferredHeight: Layout.preferredWidth }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            QQC2.Label { text: modelData.path.substring(modelData.path.lastIndexOf("/") + 1); textFormat: Text.PlainText; elide: Text.ElideMiddle; Layout.fillWidth: true; font.bold: true }
                            QQC2.ProgressBar { visible: modelData.state === "in_progress"; Layout.fillWidth: true; from: 0; to: Math.max(1, row.total); value: row.received; indeterminate: row.total <= 0 && !row.waiting && !(row.request && row.request.isPaused) }
                            QQC2.Label {
                                font: Kirigami.Theme.smallFont; opacity: 0.75
                                elide: Text.ElideRight; Layout.fillWidth: true
                                text: row.request ? (row.waiting ? "Connection lost, trying again — " : "") + w.app.downloadProgressText(row.request)
                                    : modelData.state === "in_progress" ? w.app.formatBytes(modelData.received) + " of " + w.app.formatBytes(modelData.total)
                                    : modelData.state === "complete" ? w.app.formatBytes(modelData.total) + " — " + Browser.hostOf(modelData.url)
                                    : modelData.state === "cancelled" ? "Cancelled" : w.app.downloadFailedText(modelData.id)
                                textFormat: Text.PlainText
                            }
                        }
                        KiteToolButton {
                            // (Not for one that can't be paused: a kweb page's, KwebDownload.qml.)
                            readonly property bool paused: !!row.request && row.request.isPaused
                            visible: !!row.request && row.request.canPause !== false && !row.waiting
                            icon.name: paused ? "media-playback-start" : "media-playback-pause"
                            onClicked: paused ? row.request.resume() : row.request.pause()
                            QQC2.ToolTip.text: paused ? "Resume" : "Pause"; QQC2.ToolTip.visible: hovered
                        }
                        KiteToolButton { icon.name: "dialog-cancel"; visible: !!row.request; onClicked: row.request.cancel(); QQC2.ToolTip.text: "Cancel"; QQC2.ToolTip.visible: hovered }
                        KiteToolButton { icon.name: "document-open-symbolic"; visible: modelData.state === "complete"; onClicked: Qt.openUrlExternally(w.app.fileUrl(modelData.path)); QQC2.ToolTip.text: "Open"; QQC2.ToolTip.visible: hovered }
                        KiteToolButton { icon.name: "folder-open"; visible: modelData.state === "complete"; onClicked: w.app.showInFolder(modelData.path); QQC2.ToolTip.text: "Show in folder"; QQC2.ToolTip.visible: hovered }
                        KiteToolButton { icon.name: "view-refresh"; visible: modelData.state === "interrupted"; onClicked: w.app.retryDownload(modelData.id); QQC2.ToolTip.text: "Try again"; QQC2.ToolTip.visible: hovered }
                        KiteToolButton { icon.name: "edit-delete-remove"; visible: modelData.state !== "in_progress"; onClicked: Browser.removeDownload(modelData.id); QQC2.ToolTip.text: "Remove from list"; QQC2.ToolTip.visible: hovered }
                    }
                    onDoubleClicked: if (modelData.state === "complete") Qt.openUrlExternally(w.app.fileUrl(modelData.path))
                }
            }
        }
    }
}
