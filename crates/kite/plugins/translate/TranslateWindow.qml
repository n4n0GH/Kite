import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "translate.js" as T

// Translate in a browser window: "Translate Selection" in the page's context menu
// (and as an action, for a shortcut), and the panel it opens over the page, by where
// the menu was: the languages (the source as detected, both changeable), the
// translation and Copy. A pair whose models aren't on this computer yet is downloaded
// first, after asking (TranslateApp.qml does the work).
Item {
    id: root
    property var win
    property var app
    property var plugin

    property var store: null
    Component.onCompleted: Qt.callLater(() => root.store = root.app.pluginAppItem(root.plugin.id))

    // (A select-all of a long page stays in bounds; the panel says when it's cut.)
    readonly property int maxText: 5000

    function contextItems(info) {
        if (!info.selectionText || info.editable) return []
        const tab = win.currentTab
        return [{title: "Translate Selection", iconName: "translate", run: () => open(tab, info.selectionText, info.position)}]
    }

    function runAction(id) {
        if (id !== "translate.selection") return
        const tab = win.currentTab
        if (!tab) return
        // (The top frame's selection: a frame's needs its context menu.)
        tab.runInMainFrame("String(getSelection())", text => {
            if (typeof text !== "string" || !text.trim()) { win.toast("Translate: select some text first", plugin.icon); return }
            open(tab, text, null)
        })
    }

    // The panel's phase: what's translated, between which languages, and how far it is:
    // "languages" (the list is coming), "pick" (the source language unknown),
    // "checking", "ask" (models to download), "downloading", "translating", "done",
    // "error".
    property var tab: null
    property string text: ""
    property bool cut: false
    property string src: ""
    property string trg: ""
    property string detected: ""
    property string phase: ""
    property string result: ""
    property string error: ""
    property real needBytes: 0
    property int request: 0

    function open(tab, text, position) {
        if (!store) return
        const clipped = T.clip(text, maxText)
        root.tab = tab
        root.text = clipped.text
        root.cut = clipped.cut
        root.detected = store.detect(clipped.text)
        root.src = root.detected
        root.trg = ""
        root.result = ""
        root.error = ""
        const area = tab.pageArea
        panel.anchorX = position ? position.x : area.width / 2
        panel.anchorY = position ? position.y : area.height / 3
        panel.parent = area
        panel.open()
        store.ensureLanguages()
        start()
    }

    function target() {
        const chosen = app.pluginSetting(plugin, "target")
        const codes = store.codes()
        return chosen && codes.indexOf(chosen) >= 0 ? chosen : T.defaultTarget(Qt.locale().name, codes)
    }

    // On to the next step from what's known.
    function start() {
        if (!panel.opened && !panel.visible) return
        request++
        if (store.languages.length === 0) {
            phase = store.languagesError ? "error" : "languages"
            error = store.languagesError ? "Mozilla's list of translation models couldn't be reached. " + store.languagesError : ""
            return
        }
        if (!trg) trg = target()
        if (!src || store.codes().indexOf(src) < 0) { phase = "pick"; return }
        if (src === trg) { phase = "done"; result = text; return }
        phase = "checking"
        const asked = request
        store.prepare(src, trg, (bytes, error) => {
            if (asked !== request) return
            if (error) { phase = "error"; root.error = error; return }
            if (bytes > 0) {
                needBytes = bytes
                if (app.pluginSetting(plugin, "askBeforeDownload")) phase = "ask"
                else download()
                return
            }
            translateNow()
        })
    }
    function download() {
        phase = "downloading"
        store.download(src, trg)
    }
    function translateNow() {
        phase = "translating"
        const asked = request
        store.translate(text, src, trg, (out, error) => {
            if (asked !== request) return
            if (error) { phase = "error"; root.error = error; return }
            result = out
            phase = "done"
        })
    }
    function setLanguages(newSrc, newTrg) {
        if (newSrc === src && newTrg === trg) return
        src = newSrc
        trg = newTrg
        result = ""
        start()
    }

    Connections {
        target: root.store
        function onLanguagesChanged() { if (root.phase === "languages") root.start() }
        function onLanguagesErrorChanged() { if (root.phase === "languages" && root.store.languagesError) root.start() }
        function onDownloadEnded(src, trg, error) {
            if (src !== root.src || trg !== root.trg || root.phase !== "downloading") return
            if (error) { root.phase = "error"; root.error = "The models couldn't be downloaded. " + error; return }
            root.translateNow()
        }
    }
    // The page went elsewhere, or the tab away: the panel with it.
    Connections {
        target: root.tab
        ignoreUnknownSignals: true
        function onUrlChanged() { panel.close() }
    }
    Connections {
        target: root.win
        function onCurrentTabChanged() { panel.close() }
    }

    readonly property var download_: store && phase === "downloading" ? store.downloads[src + ">" + trg] : null

    QQC2.Popup {
        id: panel
        property real anchorX: 0
        property real anchorY: 0
        readonly property real margin: Kirigami.Units.smallSpacing * 2
        width: Math.min(Kirigami.Units.gridUnit * 26, (parent ? parent.width : 600) - 2 * margin)
        readonly property var spot: T.place(anchorX, anchorY, width, height, parent ? parent.width : 0, parent ? parent.height : 0, margin)
        x: spot.x
        y: spot.y
        padding: Kirigami.Units.largeSpacing
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
        onClosed: { root.request++; root.phase = "" }

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing

            // From and to.
            RowLayout {
                Layout.fillWidth: true
                enabled: root.store && root.store.languages.length > 0
                QQC2.ComboBox {
                    id: fromBox
                    Layout.fillWidth: true
                    model: root.store ? root.store.languages : []
                    textRole: "name"
                    valueRole: "code"
                    currentIndex: model.findIndex ? model.findIndex(l => l.code === root.src) : -1
                    displayText: currentIndex < 0 ? "Language?" : root.src === root.detected ? currentText + " (detected)" : currentText
                    onActivated: root.setLanguages(currentValue, root.trg)
                    QQC2.ToolTip.text: "The language of the selection"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                QQC2.ToolButton {
                    icon.name: "exchange-positions"
                    enabled: !!root.src && !!root.trg
                    onClicked: root.setLanguages(root.trg, root.src)
                    QQC2.ToolTip.text: "Swap the languages"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                QQC2.ComboBox {
                    id: toBox
                    Layout.fillWidth: true
                    model: root.store ? root.store.languages : []
                    textRole: "name"
                    valueRole: "code"
                    currentIndex: model.findIndex ? model.findIndex(l => l.code === root.trg) : -1
                    onActivated: root.setLanguages(root.src, currentValue)
                    QQC2.ToolTip.text: "The language to translate into"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                QQC2.ToolButton {
                    icon.name: "window-close"
                    onClicked: panel.close()
                    QQC2.ToolTip.text: "Close"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }

            // The selection, small.
            QQC2.Label {
                Layout.fillWidth: true
                text: root.text
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                opacity: 0.7
                font: Kirigami.Theme.smallFont
            }

            // Waiting.
            RowLayout {
                visible: ["languages", "checking", "translating"].indexOf(root.phase) >= 0
                QQC2.BusyIndicator { running: parent.visible; Layout.preferredHeight: Kirigami.Units.gridUnit * 1.5; Layout.preferredWidth: Layout.preferredHeight }
                QQC2.Label {
                    text: root.phase === "languages" ? "Getting the list of languages…" : root.phase === "checking" ? "Getting ready…" : "Translating…"
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: root.phase === "pick"
                wrapMode: Text.Wrap
                text: root.detected ? "There are no models for " + root.store.name(root.detected) + ". Choose another language above if it's a different one."
                                    : "Kite couldn't tell the language of the selection. Choose it above."
            }

            // Models to download.
            ColumnLayout {
                Layout.fillWidth: true
                visible: root.phase === "ask"
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: "To translate " + (root.store ? root.store.name(root.src) + " into " + root.store.name(root.trg) : "") +
                          " on this computer, Kite needs Mozilla's models for it: " + T.size(root.needBytes) + ", downloaded once."
                }
                RowLayout {
                    Layout.alignment: Qt.AlignRight
                    QQC2.CheckBox {
                        id: dontAsk
                        text: "Don't ask again"
                    }
                    QQC2.Button {
                        text: "Download"
                        icon.name: "download"
                        onClicked: {
                            if (dontAsk.checked) root.app.setPluginSetting(root.plugin, "askBeforeDownload", false)
                            root.download()
                        }
                    }
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                visible: root.phase === "downloading"
                QQC2.ProgressBar {
                    Layout.fillWidth: true
                    from: 0; to: 1
                    indeterminate: !root.download_ || root.download_.total <= 0
                    value: root.download_ && root.download_.total > 0 ? root.download_.done / root.download_.total : 0
                }
                QQC2.Label {
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: !root.download_ || root.download_.total <= 0 ? "Downloading the models…"
                        : "Downloading the models: " + T.size(root.download_.done) + " of " + T.size(root.download_.total)
                }
            }

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: root.phase === "error"
                type: Kirigami.MessageType.Error
                text: root.error
                actions: [Kirigami.Action { text: "Try Again"; icon.name: "view-refresh"; onTriggered: { root.store.ensureLanguages(); root.start() } }]
            }

            // The translation.
            QQC2.ScrollView {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(resultText.implicitHeight, Kirigami.Units.gridUnit * 14)
                visible: root.phase === "done"
                QQC2.TextArea {
                    id: resultText
                    text: root.result
                    textFormat: TextEdit.PlainText
                    readOnly: true
                    selectByMouse: true
                    wrapMode: TextEdit.Wrap
                    background: null
                    leftPadding: 0; rightPadding: 0
                }
            }
            RowLayout {
                Layout.fillWidth: true
                visible: root.phase === "done"
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: (root.cut ? "Only the first " + root.maxText.toLocaleString(Qt.locale(), "f", 0) + " characters. " : "") +
                          (root.src === root.trg ? "The selection is in that language already." : "Translated on this computer.")
                }
                QQC2.Button {
                    text: "Copy"
                    icon.name: "edit-copy"
                    onClicked: { Browser.copyText(root.result); root.win.toast("Translation copied", "edit-copy") }
                }
            }
        }
    }
}
