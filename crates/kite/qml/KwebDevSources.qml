import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "sourcepretty.js" as Pretty

// The sources of kweb's developer tools (KwebDevTools.qml): the page's markup as it is
// now, its scripts and its style sheets, as text to read. A sidebar lists them in groups
// (Page, Script, Style) by name; the one chosen is shown in the middle with its lines
// numbered, coloured by KDE's syntax highlighting (KwebDevHighlight.qml, where the
// module is there) and laid out where it came minified ("Pretty print").
//
// What stands in the page is taken from there. A file is fetched again by the tools'
// script, as the page itself could (so from the cache where it is there, and not at
// all where the page may not read it: another site's file that isn't shared).
FocusScope {
    id: src

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { side.forceActiveFocus() }

    // [{k: "doc" | "script" | "sheet", i: which of them, s: its address or what it is}]
    property var list: []
    property bool listed: false
    property int current: -1
    // The text as it came, and as it is shown (laid out, or as it came).
    property string raw: ""
    property string body: ""
    property string note: ""
    // Lay the text out: on for what came minified, until switched.
    property bool pretty: false
    property bool prettyChosen: false
    // The latest text asked for: an answer to an earlier one is dropped.
    property int asked: 0
    // (More than this is slow to lay out; colours up to the less.)
    readonly property int most: 400000
    readonly property int mostColoured: 200000
    property string filter: ""

    readonly property var groups: [{k: "doc", title: "Page"}, {k: "script", title: "Script"}, {k: "sheet", title: "Style"}]
    // The sidebar's rows: each group's heading, then its entries by name.
    readonly property var rows: {
        const out = [], f = filter.toLowerCase()
        for (const g of groups) {
            const items = []
            list.forEach((s, i) => { if (s.k === g.k && (f === "" || String(s.s).toLowerCase().includes(f))) items.push({kind: "item", at: i, name: name(s), full: s.s}) })
            if (items.length === 0) continue
            out.push({kind: "group", title: g.title, count: items.length})
            for (const it of items) out.push(it)
        }
        return out
    }

    function read(keep) {
        dev.call("sources", [], l => {
            list = l || []
            listed = true
            if (list.length > 0) show(keep === undefined ? 0 : Math.max(0, Math.min(keep, list.length - 1)))
        })
    }
    onShownChanged: if (shown && !listed) read()
    Connections {
        target: src.dev
        function onGenerationChanged() {
            src.listed = false
            src.list = []
            src.current = -1
            src.raw = ""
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
    // What came: laid out if it is to be (or if it looks minified and nothing was chosen).
    function take(text) {
        const kind = current >= 0 ? list[current].k : ""
        raw = text
        if (!prettyChosen) pretty = kind !== "doc" && Pretty.looksMinified(text)
        layOut()
    }
    function layOut() {
        const kind = current >= 0 ? list[current].k : ""
        let text = raw
        if (pretty && kind === "script") text = Pretty.script(raw)
        else if (pretty && kind === "sheet") text = Pretty.sheet(raw)
        note = text.length > most ? "Shown: the first " + most.toLocaleString(Qt.locale("en_US"), "f", 0) + " of " + text.length.toLocaleString(Qt.locale("en_US"), "f", 0) + " characters." : text === "" ? "It is empty." : ""
        body = text.length > most ? text.substring(0, most) : text
    }
    function show(i) {
        if (i < 0 || i >= list.length) return
        current = i
        raw = ""
        body = ""
        note = "Reading…"
        prettyChosen = false
        fetchText()
    }
    // The text asked for; the page's markup is laid out by the page (its tree).
    function fetchText() {
        const i = current
        const req = ++asked
        dev.call("sourceText", [list[i].k, list[i].i, req, list[i].k === "doc" && pretty], r => {
            if (req !== asked) return
            if (!r) note = "The page didn't answer."
            else if (r.error) note = r.error
            else if (!r.wait) take(r.text)
        })
    }
    function setPretty(on) {
        pretty = on
        prettyChosen = true
        if (current >= 0 && list[current].k === "doc") { note = "Reading…"; fetchText() }
        else layOut()
    }
    // A source's name: its file's, or what it is (a script in the page).
    function name(s) {
        const m = String(s.s).match(/^[a-z][a-z0-9+.-]*:\/\/([^\/?#]*)([^?#]*)/i)
        if (!m) return s.s
        if (s.k === "doc") return m[2].split("/").filter(x => x !== "").pop() || m[1]
        return m[2].split("/").filter(x => x !== "").pop() || m[1]
    }
    function step(by) {
        const items = rows.map((r, i) => [r, i]).filter(p => p[0].kind === "item")
        if (items.length === 0) return
        let at = items.findIndex(p => p[0].at === current) + by
        at = Math.max(0, Math.min(items.length - 1, at))
        show(items[at][0].at)
        side.positionViewAtIndex(items[at][1], ListView.Contain)
    }
    readonly property string numbers: {
        let n = 1
        for (let i = body.indexOf("\n"); i >= 0; i = body.indexOf("\n", i + 1)) n++
        if (body === "" || n > 30000) return ""
        let out = "1"
        for (let i = 2; i <= n; i++) out += "\n" + i
        return out
    }

    QQC2.SplitView {
        anchors.fill: parent
        orientation: Qt.Horizontal

        // ---- the sidebar ----
        ColumnLayout {
            QQC2.SplitView.preferredWidth: Math.max(Kirigami.Units.gridUnit * 11, src.width * 0.28)
            QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 8
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
                spacing: 2
                Kirigami.SearchField {
                    // (Ctrl+F stays the window's.)
                    focusSequences: []
                    Layout.fillWidth: true
                    placeholderText: "Filter…"
                    onTextChanged: src.filter = text.trim()
                }
                QQC2.ToolButton {
                    icon.name: "view-refresh"
                    text: "Read again"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: src.read(src.current)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            ListView {
                id: side
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                focus: true
                boundsBehavior: Flickable.StopAtBounds
                reuseItems: false
                model: src.rows
                QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
                FontMetrics { id: metrics; font.family: src.dev.mono }
                Keys.onUpPressed: src.step(-1)
                Keys.onDownPressed: src.step(1)
                Keys.onEscapePressed: src.dev.wt.focusPage()
                Kirigami.PlaceholderMessage {
                    anchors.centerIn: parent
                    width: parent.width - Kirigami.Units.gridUnit * 2
                    visible: side.count === 0 && src.listed
                    text: src.filter !== "" ? "Nothing matches the filter" : "Nothing to show"
                }
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool group: modelData.kind === "group"
                    readonly property bool chosen: !group && modelData.at === src.current
                    width: side.width
                    height: group ? groupLabel.implicitHeight + Kirigami.Units.smallSpacing * 2 : Math.round(metrics.height) + Kirigami.Units.smallSpacing * 2
                    Rectangle {
                        anchors.fill: parent
                        color: row.group ? Qt.alpha(Kirigami.Theme.textColor, 0.06)
                             : row.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : "transparent"
                    }
                    HoverHandler { id: hover }
                    TapHandler { enabled: !row.group; onTapped: { side.forceActiveFocus(); src.show(row.modelData.at) } }
                    QQC2.ToolTip.text: row.group ? "" : row.modelData.full
                    QQC2.ToolTip.visible: hover.hovered && !row.group
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    RowLayout {
                        visible: row.group
                        anchors.fill: parent
                        anchors.leftMargin: Kirigami.Units.smallSpacing
                        anchors.rightMargin: Kirigami.Units.smallSpacing
                        QQC2.Label {
                            id: groupLabel
                            Layout.fillWidth: true
                            font.bold: true
                            text: row.group ? row.modelData.title : ""
                        }
                        QQC2.Label {
                            text: row.group ? String(row.modelData.count) : ""
                            opacity: 0.6
                            font: Kirigami.Theme.smallFont
                        }
                    }
                    Text {
                        visible: !row.group
                        x: Kirigami.Units.gridUnit
                        width: parent.width - x - Kirigami.Units.smallSpacing
                        anchors.verticalCenter: parent.verticalCenter
                        elide: Text.ElideMiddle
                        textFormat: Text.PlainText
                        font.family: src.dev.mono
                        color: row.chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        text: row.group ? "" : row.modelData.name
                    }
                }
            }
        }

        // ---- the chosen source ----
        ColumnLayout {
            QQC2.SplitView.fillWidth: true
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideMiddle
                    textFormat: Text.PlainText
                    font: Kirigami.Theme.smallFont
                    opacity: 0.75
                    text: src.current >= 0 && src.current < src.list.length ? src.list[src.current].s + (src.list[src.current].k === "doc" ? " — the markup as it is now, not as it was sent" : "") : ""
                }
                QQC2.CheckBox {
                    text: "Pretty print"
                    enabled: src.current >= 0
                    checked: src.pretty
                    onToggled: src.setPretty(checked)
                    QQC2.ToolTip.text: "Laid out a statement or element a line, indented (on by itself for what came minified)"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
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
                        topPadding: Kirigami.Units.smallSpacing
                        Text {
                            visible: text !== ""
                            horizontalAlignment: Text.AlignRight
                            textFormat: Text.PlainText
                            font.family: src.dev.mono
                            color: src.dev.dimColor
                            text: src.numbers
                        }
                        TextEdit {
                            id: code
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
    // Colours for the text (none where KDE's syntax highlighting isn't there, or the
    // text is long).
    Loader {
        active: src.body !== "" && src.body.length <= src.mostColoured && src.current >= 0
        source: "KwebDevHighlight.qml"
        onLoaded: {
            item.target = code
            item.kind = Qt.binding(() => src.current >= 0 && src.current < src.list.length ? src.list[src.current].k : "script")
            item.dark = Qt.binding(() => Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark)
        }
    }
}
