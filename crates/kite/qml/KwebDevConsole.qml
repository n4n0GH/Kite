import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// The console of kweb's developer tools (KwebDevTools.qml): what the page writes to
// its console, and a line to evaluate code in the page.
//
// The page's lines come as text (KwebView.consoleMessage); the latest ones from before
// the tools were opened are the page's view's to give (KwebPage.consoleLines). What is
// evaluated here comes back described by the tools' script: a value that holds others
// can be opened, and its parts are asked for then.
//
// One list holds everything: a line, and under an opened value its parts as rows of
// their own, further in.
FocusScope {
    id: con

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { input.forceActiveFocus() }

    // Lines stay when the tab goes to another page.
    property bool preserve: false
    property string filter: ""
    property var levels: ({error: true, warning: true, info: true, debug: true})
    // What was evaluated, oldest first, and where Up and Down are in it (-1: at the
    // line being written, which is kept meanwhile).
    property var history: []
    property int historyAt: -1
    property string draft: ""
    property int errors: 0
    property int warnings: 0

    // kind: "msg" a line of the page, "in" code that was evaluated, "out" what it gave,
    // "err" what it failed with, "prop" a part of an opened value, "note" a remark of
    // the tools. vt: the value's kind (for its colour). oid: the number the value is
    // kept under by the script (0: nothing to open). lazy: a getter not called yet, of
    // the object `owner`. hit: passes the filter.
    // A table of console.table: a heading row, the rows in turn on a lighter and a darker
    // ground, columns as wide as their text needs (cut down where the console is narrow,
    // their cells wrapping), across the console's width; a click on a heading sorts by
    // that column (again: the other way).
    component ConsoleTable: Item {
        id: tbl
        // The table as console.table's JSON: {group, headers, rows}.
        property string json
        readonly property var parsed: { try { return JSON.parse(tbl.json || "null") } catch (e) { return null } }
        readonly property var headers: parsed ? parsed.headers : []
        property int sortBy: -1
        property bool ascending: true
        readonly property var rows: {
            const rows = parsed ? parsed.rows.slice() : []
            if (sortBy < 0) return rows
            const k = sortBy, dir = ascending ? 1 : -1
            const num = v => v !== "" && !isNaN(Number(v))
            return rows.sort((a, b) => {
                const x = a[k] ?? "", y = b[k] ?? ""
                return dir * (num(x) && num(y) ? Number(x) - Number(y) : x.localeCompare(y))
            })
        }
        readonly property real pad: Kirigami.Units.smallSpacing * 1.5
        function shown(v) { return v.length >= 2 && v[0] === '"' && v[v.length - 1] === '"' ? v.substring(1, v.length - 1) : v }
        // Each column's width: what its widest cell needs (up to 40 characters), then the
        // room left shared out by that, or all cut down by it where there is too little.
        readonly property var widths: {
            const n = headers.length
            if (n === 0) return []
            const need = []
            for (let i = 0; i < n; i++) {
                let w = cellMetrics.advanceWidth(String(headers[i])) + Kirigami.Units.gridUnit
                for (const r of (parsed ? parsed.rows : []))
                    w = Math.max(w, cellMetrics.advanceWidth(shown(String(r[i] ?? "")).substring(0, 40)))
                need.push(w + pad * 2)
            }
            const total = need.reduce((a, b) => a + b, 0)
            // Room to spare: shared out by what each needs.
            if (total <= tbl.width) return need.map(w => w * tbl.width / total)
            // Too little: narrow columns keep what they need, the wide ones share the rest
            // evenly (and wrap).
            const out = need.slice()
            let left = tbl.width, open = need.map((_, i) => i)
            for (;;) {
                const share = left / open.length
                const fit = open.filter(i => need[i] <= share)
                if (fit.length === 0 || fit.length === open.length) break
                for (const i of fit) left -= need[i]
                open = open.filter(i => need[i] > share)
            }
            for (const i of open) out[i] = Math.max(Kirigami.Units.gridUnit * 2, left / open.length)
            return out
        }
        implicitHeight: column.implicitHeight + 2
        FontMetrics { id: cellMetrics; font.family: con.dev.mono }
        Rectangle {
            anchors.fill: column
            anchors.margins: -1
            color: "transparent"
            border.color: Qt.alpha(Kirigami.Theme.textColor, 0.18)
            radius: 3
        }
        Column {
            id: column
            width: tbl.width
            Repeater {
                // (The heading row is row -1.)
                model: tbl.rows.length + 1
                delegate: Item {
                    id: tr
                    required property int index
                    readonly property bool heading: index === 0
                    readonly property var cells: heading ? tbl.headers : tbl.rows[index - 1]
                    width: column.width
                    height: cellsRow.implicitHeight
                    Rectangle {
                        anchors.fill: parent
                        color: tr.heading ? Qt.alpha(Kirigami.Theme.textColor, 0.10)
                             : tr.index % 2 === 0 ? Qt.alpha(Kirigami.Theme.textColor, 0.045) : "transparent"
                    }
                    Rectangle {
                        visible: !tr.heading
                        width: parent.width
                        height: 1
                        color: Qt.alpha(Kirigami.Theme.textColor, 0.07)
                    }
                    Row {
                        id: cellsRow
                        Repeater {
                            model: tbl.headers.length
                            delegate: Item {
                                id: cell
                                required property int index
                                width: tbl.widths[index] || 0
                                implicitHeight: cellText.implicitHeight + tbl.pad
                                Text {
                                    id: cellText
                                    x: tbl.pad
                                    y: tbl.pad / 2
                                    width: parent.width - tbl.pad * 2 - (tr.heading ? sortMark.width : 0)
                                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                    textFormat: Text.PlainText
                                    font.family: con.dev.mono
                                    font.bold: tr.heading
                                    color: tr.heading ? Kirigami.Theme.textColor : cell.index === 0 ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor
                                    // (A string without its quotes, as Firefox shows them.)
                                    text: tbl.shown(String((tr.cells || [])[cell.index] ?? ""))
                                }
                                // Which way the table is sorted by this column.
                                Text {
                                    id: sortMark
                                    anchors.right: parent.right
                                    anchors.rightMargin: tbl.pad
                                    y: tbl.pad / 2
                                    visible: tr.heading && tbl.sortBy === cell.index
                                    text: tbl.ascending ? "▴" : "▾"
                                    color: Kirigami.Theme.highlightColor
                                }
                                // the line between this column and the next
                                Rectangle {
                                    visible: cell.index < tbl.headers.length - 1
                                    anchors.right: parent.right
                                    width: 1
                                    height: tr.height
                                    color: Qt.alpha(Kirigami.Theme.textColor, 0.12)
                                }
                                TapHandler {
                                    enabled: tr.heading
                                    onTapped: {
                                        if (tbl.sortBy === cell.index) tbl.ascending = !tbl.ascending
                                        else { tbl.sortBy = cell.index; tbl.ascending = true }
                                    }
                                }
                                HoverHandler { enabled: tr.heading; cursorShape: Qt.PointingHandCursor }
                            }
                        }
                    }
                }
            }
        }
    }

    ListModel { id: log }
    function row(kind, text, more) {
        return Object.assign({kind: kind, level: "info", key: "", text: text, vt: "", depth: 0, oid: 0, owner: 0, lazy: false, sym: false,
                              open: false, count: 1, nid: 0, dim: false, hit: true, table: ""}, more || {})
    }
    function passes(r) {
        // (console.log goes with Info, as in other browsers' tools.)
        if (r.kind === "msg" && !levels[r.level === "log" ? "info" : r.level]) return false
        return filter === "" || r.text.toLowerCase().includes(filter.toLowerCase())
    }
    function add(r) {
        const atEnd = view.atYEnd
        r.hit = passes(r)
        log.append(r)
        // (Not without end: the oldest lines go, whole.)
        if (log.count > 4000) {
            log.remove(0, 500)
            while (log.count > 0 && log.get(0).depth > 0) log.remove(0)
        }
        if (atEnd) Qt.callLater(view.positionViewAtEnd)
    }
    function refilter() {
        let hit = true
        for (let i = 0; i < log.count; i++) {
            const r = log.get(i)
            // (A value's parts go with their line.)
            if (r.depth === 0) hit = passes(r)
            if (r.hit !== hit) log.setProperty(i, "hit", hit)
        }
    }
    onFilterChanged: refilter()
    onLevelsChanged: refilter()
    function clear() {
        log.clear()
        errors = 0
        warnings = 0
        dev.call("release", [], null)
    }

    // A line of the page's console.
    function said(level, message) {
        // console.table: the table as data ({group, headers, rows}), laid out as a table;
        // its text (for the filter and copying) the cells, a tab apart.
        if (level === "table") {
            let t = null
            try { t = JSON.parse(message) } catch (e) {}
            if (t && Array.isArray(t.headers) && Array.isArray(t.rows)) {
                const flat = [t.headers].concat(t.rows).map(r => r.join("\t")).join("\n")
                add(row("table", flat, {level: "log", table: message}))
                return
            }
            level = "log"
        }
        if (level === "error") errors++
        else if (level === "warning") warnings++
        // The same line again counts up the one before.
        const last = log.count > 0 ? log.get(log.count - 1) : null
        if (last && last.kind === "msg" && last.level === level && last.text === message) { log.setProperty(log.count - 1, "count", last.count + 1); return }
        add(row("msg", message, {level: level}))
    }
    Connections {
        target: con.dev.page
        ignoreUnknownSignals: true
        function onConsoleMessage(level, message) { con.said(level, message) }
    }
    // What the page said before the tools were opened: its latest lines, which the
    // page's view keeps (KwebPage.consoleLines).
    Component.onCompleted: {
        const before = dev.page && dev.page.consoleLines ? dev.page.consoleLines : []
        for (const l of before) said(l.level, l.text)
    }
    Connections {
        target: con.dev
        function onNavigating(url) {
            if (!con.preserve) con.clear()
            else con.add(con.row("note", "Navigated to " + url))
        }
        function onSaid(m) {
            // A promise that was shown has settled.
            if (m.ev !== "settled") return
            for (let i = log.count - 1; i >= 0; i--) {
                const r = log.get(i)
                if (r.oid !== m.id || r.kind === "prop") continue
                log.setProperty(i, "text", "Promise {<" + m.how + ">: " + con.inner(m.v) + "}")
                if (m.how === "rejected") log.setProperty(i, "vt", "error")
                break
            }
        }
    }

    // A value as text inside another's line.
    function inner(d) { return d.t === "string" ? JSON.stringify(d.s) : d.s }
    // The row of a value: `d` as the script describes it ({t, s, id, nid, n}).
    function valueRow(kind, d, more) {
        let text = d.s
        if (d.t === "string") {
            // (A part's text on one line; a result's as it is, in quotes.)
            text = kind === "prop" ? JSON.stringify(d.s) : "\"" + d.s + "\""
            if (d.n > d.s.length) text += " (" + d.n + " characters)"
        }
        return row(kind, text, Object.assign({vt: d.t, oid: d.id || 0, nid: d.nid || 0}, more || {}))
    }
    function addValue(d) { add(valueRow("out", d)) }

    function run() {
        const code = input.text
        if (code.trim() === "") return
        if (history.length === 0 || history[history.length - 1] !== code) history.push(code)
        if (history.length > 200) history.shift()
        historyAt = -1
        draft = ""
        input.text = ""
        add(row("in", code))
        Qt.callLater(view.positionViewAtEnd)
        const from = log.count
        dev.evaluate(code, r => {
            if (!r) add(row("err", "No answer from the page.", {vt: "error"}))
            else if (r.err) {
                // The engine has written the same error to the page's console: once is enough.
                for (let i = log.count - 1; i >= Math.max(0, from); i--) {
                    const l = log.get(i)
                    if (l.kind === "msg" && l.level === "error" && l.count === 1 && l.text.startsWith("Error at") && l.text.endsWith(r.err.message)) { log.remove(i); errors--; break }
                }
                // (Where in the line that was typed says nothing.)
                const stack = r.err.stack.trim().split("\n").filter(l => l !== "" && !/^@:\d+:\d+$/.test(l))
                add(row("err", "Uncaught: " + r.err.message + (stack.length > 0 ? "\n" + stack.map(l => "    " + l).join("\n") : ""), {vt: "error"}))
            } else add(valueRow("out", r.ok))
            Qt.callLater(view.positionViewAtEnd)
        })
    }
    // Up and Down through what was evaluated before.
    function recall(by) {
        if (history.length === 0) return
        if (historyAt < 0) {
            if (by > 0) return
            draft = input.text
            historyAt = history.length - 1
        } else {
            historyAt += by
            if (historyAt >= history.length) { historyAt = -1; input.text = draft; input.cursorPosition = input.length; return }
            if (historyAt < 0) historyAt = 0
        }
        input.text = history[historyAt]
        input.cursorPosition = input.length
    }

    // Opens a value (its parts become rows under it) or closes it.
    function toggle(index) {
        const r = log.get(index)
        if (r.oid <= 0) return
        if (r.open) {
            let n = 0
            while (index + 1 + n < log.count && log.get(index + 1 + n).depth > r.depth) n++
            log.remove(index + 1, n)
            log.setProperty(index, "open", false)
            return
        }
        const oid = r.oid, depth = r.depth, hit = r.hit
        dev.call("props", [oid], got => {
            // (The list can have moved on meanwhile: the row is looked for again.)
            let at = -1
            for (let i = Math.min(index, log.count - 1); i >= 0; i--) if (log.get(i).oid === oid && log.get(i).depth === depth) { at = i; break }
            if (at < 0) for (let i = index + 1; i < log.count; i++) if (log.get(i).oid === oid && log.get(i).depth === depth) { at = i; break }
            if (at < 0 || log.get(at).open) return
            const rows = []
            if (!got) rows.push(row("prop", "(no longer kept: evaluate it again)", {depth: depth + 1, vt: "undefined", hit: hit}))
            else {
                for (const p of got.rows) {
                    const more = {depth: depth + 1, key: p.k, dim: !!p.d, sym: !!p.y, hit: hit}
                    if (p.g) rows.push(row("prop", "(…)", Object.assign(more, {lazy: true, owner: p.p || oid})))
                    else rows.push(valueRow("prop", p.v, more))
                }
                if (got.more > 0) rows.push(row("prop", "… and " + got.more + " more", {depth: depth + 1, vt: "undefined", hit: hit}))
                if (got.rows.length === 0) rows.push(row("prop", "(nothing in it)", {depth: depth + 1, vt: "undefined", hit: hit}))
            }
            for (let i = 0; i < rows.length; i++) log.insert(at + 1 + i, rows[i])
            log.setProperty(at, "open", true)
        })
    }
    // Calls a getter that was listed and not called.
    function fetch(index) {
        const r = log.get(index)
        if (!r.lazy) return
        const key = r.key, owner = r.owner, depth = r.depth
        dev.call("getter", [owner, key, r.sym], d => {
            if (index >= log.count) return
            const now = log.get(index)
            if (!now.lazy || now.key !== key || now.owner !== owner) return
            log.set(index, d ? valueRow("prop", d, {depth: depth, key: key, dim: now.dim, sym: now.sym, hit: now.hit})
                             : row("prop", "(no longer kept)", {depth: depth, key: key, vt: "undefined", hit: now.hit}))
        })
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            QQC2.ToolButton {
                icon.name: "edit-clear-history"
                text: "Clear the console"
                display: QQC2.AbstractButton.IconOnly
                onClicked: { con.clear(); input.forceActiveFocus() }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            Kirigami.SearchField {
                // (Ctrl+F stays the window's.)
                focusSequences: []
                Layout.fillWidth: true
                placeholderText: "Filter…"
                onTextChanged: con.filter = text
            }
            QQC2.ToolButton {
                id: levelsButton
                text: "Levels"
                icon.name: "view-filter"
                down: levelsMenu.visible
                onClicked: levelsMenu.visible ? levelsMenu.close() : levelsMenu.popup(levelsButton, 0, levelsButton.height)
                QQC2.Menu {
                    id: levelsMenu
                    Repeater {
                        model: [{level: "error", text: "Errors"}, {level: "warning", text: "Warnings"}, {level: "info", text: "Info"}, {level: "debug", text: "Debug"}]
                        delegate: QQC2.MenuItem {
                            required property var modelData
                            text: modelData.text
                            checkable: true
                            checked: con.levels[modelData.level]
                            onTriggered: con.levels = Object.assign({}, con.levels, {[modelData.level]: checked})
                        }
                    }
                }
            }
            QQC2.CheckBox {
                text: "Keep on navigation"
                checked: con.preserve
                onToggled: con.preserve = checked
                QQC2.ToolTip.text: "Lines stay when the tab goes to another page"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            id: view
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: log
            boundsBehavior: Flickable.StopAtBounds
            reuseItems: false
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: log.count === 0
                icon.name: "utilities-terminal"
                text: "Nothing in the console"
                explanation: "What the page writes to its console shows here."
            }
            delegate: Item {
                id: line
                required property int index
                required property string kind
                required property string level
                required property string key
                required property string text
                required property string vt
                required property int depth
                required property int oid
                required property bool lazy
                required property bool open
                required property int count
                required property int nid
                required property bool dim
                required property bool hit
                required property string table
                readonly property bool bad: kind === "err" || (kind === "msg" && level === "error")
                readonly property bool warn: kind === "msg" && level === "warning"
                // console.info in light blue, console.debug in yellow, as their ground and
                // the mark in the gutter (an "i", a bug).
                readonly property bool info: kind === "msg" && level === "info"
                readonly property bool debug: kind === "msg" && level === "debug"
                readonly property color infoColor: Qt.rgba(0.35, 0.68, 1.0, 1)
                readonly property color debugColor: Qt.rgba(0.93, 0.76, 0.08, 1)
                width: view.width
                height: !hit ? 0 : line.kind === "table" ? tableView.implicitHeight + 8 : Math.max(value.implicitHeight, keyLabel.implicitHeight) + 4
                visible: hit
                // Errors and warnings stand out by their ground too.
                Rectangle {
                    anchors.fill: parent
                    visible: line.depth === 0 && (line.bad || line.warn || line.info || line.debug)
                    color: Qt.alpha(line.bad ? Kirigami.Theme.negativeTextColor : line.warn ? Kirigami.Theme.neutralTextColor
                                    : line.info ? line.infoColor : line.debugColor, line.debug ? 0.16 : 0.12)
                }
                Rectangle {
                    visible: line.depth === 0 && line.index > 0
                    width: parent.width
                    height: 1
                    color: Qt.alpha(Kirigami.Theme.textColor, 0.08)
                }
                // What kind of line it is.
                Text {
                    x: Kirigami.Units.smallSpacing
                    y: 2
                    width: Kirigami.Units.gridUnit
                    horizontalAlignment: Text.AlignHCenter
                    visible: line.depth === 0 && !line.info && !line.debug
                    font.family: con.dev.mono
                    text: line.kind === "in" ? "›" : line.kind === "out" ? "‹" : line.bad ? "✕" : line.warn ? "!" : line.kind === "note" ? "→" : ""
                    color: line.bad ? Kirigami.Theme.negativeTextColor : line.warn ? Kirigami.Theme.neutralTextColor : line.kind === "in" ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
                }
                // (The "i" and the bug drawn here, the same in every icon theme: the themes'
                // "report bug" icon is a sad face.)
                Rectangle {
                    x: Kirigami.Units.smallSpacing + (Kirigami.Units.gridUnit - width) / 2
                    y: 3
                    width: Math.round(Kirigami.Units.gridUnit * 0.75)
                    height: width
                    radius: width / 2
                    visible: line.depth === 0 && line.info
                    color: line.infoColor
                    Text {
                        anchors.centerIn: parent
                        text: "i"
                        font.bold: true
                        font.family: "serif"
                        font.pixelSize: Math.round(parent.height * 0.8)
                        color: "white"
                    }
                }
                Canvas {
                    x: Kirigami.Units.smallSpacing + (Kirigami.Units.gridUnit - width) / 2
                    y: 2
                    width: Math.round(Kirigami.Units.gridUnit * 0.85)
                    height: width
                    visible: line.depth === 0 && line.debug
                    onPaint: {
                        const c = getContext("2d"), w = width, h = height
                        c.reset()
                        c.fillStyle = line.debugColor
                        c.strokeStyle = line.debugColor
                        c.lineWidth = Math.max(1, w / 12)
                        // legs, three a side
                        for (const y of [0.45, 0.62, 0.79]) {
                            c.beginPath(); c.moveTo(w * 0.5, h * y); c.lineTo(w * 0.08, h * (y - 0.06)); c.stroke()
                            c.beginPath(); c.moveTo(w * 0.5, h * y); c.lineTo(w * 0.92, h * (y - 0.06)); c.stroke()
                        }
                        // feelers
                        c.beginPath(); c.moveTo(w * 0.42, h * 0.2); c.lineTo(w * 0.28, h * 0.04); c.stroke()
                        c.beginPath(); c.moveTo(w * 0.58, h * 0.2); c.lineTo(w * 0.72, h * 0.04); c.stroke()
                        // head and body
                        c.beginPath(); c.ellipse(w * 0.36, h * 0.12, w * 0.28, h * 0.22); c.fill()
                        c.beginPath(); c.ellipse(w * 0.24, h * 0.3, w * 0.52, h * 0.66); c.fill()
                    }
                }
                Text {
                    id: opener
                    x: Kirigami.Units.gridUnit * 1.5 + line.depth * Kirigami.Units.gridUnit
                    y: 2
                    width: Kirigami.Units.gridUnit * 0.8
                    visible: line.oid > 0
                    text: line.open ? "▾" : "▸"
                    color: Kirigami.Theme.disabledTextColor
                    font.family: con.dev.mono
                    TapHandler { onTapped: con.toggle(line.index) }
                }
                Text {
                    id: keyLabel
                    x: opener.x + opener.width
                    y: 2
                    visible: line.key !== ""
                    text: line.key + (line.key.endsWith("=>") ? " " : ": ")
                    textFormat: Text.PlainText
                    font.family: con.dev.mono
                    color: con.dev.tagColor
                    opacity: line.dim ? 0.6 : 1
                    TapHandler { onTapped: line.lazy ? con.fetch(line.index) : con.toggle(line.index) }
                }
                // console.table, across the console's width.
                ConsoleTable {
                    id: tableView
                    visible: line.kind === "table"
                    x: Kirigami.Units.gridUnit * 1.5
                    y: 4
                    width: line.width - x - Kirigami.Units.gridUnit
                    json: line.kind === "table" ? line.table : ""
                }
                TextEdit {
                    id: value
                    visible: line.kind !== "table"
                    x: keyLabel.x + (keyLabel.visible ? keyLabel.implicitWidth : 0)
                    y: 2
                    width: Math.max(Kirigami.Units.gridUnit * 4, line.width - x - badge.width - Kirigami.Units.smallSpacing * 2)
                    readOnly: true
                    selectByMouse: !line.lazy
                    activeFocusOnPress: !line.lazy
                    wrapMode: TextEdit.WrapAnywhere
                    textFormat: TextEdit.PlainText
                    font.family: con.dev.mono
                    font.italic: line.vt === "function" || line.kind === "note"
                    text: line.text
                    color: line.bad ? Kirigami.Theme.negativeTextColor : line.lazy ? Kirigami.Theme.linkColor : line.kind === "note" ? Kirigami.Theme.disabledTextColor
                         : line.vt !== "" ? con.dev.valueColor(line.vt) : Kirigami.Theme.textColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    selectionColor: Kirigami.Theme.highlightColor
                    Keys.onEscapePressed: input.forceActiveFocus()
                    // What is typed while a line is the one clicked last goes to the input.
                    Keys.onPressed: event => {
                        if (event.text === "" || event.text.charCodeAt(0) < 32 || (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) return
                        event.accepted = true
                        input.forceActiveFocus()
                        input.insert(input.cursorPosition, event.text)
                    }
                    // (A getter is called by a click on its "(…)".)
                    TapHandler { enabled: line.lazy; onTapped: con.fetch(line.index) }
                }
                Row {
                    id: badge
                    anchors.right: parent.right
                    anchors.rightMargin: Kirigami.Units.gridUnit
                    y: 1
                    spacing: Kirigami.Units.smallSpacing
                    // A node can be shown in the element tree.
                    QQC2.ToolButton {
                        visible: line.nid > 0
                        icon.name: "go-jump"
                        text: "Show in Elements"
                        display: QQC2.AbstractButton.IconOnly
                        implicitWidth: Kirigami.Units.gridUnit * 1.2
                        implicitHeight: Kirigami.Units.gridUnit * 1.2
                        padding: 0
                        onClicked: con.dev.reveal(line.nid)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                    Rectangle {
                        visible: line.count > 1
                        width: countText.implicitWidth + Kirigami.Units.smallSpacing * 2
                        height: countText.implicitHeight
                        radius: height / 2
                        color: Qt.alpha(Kirigami.Theme.textColor, 0.15)
                        Text { id: countText; anchors.centerIn: parent; text: line.count; color: Kirigami.Theme.textColor; font: Kirigami.Theme.smallFont }
                    }
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            spacing: 0
            Text {
                Layout.alignment: Qt.AlignTop
                Layout.topMargin: input.topPadding
                Layout.leftMargin: Kirigami.Units.smallSpacing
                Layout.preferredWidth: Kirigami.Units.gridUnit
                horizontalAlignment: Text.AlignHCenter
                text: "›"
                font.family: con.dev.mono
                font.bold: true
                color: Kirigami.Theme.highlightColor
            }
            // (As high as what is written in it, up to a part of the console.)
            Flickable {
                id: inputArea
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(input.implicitHeight, Math.max(Kirigami.Units.gridUnit * 2, con.height * 0.4))
                contentWidth: width
                contentHeight: input.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
                // The line being written stays in view.
                function follow() {
                    const r = input.cursorRectangle
                    if (r.y < contentY) contentY = r.y
                    else if (r.y + r.height > contentY + height) contentY = r.y + r.height - height
                }
                QQC2.TextArea {
                    id: input
                    width: inputArea.width
                    focus: true
                    font.family: con.dev.mono
                    wrapMode: TextEdit.WrapAnywhere
                    placeholderText: "Evaluate in the page"
                    background: null
                    onCursorRectangleChanged: inputArea.follow()
                    Keys.onPressed: event => {
                        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                        if (enter && !(event.modifiers & Qt.ShiftModifier)) {
                            event.accepted = true
                            con.run()
                        } else if (event.key === Qt.Key_Up && (cursorPosition === 0 || text.lastIndexOf("\n", cursorPosition - 1) < 0)) {
                            event.accepted = true
                            con.recall(-1)
                        } else if (event.key === Qt.Key_Down && text.indexOf("\n", cursorPosition) < 0) {
                            event.accepted = true
                            con.recall(1)
                        } else if (event.key === Qt.Key_Escape) {
                            // Escape empties the line; from an empty line it goes back to the page.
                            event.accepted = true
                            if (text !== "") { text = ""; con.historyAt = -1 }
                            else con.dev.wt.focusPage()
                        }
                    }
                }
            }
        }
    }
}
