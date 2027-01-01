import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "contextmenu.js" as ContextMenu
import "nodelinks.js" as NodeLinks

// The element tree of kweb's developer tools (KwebDevTools.qml), and beside it what
// there is to say of the chosen node: the style rules that apply to it, what its
// style comes to, and its box.
//
// The tree is one list. A node is a row; opened, its children are rows under it,
// further in, asked of the page then. The tools' script in the page gives each node it
// has shown a number, which is how rows and nodes find each other, and says when a
// node that is shown has changed.
FocusScope {
    id: el

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { tree.forceActiveFocus() }

    // The document the tree was read from (the script's token; "": none yet).
    property string loadedToken: ""
    property bool loading: false
    // A node to show once the tree is there.
    property int pendingReveal: 0
    // The chosen node's number, and what the page says of it (the script's detail()).
    property int selected: 0
    property var info: null
    property var computedStyle: null
    property string computedFilter: ""
    // The node whose row is being edited, and what of it: "tag" (its attributes, or a
    // text node's text) or "text" (the text an element shows on its row).
    property int editing: 0
    property string editWhat: "tag"
    property string editText: ""
    // Where the editor's caret is to be: at this character of what the row shows, with the word
    // there selected; -1 for before the end of a tag, or all of a text. And where each
    // attribute begins in the tag that is edited.
    property int editAt: -1
    property var editStarts: []
    property string problem: ""
    // What the search found, and which of them is shown.
    property var hits: []
    property string hitsFor: ""
    property int hitAt: -1
    // Declarations switched off here, by rule: the page no longer has them, so they
    // are remembered to be shown, and to be switched on again.
    property var disabled: ({})

    // t: the node's type (1 element, 3 text, 8 comment, 9 document, 10 doctype,
    // 11 shadow root or fragment). attrs: JSON of [[name, value], …]. inl: the row
    // shows the element's text too (it holds nothing else). kids: rows under it when
    // opened. close: the row of a closing tag, under an opened element's children.
    ListModel { id: rows }
    function rowOf(k, depth) {
        return {nid: k.id, t: k.t, name: k.n || "", attrs: JSON.stringify(k.a || []), text: k.inl !== undefined ? k.inl : (k.v || ""),
                inl: k.inl !== undefined, kids: k.c || 0, depth: depth, open: false, close: false}
    }
    function indexOf(nid) {
        for (let i = 0; i < rows.count; i++) { const r = rows.get(i); if (r.nid === nid && !r.close) return i }
        return -1
    }

    onShownChanged: refresh()
    // Whether it can be seen. While it can't, the page only notes what changes, and says it
    // all once it can.
    readonly property bool watching: shown && visible
    onWatchingChanged: {
        if (loadedToken === "" || loadedToken !== dev.docToken) return
        dev.call("observe", [true, !watching], null)
        if (watching && due) describe()
    }
    // How many editors are open in the side (a declaration's, a value's of the box): the
    // styles aren't read anew under one, but once it is closed.
    property int sideEditors: 0
    property bool due: false
    onSideEditorsChanged: if (sideEditors === 0 && due) again.restart()
    Connections {
        target: el.dev
        function onGenerationChanged() { fontsView.clear(); htmlEditor.close(); el.loading = false; el.refresh() }
        function onSaid(m) { if (m.ev === "dom") el.changed(m) }
    }
    // Reads the tree when it is looked at and isn't this document's.
    function refresh() {
        if (!shown || loading) return
        if (loadedToken !== "" && loadedToken === dev.docToken) return
        load()
    }
    // (Which reading it is: an answer to one before is late.)
    property int loads: 0
    function load() {
        loading = true
        const mine = ++loads
        dev.call("observe", [true, !watching], null)
        dev.call("root", [], r => {
            if (mine !== loads) return
            if (!r) { loading = false; return }
            dev.call("children", [r.root.id], kids => {
                if (mine !== loads) return
                rows.clear()
                selected = 0
                info = null
                computedStyle = null
                editing = 0
                hits = []
                hitsFor = ""
                hitAt = -1
                disabled = ({})
                loading = false
                loadedToken = r.token
                if (!kids) return
                for (const k of kids) rows.append(rowOf(k, 0))
                // The page's html and body are open to begin with.
                const named = name => { for (let i = 0; i < rows.count; i++) if (rows.get(i).name === name && rows.get(i).t === 1) return rows.get(i).nid; return 0 }
                const done = () => { if (pendingReveal) { const n = pendingReveal; pendingReveal = 0; reveal(n) } }
                expand(named("html"), () => expand(named("body"), done))
            })
        })
    }

    // Puts a node's children under its row.
    function fill(at, kids) {
        const r = rows.get(at)
        let n = at + 1
        for (const k of kids) rows.insert(n++, rowOf(k, r.depth + 1))
        if (r.t === 1) rows.insert(n, {nid: r.nid, t: 1, name: r.name, attrs: "[]", text: "", inl: false, kids: 0, depth: r.depth, open: false, close: true})
        rows.setProperty(at, "open", true)
    }
    // `then(true)` once the node's row is open.
    function expand(nid, then) {
        const i = indexOf(nid)
        if (i < 0 || rows.get(i).kids <= 0) { if (then) then(false); return }
        if (rows.get(i).open) { if (then) then(true); return }
        dev.call("children", [nid], kids => {
            const at = indexOf(nid)
            if (at < 0 || !kids) { if (then) then(false); return }
            if (!rows.get(at).open) fill(at, kids)
            if (then) then(true)
        })
    }
    function collapse(nid, keepSelection) {
        const i = indexOf(nid)
        if (i < 0 || !rows.get(i).open) return
        const depth = rows.get(i).depth
        let n = 0
        for (; i + 1 + n < rows.count; n++) {
            const x = rows.get(i + 1 + n)
            if (!(x.depth > depth || (x.close && x.nid === nid))) break
        }
        rows.remove(i + 1, n)
        rows.setProperty(i, "open", false)
        // (What was chosen went with it.)
        if (!keepSelection && selected && indexOf(selected) < 0) select(nid)
    }
    function toggle(nid) {
        const i = indexOf(nid)
        if (i < 0) return
        if (rows.get(i).open) collapse(nid)
        else expand(nid, null)
    }

    // The page says nodes that are shown have changed: {rows: as they read now,
    // kids: those whose children are no longer the same}.
    function changed(m) {
        for (const d of m.rows) {
            const i = indexOf(d.id)
            if (i < 0) continue
            const now = rowOf(d, 0)
            for (const role of ["name", "attrs", "text", "inl", "kids"]) if (rows.get(i)[role] !== now[role]) rows.setProperty(i, role, now[role])
            if (rows.get(i).open && now.kids <= 0) collapse(d.id)
        }
        for (const id of m.kids) {
            const i = indexOf(id)
            if (i >= 0 && rows.get(i).open) resync(id)
        }
        // The chosen node's styles can have changed with it, or with what it is in.
        if (info && info.path && m.rows.some(d => info.path.some(p => p.id === d.id))) again.start()
    }
    Timer { id: again; interval: 300; onTriggered: el.describe() }
    // An open node's children are not what its rows show: the rows are made anew,
    // and what was open under them is opened again.
    function resync(nid) {
        dev.call("children", [nid], kids => {
            const at = indexOf(nid)
            if (at < 0 || !kids || !rows.get(at).open) return
            const depth = rows.get(at).depth, have = [], opened = []
            for (let j = at + 1; j < rows.count; j++) {
                const x = rows.get(j)
                if (x.depth <= depth) break
                if (x.close) continue
                if (x.depth === depth + 1) have.push(x.nid)
                if (x.open) opened.push(x.nid)
            }
            if (have.length === kids.length && have.every((v, n) => v === kids[n].id)) return
            collapse(nid, true)
            fill(indexOf(nid), kids)
            let n = 0
            const next = () => {
                if (n < opened.length) { expand(opened[n++], next); return }
                if (selected && indexOf(selected) < 0) select(nid)
            }
            next()
        })
    }

    // ---- the chosen node ----
    function select(nid) {
        if (selected === nid && info) return
        selected = nid
        info = null
        computedStyle = null
        fontsView.info = null
        problem = ""
        describe(true)
    }
    // `now`: whatever is open in the side (another node was chosen).
    function describe(now) {
        const nid = selected
        if (!nid) return
        due = !now && (sideEditors > 0 || !watching)
        if (due) return
        dev.call("detail", [nid], d => {
            if (selected !== nid) return
            // (Where the side was scrolled to stays.)
            const y = side.contentItem.contentY
            info = d
            side.contentItem.contentY = y
        })
        readComputed()
        fontsView.read()
    }
    function readComputed() {
        const nid = selected
        if (nid) dev.call("computed", [nid], c => { if (selected === nid) computedStyle = c })
    }
    // Opens the tree down to a node, chooses it and brings it into view.
    function reveal(nid) {
        if (loadedToken === "" || loading) { pendingReveal = nid; refresh(); return }
        dev.call("pathTo", [nid], path => {
            if (!path) return
            // (path[0] is the document, whose children are the top rows.)
            let i = 1
            const finish = () => {
                let at = -1, id = 0
                // (A text an element shows on its own row has no row: its element then.)
                for (let j = path.length - 1; j >= 1 && at < 0; j--) { id = path[j]; at = indexOf(id) }
                if (at < 0) return
                select(id)
                tree.positionViewAtIndex(at, ListView.Center)
            }
            const step = () => {
                if (i >= path.length - 1) { finish(); return }
                expand(path[i++], ok => { if (ok) step(); else finish() })
            }
            step()
        })
    }
    // Up and down the rows, past the closing tags.
    function move(by) {
        let i = selected ? indexOf(selected) : (by > 0 ? -1 : rows.count)
        for (i += by; i >= 0 && i < rows.count; i += by) {
            if (rows.get(i).close) continue
            select(rows.get(i).nid)
            tree.positionViewAtIndex(i, ListView.Contain)
            return
        }
    }
    function parentOf(nid) {
        const i = indexOf(nid)
        if (i < 0) return 0
        for (let j = i - 1; j >= 0; j--) if (rows.get(j).depth < rows.get(i).depth && !rows.get(j).close) return rows.get(j).nid
        return 0
    }

    // ---- changing the page ----
    function answer(r, what) {
        problem = !r ? what + ": the node is no longer there." : r.ok === false ? what + ": " + r.why : ""
        return !!r && r.ok !== false
    }
    function edit(nid, what, at) {
        const i = indexOf(nid)
        if (i < 0) return
        const r = rows.get(i)
        if (r.t !== 1 && r.t !== 3 && r.t !== 8) return
        const mode = r.t === 1 ? (what || "tag") : "tag"
        dev.call(mode === "text" ? "textOf" : "tagText", [nid], t => {
            if (!t) { problem = "This element holds more than text: open it and edit the text there."; return }
            editWhat = mode
            editText = t.text
            editAt = at === undefined ? -1 : at
            editStarts = t.at || []
            editing = nid
        })
    }
    function commit(text) {
        const nid = editing
        closeEditor()
        if (!nid || text === editText) return
        dev.call(editWhat === "text" ? "setTextOf" : "setTag", [nid, text], r => { if (answer(r, "Not changed")) again.start() })
    }
    // The row's editor goes, and the keyboard is the tree's again: once it has gone. (While the
    // editor has the keyboard the tree has it as well, as what the editor is in: asked for it
    // then, nothing changed, and the editor stayed.)
    function closeEditor() {
        editing = 0
        Qt.callLater(() => tree.forceActiveFocus())
    }
    function removeNode(nid) {
        const next = parentOf(nid)
        dev.call("remove", [nid], r => { if (answer(r, "Not removed") && next) select(next) })
    }
    function copy(method, nid) {
        dev.call(method, [nid], r => { if (r && r.text !== undefined) Browser.copyText(r.text) })
    }
    // A declaration of a rule (rid; 0: the element's own style): changed, switched
    // off or on, or added. `text` can end in !important.
    function setDecl(decl, text) {
        let value = text.trim().replace(/;$/, "").trim(), important = false
        const m = value.match(/\s*!\s*important$/i)
        if (m) { important = true; value = value.substring(0, m.index) }
        dev.call("setDecl", [decl.rid, selected, decl.n, value, important], r => { answer(r, decl.n); describe() })
    }
    function switchDecl(decl, on) {
        const d = Object.assign({}, disabled)
        const list = (d[decl.key] || []).filter(x => x.n !== decl.n)
        if (!on) list.push({n: decl.n, v: decl.v, i: decl.i})
        d[decl.key] = list
        disabled = d
        dev.call("setDecl", [decl.rid, selected, decl.n, on ? decl.v : null, decl.i], r => { answer(r, decl.n); describe() })
    }
    // A property set from the computed style or the box: on the element's own style,
    // as !important where a stronger rule would still win (the page script's
    // setComputed). A bare number for a length of the box is taken as pixels.
    function setComputed(name, text, pixels) {
        let value = text.trim().replace(/;$/, "").trim()
        if (pixels && /^-?\d+(\.\d+)?$/.test(value)) value += "px"
        dev.call("setComputed", [selected, name, value], r => {
            if (answer(r, name) && r.still) problem = name + " is set, but on this element it still computes to " + r.now + "."
            describe()
        })
    }
    function addDecl(rid, text) {
        const at = text.indexOf(":")
        if (at < 1) { problem = "A declaration reads “property: value”."; return }
        setDecl({rid: rid, n: text.substring(0, at).trim()}, text.substring(at + 1))
    }

    // ---- the right button's menu on the side ----
    KwebDevCopyMenu { id: sideCopy }
    // A declaration as written in a rule.
    function declText(d) { return d.n + ": " + d.v + (d.i ? " !important" : "") + ";" }
    // The rule a row of the styles is in: its selector and its declarations (those
    // switched off left out), as CSS.
    function ruleText(index) {
        const rows = styleRows
        let head = index
        while (head >= 0 && rows[head].kind !== "head") head--
        if (head < 0) return ""
        const decls = []
        for (let i = head + 1; i < rows.length && rows[i].kind === "decl"; i++)
            if (rows[i].on) decls.push("  " + declText(rows[i]))
        return rows[head].text + " {\n" + decls.join("\n") + (decls.length ? "\n" : "") + "}"
    }
    function styleMenu(index) {
        const r = styleRows[index]
        if (!r) return
        const items = []
        if (r.kind === "decl") {
            items.push({text: "Copy Declaration", icon: "edit-copy", copy: declText(r)})
            items.push({text: "Copy Name", icon: "edit-copy", copy: r.n})
            items.push({text: "Copy Value", icon: "edit-copy", copy: r.v})
        } else if (r.kind === "head") {
            items.push({text: "Copy Selector", icon: "edit-copy", copy: r.text})
            if (r.src) items.push({text: "Copy Source", icon: "edit-copy", copy: r.src})
        } else if (r.kind === "within" || r.kind === "note") {
            items.push({text: "Copy", icon: "edit-copy", copy: r.text})
        }
        if (r.kind === "decl" || r.kind === "head" || r.kind === "add") items.push({text: "Copy Rule", icon: "edit-copy", copy: ruleText(index)})
        sideCopy.show(null, items)
    }
    // A property of the computed style ([name, value]).
    function computedMenu(p) {
        sideCopy.show(null, [
            {text: "Copy Declaration", icon: "edit-copy", copy: p[0] + ": " + p[1] + ";"},
            {text: "Copy Name", icon: "edit-copy", copy: p[0]},
            {text: "Copy Value", icon: "edit-copy", copy: p[1]},
            {text: "Copy All Computed", icon: "edit-copy", copy: (computedStyle || []).map(q => q[0] + ": " + q[1] + ";").join("\n")}
        ])
    }

    // The side's rows for the rules: the element's own style first, then each rule
    // that applies, strongest first.
    readonly property var styleRows: {
        const out = []
        if (!info || info.t !== 1) return out
        const section = (rid, key, head, src, within, decls) => {
            for (const w of within) out.push({kind: "within", text: w})
            out.push({kind: "head", text: head, src: src})
            for (const d of decls) out.push({kind: "decl", rid: rid, key: key, n: d.n, v: d.v, i: !!d.i, o: !!d.o, on: true})
            for (const d of disabled[key] || []) if (!decls.some(x => x.n === d.n)) out.push({kind: "decl", rid: rid, key: key, n: d.n, v: d.v, i: !!d.i, o: false, on: false})
            out.push({kind: "add", rid: rid})
        }
        section(0, "element|" + info.id, "element.style", "", [], info.inline || [])
        // (Two rules that read alike, in one file: told apart by which of them it is.)
        const alike = {}
        for (const r of info.rules || []) {
            const reads = r.sel + "|" + r.href + "|" + r.within.join("|")
            alike[reads] = (alike[reads] || 0) + 1
            section(r.rid, reads + "|" + alike[reads], r.sel, r.src, r.within, r.decls)
        }
        if ((info.blocked || []).length > 0) out.push({kind: "note", text: "Not read (another site's style sheets, which the page may not look into): " + info.blocked.join(", ")})
        out.push({kind: "note", text: "The engine's own style sheet, what is inherited and rules for ::before and the like are not listed. Computed has what it all comes to."})
        return out
    }

    // The quotation marks that an attribute's value is shown and edited between: those that are
    // not in it (kweb_devtools.js, `attrText`).
    function quoted(v) { return v.includes("\"") && !v.includes("'") ? "'" : "\"" }
    // What a row shows, without its colours: {tag: the opening tag, or a text or a comment, starts:
    // where each attribute begins in it, text: what the element holds, on its own row}.
    function shownText(r) {
        if (r.t !== 1) return {tag: r.t === 3 ? "\"" + r.text + "\"" : r.t === 8 ? "<!--" + r.text + "-->" : r.text, starts: [], text: ""}
        let s = "<" + r.name, attrs = []
        const starts = []
        try { attrs = JSON.parse(r.attrs) } catch (e) {}
        for (const a of attrs) {
            starts.push(s.length + 1)
            s += " " + a[0] + (a[1] === "" ? "" : "=" + quoted(a[1]) + a[1] + quoted(a[1]))
        }
        return {tag: s + ">", starts: starts, text: r.inl ? r.text : ""}
    }
    // The place in what is edited for one in what the row shows. Within an attribute, whose value
    // may be shortened in the row, and written with some characters escaped.
    function placeInEdited(r) {
        if (r.t !== 1 || editWhat === "text") return Math.min(editAt, editText.length)
        const shown = shownText(r)
        let k = shown.starts.length - 1
        while (k >= 0 && shown.starts[k] > editAt) k--
        if (k < 0 || k >= editStarts.length) return Math.min(editAt, editText.length)
        const end = k + 1 < editStarts.length ? editStarts[k + 1] - 1 : editText.length - 1
        let at = editStarts[k]
        for (let i = shown.starts[k]; i < editAt && at < end; i++) {
            const c = shown.tag[i]
            at += c === "\"" && editText.startsWith("&quot;", at) ? 6 : c === "&" && editText.startsWith("&amp;", at) ? 5 : 1
        }
        return Math.min(at, end)
    }
    // A double click at a place of a row's label: the tag is edited there, or the text it holds.
    // (An item that shows text can't say which character is where; one that edits it can.)
    function editAtPoint(r, width, x, y) {
        const shown = shownText(r)
        probe.width = width
        probe.text = shown.tag + shown.text
        const at = probe.positionAt(x, y)
        if (shown.text !== "" && at >= shown.tag.length && at < probe.length) edit(r.nid, "text", at - shown.tag.length)
        else edit(r.nid, "tag", r.t === 1 ? Math.min(at, shown.tag.length - 1) : Math.max(0, at - (r.t === 3 ? 1 : r.t === 8 ? 4 : 0)))
    }
    TextEdit { id: probe; visible: false; textFormat: TextEdit.PlainText; wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere; font.family: el.dev.mono }

    // A row's markup: names, attributes and values in the colours of code.
    function esc(s) { return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;") }
    function markup(r, chosen) {
        const paint = (color, s) => chosen ? s : "<font color=\"" + color + "\">" + s + "</font>"
        const tag = "" + dev.tagColor, name = "" + dev.nameColor, value = "" + dev.stringColor, dim = "" + dev.dimColor
        if (r.close) return paint(tag, "&lt;/" + esc(r.name) + "&gt;")
        if (r.t === 1) {
            let s = paint(tag, "&lt;" + esc(r.name))
            let attrs = []
            try { attrs = JSON.parse(r.attrs) } catch (e) {}
            for (const a of attrs) s += " " + paint(name, esc(a[0])) + (a[1] === "" ? "" : paint(tag, "=") + paint(value, quoted(a[1]) + linkedValue(r.name, a[0], a[1], attrs) + quoted(a[1])))
            s += paint(tag, "&gt;")
            if (r.inl) s += esc(r.text) + paint(tag, "&lt;/" + esc(r.name) + "&gt;")
            else if (r.kids > 0 && !r.open) s += "…" + paint(tag, "&lt;/" + esc(r.name) + "&gt;")
            else if (r.kids <= 0 && !/^(area|base|br|col|embed|hr|img|input|link|meta|source|track|wbr)$/.test(r.name)) s += paint(tag, "&lt;/" + esc(r.name) + "&gt;")
            return s
        }
        if (r.t === 3) return "\"" + esc(r.text) + "\""
        if (r.t === 8) return paint(dim, "&lt;!--" + esc(r.text) + "--&gt;")
        if (r.t === 10) return paint(dim, esc(r.text))
        return paint(dim, esc(r.name) + (r.t === 9 && r.text ? " " + esc(r.text) : ""))
    }

    // ---- addresses ----
    // Those in an attribute's value are links on its row (nodelinks.js): opened in a tab with
    // Ctrl+click or the middle button, or from the right button's menu. "kdt:" for one that may
    // be a picture, which a preview is shown of; "kdl:" for the rest, which nothing fetches.
    // (A value is shortened at any place: half of a character there is none to encode.)
    function whole(t) { return t.replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/g, "\uFFFD") }
    function linkedValue(element, attribute, v, attrs) {
        return NodeLinks.parts(element, attribute, v, attrs).map(p =>
            p.link ? "<a href=\"" + (p.link === "picture" ? "kdt:" : "kdl:") + encodeURIComponent(whole(p.text)) + "\">" + esc(p.text) + "</a>" : esc(p.text)).join("")
    }
    function addressOf(link) { return /^kd[tl]:/.test(link) ? decodeURIComponent(link.slice(4)) : "" }
    // As the page's own menu opens a link of the page, and no other addresses than that does
    // (contextmenu.js: a website's may not lead to local files or Kite's pages, say).
    function openAddress(nid, value, inFront) {
        dev.call("resolveUrl", [nid, value], url => {
            const wt = dev.wt, page = wt.url.toString()
            if (!url || !(ContextMenu.linkOpenable(url, page) || ContextMenu.imageOpenable(url, page))) { problem = "This address can't be opened in a tab."; return }
            problem = ""
            wt.window.openTab(url, {background: !inFront && !wt.app.setting("tabs.switchToNewTabFromLink"), index: wt.window.linkTabIndex(wt), openerTabId: wt.tabId, fromLink: true, container: wt.container})
        })
    }

    // ---- previews of pictures ----
    // With the pointer on the address of what may be a picture for a moment, it is fetched
    // (Browser.previewImage, as Copy Image fetches) and shown small beside the pointer, with its
    // size and type. Nothing is shown when it is no picture.
    property var previews: ({})        // address → {data, mime, bytes, width, height}, or null: none
    property string previewValue: ""   // the value the pointer is on
    property int previewNode: 0
    // Where the pointer is, asked when the picture shows (the row's hover handler has
    // not seen it yet when the link under it changes).
    property var previewPointer: null
    property point previewAt
    property string previewWanted: "" // its whole address, being fetched or shown
    function hoverLink(nid, link, pointer) {
        // (From one row's address straight to another's, the row that was left may say so last.)
        if (link === "" && nid !== previewNode) return
        if (!link.startsWith("kdt:")) {
            previewNode = nid
            previewTimer.stop()
            previewValue = ""
            previewWanted = ""
            imagePreview.close()
            return
        }
        previewNode = nid
        previewPointer = pointer
        const value = addressOf(link)
        if (value === previewValue && imagePreview.opened) return
        previewValue = value
        imagePreview.close()
        previewTimer.restart()
    }
    Timer {
        id: previewTimer
        interval: 300
        onTriggered: {
            const value = el.previewValue
            const go = address => {
                if (!address || el.previewValue !== value) return
                el.previewWanted = address
                if (address in el.previews) el.showPreview(address)
                else {
                    // (Kept for the session of the tools; a few dozen at most.)
                    if (Object.keys(el.previews).length > 40) el.previews = ({})
                    el.previews[address] = null
                    Browser.previewImage(address, address, el.dev.page ? el.dev.page.url.toString() : "", 400)
                }
            }
            if (/^data:/i.test(value)) go(value)
            else el.dev.call("resolveUrl", [el.previewNode, value], go)
        }
    }
    Connections {
        target: Browser
        function onImagePreviewed(url, data, mime, bytes, width, height) {
            if (!(url in el.previews)) return
            el.previews[url] = data ? {data: data, mime: mime, bytes: bytes, width: width, height: height} : null
            if (url === el.previewWanted) el.showPreview(url)
        }
    }
    function showPreview(address) {
        const p = previews[address]
        if (!p || !previewPointer) return
        // (The row may have gone meanwhile, the tree read again.)
        try { previewAt = previewPointer() } catch (e) { return }
        imagePreview.picture = p
        imagePreview.address = address
        imagePreview.open()
    }
    // Beside the pointer, never over it (that would take the pointer off the link, and
    // close it): below it, else above, else to a side.
    function placePreview() {
        const gap = Kirigami.Units.gridUnit, w = imagePreview.width, h = imagePreview.height
        let x = Math.max(0, Math.min(previewAt.x + gap, el.width - w))
        let y = previewAt.y + gap
        if (y + h > el.height) {
            y = previewAt.y - gap - h
            if (y < 0) {
                y = Math.max(0, Math.min(previewAt.y - h / 2, el.height - h))
                x = previewAt.x + gap + w <= el.width ? previewAt.x + gap : Math.max(0, previewAt.x - gap - w)
            }
        }
        imagePreview.x = x
        imagePreview.y = y
    }
    function byteSize(n) {
        return n < 1024 ? n + " B" : n < 1024 * 1024 ? (n / 1024).toFixed(1) + " kB" : (n / 1024 / 1024).toFixed(1) + " MB"
    }
    QQC2.Popup {
        id: imagePreview
        property var picture: ({})
        property string address: ""
        // The picture at its own size, a large one at most this a side.
        readonly property real box: Kirigami.Units.gridUnit * 12
        readonly property real fit: picture.width ? Math.min(1, box / picture.width, box / picture.height) : 1
        parent: el
        padding: Kirigami.Units.smallSpacing
        focus: false
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
        onAboutToShow: el.placePreview()
        onWidthChanged: if (visible) el.placePreview()
        onHeightChanged: if (visible) el.placePreview()
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing
            Image {
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: Math.max(1, Math.round((imagePreview.picture.width || 0) * imagePreview.fit))
                Layout.preferredHeight: Math.max(1, Math.round((imagePreview.picture.height || 0) * imagePreview.fit))
                source: imagePreview.picture.data || ""
                fillMode: Image.PreserveAspectFit
                smooth: true
                mipmap: true
            }
            QQC2.Label {
                Layout.alignment: Qt.AlignHCenter
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                text: (imagePreview.picture.width || 0) + " × " + (imagePreview.picture.height || 0) + " px · "
                    + String(imagePreview.picture.mime || "").replace(/^image\//, "").replace(/\+xml$/, "").toUpperCase()
                    + " · " + el.byteSize(imagePreview.picture.bytes || 0)
            }
            QQC2.Label {
                Layout.preferredWidth: Math.min(implicitWidth, imagePreview.box)
                Layout.maximumWidth: imagePreview.box
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                elide: Text.ElideMiddle
                color: Kirigami.Theme.disabledTextColor
                text: imagePreview.address.startsWith("data:") ? imagePreview.address.slice(0, 40) + "…" : imagePreview.address
            }
        }
    }

    function search(forward) {
        const q = finder.text.trim()
        if (q === "") { hits = []; hitsFor = ""; hitAt = -1; return }
        if (hits.length > 0 && hitsFor === q) {
            hitAt = (hitAt + (forward ? 1 : hits.length - 1)) % hits.length
            reveal(hits[hitAt])
            return
        }
        dev.call("find", [q], list => {
            hits = list || []
            hitsFor = q
            hitAt = hits.length > 0 ? 0 : -1
            if (hitAt === 0) reveal(hits[0])
        })
    }

    QQC2.Menu {
        id: menu
        property int nid: 0
        property int t: 0
        property bool inl: false
        // The address under the pointer, if there is one.
        property string address: ""
        function show(r, link) { nid = r.nid; t = r.t; inl = r.inl; address = el.addressOf(link || ""); popup() }
        QQC2.MenuItem { text: "Open Link in New Tab"; icon.name: "tab-new"; visible: menu.address !== ""; height: visible ? implicitHeight : 0; onTriggered: el.openAddress(menu.nid, menu.address, false) }
        QQC2.MenuItem {
            text: "Copy Link Address"; icon.name: "edit-copy"; visible: menu.address !== ""; height: visible ? implicitHeight : 0
            onTriggered: el.dev.call("resolveUrl", [menu.nid, menu.address], url => Browser.copyText(url || menu.address))
        }
        QQC2.MenuSeparator { visible: menu.address !== ""; height: visible ? implicitHeight : 0 }
        QQC2.MenuItem { text: menu.t === 1 ? "Edit Attributes" : "Edit Text"; icon.name: "document-edit"; enabled: menu.t === 1 || menu.t === 3 || menu.t === 8; onTriggered: el.edit(menu.nid, "tag") }
        QQC2.MenuItem { text: "Edit Text"; icon.name: "edit-rename"; visible: menu.t === 1 && menu.inl; height: visible ? implicitHeight : 0; onTriggered: el.edit(menu.nid, "text") }
        QQC2.MenuItem { text: "Edit as HTML…"; icon.name: "text-html"; enabled: menu.t === 1; onTriggered: htmlEditor.edit(menu.nid) }
        QQC2.MenuItem { text: "Delete Node"; icon.name: "edit-delete"; enabled: menu.t !== 9 && menu.t !== 11; onTriggered: el.removeNode(menu.nid) }
        QQC2.MenuSeparator {}
        QQC2.MenuItem { text: "Copy Outer HTML"; icon.name: "edit-copy"; onTriggered: el.copy("outer", menu.nid) }
        QQC2.MenuItem { text: "Copy Selector"; icon.name: "edit-copy"; enabled: menu.t === 1; onTriggered: el.copy("selector", menu.nid) }
        QQC2.MenuSeparator {}
        QQC2.MenuItem { text: "Scroll into View"; icon.name: "go-jump"; onTriggered: el.dev.call("scrollTo", [menu.nid], null) }
        QQC2.MenuItem { text: "Show in Console"; icon.name: "utilities-terminal"; onTriggered: el.dev.logNode(menu.nid) }
        QQC2.MenuItem {
            // (A name on the page's window: the page can see it too.)
            text: "Store as a Global Variable"
            icon.name: "code-variable"
            onTriggered: el.dev.call("store", [menu.nid], r => { if (r) el.problem = "Stored as " + r.name + " on the page's window." })
        }
    }

    // An element's markup as text, to rewrite it whole.
    QQC2.Dialog {
        id: htmlEditor
        property int nid: 0
        // (Settled as it opens: colouring changes what the text says of itself.)
        property bool coloured: false
        function edit(id) {
            el.dev.call("markup", [id], r => {
                if (!r) return
                nid = id
                coloured = r.text.length > 0 && r.text.length <= 100000
                htmlText.text = r.text
                open()
                htmlText.forceActiveFocus()
                htmlText.cursorPosition = 0
            })
        }
        parent: el
        anchors.centerIn: parent
        width: Math.max(Kirigami.Units.gridUnit * 16, el.width - Kirigami.Units.gridUnit * 2)
        height: Math.max(Kirigami.Units.gridUnit * 10, el.height - Kirigami.Units.gridUnit * 2)
        modal: true
        title: "Edit as HTML (Ctrl+Enter: done)"
        standardButtons: QQC2.Dialog.Ok | QQC2.Dialog.Cancel
        onAccepted: el.dev.call("setOuter", [nid, htmlText.text], r => el.answer(r, "Not changed"))
        contentItem: QQC2.ScrollView {
            QQC2.TextArea {
                id: htmlText
                font.family: el.dev.mono
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                // (Coloured as other code is; a very long one is plain, and quicker.)
                Loader {
                    active: htmlEditor.visible && htmlEditor.coloured
                    source: "KwebDevHighlight.qml"
                    onLoaded: {
                        item.target = htmlText
                        item.kind = "doc"
                        item.dark = Qt.binding(() => Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark)
                    }
                }
                // (Enter is a new line here: Ctrl+Enter is OK.)
                Keys.onPressed: event => {
                    if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && (event.modifiers & Qt.ControlModifier)) { event.accepted = true; htmlEditor.accept() }
                }
            }
        }
    }

    // A ring of the box model: its name, its four widths, and what is inside it.
    // A ring of the box (margin, border, padding): its four values, each of which a click
    // rewrites (the property of that side: `margin-top`, `border-left-width`…).
    component BoxRing: Rectangle {
        id: ring
        property string label
        property var values: [0, 0, 0, 0]
        // The properties of the four sides, top, right, bottom, left.
        property var properties: []
        property int editing: -1
        readonly property bool busy: editing >= 0
        onBusyChanged: el.sideEditors += busy ? 1 : -1
        default property alias inner: slot.data
        readonly property real band: Kirigami.Units.gridUnit * 1.7
        function show(v) { return v === 0 ? "–" : el.dev.px(v) }
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.35)
        border.width: 1
        Text { x: 4; y: 2; text: ring.label; font: Kirigami.Theme.smallFont; color: Kirigami.Theme.textColor; opacity: 0.7 }
        Repeater {
            model: 4
            delegate: Text {
                id: side
                required property int index
                // Where each side's value goes: top, right, bottom, left.
                x: index === 3 ? (ring.band - width) / 2 : index === 1 ? ring.width - ring.band + (ring.band - width) / 2 : (ring.width - width) / 2
                y: index === 0 ? (ring.band - height) / 2 : index === 2 ? ring.height - ring.band + (ring.band - height) / 2 : (ring.height - height) / 2
                visible: ring.editing !== index
                text: ring.show(ring.values[index])
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.textColor
                HoverHandler { id: sideHover; cursorShape: Qt.IBeamCursor }
                Rectangle { anchors.fill: parent; anchors.margins: -2; z: -1; color: sideHover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.25) : "transparent"; radius: 2 }
                TapHandler { onTapped: ring.editing = side.index }
            }
        }
        Loader {
            active: ring.editing >= 0
            readonly property int at: ring.editing
            width: Kirigami.Units.gridUnit * 4
            x: at === 3 ? 2 : at === 1 ? ring.width - width - 2 : (ring.width - width) / 2
            y: at === 0 ? (ring.band - height) / 2 : at === 2 ? ring.height - ring.band + (ring.band - height) / 2 : (ring.height - height) / 2
            z: 2
            sourceComponent: QQC2.TextField {
                font: Kirigami.Theme.smallFont
                topPadding: 0
                bottomPadding: 0
                horizontalAlignment: TextInput.AlignHCenter
                text: String(Math.round(ring.values[ring.editing] * 100) / 100)
                Component.onCompleted: { forceActiveFocus(); selectAll() }
                onAccepted: { const p = ring.properties[ring.editing]; const t = text; ring.editing = -1; el.setComputed(p, t, true) }
                Keys.onEscapePressed: ring.editing = -1
                onActiveFocusChanged: if (!activeFocus) ring.editing = -1
            }
        }
        Item { id: slot; anchors.fill: parent; anchors.margins: ring.band }
    }

    // A heading of the side: Styles, Box, Computed.
    component SideHeading: QQC2.Label {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing
        leftPadding: Kirigami.Units.smallSpacing
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        font.bold: true
        background: Rectangle { color: Qt.alpha(Kirigami.Theme.textColor, 0.06) }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            Kirigami.SearchField {
                // (Ctrl+F stays the window's.)
                focusSequences: []
                id: finder
                Layout.fillWidth: true
                placeholderText: "Find by selector or text…"
                // (As it is typed nothing is searched: Enter does, and goes on to the next.)
                autoAccept: false
                onAccepted: el.search(true)
                Keys.onEscapePressed: { text = ""; el.hits = []; el.hitsFor = ""; el.hitAt = -1; tree.forceActiveFocus() }
            }
            QQC2.Label {
                visible: finder.text !== "" && el.hitsFor === finder.text.trim()
                text: el.hits.length === 0 ? "Nothing found" : (el.hitAt + 1) + " of " + el.hits.length
                opacity: 0.75
            }
            KiteToolButton {
                icon.name: "view-refresh"
                text: "Read the tree again"
                display: QQC2.AbstractButton.IconOnly
                onClicked: { el.loadedToken = ""; el.refresh() }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.SplitView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            // The side is beside the tree where there is width for both, else under it.
            orientation: el.width > Kirigami.Units.gridUnit * 50 ? Qt.Horizontal : Qt.Vertical

            ColumnLayout {
                QQC2.SplitView.fillWidth: true
                QQC2.SplitView.fillHeight: true
                QQC2.SplitView.minimumHeight: Kirigami.Units.gridUnit * 5
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
                spacing: 0
                ListView {
                    id: tree
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    // (Code: on the background of the user's scheme for views, in a
                    // private window too, not its purple.)
                    Kirigami.Theme.colorSet: Kirigami.Theme.View
                    Kirigami.Theme.inherit: false
                    Rectangle { parent: tree; anchors.fill: parent; z: -1; color: el.dev.codeBackground }
                    clip: true
                    focus: true
                    model: rows
                    boundsBehavior: Flickable.StopAtBounds
                    reuseItems: false
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: treeBar }
                    FontMetrics { id: treeMetrics; font.family: el.dev.mono }
                    Keys.onUpPressed: el.move(-1)
                    Keys.onDownPressed: el.move(1)
                    Keys.onRightPressed: {
                        const i = el.indexOf(el.selected)
                        if (i < 0) return
                        if (rows.get(i).open) el.move(1)
                        else el.expand(el.selected, null)
                    }
                    Keys.onLeftPressed: {
                        const i = el.indexOf(el.selected)
                        if (i < 0) return
                        if (rows.get(i).open) el.collapse(el.selected)
                        else { const p = el.parentOf(el.selected); if (p) { el.select(p); tree.positionViewAtIndex(el.indexOf(p), ListView.Contain) } }
                    }
                    Keys.onReturnPressed: if (el.selected) el.edit(el.selected, "tag")
                    Keys.onEnterPressed: if (el.selected) el.edit(el.selected, "tag")
                    Keys.onDeletePressed: if (el.selected) el.removeNode(el.selected)
                    Keys.onEscapePressed: {
                        if (el.dev.picking) el.dev.setPicking(false)
                        else el.dev.wt.focusPage()
                    }
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_F2 && el.selected) { event.accepted = true; el.edit(el.selected, "tag") }
                        // (To the search with a slash: Ctrl+F is the window's.)
                        else if (event.text === "/") { event.accepted = true; finder.forceActiveFocus(); finder.selectAll() }
                    }
                    Kirigami.PlaceholderMessage {
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 4
                        visible: rows.count === 0
                        text: el.loading ? "Reading the page…" : "No elements to show"
                    }
                    delegate: Item {
                        id: node
                        required property int index
                        required property int nid
                        required property int t
                        required property string name
                        required property string attrs
                        required property string text
                        required property bool inl
                        required property int kids
                        required property int depth
                        required property bool open
                        required property bool close
                        readonly property bool chosen: el.selected === nid && !close
                        readonly property bool edited: el.editing === nid && !close
                        function linkAt(p) { return label.visible ? label.linkAt(p.x - label.x, p.y - label.y) : "" }
                        readonly property real indent: Kirigami.Units.smallSpacing + Math.min(depth, 40) * treeMetrics.averageCharacterWidth * 1.5
                        width: tree.width - (treeBar.visible ? treeBar.width : 0)
                        // A long tag or text wraps (at spaces, else anywhere: a long
                        // attribute value), and its row grows to hold it.
                        height: Math.max(Math.round(treeMetrics.height), label.visible ? label.height : 0, rowEditor.item ? rowEditor.item.implicitHeight : 0) + 4
                        Rectangle {
                            anchors.fill: parent
                            color: node.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : "transparent"
                        }
                        Text {
                            id: opener
                            x: node.indent
                            y: 2
                            width: treeMetrics.averageCharacterWidth * 1.6
                            visible: node.kids > 0 && !node.close
                            text: node.open ? "▾" : "▸"
                            font.family: el.dev.mono
                            color: node.chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.disabledTextColor
                        }
                        Text {
                            id: label
                            x: opener.x + opener.width
                            y: 2
                            width: node.width - x - Kirigami.Units.smallSpacing
                            visible: !node.edited
                            textFormat: Text.StyledText
                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                            font.family: el.dev.mono
                            color: node.chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            // (Addresses are links: see linkedValue.)
                            linkColor: node.chosen ? Kirigami.Theme.highlightedTextColor : el.dev.stringColor
                            text: el.markup(node, node.chosen)
                            onHoveredLinkChanged: el.hoverLink(node.nid, hoveredLink, () => node.mapToItem(el, hover.point.position.x, hover.point.position.y))
                        }
                        // The page shows which node the pointer is on here.
                        HoverHandler {
                            id: hover
                            onHoveredChanged: hovered ? el.dev.highlight(node.nid) : el.dev.unhighlight(node.nid)
                            // (A click alone chooses the row, on a link too.)
                            cursorShape: label.hoveredLink !== "" && (point.modifiers & Qt.ControlModifier) ? Qt.PointingHandCursor : Qt.ArrowCursor
                        }
                        TapHandler {
                            id: tap
                            acceptedButtons: Qt.LeftButton
                            // The keys held as the button went down.
                            property int held: 0
                            onPressedChanged: if (pressed) held = tap.point.modifiers
                            onTapped: (point, button) => {
                                const link = held & Qt.ControlModifier ? node.linkAt(point.position) : ""
                                if (link) {
                                    if (tapCount === 1) el.openAddress(node.nid, el.addressOf(link), !!(held & Qt.ShiftModifier))
                                    return
                                }
                                // (A click elsewhere leaves a row that is being edited as it was.)
                                if (el.editing && el.editing !== node.nid) el.editing = 0
                                tree.forceActiveFocus()
                                if (node.kids > 0 && !node.close && point.position.x < label.x) el.toggle(node.nid)
                                else el.select(node.nid)
                            }
                            onDoubleTapped: (point, button) => { if (!node.close && !(held & Qt.ControlModifier) && point.position.x >= label.x) el.editAtPoint(node, label.width, point.position.x - label.x, point.position.y - label.y) }
                        }
                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: point => { el.select(node.nid); menu.show(node, node.linkAt(point.position)) }
                        }
                        TapHandler {
                            acceptedButtons: Qt.MiddleButton
                            onTapped: point => { const link = node.linkAt(point.position); if (link) el.openAddress(node.nid, el.addressOf(link), false) }
                        }
                        // In the place of the label and wrapped as that is, so that all stays where it was.
                        Loader {
                            id: rowEditor
                            active: node.edited
                            x: label.x
                            y: 2
                            width: label.width
                            // (What the editor has no use for, Up in its first line, is not for the
                            // tree, which would move on to another row. Only while it is there: the
                            // keyboard stays here after it, and goes on to the tree.)
                            Keys.enabled: active
                            Keys.onPressed: event => event.accepted = true
                            sourceComponent: QQC2.TextArea {
                                id: rowText
                                font.family: el.dev.mono
                                textFormat: TextEdit.PlainText
                                wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                                color: el.dev.codeText
                                text: el.editText
                                padding: 0
                                topPadding: 0
                                bottomPadding: 0
                                leftPadding: 0
                                rightPadding: 0
                                implicitHeight: contentHeight
                                background: Rectangle {
                                    x: -3
                                    y: -1
                                    width: rowText.width + 6
                                    height: rowText.height + 2
                                    color: el.dev.codeBackground
                                    border.color: Kirigami.Theme.highlightColor
                                    radius: 3
                                }
                                Component.onCompleted: {
                                    forceActiveFocus()
                                    if (el.editAt >= 0) {
                                        cursorPosition = el.placeInEdited(node)
                                        selectWord()
                                    } else if (node.t === 1 && el.editWhat === "tag") cursorPosition = Math.max(0, length - 1)
                                    else selectAll()
                                }
                                // Enter: done; with Shift, a new line. (A moment later: the editor goes
                                // with it, which it may not while its key is still being handed on.)
                                Keys.onPressed: event => {
                                    const done = (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !(event.modifiers & Qt.ShiftModifier)
                                    if (done || event.key === Qt.Key_Escape) {
                                        event.accepted = true
                                        const what = text, nid = node.nid
                                        Qt.callLater(() => {
                                            if (el.editing !== nid) return
                                            if (done) el.commit(what)
                                            else el.closeEditor()
                                        })
                                    }
                                }
                                onActiveFocusChanged: if (!activeFocus && el.editing === node.nid) el.editing = 0
                            }
                        }
                    }
                }
                // What could not be done, or was (a line that goes with the next choice).
                QQC2.Label {
                    Layout.fillWidth: true
                    Layout.margins: Kirigami.Units.smallSpacing
                    visible: el.problem !== ""
                    text: el.problem
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.neutralTextColor
                }
                Kirigami.Separator { Layout.fillWidth: true; visible: crumbs.count > 0 }
                // Where the chosen node is: from the page's root down to it.
                ListView {
                    id: crumbs
                    Layout.fillWidth: true
                    Layout.preferredHeight: count > 0 ? Math.round(treeMetrics.height) + Kirigami.Units.smallSpacing * 2 : 0
                    orientation: ListView.Horizontal
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    model: el.info && el.info.path ? el.info.path : []
                    onCountChanged: Qt.callLater(positionViewAtEnd)
                    delegate: QQC2.AbstractButton {
                        id: crumb
                        required property var modelData
                        required property int index
                        height: crumbs.height
                        leftPadding: Kirigami.Units.smallSpacing
                        rightPadding: Kirigami.Units.smallSpacing
                        onClicked: el.reveal(modelData.id)
                        onHoveredChanged: hovered ? el.dev.highlight(modelData.id) : el.dev.unhighlight(modelData.id)
                        contentItem: Text {
                            verticalAlignment: Text.AlignVCenter
                            textFormat: Text.PlainText
                            font.family: el.dev.mono
                            font.pointSize: Kirigami.Theme.smallFont.pointSize
                            text: (crumb.index > 0 ? "› " : "") + crumb.modelData.s
                            color: crumb.modelData.id === el.selected ? Kirigami.Theme.highlightColor : crumb.hovered ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                        }
                    }
                }
            }

            ColumnLayout {
                QQC2.SplitView.preferredWidth: Kirigami.Units.gridUnit * 22
                QQC2.SplitView.preferredHeight: el.height * 0.45
                QQC2.SplitView.minimumHeight: Kirigami.Units.gridUnit * 5
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 12
                spacing: 0
                Kirigami.Separator { Layout.fillWidth: true }
                // Styles, the box and the computed style in one column that scrolls; every
                // value can be rewritten, and what is written shows in the page at once.
                QQC2.ScrollView {
                    id: side
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    contentWidth: availableWidth
                    // (As the tree.)
                    Kirigami.Theme.colorSet: Kirigami.Theme.View
                    Kirigami.Theme.inherit: false
                    background: Rectangle { color: el.dev.codeBackground }
                    ColumnLayout {
                        id: sideColumn
                        width: side.availableWidth
                        spacing: 0
                        Kirigami.PlaceholderMessage {
                            Layout.fillWidth: true
                            Layout.topMargin: Kirigami.Units.gridUnit * 2
                            visible: !el.info || el.info.t !== 1
                            text: el.selected ? "Only elements have styles" : "Choose a node to see its styles"
                        }
                        SideHeading { visible: !!el.info && el.info.t === 1; text: "Styles" }
                        Repeater {
                            model: el.styleRows
                            delegate: Item {
                            id: decl
                            required property var modelData
                            required property int index
                            readonly property string kind: modelData.kind
                            // (The right button: the declaration, the rule.)
                            TapHandler { acceptedButtons: Qt.RightButton; onTapped: el.styleMenu(decl.index) }
                            // Being rewritten: a declaration's value, or the line for a new one.
                            property bool editing: false
                            onEditingChanged: el.sideEditors += editing ? 1 : -1
                            Component.onDestruction: if (editing) el.sideEditors--
                                Layout.fillWidth: true
                                implicitHeight: kind === "note" ? note.implicitHeight + Kirigami.Units.largeSpacing : kind === "add" ? Math.round(treeMetrics.height) + 6 : Math.max(Math.round(treeMetrics.height) + 2, valueText.implicitHeight + 2)
                            // Above a rule: what it is inside of.
                            Text {
                                x: Kirigami.Units.smallSpacing
                                visible: decl.kind === "within"
                                width: parent.width - x * 2
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                                font.family: el.dev.mono
                                color: el.dev.dimColor
                                text: decl.kind === "within" ? decl.modelData.text : ""
                            }
                            // The rule's selector, and the file it is from.
                            RowLayout {
                                visible: decl.kind === "head"
                                x: Kirigami.Units.smallSpacing
                                width: parent.width - x - Kirigami.Units.gridUnit
                                spacing: Kirigami.Units.smallSpacing
                                Text {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                    font.family: el.dev.mono
                                    color: decl.modelData.text === "element.style" ? el.dev.dimColor : el.dev.tagColor
                                    text: decl.kind === "head" ? decl.modelData.text + " {" : ""
                                }
                                Text {
                                    Layout.maximumWidth: decl.width * 0.4
                                    elide: Text.ElideMiddle
                                    textFormat: Text.PlainText
                                    font: Kirigami.Theme.smallFont
                                    color: el.dev.dimColor
                                    text: decl.kind === "head" ? decl.modelData.src : ""
                                }
                            }
                            // A declaration: a box to switch it off, its name, its value (a
                            // click rewrites it). One that loses to a stronger is struck out.
                            Rectangle {
                                id: box
                                visible: decl.kind === "decl"
                                x: Kirigami.Units.gridUnit * 0.7
                                anchors.verticalCenter: nameText.verticalCenter
                                width: Math.round(treeMetrics.height * 0.7)
                                height: width
                                radius: 2
                                color: "transparent"
                                border.color: Qt.alpha(Kirigami.Theme.textColor, 0.4)
                                Text { anchors.centerIn: parent; visible: decl.kind === "decl" && decl.modelData.on; text: "✓"; font.pixelSize: parent.height; color: Kirigami.Theme.textColor }
                                TapHandler { onTapped: el.switchDecl(decl.modelData, !decl.modelData.on) }
                            }
                            Text {
                                id: nameText
                                visible: decl.kind === "decl"
                                x: box.x + box.width + Kirigami.Units.smallSpacing
                                y: 1
                                textFormat: Text.PlainText
                                font.family: el.dev.mono
                                font.strikeout: decl.kind === "decl" && (decl.modelData.o || !decl.modelData.on)
                                opacity: decl.kind === "decl" && (decl.modelData.o || !decl.modelData.on) ? 0.6 : 1
                                color: el.dev.nameColor
                                text: decl.kind === "decl" ? decl.modelData.n + ": " : ""
                            }
                            Text {
                                id: valueText
                                visible: decl.kind === "decl" && !decl.editing
                                x: nameText.x + nameText.implicitWidth
                                y: 1
                                width: parent.width - x - Kirigami.Units.smallSpacing
                                wrapMode: Text.WrapAnywhere
                                textFormat: Text.PlainText
                                font.family: el.dev.mono
                                font.strikeout: nameText.font.strikeout
                                opacity: nameText.opacity
                                color: Kirigami.Theme.textColor
                                text: decl.kind === "decl" ? decl.modelData.v + (decl.modelData.i ? " !important" : "") + ";" : ""
                                TapHandler { enabled: decl.kind === "decl" && decl.modelData.on; onTapped: decl.editing = true }
                            }
                            // The end of a rule, where a click adds a declaration.
                            Text {
                                visible: decl.kind === "add" && !decl.editing
                                x: Kirigami.Units.smallSpacing
                                width: parent.width - x * 2
                                font.family: el.dev.mono
                                color: el.dev.dimColor
                                text: "}"
                                TapHandler { onTapped: decl.editing = true }
                                HoverHandler { id: addHover }
                                Text { x: Kirigami.Units.gridUnit * 1.5; visible: addHover.hovered; text: "click to add a declaration"; font: Kirigami.Theme.smallFont; color: el.dev.dimColor; anchors.verticalCenter: parent.verticalCenter }
                            }
                            Loader {
                                active: decl.editing
                                x: decl.kind === "add" ? box.x : valueText.x
                                width: parent.width - x - Kirigami.Units.smallSpacing
                                sourceComponent: QQC2.TextField {
                                    font.family: el.dev.mono
                                    topPadding: 0
                                    bottomPadding: 0
                                    implicitHeight: decl.height
                                    placeholderText: decl.kind === "add" ? "property: value" : ""
                                    text: decl.kind === "decl" ? decl.modelData.v + (decl.modelData.i ? " !important" : "") : ""
                                    Component.onCompleted: { forceActiveFocus(); selectAll() }
                                    onAccepted: {
                                        const t = text
                                        decl.editing = false
                                        if (decl.kind === "add") { if (t.trim() !== "") el.addDecl(decl.modelData.rid, t) }
                                        else el.setDecl(decl.modelData, t)
                                    }
                                    Keys.onEscapePressed: decl.editing = false
                                    onActiveFocusChanged: if (!activeFocus) decl.editing = false
                                }
                            }
                            QQC2.Label {
                                id: note
                                visible: decl.kind === "note"
                                x: Kirigami.Units.smallSpacing
                                y: Kirigami.Units.smallSpacing
                                width: parent.width - x * 2
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.smallFont
                                opacity: 0.7
                                text: decl.kind === "note" ? decl.modelData.text : ""
                            }
                        }
                        }

                        SideHeading { visible: sidebox.box !== null; text: "Box" }
                        ColumnLayout {
                            id: sidebox
                            readonly property var box: el.info && el.info.box && el.info.box.m ? el.info.box : null
                            visible: box !== null
                            Layout.fillWidth: true
                            Layout.topMargin: Kirigami.Units.largeSpacing
                            spacing: Kirigami.Units.largeSpacing
                            BoxRing {
                                Layout.alignment: Qt.AlignHCenter
                                Layout.preferredWidth: Math.min(sideColumn.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 24)
                                Layout.preferredHeight: band * 8
                                label: "margin"
                                values: sidebox.box ? sidebox.box.m : [0, 0, 0, 0]
                                properties: ["margin-top", "margin-right", "margin-bottom", "margin-left"]
                                color: Qt.rgba(0.97, 0.6, 0.2, 0.3)
                                BoxRing {
                                    anchors.fill: parent
                                    label: "border"
                                    values: sidebox.box ? sidebox.box.b : [0, 0, 0, 0]
                                    properties: ["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"]
                                    color: Qt.rgba(0.98, 0.85, 0.3, 0.4)
                                    BoxRing {
                                        anchors.fill: parent
                                        label: "padding"
                                        values: sidebox.box ? sidebox.box.p : [0, 0, 0, 0]
                                        properties: ["padding-top", "padding-right", "padding-bottom", "padding-left"]
                                        color: Qt.rgba(0.45, 0.75, 0.4, 0.4)
                                        Rectangle {
                                            anchors.fill: parent
                                            color: Qt.rgba(0.3, 0.6, 0.95, 0.4)
                                            border.color: Qt.alpha(Kirigami.Theme.textColor, 0.35)
                                            Text {
                                                anchors.centerIn: parent
                                                font: Kirigami.Theme.smallFont
                                                color: Kirigami.Theme.textColor
                                                text: {
                                                    const b = sidebox.box
                                                    if (!b) return ""
                                                    return el.dev.px(Math.max(0, b.w - b.b[1] - b.b[3] - b.p[1] - b.p[3])) + " × " + el.dev.px(Math.max(0, b.h - b.b[0] - b.b[2] - b.p[0] - b.p[2]))
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            // The box in the window, and what kind of box it is.
                            GridLayout {
                                Layout.alignment: Qt.AlignHCenter
                                columns: 2
                                columnSpacing: Kirigami.Units.largeSpacing
                                rowSpacing: 2
                                Repeater {
                                    model: {
                                        const b = sidebox.box, out = []
                                        if (!b) return out
                                        out.push("size", el.dev.px(b.w) + " × " + el.dev.px(b.h))
                                        out.push("in the window", el.dev.px(b.x) + ", " + el.dev.px(b.y))
                                        for (const k in el.info.lay || {}) out.push(k, el.info.lay[k])
                                        return out
                                    }
                                    delegate: Text {
                                        required property string modelData
                                        required property int index
                                        Layout.alignment: index % 2 === 0 ? Qt.AlignRight : Qt.AlignLeft
                                        textFormat: Text.PlainText
                                        font.family: el.dev.mono
                                        color: index % 2 === 0 ? el.dev.nameColor : Kirigami.Theme.textColor
                                        text: modelData
                                    }
                                }
                            }
                        }

                        // The fonts the text is drawn with, and the font properties as sliders.
                        SideHeading { visible: fontsView.visible; text: "Fonts" }
                        KwebDevFonts {
                            id: fontsView
                            Layout.fillWidth: true
                            dev: el.dev
                            el: el
                        }

                        SideHeading { id: computedHeading; visible: !!el.computedStyle; text: "Computed" }
                        Kirigami.SearchField {
                            visible: !!el.computedStyle
                            // (Ctrl+F stays the window's.)
                            focusSequences: []
                            Layout.fillWidth: true
                            Layout.margins: Kirigami.Units.smallSpacing
                            placeholderText: "Filter properties…"
                            // (While filtering, the heading at the top: the field and what it
                            // found stay in view as the list gets shorter.)
                            onTextChanged: {
                                el.computedFilter = text.trim().toLowerCase()
                                if (text !== "") Qt.callLater(() => side.contentItem.contentY = computedHeading.y)
                            }
                        }
                        QQC2.Label {
                            visible: !!el.computedStyle && computedRows.count === 0
                            Layout.margins: Kirigami.Units.smallSpacing
                            opacity: 0.7
                            text: "No property matches"
                        }
                        // Each property's value, which a click rewrites: set on the element.
                        Repeater {
                            id: computedRows
                            // (Filtered: a property of that very name first, then those that start
                            // with it, then the rest that have it in their name or value.)
                            model: {
                                if (!el.computedStyle) return []
                                const f = el.computedFilter
                                if (f === "") return el.computedStyle
                                const rank = p => p[0] === f ? 0 : p[0].startsWith(f) ? 1 : 2
                                return el.computedStyle.filter(p => p[0].includes(f) || p[1].toLowerCase().includes(f)).sort((a, b) => rank(a) - rank(b))
                            }
                            delegate: Item {
                                id: prop
                                required property var modelData
                                property bool editing: false
                                onEditingChanged: el.sideEditors += editing ? 1 : -1
                                Component.onDestruction: if (editing) el.sideEditors--
                                TapHandler { acceptedButtons: Qt.RightButton; onTapped: el.computedMenu(prop.modelData) }
                                Layout.fillWidth: true
                                implicitHeight: Math.max(Math.round(treeMetrics.height) + 2, propValue.implicitHeight + 2)
                                Text {
                                    id: propName
                                    x: Kirigami.Units.smallSpacing
                                    y: 1
                                    textFormat: Text.PlainText
                                    font.family: el.dev.mono
                                    color: el.dev.nameColor
                                    text: prop.modelData[0] + ": "
                                }
                                Text {
                                    id: propValue
                                    visible: !prop.editing
                                    x: propName.x + propName.implicitWidth
                                    y: 1
                                    width: parent.width - x - Kirigami.Units.smallSpacing
                                    wrapMode: Text.WrapAnywhere
                                    textFormat: Text.PlainText
                                    font.family: el.dev.mono
                                    color: Kirigami.Theme.textColor
                                    text: prop.modelData[1]
                                }
                                // (Anywhere on the row: its value is rewritten.)
                                HoverHandler { id: propHover; cursorShape: Qt.IBeamCursor }
                                Rectangle { anchors.fill: parent; z: -1; color: propHover.hovered && !prop.editing ? Qt.alpha(Kirigami.Theme.highlightColor, 0.12) : "transparent" }
                                TapHandler { enabled: !prop.editing; onTapped: prop.editing = true }
                                Loader {
                                    active: prop.editing
                                    x: propValue.x
                                    width: parent.width - x - Kirigami.Units.smallSpacing
                                    sourceComponent: QQC2.TextField {
                                        font.family: el.dev.mono
                                        topPadding: 0
                                        bottomPadding: 0
                                        implicitHeight: prop.height
                                        text: prop.modelData[1]
                                        Component.onCompleted: { forceActiveFocus(); selectAll() }
                                        onAccepted: { const t = text; prop.editing = false; el.setComputed(prop.modelData[0], t, false) }
                                        Keys.onEscapePressed: prop.editing = false
                                        onActiveFocusChanged: if (!activeFocus) prop.editing = false
                                    }
                                }
                            }
                        }
                        // (Room below for the heading to reach the top while filtering.)
                        Item { Layout.preferredHeight: el.computedFilter !== "" ? side.availableHeight : Kirigami.Units.largeSpacing }
                    }
                }
            }
        }
    }
}
