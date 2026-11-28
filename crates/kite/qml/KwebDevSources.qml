import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// The sources of kweb's developer tools (KwebDevTools.qml): the page's markup as it is
// now, its scripts and its style sheets, as text to read.
//
// What stands in the page is taken from there. A file is fetched again by the tools'
// script, as the page itself could (so from the cache where it is there, and not at
// all where the page may not read it: another site's file that isn't shared).
FocusScope {
    id: src

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { picker.forceActiveFocus() }

    // [{k: "doc" | "script" | "sheet", i: which of them, s: its address or what it is}]
    property var list: []
    property bool listed: false
    property int current: -1
    property string body: ""
    property string note: ""
    // The latest text asked for: an answer to an earlier one is dropped.
    property int asked: 0
    // (More than this is slow to lay out.)
    readonly property int most: 400000

    function read() {
        dev.call("sources", [], l => {
            list = l || []
            listed = true
            if (list.length > 0) show(0)
        })
    }
    onShownChanged: if (shown && !listed) read()
    Connections {
        target: src.dev
        function onGenerationChanged() {
            src.listed = false
            src.list = []
            src.current = -1
            src.body = ""
            src.note = ""
            if (src.shown) src.read()
        }
        function onSaid(m) {
            if (m.ev !== "source" || m.req !== src.asked) return
            if (m.error) src.note = m.error
            else src.take(m.text)
        }
    }
    function take(text) {
        note = text.length > most ? "Shown: the first " + most + " of " + text.length + " characters." : text === "" ? "It is empty." : ""
        body = text.length > most ? text.substring(0, most) : text
    }
    function show(i) {
        if (i < 0 || i >= list.length) return
        current = i
        body = ""
        note = "Reading…"
        const req = ++asked
        dev.call("sourceText", [list[i].k, list[i].i, req], r => {
            if (req !== asked) return
            if (!r) note = "The page didn't answer."
            else if (r.error) note = r.error
            else if (!r.wait) take(r.text)
        })
    }
    function label(s) {
        const kind = s.k === "doc" ? "Page" : s.k === "script" ? "Script" : "Style"
        const m = String(s.s).match(/^[a-z][a-z0-9+.-]*:\/\/[^\/?#]*([^?#]*)/i)
        const name = m ? (m[1].split("/").filter(x => x !== "").pop() || "/") : s.s
        return kind + ": " + name
    }
    readonly property string numbers: {
        let n = 1
        for (let i = body.indexOf("\n"); i >= 0; i = body.indexOf("\n", i + 1)) n++
        if (body === "" || n > 30000) return ""
        let out = "1"
        for (let i = 2; i <= n; i++) out += "\n" + i
        return out
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            QQC2.ComboBox {
                id: picker
                Layout.fillWidth: true
                model: src.list.map(src.label)
                currentIndex: src.current
                onActivated: index => src.show(index)
            }
            QQC2.ToolButton {
                icon.name: "edit-copy"
                text: "Copy the text"
                display: QQC2.AbstractButton.IconOnly
                enabled: src.body !== ""
                onClicked: Browser.copyText(src.body)
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ToolButton {
                icon.name: "view-refresh"
                text: "Read again"
                display: QQC2.AbstractButton.IconOnly
                onClicked: { const at = src.current; src.dev.call("sources", [], l => { src.list = l || []; src.show(Math.max(0, Math.min(at, src.list.length - 1))) }) }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            Layout.rightMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            visible: src.current >= 0
            elide: Text.ElideMiddle
            textFormat: Text.PlainText
            font: Kirigami.Theme.smallFont
            opacity: 0.75
            text: src.current >= 0 && src.current < src.list.length ? src.list[src.current].s + (src.list[src.current].k === "doc" ? " — the markup as it is now, not as it was sent" : "") : ""
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            visible: src.note !== ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: Kirigami.Theme.neutralTextColor
            text: src.note
        }
        QQC2.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Flickable {
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                contentWidth: lines.width
                contentHeight: lines.height
                Row {
                    id: lines
                    spacing: Kirigami.Units.largeSpacing
                    leftPadding: Kirigami.Units.smallSpacing
                    Text {
                        visible: text !== ""
                        horizontalAlignment: Text.AlignRight
                        textFormat: Text.PlainText
                        font.family: src.dev.mono
                        color: src.dev.dimColor
                        text: src.numbers
                    }
                    TextEdit {
                        readOnly: true
                        selectByMouse: true
                        textFormat: TextEdit.PlainText
                        font.family: src.dev.mono
                        color: Kirigami.Theme.textColor
                        selectedTextColor: Kirigami.Theme.highlightedTextColor
                        selectionColor: Kirigami.Theme.highlightColor
                        text: src.body
                    }
                }
            }
        }
    }
}
