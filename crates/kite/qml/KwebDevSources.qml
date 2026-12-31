import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "sourcepretty.js" as Pretty
import "sourcemap.js" as SourceMap
import "plaintext.js" as PlainText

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

    // [{k: "doc" | "script" | "sheet", i: the number the script in the page has for it, s: its
    // address or what it is}]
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
    // (More than this is slow to lay out: a text not laid out, whose lines can be very
    // long; laid out, its blocks of lines are made as they come into sight.)
    readonly property int most: 400000
    readonly property int mostLaidOut: 4000000
    property string filter: ""
    // A line to go to once the text it is in has come (openAt).
    property int wantLine: 0

    // (Original: the files the scripts' and style sheets' source maps were made from.)
    readonly property var groups: [{k: "doc", title: "Page"}, {k: "script", title: "Script"}, {k: "sheet", title: "Style"}, {k: "orig", title: "Original"}]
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

    // `keep`: the source to go on showing, if it is still there.
    function read(keep) {
        dev.call("sources", [], l => {
            current = -1
            list = l || []
            listed = true
            // (With the originals of the maps that are there.)
            loadMaps()
            const same = keep ? list.findIndex(s => s.k === keep.k && s.s === keep.s && (keep.k === "orig" || s.i === keep.i)) : -1
            const alike = keep && same < 0 ? list.findIndex(s => s.k === keep.k && s.s === keep.s) : same
            if (list.length > 0) show(Math.max(0, alike))
        })
    }
    // ---- source maps: the original files ----
    // (An address of a file, not what a script in the page is called.)
    function isAddress(t) { return /^[a-z][a-z0-9+.-]*:/i.test(String(t)) }
    // Asks for the maps of the scripts and style sheets listed (no more than 100).
    function loadMaps() {
        let n = 0
        for (const s of list) {
            if ((s.k !== "script" && s.k !== "sheet") || ++n > 100) continue
            dev.loadMap(s.k, s.i, isAddress(s.s) ? s.s : "")
        }
        addOriginals()
    }
    // The list with the files the maps that have come name, under Original (each once).
    function addOriginals() {
        const base = list.filter(s => s.k !== "orig")
        const seen = new Set()
        const originals = []
        for (const s of base) {
            if (s.k !== "script" && s.k !== "sheet") continue
            const key = dev.mapKey(s.k, s.i, isAddress(s.s) ? s.s : "")
            const e = dev.maps[key]
            if (!e || e.state !== "ok") continue
            e.map.sources.forEach((url, idx) => {
                if (seen.has(url)) return
                seen.add(url)
                originals.push({k: "orig", s: url, key: key, idx: idx})
            })
        }
        const was = current >= 0 && current < list.length ? list[current] : null
        if (originals.length === list.length - base.length && originals.every((o, j) => list[base.length + j].s === o.s)) return
        list = base.concat(originals)
        // (What was shown stays chosen.)
        if (was && was.k === "orig") current = list.findIndex(s => s.k === "orig" && s.s === was.s)
    }
    Connections {
        target: src.dev
        function onMapsUpdated() { if (src.listed) src.addOriginals() }
    }
    // What highlights a file: an original's kind by its name.
    function kindOf(s) {
        if (!s) return ""
        if (s.k !== "orig") return s.k
        if (/\.(m?[jt]sx?|cjs|cts|mts)(\?|$)/i.test(s.s)) return "script"
        if (/\.(css|scss|sass|less)(\?|$)/i.test(s.s)) return "sheet"
        if (/\.(html?|vue|svelte)(\?|$)/i.test(s.s)) return "doc"
        return ""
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
            if ((m.ev !== "source" && m.ev !== "fetched") || m.req !== src.asked) return
            if (m.error) src.note = m.error
            else src.take(m.text)
        }
    }
    // What came: laid out if it is to be (or if it looks minified and nothing was chosen).
    function take(text) {
        const kind = current >= 0 ? list[current].k : ""
        // (An original is no minified file.)
        if (kind === "orig" && !prettyChosen) pretty = false
        raw = text
        // (Going to a line: as it came, which is what the line counts.)
        if (wantLine > 0) { pretty = false; prettyChosen = true }
        else if (!prettyChosen) pretty = kind !== "doc" && kind !== "orig" && Pretty.looksMinified(text)
        layOut()
        if (wantLine > 0) {
            const n = wantLine
            wantLine = 0
            Qt.callLater(() => code.goToLine(n))
        }
    }
    function layOut() {
        const kind = current >= 0 ? list[current].k : ""
        let text = raw
        if (pretty && kind === "script") text = Pretty.script(raw)
        else if (pretty && kind === "sheet") text = Pretty.sheet(raw)
        const limit = pretty ? mostLaidOut : most
        note = text.length > limit ? "Shown: the first " + limit.toLocaleString(Qt.locale("en_US"), "f", 0) + " of " + text.length.toLocaleString(Qt.locale("en_US"), "f", 0) + " characters." : text === "" ? "It is empty." : ""
        body = text.length > limit ? text.substring(0, limit) : text
    }
    // `line`: to go to, once the text has come.
    function show(i, line) {
        if (i < 0 || i >= list.length) return
        wantLine = line || 0
        code.markLine = 0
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
        // An original: the text the map holds, else the file fetched by its address.
        if (list[i].k === "orig") {
            const e = dev.maps[list[i].key]
            const text = e && e.map ? e.map.contents[list[i].idx] : null
            if (text !== null && text !== undefined) { take(text); return }
            dev.call("fetchText", [list[i].s, req], r => {
                if (req !== asked) return
                if (!r) note = "The page didn't answer."
                else if (r.error) note = r.error
            })
            return
        }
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
    // A script's place, from a console line: the source with that address (a script
    // of its own, else the page it is in) at that line.
    function openAt(url, line) {
        if (!listed) {
            dev.call("sources", [], l => {
                list = l || []
                listed = true
                // (With the originals of the maps that are there: the console's.)
                loadMaps()
                openAt(url, line)
            })
            return
        }
        let i = list.findIndex(s => s.k === "script" && s.s === url)
        if (i < 0) i = list.findIndex(s => s.s === url)
        if (i < 0) {
            note = "Not among the page's sources: " + url
            return
        }
        const row = rows.findIndex(r => r.kind === "item" && r.at === i)
        if (row >= 0) side.positionViewAtIndex(row, ListView.Contain)
        if (i === current && raw !== "") {
            if (pretty) { pretty = false; prettyChosen = true; layOut() }
            Qt.callLater(() => code.goToLine(line))
            return
        }
        show(i, line)
        prettyChosen = true
    }
    // A source's name: its file's, or what it is (a script in the page).
    function name(s) {
        if (s.k === "orig") return SourceMap.shortName(s.s)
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
                KiteToolButton {
                    icon.name: "view-refresh"
                    text: "Read again"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: src.read(src.list[src.current])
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
                QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: sideBar }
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
                    width: side.width - (sideBar.visible ? sideBar.width : 0)
                    height: group ? groupLabel.implicitHeight + Kirigami.Units.smallSpacing * 2 : Math.round(metrics.height) + Kirigami.Units.smallSpacing * 2
                    Rectangle {
                        anchors.fill: parent
                        color: row.group ? Qt.alpha(Kirigami.Theme.textColor, 0.06)
                             : row.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : "transparent"
                    }
                    HoverHandler { id: hover }
                    TapHandler { enabled: !row.group; onTapped: { side.forceActiveFocus(); src.show(row.modelData.at) } }
                    QQC2.ToolTip.text: row.group ? "" : PlainText.tipText(row.modelData.full)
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
                KiteToolButton {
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
            KwebDevCode {
                id: code
                Layout.fillWidth: true
                moreItems: src.current >= 0 && src.current < src.list.length && /^[a-z][a-z0-9+.-]*:/i.test(String(src.list[src.current].s))
                           ? [{text: "Copy Address", icon: "edit-copy", copy: String(src.list[src.current].s)}] : []
                Layout.fillHeight: true
                dev: src.dev
                text: src.body
                kind: src.current >= 0 && src.current < src.list.length ? src.kindOf(src.list[src.current]) : ""
            }
        }
    }
}
