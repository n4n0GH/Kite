import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "consolecomplete.js" as Complete
import "sourcemap.js" as SourceMap
import "plaintext.js" as PlainText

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
    // When each line was written, beside it (a setting: the same in every tab).
    property bool times: dev.wt.app.setting("devtools.consoleTimes") !== false
    Connections {
        target: Browser
        function onSettingChanged(key, json) { if (key === "devtools.consoleTimes") con.times = json !== "false" }
    }
    FontMetrics { id: timeMetrics; font.family: con.dev.mono; font.pointSize: Kirigami.Theme.smallFont.pointSize }
    readonly property real timeWidth: times ? Math.ceil(timeMetrics.advanceWidth("00:00:00.000")) + Kirigami.Units.smallSpacing : 0
    // A time as the console shows it: hours, minutes, seconds, thousandths.
    function clock(ms) { return ms > 0 ? Qt.formatDateTime(new Date(ms), "hh:mm:ss.zzz") : "" }
    // How long after the one before it a line was written (the lines shown, not the parts of
    // values): what a race is found by.
    function after(index) {
        const t = log.get(index).time
        for (let i = index - 1; i >= 0; i--) {
            const r = log.get(i)
            if (r.depth > 0 || !r.hit) continue
            const d = t - r.time, much = Math.abs(d)
            const text = much < 100 ? much.toFixed(3) + " ms" : much < 10000 ? much.toFixed(0) + " ms" : (much / 1000).toFixed(1) + " s"
            // (Another thread's line can come first and be the later one.)
            return d >= 0 ? text + " after the line above" : text + " before the line above"
        }
        return ""
    }
    property string filter: ""
    property var levels: ({error: true, warning: true, info: true, debug: true})
    // What was evaluated, oldest first, and where Up and Down are in it (-1: at the
    // line being written, which is kept meanwhile).
    property var history: []
    property int historyAt: -1
    property string draft: ""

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
                              open: false, count: 1, nid: 0, dim: false, hit: true, table: "", src: "", srcLine: 0, srcColumn: 0,
                              mapped: "", origSrc: "", origLine: 0, time: Date.now()}, more || {})
    }
    function passes(r) {
        // (console.log goes with Info, as in other browsers' tools.)
        if (r.kind === "msg" && !levels[r.level === "log" ? "info" : r.level]) return false
        return filter === "" || r.text.toLowerCase().includes(filter.toLowerCase())
    }
    function add(r) {
        const atEnd = view.atYEnd
        r.hit = passes(r)
        askMaps(r)
        Object.assign(r, mappedParts(r))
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
        dev.call("release", [], null)
        // (The page's global, kept for completion, was let go with the rest.)
        globalOid = 0
    }

    // ---- completing what is typed ----
    // The names that fit ([{n, f: 1 for a function}]), which is chosen, and where the
    // name being completed starts in the line. A popup lists them above the line, and
    // what the chosen one adds shows dimmed after the cursor.
    property var completions: []
    property int compIndex: 0
    property int compStart: 0
    property bool compOpen: false
    property int compAsked: 0
    // The page's global as a kept value of the tools (its number), and the names last
    // fetched for a path: typing more of a name filters them without asking again.
    property int globalOid: 0
    property string cacheKey: "-"
    property var cacheNames: []
    // Names the console's own code declared (let, const, class: not on the global).
    property var declaredNames: []
    // (Set while the line is changed by the console itself, not typed.)
    property bool settingText: false
    function closeCompletion() { compOpen = false; completions = [] }
    function forgetNames() { cacheKey = "-"; cacheNames = [] }
    // The page's global, kept by the tools, for `then`.
    function withGlobal(then) {
        if (globalOid > 0) { then(globalOid); return }
        dev.evaluate("globalThis", r => {
            if (r && r.ok && r.ok.id) { globalOid = r.ok.id; then(globalOid) }
        })
    }
    // Looks at what is typed before the cursor and lists the names that fit. By itself
    // after a dot or within a name; `manual` (Ctrl+Space, Tab) also for nothing typed.
    function requestCompletion(manual, retried) {
        const before = input.text.substring(0, input.cursorPosition)
        const ctx = Complete.context(before)
        if (!ctx || (!manual && !ctx.dotted && ctx.prefix === "")) { closeCompletion(); return }
        // The code typed so far, not run yet: the names it declares, and what they hold
        // as far as that can be read from what they are set to.
        const typed = input.text.substring(0, ctx.start)
        let path = ctx.path, own = []
        if (path.length === 0) own = Complete.declared(typed)
        else {
            const inf = Complete.infer(typed, path[0])
            if (inf) {
                path = inf.path.concat(path.slice(1))
                if (ctx.path.length === 1) own = inf.keys
            }
        }
        const key = path.join("\u0001")
        const show = names => {
            let all = own.map(n => [n, 0]).concat(names)
            if (path.length === 0 && ctx.path.length === 0) {
                all = declaredNames.map(n => [n, 0]).concat(all)
                if (!ctx.dotted) all = all.concat(Complete.KEYWORDS.map(k => [k, 0]))
            }
            const first = new Set(own.concat(path.length === 0 && ctx.path.length === 0 ? declaredNames : []))
            const list = Complete.rank(all, ctx.prefix, 300, first)
            completions = list
            compStart = ctx.start
            compIndex = 0
            compOpen = list.length > 0
            if (compOpen) placeCompletion()
        }
        if (key === cacheKey) { show(cacheNames); return }
        const req = ++compAsked
        const take = r => {
            if (req !== compAsked) return
            cacheKey = key
            cacheNames = r && r.names ? r.names : []
            // (The line may have changed while the page answered.)
            if (input.text.substring(0, input.cursorPosition) === before) show(cacheNames)
            else requestCompletion(manual, true)
        }
        withGlobal(oid => dev.call("complete", [oid, path], r => {
            if (req !== compAsked) return
            if (r && r.gone && !retried) { globalOid = 0; requestCompletion(manual, true); return }
            if (!(r && r.missing)) { take(r); return }
            // A name that isn't on the global: a let, const or class (the page's, or
            // the console's own), which is read by its name (it has no getter to run);
            // a string or number as an object, for its methods.
            // (Asked with typeof first: a name that isn't there throws, and the engine
            // would write that into the console.)
            const name = path[0]
            dev.evaluate("typeof " + name + " === 'undefined' ? undefined : " + name, v => {
                if (req !== compAsked) return
                const d = v && v.ok
                if (d && d.id) { dev.call("complete", [d.id, path.slice(1)], take); return }
                if (d && /^(string|number|boolean|bigint)$/.test(d.t))
                    dev.evaluate("Object(" + name + ")", w => { if (w && w.ok && w.ok.id) dev.call("complete", [w.ok.id, path.slice(1)], take); else take(null) })
                else take(null)
            })
        }))
    }
    // The chosen name in place of what was typed of it (and of the rest of that name
    // after the cursor).
    function applyCompletion() {
        const item = completions[compIndex]
        if (!item) { closeCompletion(); return }
        let end = input.cursorPosition
        while (end < input.text.length && /[\w$]/.test(input.text[end])) end++
        settingText = true
        input.remove(compStart, end)
        input.insert(compStart, item.n)
        input.cursorPosition = compStart + item.n.length
        settingText = false
        closeCompletion()
    }
    function moveCompletion(by) {
        if (completions.length === 0) return
        compIndex = by === 1 || by === -1 ? (compIndex + by + completions.length) % completions.length
                                          : Math.max(0, Math.min(completions.length - 1, compIndex + by))
        compList.positionViewAtIndex(compIndex, ListView.Contain)
    }
    // Above the line being typed, at the start of the name (below where there is no room).
    function placeCompletion() {
        const r = input.positionToRectangle(compStart)
        const p = input.mapToItem(con, r.x, r.y)
        compBox.x = Math.max(0, Math.min(con.width - compBox.width, p.x - Kirigami.Units.smallSpacing - compMark.width))
        compBox.y = p.y - compBox.height - 2 >= 0 ? p.y - compBox.height - 2 : p.y + r.height + 2
    }

    // A line of the page's console.
    // `url`, `line`, `column`: where the script that wrote it is (an empty address where
    // that isn't known), shown beside the line; a click opens it in Sources.
    // `time`: when it was written (milliseconds since 1970).
    function said(level, message, url, line, column, time) {
        const place = {src: url || "", srcLine: line || 0, srcColumn: column || 0, time: time || Date.now()}
        // console.table: the table as data ({group, headers, rows}), laid out as a table;
        // its text (for the filter and copying) the cells, a tab apart.
        if (level === "table") {
            let t = null
            try { t = JSON.parse(message) } catch (e) {}
            if (t && Array.isArray(t.headers) && Array.isArray(t.rows)) {
                const flat = [t.headers].concat(t.rows).map(r => r.join("\t")).join("\n")
                add(row("table", flat, Object.assign({level: "log", table: message}, place)))
                return
            }
            level = "log"
        }
        // The same line again counts up the one before, unless the times are shown: then each
        // has its own.
        const last = log.count > 0 ? log.get(log.count - 1) : null
        if (last && (!times || clock(last.time) === clock(place.time)) && last.kind === "msg" && last.level === level && last.text === message && last.src === place.src && last.srcLine === place.srcLine) { log.setProperty(log.count - 1, "count", last.count + 1); return }
        add(row("msg", message, Object.assign({level: level}, place)))
    }
    Connections {
        target: con.dev.page
        ignoreUnknownSignals: true
        function onConsoleMessage(level, message, url, line, column, time) { con.said(level, message, url, line, column, time) }
    }
    // What the page said before the tools were opened: its latest lines, which the
    // page's view keeps (KwebPage.consoleLines).
    Component.onCompleted: {
        const before = dev.page && dev.page.consoleLines ? dev.page.consoleLines : []
        for (const l of before) said(l.level, l.text, l.url, l.line, l.column, l.time)
    }
    Connections {
        target: con.dev
        function onNavigating(url) {
            con.globalOid = 0
            con.forgetNames()
            con.closeCompletion()
            if (!con.preserve) con.clear()
            else con.add(con.row("note", "Navigated to " + url))
        }
        // (Lines kept over it: the values in them are of the page that is gone, whose numbers
        // are others' in this one. They stay to be read, and can't be opened.)
        function onGenerationChanged() {
            con.globalOid = 0
            con.forgetNames()
            for (let i = 0; i < log.count; i++) {
                const r = log.get(i)
                if (r.oid > 0) log.setProperty(i, "oid", 0)
                if (r.nid > 0) log.setProperty(i, "nid", 0)
                if (r.lazy) log.setProperty(i, "lazy", false)
            }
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

    // ---- the right button's menu ----
    KwebDevCopyMenu { id: copyMenu }
    // A line's: what it says (a part of a value: the value and its name), where it was
    // written, everything shown, and clearing. `target`: its text, for the selection.
    function lineMenu(index, target) {
        const r = log.get(index)
        const items = []
        if (r.kind === "prop") {
            items.push({text: "Copy Value", icon: "edit-copy", copy: r.text})
            if (r.key !== "") items.push({text: "Copy Name", icon: "edit-copy", copy: r.key})
        } else {
            items.push({text: "Copy Message", icon: "edit-copy", copy: r.mapped !== "" ? r.mapped : r.text})
        }
        // (In the original file where a source map knows it; where it ran too.)
        if (r.origSrc !== "") {
            items.push({text: "Copy Address", icon: "edit-copy", copy: r.origSrc + ":" + r.origLine})
            items.push({text: "Open in Sources", icon: "document-open", run: () => dev.openSource(r.origSrc, r.origLine)})
        }
        if (r.src !== "") {
            items.push({text: r.origSrc !== "" ? "Copy Address Where It Ran" : "Copy Address", icon: "edit-copy", copy: r.src + (r.srcLine > 0 ? ":" + r.srcLine : "")})
            items.push({text: r.origSrc !== "" ? "Open Where It Ran" : "Open in Sources", icon: "document-open", run: () => dev.openSource(r.src, r.srcLine)})
        }
        items.push({text: "Copy All Messages", icon: "edit-copy", copy: allText()})
        items.push({text: "Clear Console", icon: "edit-clear-all", run: () => clear()})
        copyMenu.show(target, items)
    }
    // The lines shown (those the filter lets through), as text: what was evaluated
    // after "›", what it gave after "‹", a line of the page with where it was written. With
    // their times where these are shown.
    function allText() {
        const out = []
        for (let i = 0; i < log.count; i++) {
            const r = log.get(i)
            if (!r.hit || r.depth > 0) continue
            const mark = r.kind === "in" ? "› " : r.kind === "out" ? "‹ " : ""
            const place = r.origSrc !== "" ? "  (" + SourceMap.shortName(r.origSrc) + ":" + r.origLine + ")"
                        : r.src !== "" ? "  (" + placeName(r.src) + (r.srcLine > 0 ? ":" + r.srcLine : "") + ")" : ""
            out.push((times ? clock(r.time) + "  " : "") + mark + (r.mapped !== "" ? r.mapped : r.text) + place)
        }
        return out.join("\n")
    }
    // ---- source maps ----
    // The files a line points to (its place, its stack's frames), whose maps are asked
    // for: not the page itself, which has none of its own.
    readonly property var frameAt: /@(.+):(\d+):(\d+)\s*$/
    function filesOf(r) {
        const out = []
        if (r.src !== "") out.push(r.src)
        if (r.kind === "msg" || r.kind === "err") {
            for (const l of String(r.text).split("\n")) {
                const m = l.match(frameAt)
                if (m && !out.includes(m[1])) out.push(m[1])
                if (out.length >= 8) break
            }
        }
        const page = dev.page ? String(dev.page.url) : ""
        return out.filter(u => u !== page && /^(https?|file):/i.test(u))
    }
    function askMaps(r) { for (const u of filesOf(r)) dev.loadMap("", -1, u) }
    // A line in the original files where maps know them: its place, and its stack with
    // each frame's original place after it.
    function mappedParts(r) {
        const out = {}
        if (r.src !== "" && r.srcLine > 0) {
            const at = SourceMap.lookup(dev.mapOf(r.src), r.srcLine, r.srcColumn)
            if (at) { out.origSrc = at.source; out.origLine = at.line }
        }
        if ((r.kind === "msg" || r.kind === "err") && /@.+:\d+:\d+/.test(r.text)) {
            const mapped = SourceMap.mapStack(r.text, u => dev.mapOf(u))
            if (mapped !== r.text) out.mapped = mapped
        }
        return out
    }
    Connections {
        target: con.dev
        // Maps have come: the lines they know are shown in the original files.
        function onMapsUpdated() {
            for (let i = 0; i < log.count; i++) {
                const r = log.get(i)
                if (r.depth > 0 || (r.src === "" && r.kind !== "err" && r.kind !== "msg")) continue
                const parts = con.mappedParts(r)
                if (parts.origSrc !== undefined && (parts.origSrc !== r.origSrc || parts.origLine !== r.origLine)) {
                    log.setProperty(i, "origSrc", parts.origSrc)
                    log.setProperty(i, "origLine", parts.origLine)
                }
                if (parts.mapped !== undefined && parts.mapped !== r.mapped) log.setProperty(i, "mapped", parts.mapped)
            }
        }
    }
    // A script's address as shown beside a line: its file's name (the page's own for
    // a script in the page).
    function placeName(url) {
        const m = String(url).match(/^[a-z][a-z0-9+.-]*:\/\/([^\/?#]*)([^?#]*)/i)
        if (!m) return url
        return m[2].split("/").filter(x => x !== "").pop() || m[1]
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
        closeCompletion()
        // (What it declares can be completed; what it changed is asked again.)
        const names = Complete.declared(code).filter(n => declaredNames.indexOf(n) < 0)
        if (names.length) declaredNames = declaredNames.concat(names)
        forgetNames()
        if (history.length === 0 || history[history.length - 1] !== code) history.push(code)
        if (history.length > 200) history.shift()
        historyAt = -1
        draft = ""
        settingText = true
        input.text = ""
        settingText = false
        add(row("in", code))
        Qt.callLater(view.positionViewAtEnd)
        const from = log.count
        dev.evaluate(code, r => {
            if (!r) add(row("err", "No answer from the page.", {vt: "error"}))
            else if (r.err) {
                // The engine has written the same error to the page's console, with its kind
                // ("Uncaught TypeError: …") and, below, where: once is enough.
                const first = t => String(t).split("\n")[0]
                let says = "Uncaught: " + r.err.message
                for (let i = log.count - 1; i >= Math.max(0, from); i--) {
                    const l = log.get(i)
                    if (l.kind === "msg" && l.level === "error" && l.count === 1 && l.text.startsWith("Uncaught") && first(l.text).endsWith(first(r.err.message))) {
                        says = first(l.text) + r.err.message.substring(first(r.err.message).length)
                        log.remove(i)
                        break
                    }
                }
                // (Where in the line that was typed says nothing.)
                const stack = r.err.stack.trim().split("\n").filter(l => l !== "" && !/^@:\d+:\d+$/.test(l))
                add(row("err", says + (stack.length > 0 ? "\n" + stack.map(l => "    " + l).join("\n") : ""), {vt: "error"}))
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
            if (historyAt >= history.length) { historyAt = -1; settingText = true; input.text = draft; input.cursorPosition = input.length; settingText = false; return }
            if (historyAt < 0) historyAt = 0
        }
        settingText = true
        input.text = history[historyAt]
        input.cursorPosition = input.length
        settingText = false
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
            KiteToolButton {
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
                Layout.minimumWidth: Kirigami.Units.gridUnit * 5
                placeholderText: "Filter…"
                onTextChanged: con.filter = text
            }
            KiteToolButton {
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
            KiteToolButton {
                text: "Show when each line was written"
                icon.name: "chronometer"
                display: QQC2.AbstractButton.IconOnly
                checkable: true
                checked: con.times
                onToggled: Browser.setSetting("devtools.consoleTimes", JSON.stringify(checked))
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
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
            // (Code: on the background of the user's scheme for views, in a private
            // window too, not its purple.)
            Kirigami.Theme.colorSet: Kirigami.Theme.View
            Kirigami.Theme.inherit: false
            Rectangle { parent: view; anchors.fill: parent; z: -1; color: con.dev.codeBackground }
            boundsBehavior: Flickable.StopAtBounds
            reuseItems: false
            QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: logBar }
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
                required property string src
                required property int srcLine
                required property string mapped
                required property string origSrc
                required property int origLine
                required property double time
                readonly property bool bad: kind === "err" || (kind === "msg" && level === "error")
                readonly property bool warn: kind === "msg" && level === "warning"
                // console.info in light blue, console.debug in yellow, as their ground and
                // the mark in the gutter (an "i", a bug).
                readonly property bool info: kind === "msg" && level === "info"
                readonly property bool debug: kind === "msg" && level === "debug"
                readonly property color infoColor: Qt.rgba(0.35, 0.68, 1.0, 1)
                readonly property color debugColor: Qt.rgba(0.93, 0.76, 0.08, 1)
                width: view.width - (logBar.visible ? logBar.width : 0)
                // (The right button anywhere on the line: its menu.)
                TapHandler { acceptedButtons: Qt.RightButton; onTapped: con.lineMenu(line.index, line.kind === "table" ? null : value) }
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
                // When it was written: beside the first row of its text, small and dimmed. On
                // hovering, the date and how long after the line above.
                Text {
                    visible: con.times && line.depth === 0
                    x: Kirigami.Units.gridUnit * 1.5
                    anchors.baseline: line.kind === "table" ? undefined : value.baseline
                    y: 4
                    text: visible ? con.clock(line.time) : ""
                    font: timeMetrics.font
                    color: Kirigami.Theme.disabledTextColor
                    HoverHandler { id: timeHover }
                    QQC2.ToolTip.text: timeHover.hovered ? Qt.formatDateTime(new Date(line.time), "yyyy-MM-dd hh:mm:ss.zzz") + (con.after(line.index) !== "" ? "\n" + con.after(line.index) : "") : ""
                    QQC2.ToolTip.visible: timeHover.hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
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
                    x: Kirigami.Units.gridUnit * 1.5 + con.timeWidth + line.depth * Kirigami.Units.gridUnit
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
                    x: Kirigami.Units.gridUnit * 1.5 + con.timeWidth
                    y: 4
                    // (Beside the place it was written, not under it.)
                    width: line.width - x - Kirigami.Units.gridUnit - (badge.width > 0 ? badge.width + Kirigami.Units.smallSpacing : 0)
                    json: line.kind === "table" ? line.table : ""
                }
                TextEdit {
                    id: value
                    visible: line.kind !== "table"
                    x: keyLabel.x + (keyLabel.visible ? keyLabel.implicitWidth : 0)
                    y: 2
                    width: Math.max(Kirigami.Units.gridUnit * 4, line.width - x - (badge.width > 0 ? badge.width + Kirigami.Units.gridUnit : 0) - Kirigami.Units.smallSpacing * 2)
                    readOnly: true
                    selectByMouse: !line.lazy
                    activeFocusOnPress: !line.lazy
                    wrapMode: TextEdit.WrapAnywhere
                    textFormat: TextEdit.PlainText
                    font.family: con.dev.mono
                    font.italic: line.vt === "function" || line.kind === "note"
                    text: line.mapped !== "" ? line.mapped : line.text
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
                    // Where the line was written: the file's name and the line, the whole
                    // address on hovering; a click opens it in Sources at that line.
                    Text {
                        visible: line.depth === 0 && line.src !== ""
                        anchors.verticalCenter: parent.verticalCenter
                        // (In the original file, where a source map knows it.)
                        text: line.origSrc !== "" ? SourceMap.shortName(line.origSrc) + ":" + line.origLine
                                                  : con.placeName(line.src) + (line.srcLine > 0 ? ":" + line.srcLine : "")
                        textFormat: Text.PlainText
                        font.family: con.dev.mono
                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                        font.underline: placeHover.hovered
                        color: Kirigami.Theme.linkColor
                        elide: Text.ElideMiddle
                        // (Not more than its share where the tools are narrow.)
                        width: Math.min(implicitWidth, Kirigami.Units.gridUnit * 14, (line.width - opener.x) * 0.4)
                        HoverHandler { id: placeHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: line.origSrc !== "" ? con.dev.openSource(line.origSrc, line.origLine) : con.dev.openSource(line.src, line.srcLine) }
                        QQC2.ToolTip.text: PlainText.tipText((line.origSrc !== "" ? line.origSrc + ":" + line.origLine + "\n(ran at " : "")
                                           + line.src + (line.srcLine > 0 ? ":" + line.srcLine : "") + (line.origSrc !== "" ? ")" : ""))
                        QQC2.ToolTip.visible: placeHover.hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                    // A node can be shown in the element tree.
                    KiteToolButton {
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
        // (As the lines above.)
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: inputRow.implicitHeight
            Kirigami.Theme.colorSet: Kirigami.Theme.View
            Kirigami.Theme.inherit: false
            color: con.dev.codeBackground
            RowLayout {
                id: inputRow
                anchors.fill: parent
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
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: inputBar }
                    // The line being written stays in view.
                    function follow() {
                        const r = input.cursorRectangle
                        if (r.y < contentY) contentY = r.y
                        else if (r.y + r.height > contentY + height) contentY = r.y + r.height - height
                    }
                    QQC2.TextArea {
                        id: input
                        width: inputArea.width - (inputBar.visible ? inputBar.width : 0)
                        focus: true
                        font.family: con.dev.mono
                        wrapMode: TextEdit.WrapAnywhere
                        placeholderText: "Evaluate in the page"
                        background: null
                        onCursorRectangleChanged: inputArea.follow()
                        // Typing asks for names a moment later (once for a burst of keys).
                        onTextChanged: if (!con.settingText && activeFocus) compTimer.restart()
                        onCursorPositionChanged: if (con.compOpen && (cursorPosition < con.compStart || !compTimer.running && text.substring(con.compStart, cursorPosition).search(/[^\w$]/) >= 0)) con.closeCompletion()
                        onActiveFocusChanged: if (!activeFocus) con.closeCompletion()
                        Timer { id: compTimer; interval: 60; onTriggered: con.requestCompletion(con.compOpen) }
                        // What the chosen name would add, dimmed after the cursor.
                        Text {
                            readonly property var item: con.compOpen ? con.completions[con.compIndex] : null
                            readonly property string typed: con.compOpen ? input.text.substring(con.compStart, input.cursorPosition) : ""
                            visible: !!item && item.n.startsWith(typed) && input.cursorPosition === input.length
                            x: input.cursorRectangle.x
                            y: input.cursorRectangle.y
                            height: input.cursorRectangle.height
                            verticalAlignment: Text.AlignVCenter
                            textFormat: Text.PlainText
                            font: input.font
                            color: con.dev.dimColor
                            text: visible ? item.n.substring(typed.length) : ""
                        }
                        Keys.onPressed: event => {
                            const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                            const ctrl = event.modifiers & Qt.ControlModifier
                            // The list of names, while it is open.
                            if (con.compOpen) {
                                if (event.key === Qt.Key_Up) { event.accepted = true; con.moveCompletion(-1); return }
                                if (event.key === Qt.Key_Down) { event.accepted = true; con.moveCompletion(1); return }
                                if (event.key === Qt.Key_PageUp) { event.accepted = true; con.moveCompletion(-7); return }
                                if (event.key === Qt.Key_PageDown) { event.accepted = true; con.moveCompletion(7); return }
                                if (event.key === Qt.Key_Tab || (enter && !(event.modifiers & Qt.ShiftModifier))
                                    || (event.key === Qt.Key_Right && cursorPosition === length)) { event.accepted = true; con.applyCompletion(); return }
                                if (event.key === Qt.Key_Escape) { event.accepted = true; con.closeCompletion(); return }
                            }
                            if ((event.key === Qt.Key_Space && ctrl) || (event.key === Qt.Key_Tab && !(event.modifiers & Qt.ShiftModifier))) {
                                event.accepted = true
                                compTimer.stop()
                                con.requestCompletion(true)
                                return
                            }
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

    // The names that fit, above the line being typed.
    Rectangle {
        id: compBox
        visible: con.compOpen
        z: 100
        readonly property real rowHeight: compMetrics.height + 4
        width: Math.min(con.width, Math.max(Kirigami.Units.gridUnit * 12, compMetrics.advanceWidth(con.completions.reduce((m, e) => e.n.length > m.length ? e.n : m, "")) + compMark.width + Kirigami.Units.gridUnit * 2.5))
        height: Math.min(9, con.completions.length) * rowHeight + 2
        color: Kirigami.Theme.backgroundColor
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.25)
        radius: 3
        Kirigami.Theme.colorSet: Kirigami.Theme.View
        Kirigami.Theme.inherit: false
        FontMetrics { id: compMetrics; font.family: con.dev.mono }
        Text { id: compMark; visible: false; font.family: con.dev.mono; text: "ƒ " }
        ListView {
            id: compList
            anchors.fill: parent
            anchors.margins: 1
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            model: con.completions
            currentIndex: con.compIndex
            QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: compBar }
            delegate: Rectangle {
                id: entry
                required property var modelData
                required property int index
                readonly property bool chosen: index === con.compIndex
                width: compList.width - (compBar.visible ? compBar.width : 0)
                height: compBox.rowHeight
                color: chosen ? Kirigami.Theme.highlightColor : entryMouse.containsMouse ? Qt.alpha(Kirigami.Theme.highlightColor, 0.2) : "transparent"
                Text {
                    id: mark
                    x: Kirigami.Units.smallSpacing
                    anchors.verticalCenter: parent.verticalCenter
                    width: compMark.width
                    font.family: con.dev.mono
                    font.italic: true
                    color: entry.chosen ? Kirigami.Theme.highlightedTextColor : con.dev.tagColor
                    text: entry.modelData.f ? "ƒ" : ""
                }
                // The name, what was typed of it in bold.
                Text {
                    anchors.left: mark.right
                    anchors.right: parent.right
                    anchors.rightMargin: Kirigami.Units.smallSpacing
                    anchors.verticalCenter: parent.verticalCenter
                    elide: Text.ElideRight
                    textFormat: Text.StyledText
                    font.family: con.dev.mono
                    color: entry.chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    text: {
                        const n = entry.modelData.n
                        const typed = con.compOpen ? input.text.substring(con.compStart, input.cursorPosition) : ""
                        const at = typed === "" ? -1 : n.toLowerCase().indexOf(typed.toLowerCase())
                        const esc = s => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
                        return at < 0 ? esc(n) : esc(n.substring(0, at)) + "<b>" + esc(n.substring(at, at + typed.length)) + "</b>" + esc(n.substring(at + typed.length))
                    }
                }
                MouseArea {
                    id: entryMouse
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: { con.compIndex = entry.index; con.applyCompletion(); input.forceActiveFocus() }
                }
            }
        }
    }
}
