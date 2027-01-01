import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "sourcepretty.js" as Pretty
import "plaintext.js" as PlainText

// The network list of kweb's developer tools (KwebDevTools.qml): what the page asks
// the network for, when, and what came back.
//
// kweb says of a request that it starts (KwebView.requestStarted: address, method,
// what it is for, whether the content blocker refused it). While the tools are open
// the engine's network code also says what was sent and what came back
// (KwebView.watchNetwork, networkEvent): the headers both ways, the status, when each
// step was, and it keeps the answer's content to be asked for (networkContent). That
// is so for what goes out over the network: an answer from the HTTP cache, and what
// was asked before the tools were opened, is known only by the page's own timings
// (performance entries), as far as the engine keeps them.
FocusScope {
    id: net

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { view.forceActiveFocus() }

    // Requests stay when the tab goes to another page.
    property bool preserve: false
    property string filter: ""
    // Which kinds are listed (groups of `groupOf`, "blocked", "inpage"): none chosen
    // is all of them but what is in the page itself.
    property var groups: []
    function toggleGroup(g) {
        if (g === "") { groups = []; return }
        const next = groups.slice(), at = next.indexOf(g)
        if (at < 0) next.push(g); else next.splice(at, 1)
        groups = next
    }
    // Counts the documents the list has seen: timings are the latest one's.
    property int doc: 0
    property int serial: 0
    property int selected: -1
    // ---- sorting ----
    // The column the list is sorted by ("" for the order the requests came in: name,
    // method, kind, state, time, start) and which way. Rows are moved in the model;
    // what needs the order they came in goes by their number (`n`).
    property string sortBy: ""
    property bool sortDown: false
    // A click on a column's name: by it, then the other way, then as they came.
    function sortColumn(col) {
        if (sortBy !== col) { sortBy = col; sortDown = false }
        else if (!sortDown) sortDown = true
        else { sortBy = ""; sortDown = false }
        resort()
    }
    function sortKey(r) {
        switch (sortBy) {
        case "name": return nameOf(r.url).toLowerCase()
        case "method": return r.early ? "" : r.method
        case "kind": return kindName(r.kind)
        case "state": return r.blocked ? 2000 : r.error !== "" ? 1999 : r.status > 0 ? r.status : r.done || r.fin ? 1000 : 1998
        // (Not known yet: last.)
        case "time": return r.dur >= 0 ? r.dur : Infinity
        case "start": return r.at
        default: return r.n
        }
    }
    function compareRows(a, b) {
        if (sortBy !== "") {
            const x = sortKey(a), y = sortKey(b)
            // (What isn't known yet goes last, either way.)
            if ((x === Infinity) !== (y === Infinity)) return x === Infinity ? 1 : -1
            if (x < y) return sortDown ? 1 : -1
            if (x > y) return sortDown ? -1 : 1
        }
        return a.n - b.n
    }
    // Moves a row, the chosen one's index with it.
    function moveRow(from, to) {
        if (from === to) return
        reqs.move(from, to, 1)
        if (selected === from) selected = to
        else if (from < selected && selected <= to) selected--
        else if (to <= selected && selected < from) selected++
    }
    // Puts row `i` where the order wants it (the rest being in order); its new index.
    function placeRow(i) {
        if (sortBy === "" && i === reqs.count - 1) return i
        const r = reqs.get(i)
        const at = k => reqs.get(k < i ? k : k + 1)
        let lo = 0, hi = reqs.count - 1
        while (lo < hi) {
            const mid = (lo + hi) >> 1
            if (compareRows(r, at(mid)) < 0) hi = mid; else lo = mid + 1
        }
        moveRow(i, lo)
        return lo
    }
    // The whole list in order again (another column, or as they came).
    function resort() {
        const rows = []
        for (let i = 0; i < reqs.count; i++) rows.push(reqs.get(i))
        const wanted = rows.slice().sort(compareRows).map(r => r.n)
        const chosenN = selected >= 0 && selected < reqs.count ? reqs.get(selected).n : -1
        const cur = rows.map(r => r.n)
        for (let p = 0; p < wanted.length; p++) {
            if (cur[p] === wanted[p]) continue
            const at = cur.indexOf(wanted[p], p)
            reqs.move(at, p, 1)
            cur.splice(at, 1)
            cur.splice(p, 0, wanted[p])
        }
        selected = chosenN >= 0 ? cur.indexOf(chosenN) : -1
        rev++
    }
    // Rows whose sorted value changed, put in place once the change is done (an index
    // held meanwhile stays right).
    property var toPlace: []
    function placeLater(n) {
        if (toPlace.includes(n)) return
        toPlace.push(n)
        if (toPlace.length === 1) Qt.callLater(() => {
            const ns = toPlace
            toPlace = []
            for (const m of ns) { const i = rowOfN(m); if (i >= 0) placeRow(i) }
        })
    }
    function rowOfN(n) {
        for (let i = 0; i < reqs.count; i++) if (reqs.get(i).n === n) return i
        return -1
    }
    // The rows' indices in the order the requests came in.
    function arrivalOrder() {
        const out = []
        for (let i = 0; i < reqs.count; i++) out.push(i)
        if (sortBy !== "") out.sort((a, b) => reqs.get(a).n - reqs.get(b).n)
        return out
    }
    // Counts up when something of the chosen request changes (a list model's row
    // says nothing by itself).
    property int rev: 0
    property int blockedCount: 0
    property int inPageCount: 0
    property real lastStarted: 0
    property real navStarted: 0
    // The timeline: how far it reaches (milliseconds from the page's start), and when
    // the page's DOM was ready and the page loaded, where the page says so.
    property real spanEnd: 0
    property real dclAt: 0
    property real loadAt: 0
    // Which part of the chosen request is shown: 0 headers, 1 preview, 2 response,
    // 3 initiator, 4 timing. And what its answer held, once asked for.
    property int tab: 0
    property var content: null
    property string contentFor: ""

    // The engine's network code tells of this view's requests while the tools are there.
    readonly property var page: dev.page
    onPageChanged: if (page) page.watchNetwork(true)
    Component.onDestruction: if (page) page.watchNetwork(false)

    // dur: milliseconds, -1 while not known. done: the page's timings have it.
    // early: from before the tools were open (its method isn't known). timing: JSON
    // of the page's timing entry.
    ListModel { id: reqs }
    // What a page has in itself (data: and blob: addresses) is no request to the
    // network, though the engine lists it: kept apart, and out of "All".
    function inPage(url) { return /^(data|blob|about):/i.test(url) }
    function groupOf(kind) {
        switch (kind) {
        case "document": case "iframe": case "frame": return "doc"
        case "style": case "xslt": return "css"
        case "script": case "worker": case "sharedworker": case "serviceworker": case "audioworklet": case "paintworklet": return "js"
        case "image": return "img"
        case "font": return "font"
        case "": case "empty": case "json": return "fetch"
        case "audio": case "video": case "track": return "media"
        default: return "other"
        }
    }
    function kindName(kind) {
        return {document: "page", iframe: "frame", frame: "frame", style: "style", script: "script", image: "image", font: "font", "": "fetch", empty: "fetch",
                json: "json", audio: "audio", video: "video", track: "track", worker: "worker", manifest: "manifest", object: "object", embed: "embed",
                report: "report"}[kind] || kind
    }
    function passes(r) {
        const own = inPage(r.url)
        if (groups.length === 0) { if (own) return false }
        else if (!(own ? groups.includes("inpage") : (r.blocked && groups.includes("blocked")) || groups.includes(groupOf(r.kind)))) return false
        return filter === "" || r.url.toLowerCase().includes(filter.toLowerCase())
    }
    function refilter() { for (let i = 0; i < reqs.count; i++) { const hit = passes(reqs.get(i)); if (reqs.get(i).hit !== hit) reqs.setProperty(i, "hit", hit) } }
    onFilterChanged: refilter()
    onGroupsChanged: refilter()
    function put(i, values) {
        for (const role in values) reqs.setProperty(i, role, values[role])
        const r = reqs.get(i)
        if (sortBy !== "") placeLater(r.n)
        if (r.doc === doc) spanEnd = Math.max(spanEnd, r.at + Math.max(r.dur, 0))
        if (i === selected) rev++
    }
    function add(more) {
        const r = Object.assign({n: ++serial, url: "", method: "", kind: "", main: false, blocked: false, doc: doc, at: 0, dur: -1, size: 0, body: 0, status: 0,
                                 proto: "", early: false, done: false, timing: "", hit: true, nid: "", statusText: "", version: "", mode: "", referrer: "",
                                 reqHeaders: "", resHeaders: "", error: "", fin: false, length: -1, kept: 0, etimes: "", cnid: "", cached: false}, more)
        r.hit = passes(r)
        const atEnd = view.atYEnd
        reqs.append(r)
        // (Where the order wants it, when the list is sorted.)
        const at = sortBy !== "" ? placeRow(reqs.count - 1) : reqs.count - 1
        spanEnd = Math.max(spanEnd, r.at + Math.max(r.dur, 0))
        if (r.blocked) blockedCount++
        else if (inPage(r.url)) inPageCount++
        else if (!r.done) waiting = true
        if (reqs.count > 5000) {
            // (The oldest 500 go: the first rows, or in a sorted list those with the lowest numbers.)
            const gone = o => { if (o.blocked) blockedCount--; else if (inPage(o.url)) inPageCount-- }
            if (sortBy === "") { for (let i = 0; i < 500; i++) gone(reqs.get(i)); reqs.remove(0, 500); selected = selected >= 500 ? selected - 500 : -1 }
            else {
                const cut = serial - 4500
                for (let i = reqs.count - 1; i >= 0; i--) {
                    if (reqs.get(i).n > cut) continue
                    gone(reqs.get(i))
                    reqs.remove(i)
                    if (selected === i) selected = -1
                    else if (selected > i) selected--
                }
            }
            if (sortBy === "") { if (atEnd) Qt.callLater(view.positionViewAtEnd); return reqs.count - 1 }
            return rowOfN(r.n)
        }
        if (atEnd && sortBy === "") Qt.callLater(view.positionViewAtEnd)
        return at
    }
    function clear() {
        reqs.clear()
        selected = -1
        blockedCount = 0
        inPageCount = 0
        spanEnd = 0
        dclAt = 0
        loadAt = 0
    }
    // The row the engine's report is of: by its number once it has one, before that
    // the oldest request for the address that has none yet (of the latest few hundred).
    function rowOfNid(nid) {
        for (let i = reqs.count - 1; i >= 0; i--) if (reqs.get(i).nid === nid) return i
        return -1
    }
    function rowAwaiting(e) {
        const u = e.url.split("#")[0]
        const fits = r => r.nid === "" && !r.blocked && !r.early && r.method === e.method && r.url.split("#")[0] === u
        if (sortBy === "") {
            for (let i = Math.max(0, reqs.count - 400); i < reqs.count; i++) if (fits(reqs.get(i))) return i
            return -1
        }
        // (Sorted: the one with the lowest number of the latest 400.)
        let best = -1, bestN = Infinity
        for (let i = 0; i < reqs.count; i++) {
            const r = reqs.get(i)
            if (r.n > serial - 400 && r.n < bestN && fits(r)) { best = i; bestN = r.n }
        }
        return best
    }
    // The latest request for an address that the server answered with "not modified".
    function rowNotModified(e) {
        const u = e.url.split("#")[0]
        const fits = r => r.status === 304 && r.cnid === "" && r.url.split("#")[0] === u
        if (sortBy === "") {
            for (let i = reqs.count - 1; i >= Math.max(0, reqs.count - 400); i--) if (fits(reqs.get(i))) return i
            return -1
        }
        let best = -1, bestN = -1
        for (let i = 0; i < reqs.count; i++) {
            const r = reqs.get(i)
            if (r.n > serial - 400 && r.n > bestN && fits(r)) { best = i; bestN = r.n }
        }
        return best
    }
    function reported(e) {
        const t = e.times || {}
        if (e.phase === "cached") {
            // The HTTP cache gave the answer. After the server said "not modified":
            // what the page got is the cache's copy, shown with that exchange.
            const kept = e.length !== undefined ? {cnid: e.id, length: e.length, kept: e.kept} : {}
            let i = e.validated ? rowNotModified(e) : -1
            if (i >= 0) { put(i, Object.assign({cached: true, fin: true}, kept)); if (i === selected) loadContent(); return }
            i = rowAwaiting(e)
            if (i < 0) {
                const now = Date.now()
                if (navStarted === 0) navStarted = now
                i = add({url: e.url, method: e.method, kind: e.kind, at: Math.max(0, now - navStarted)})
            }
            const r = reqs.get(i)
            put(i, Object.assign({nid: e.id, cached: true, fin: true, status: e.status, statusText: e.statusText || "", mode: e.mode || "", referrer: e.referrer || "",
                                  reqHeaders: JSON.stringify(e.requestHeaders || []), resHeaders: JSON.stringify(e.responseHeaders || [])},
                                 r.body <= 0 && e.length !== undefined ? {body: e.length} : {}, kept))
            if (i === selected) loadContent()
            return
        }
        if (e.phase === "finished") {
            const i = rowOfNid(e.id)
            if (i < 0) return
            const r = reqs.get(i), more = {fin: true, length: e.length, kept: e.kept, etimes: JSON.stringify(t)}
            // (A "not modified" has no content of its own: the cache's copy comes apart.)
            if (r.status !== 304 || e.length > 0) more.cnid = e.id
            if (t.end !== null && t.end !== undefined) more.dur = t.end
            if (r.body <= 0) more.body = e.length
            put(i, more)
            if (i === selected) loadContent()
            return
        }
        let i = e.url !== undefined ? rowAwaiting(e) : rowOfNid(e.id)
        if (i < 0 && e.url === undefined) return
        if (i < 0) {
            const now = Date.now()
            if (navStarted === 0) navStarted = now
            i = add({url: e.url, method: e.method, kind: e.kind, at: Math.max(0, now - navStarted - (t.answer || 0))})
        }
        const more = {}
        if (e.url !== undefined) Object.assign(more, {nid: e.id, mode: e.mode || "", referrer: e.referrer || "", version: e.version || "",
                                                    reqHeaders: JSON.stringify(e.requestHeaders || []), resHeaders: JSON.stringify(e.responseHeaders || []),
                                                    etimes: JSON.stringify(t)})
        if (e.status > 0) { more.status = e.status; more.statusText = e.statusText || "" }
        if (e.phase === "failed") { more.error = e.error || "failed"; more.fin = true }
        put(i, more)
    }

    Connections {
        target: net.dev.page
        ignoreUnknownSignals: true
        function onRequestStarted(url, method, kind, main, blocked) {
            const now = Date.now()
            if (main) {
                // The tab goes to another page.
                if (!net.preserve) net.clear()
                net.doc++
                net.navStarted = now
            }
            if (net.navStarted === 0) net.navStarted = now
            net.lastStarted = now
            net.untold = false
            net.add({url: url, method: method, kind: kind, main: main, blocked: blocked, at: now - net.navStarted})
        }
        function onNetworkEvent(event) { net.reported(event) }
        function onLoadFinished(u) { settle.restart() }
    }
    // Back to a page that was kept: nothing is requested for it. Its list is what its timings
    // still tell, as when the tools are opened on a page.
    Connections {
        target: net.dev
        function onSaid(m) {
            if (m.ev !== "shown") return
            if (!net.preserve) net.clear()
            net.doc++
            net.navStarted = 0
            net.untold = !net.preserve
            settle.restart()
        }
    }
    // The page was there before anything was heard of its requests.
    property bool untold: true
    // The page's timings are asked for while the list is looked at and requests are
    // still without one, and once a load has ended.
    Timer { id: settle; interval: 400; onTriggered: net.readTimings() }
    Timer {
        interval: 1200
        repeat: true
        running: net.shown && net.visible && net.waiting
        onTriggered: net.readTimings()
    }
    // Requests of this page are without a timing still, and may yet get one.
    property bool waiting: false
    onShownChanged: if (shown) readTimings()
    Component.onCompleted: { if (page) page.watchNetwork(true); readTimings() }
    function readTimings() {
        dev.call("perf", [], p => {
            if (!p) return
            if (p.nav) { dclAt = p.nav.dcl || 0; loadAt = p.nav.load || 0 }
            // The tools were opened on a page that had loaded: its requests as the
            // timings have them.
            if (reqs.count === 0 && untold) {
                untold = false
                const list = p.res.slice().sort((a, b) => a.s - b.s)
                if (p.nav) list.unshift(p.nav)
                for (const e of list) add(Object.assign({url: e.u, kind: e === p.nav ? "document" : kindOf(e.it), main: e === p.nav, early: true}, timed(e)))
                return
            }
            // The nth request for an address is the nth timing for it.
            const lists = {}, used = {}
            let left = 0
            for (const e of p.res) (lists[e.u] = lists[e.u] || []).push(e)
            for (const i of arrivalOrder()) {
                const r = reqs.get(i)
                if (r.blocked || r.doc !== doc || inPage(r.url)) continue
                const u = r.url.split("#")[0]
                let e = null
                if (r.main) e = p.nav
                else { const k = used[u] || 0; e = (lists[u] || [])[k] || null; used[u] = k + 1 }
                if (r.done) continue
                if (!e) { left++; continue }
                const t = timed(e)
                // (What the engine's network code said itself is the better word.)
                if (r.nid !== "") { delete t.at; if (r.dur >= 0) delete t.dur; if (r.status > 0) delete t.status }
                put(i, t)
            }
            // (A request that gets no timing isn't waited for without end.)
            waiting = left > 0 && Date.now() - lastStarted < 20000
        })
    }
    // What a timing entry says of a request. (A time that runs backwards is none.)
    function timed(e) {
        return {dur: e.d >= 0 ? e.d : -1, size: e.ts || 0, body: e.ds || e.es || 0, status: e.st || 0, proto: e.proto || "", at: e.s || 0, done: true, timing: JSON.stringify(e)}
    }
    // (What started a request is not what it is for, but near enough for these.)
    function kindOf(initiator) {
        return {script: "script", img: "image", image: "image", iframe: "iframe", frame: "frame", fetch: "empty", xmlhttprequest: "empty", link: "style",
                css: "other", audio: "audio", video: "video", navigation: "document"}[initiator] || "other"
    }
    function ms(v) { return v < 0 ? "–" : v < 1000 ? Math.round(v) + " ms" : (v / 1000).toFixed(2) + " s" }
    function bytes(v) { return v <= 0 ? "–" : v < 1024 ? v + " B" : v < 1048576 ? (v / 1024).toFixed(1) + " kB" : (v / 1048576).toFixed(1) + " MB" }
    function stateOf(r) { return r.blocked ? "blocked" : r.error !== "" ? "failed" : r.status > 0 ? r.status + (r.cached && r.status !== 304 ? " cache" : "") : r.done || r.fin ? "done" : "…" }
    function hostOf(url) {
        const m = url.match(/^[a-z][a-z0-9+.-]*:\/\/([^\/?#]*)/i)
        return m ? m[1] : ""
    }
    readonly property string pageHost: dev.page ? hostOf(dev.page.url.toString()) : ""
    function nameOf(url) {
        const m = url.match(/^[a-z][a-z0-9+.-]*:\/\/[^\/?#]*([^?#]*)(\?[^#]*)?/i)
        if (!m) return url
        const last = m[1].split("/").filter(s => s !== "").pop()
        return (last || "/") + (m[2] ? (m[2].length > 30 ? m[2].substring(0, 30) + "…" : m[2]) : "")
    }
    // ---- the chosen request ----
    readonly property var chosen: { const _ = rev; return selected >= 0 && selected < reqs.count ? reqs.get(selected) : null }
    // (By its own number: its row changes as others come and go, and that is no reason to begin
    // again with what is shown of it.)
    property int chosenN: -1
    onSelectedChanged: {
        const n = selected >= 0 && selected < reqs.count ? reqs.get(selected).n : -1
        rev++
        if (n >= 0 && n === chosenN) return
        chosenN = n
        content = null
        contentFor = ""
        loadContent()
    }
    onTabChanged: loadContent()
    // What the answer held is asked for when the preview or the response is looked at.
    function loadContent() {
        const r = selected >= 0 && selected < reqs.count ? reqs.get(selected) : null
        if (!r || (tab !== 1 && tab !== 2) || r.cnid === "" || !page || contentFor === r.cnid) return
        contentFor = r.cnid
        content = page.networkContent(r.cnid)
    }
    function parsed(text, otherwise) { try { return text ? JSON.parse(text) : otherwise } catch (e) { return otherwise } }
    // The steps of a request, each from when to when (milliseconds from its start):
    // by the engine's network code where it told, else by the page's timing.
    readonly property var stepColors: ({queued: "#9e9e9e", dns: "#009688", connect: "#ff9800", tls: "#9c27b0", waiting: "#4caf50", receiving: "#2196f3", whole: "#78909c"})
    function stepsOf(r) {
        const out = [], known = v => v !== null && v !== undefined
        const step = (key, name, from, to) => { if (known(from) && known(to) && to >= from) out.push({key: key, name: name, from: from, to: to}) }
        const t = parsed(r.etimes, null)
        if (t && (known(t.end) || known(t.answer))) {
            // (The engine times when the request was sent, when the answer's head came
            // and when it ended. Looking up the name and connecting are inside
            // "waiting": the HTTP client does not say how long they took.)
            const sent = known(t.sent) ? t.sent : 0
            if (sent > 0.5) step("queued", "Queued", 0, sent)
            step("waiting", "Waiting for the answer", sent, t.answer)
            step("receiving", "Receiving", t.answer, t.end)
            if (out.length === 0) step("whole", "All of it", 0, t.end)
            return out
        }
        const e = parsed(r.timing, null)
        if (e && r.dur >= 0) {
            const s0 = e.s || 0
            if (e.req > s0 && e.re >= e.req) {
                step("queued", "Queued, connecting", 0, e.req - s0)
                step("waiting", "Waiting for the answer", e.req - s0, e.rs - s0)
                step("receiving", "Receiving", e.rs - s0, e.re - s0)
            }
        }
        if (out.length === 0 && r.dur >= 0) step("whole", "All of it", 0, r.dur)
        return out
    }
    // The headers part: lines of name and value under headings.
    readonly property var headerLines: {
        const r = chosen, out = []
        if (!r) return out
        out.push({h: "General"})
        out.push({n: "Address", v: r.url})
        out.push({n: "Method", v: r.early ? "not known (asked before the tools were open)" : r.method})
        out.push({n: "Status", v: r.blocked ? "refused by the content blocker" : r.error !== "" ? "failed: " + r.error
                                 : r.status > 0 ? r.status + (r.statusText ? " " + r.statusText : "") + (r.cached ? r.status === 304 ? " (the page used the cache's copy)" : " (from the cache, nothing was asked of the server)" : "")
                                 : r.done || r.fin ? "done" : "not known yet"})
        if (r.version !== "" || r.proto !== "") out.push({n: "Protocol", v: r.version || r.proto})
        if (r.referrer !== "") out.push({n: "Referrer", v: r.referrer})
        out.push({n: "For", v: kindName(r.kind) + (r.main ? " (the page itself)" : "")})
        if (r.size > 0) out.push({n: "Over the network", v: bytes(r.size)})
        if (r.length >= 0) out.push({n: "Content", v: bytes(r.length)})
        else if (r.body > 0) out.push({n: "Content", v: bytes(r.body)})
        const res = parsed(r.resHeaders, []), req = parsed(r.reqHeaders, [])
        if (res.length) { out.push({h: "Response headers (" + res.length + ")"}); for (const h of res) out.push({n: h[0], v: h[1]}) }
        if (req.length) { out.push({h: "Request headers (" + req.length + ")"}); for (const h of req) out.push({n: h[0], v: h[1]}) }
        const q = r.url.split("#")[0].split("?")[1]
        if (q) {
            out.push({h: "Query"})
            for (const part of q.split("&")) {
                if (part === "") continue
                const at = part.indexOf("=")
                let name = at < 0 ? part : part.substring(0, at), value = at < 0 ? "" : part.substring(at + 1)
                try { name = decodeURIComponent(name.replace(/\+/g, " ")); value = decodeURIComponent(value.replace(/\+/g, " ")) } catch (e) {}
                out.push({n: name, v: value})
            }
        }
        if (r.nid === "" && !r.blocked) out.push({note: r.early ? "Asked before the tools were open: the headers were not kept. Reload the page to see them."
                                                               : inPage(r.url) ? "In the page itself: nothing was asked of the network."
                                                               : r.done ? "The engine's network code said nothing of this one: answered from the cache, most likely." : "No answer yet."})
        return out
    }
    readonly property var initiatorLines: {
        const r = chosen, out = []
        if (!r) return out
        const e = parsed(r.timing, null)
        const by = e ? ({script: "a script element", link: "a link element", css: "a style sheet", img: "an img element", image: "an image in SVG", iframe: "a frame",
                         frame: "a frame", fetch: "fetch() in a script", xmlhttprequest: "XMLHttpRequest in a script", navigation: "going to the page",
                         audio: "an audio element", video: "a video element", beacon: "sendBeacon() in a script", other: "something else"}[e.it] || e.it) : ""
        out.push({n: "Asked for as", v: kindName(r.kind) + (r.main ? " (the page itself)" : "")})
        if (by) out.push({n: "By", v: by})
        if (r.referrer !== "") out.push({n: "From", v: r.referrer})
        if (r.mode !== "") out.push({n: "Mode", v: ({SameOrigin: "same-origin", CorsMode: "cors", NoCors: "no-cors", Navigate: "navigate", WebSocket: "websocket"})[r.mode] || r.mode})
        if (!r.early) out.push({n: "Method", v: r.method})
        out.push({note: "kweb does not keep which line of a script asked: there is no call stack here." + (r.referrer !== "" ? " \"From\" is the document or the style sheet the request came out of." : "")})
        return out
    }
    function niceStep(span) {
        if (!(span > 0)) return 100
        const rough = span / 4, power = Math.pow(10, Math.floor(Math.log(rough) / Math.LN10))
        for (const m of [1, 2, 5, 10]) if (m * power >= rough) return m * power
        return 10 * power
    }
    readonly property real span: Math.max(spanEnd, loadAt, 100) * 1.04
    // The columns' widths: as dragged at their left edges (kept, devtools.netColumns),
    // else these. The name takes what is left.
    readonly property var savedWidths: dev.wt.app.setting("devtools.netColumns") || ({})
    property real methodWidth: savedWidths.method || Kirigami.Units.gridUnit * 3.2
    property real kindWidth: savedWidths.kind || Kirigami.Units.gridUnit * 3.6
    property real stateWidth: savedWidths.state || Kirigami.Units.gridUnit * 4.2
    property real timeWidth: savedWidths.time || Kirigami.Units.gridUnit * 3.6
    // (0: a share of the list's width.)
    property real lineChosen: savedWidths.line || 0
    function setWidth(col, w) {
        const v = Math.max(Kirigami.Units.gridUnit * 2, Math.round(w))
        if (col === "method") methodWidth = v
        else if (col === "kind") kindWidth = v
        else if (col === "state") stateWidth = v
        else if (col === "time") timeWidth = v
        else if (col === "line") lineChosen = Math.max(Kirigami.Units.gridUnit * 4, v)
    }
    function keepWidths() {
        Browser.setSetting("devtools.netColumns", JSON.stringify({method: methodWidth, kind: kindWidth, state: stateWidth, time: timeWidth, line: lineChosen}))
    }
    // What of the columns there is room for: the name always.
    readonly property real listWidth: view.width
    readonly property bool showState: listWidth > Kirigami.Units.gridUnit * 9
    readonly property bool showTime: listWidth > Kirigami.Units.gridUnit * 13
    readonly property bool showLine: listWidth > Kirigami.Units.gridUnit * 20
    readonly property bool showKind: listWidth > Kirigami.Units.gridUnit * 30
    readonly property bool showMethod: listWidth > Kirigami.Units.gridUnit * 34
    readonly property real lineWidth: !showLine ? 0 : lineChosen > 0 ? Math.min(lineChosen, listWidth * 0.7) : Math.max(Kirigami.Units.gridUnit * 6, listWidth * 0.3)

    // A column's name over the list: a click sorts by it (▲ ascending, ▼ descending, a
    // third click as they came), and its left edge is dragged to make it wider or
    // narrower (the name, which takes what is left, gives or takes the room).
    component HeadCell: Item {
        id: cell
        property string text
        property string col
        property bool alignRight: false
        property bool resizable: true
        implicitHeight: label.implicitHeight
        QQC2.Label {
            id: label
            anchors.fill: parent
            horizontalAlignment: cell.alignRight ? Text.AlignRight : Text.AlignLeft
            elide: Text.ElideRight
            font: Kirigami.Theme.smallFont
            opacity: net.sortBy === cell.col ? 1 : 0.7
            text: cell.text + (net.sortBy === cell.col ? (net.sortDown ? " ▼" : " ▲") : "")
        }
        HoverHandler { cursorShape: Qt.PointingHandCursor }
        TapHandler { onTapped: net.sortColumn(cell.col) }
        Edge { visible: cell.resizable; col: cell.col; cellWidth: cell.width }
    }
    // The left edge of a column, to drag.
    component Edge: Item {
        id: edge
        property string col
        property real cellWidth
        x: -Kirigami.Units.smallSpacing / 2 - width / 2
        width: Kirigami.Units.smallSpacing + 6
        height: parent.height
        Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 1; height: parent.height; color: Kirigami.Theme.textColor; opacity: 0.15 }
        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.SplitHCursor
            property real startX: 0
            property real startWidth: 0
            onPressed: m => { startX = mapToItem(net, m.x, 0).x; startWidth = edge.cellWidth }
            onPositionChanged: m => { if (pressed) net.setWidth(edge.col, startWidth - (mapToItem(net, m.x, 0).x - startX)) }
            onReleased: net.keepWidths()
        }
    }
    // A cell of the timeline: the bar of a request's steps, and the page's two moments.
    component Bars: Item {
        id: bars
        property var steps: []
        property real startAt: 0
        property bool pending: false
        property bool marks: true
        clip: true
        Repeater {
            model: bars.steps
            delegate: Rectangle {
                required property var modelData
                x: (bars.startAt + modelData.from) / net.span * bars.width
                width: Math.max(modelData.key === "queued" ? 1 : 2, (modelData.to - modelData.from) / net.span * bars.width)
                y: modelData.key === "queued" ? bars.height / 2 - 1 : 3
                height: modelData.key === "queued" ? 2 : bars.height - 6
                radius: modelData.key === "queued" ? 0 : 1
                color: net.stepColors[modelData.key]
            }
        }
        Rectangle {
            visible: bars.pending
            x: bars.startAt / net.span * bars.width
            y: bars.height / 2 - 1; width: 6; height: 2
            color: Kirigami.Theme.disabledTextColor
        }
        Rectangle { visible: bars.marks && net.dclAt > 0; x: net.dclAt / net.span * bars.width; width: 1; height: bars.height; color: "#2196f3"; opacity: 0.6 }
        Rectangle { visible: bars.marks && net.loadAt > 0; x: net.loadAt / net.span * bars.width; width: 1; height: bars.height; color: "#f44336"; opacity: 0.6 }
    }
    // Lines of name and value, with headings and notes between: the headers and the
    // initiator parts.
    component Lines: ListView {
        id: lines
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: linesBar }
        delegate: Item {
            id: line
            required property var modelData
            required property int index
            // (The right button: the line, its parts, or all under its heading.)
            TapHandler { acceptedButtons: Qt.RightButton; onTapped: net.linesMenu(lines.model, line.index, line.heading || line.note ? null : value) }
            readonly property bool heading: modelData.h !== undefined
            readonly property bool note: modelData.note !== undefined
            width: lines.width - (linesBar.visible ? linesBar.width : 0)
            height: (heading ? head.implicitHeight + Kirigami.Units.smallSpacing * 2 : note ? said.implicitHeight + Kirigami.Units.smallSpacing * 2 : value.implicitHeight + 4)
            QQC2.Label {
                id: head
                visible: line.heading
                x: Kirigami.Units.smallSpacing
                y: Kirigami.Units.smallSpacing
                width: parent.width - x * 2
                elide: Text.ElideRight
                font.bold: true
                text: line.heading ? line.modelData.h : ""
            }
            QQC2.Label {
                id: said
                visible: line.note
                x: Kirigami.Units.smallSpacing
                y: Kirigami.Units.smallSpacing
                width: parent.width - x * 2 - Kirigami.Units.gridUnit
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                text: line.note ? line.modelData.note : ""
            }
            Text {
                id: name
                visible: !line.heading && !line.note
                x: Kirigami.Units.largeSpacing
                y: 2
                width: Math.min(Kirigami.Units.gridUnit * 9, parent.width * 0.38)
                elide: Text.ElideRight
                textFormat: Text.PlainText
                color: net.dev.nameColor
                text: line.modelData.n || ""
            }
            TextEdit {
                id: value
                visible: name.visible
                x: name.x + name.width + Kirigami.Units.smallSpacing
                y: 2
                width: parent.width - x - Kirigami.Units.gridUnit
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.WrapAnywhere
                textFormat: TextEdit.PlainText
                font.family: net.dev.mono
                color: Kirigami.Theme.textColor
                selectedTextColor: Kirigami.Theme.highlightedTextColor
                selectionColor: Kirigami.Theme.highlightColor
                text: line.modelData.v !== undefined ? line.modelData.v : ""
            }
        }
    }
    readonly property int mostShown: 300000

    // ---- what the answer held, made readable ----
    // What the text is: "json", "doc" (HTML), "xml", "sheet", "script", "form"
    // (application/x-www-form-urlencoded), "svg", or "" (plain).
    readonly property string textKind: textKindOf(content)
    function textKindOf(c) {
        if (!c || !c.known || c.text === undefined) return ""
        const t = String(c.type || "").toLowerCase().split(";")[0].trim()
        if (t.includes("svg")) return "svg"
        if (t.includes("json")) return "json"
        if (t.includes("x-www-form-urlencoded")) return "form"
        if (t.includes("html")) return "doc"
        if (t.includes("xml")) return "xml"
        if (t.includes("css")) return "sheet"
        if (t.includes("javascript") || t.includes("ecmascript")) return "script"
        // (Text that says nothing of itself: JSON if it reads as JSON.)
        if (/^\s*[\[{]/.test(c.text) && jsonOf(c.text) !== undefined) return "json"
        if (/^\s*<(!doctype html|html)/i.test(c.text)) return "doc"
        return ""
    }
    // What a kind is called, and which colours it takes.
    function kindTitle(k) { return ({json: "JSON", doc: "HTML", xml: "XML", sheet: "CSS", script: "JavaScript", form: "Form data", svg: "SVG"})[k] || "Text" }
    function colourKind(k) { return k === "svg" ? "xml" : k === "form" ? "" : k }
    // JSON read as JSON: also with Google's ")]}'" guard before it, and JSON lines
    // (one value a line) as a list. undefined where it isn't JSON.
    function jsonOf(text) {
        const t = String(text).replace(/^\)\]\}'[^\n]*\n/, "")
        try { return Pretty.jsonRead(t) } catch (e) {}
        const lines = t.split("\n").filter(l => l.trim() !== "")
        if (lines.length > 1) { try { return lines.map(l => Pretty.jsonRead(l)) } catch (e) {} }
        return undefined
    }
    // The text laid out for its kind.
    function laidOutText(kind, text) {
        try {
            // (Its text, not what is read from it: long numbers and the order of keys stay.)
            if (kind === "json" && jsonOf(text) !== undefined) return Pretty.json(text)
            if (kind === "doc") return Pretty.markup(text, false)
            if (kind === "xml" || kind === "svg") return Pretty.markup(text, true)
            if (kind === "sheet") return Pretty.sheet(text)
            if (kind === "script") return Pretty.script(text)
            if (kind === "form") return formFields(text).map(f => f[0] + " = " + f[1]).join("\n")
        } catch (e) {}
        return text
    }
    function formFields(text) {
        const dec = s => { try { return decodeURIComponent(s.replace(/\+/g, " ")) } catch (e) { return s } }
        return String(text).split("&").filter(p => p !== "").map(p => { const i = p.indexOf("="); return i < 0 ? [dec(p), ""] : [dec(p.substring(0, i)), dec(p.substring(i + 1))] })
    }
    // The response laid out: on by itself where it came minified (or as JSON on one
    // line), until switched.
    property bool answerPretty: false
    // (What is shown is made when the content comes and when "Pretty print" is
    // switched, not by bindings: one of those was left stale.)
    property string answerText: ""
    property string previewText: ""
    function makeAnswerText() {
        const c = content, kind = textKindOf(c)
        answerText = !c || !c.known || c.text === undefined ? "" : answerPretty && kind !== "" ? laidOutText(kind, c.text) : c.text
    }
    onAnswerPrettyChanged: makeAnswerText()
    // The preview's JSON, as a tree: which of its objects and lists are open (by path).
    property var json: undefined
    property var jsonOpen: ({})
    property int jsonRev: 0
    // (Paths to values, for "Copy Value": not something to bind to.)
    property var jsonAt: ({})
    onContentChanged: {
        const c = content, kind = textKindOf(c)
        answerPretty = !!(c && c.known && c.text !== undefined && kind !== "" && kind !== "form"
                          && (Pretty.looksMinified(c.text) || (c.text.length > 120 && c.text.trim().indexOf("\n") < 0)))
        json = kind === "json" ? jsonOf(c.text) : undefined
        jsonOpen = json !== undefined ? jsonOpened(200) : ({})
        jsonRev++
        makeAnswerText()
        previewText = !c || !c.known || c.text === undefined || c.base64 || kind === "svg" || kind === "form" || json !== undefined ? ""
                      : shownText(laidOutText(kind, c.text))
        askPicture(c && c.known ? c : null, kind)
    }
    // The preview's picture, which Kite doesn't open itself (Browser.previewImage):
    // {data, width, height}, data "" if it is none; null while it is on its way.
    property var picture: null
    // (Each asking has a name that no other tools' has: theirs may be a private window's.)
    readonly property string pictureKeys: "network " + Math.random() + " "
    property int pictureAsked: 0
    function askPicture(c, kind) {
        picture = null
        pictureAsked++
        const address = !c ? "" : c.base64 ? "data:" + (/^image\/[\w.+-]+/i.exec(c.type) || ["image/unknown"])[0] + ";base64," + c.base64
                      : kind === "svg" && c.text ? "data:image/svg+xml," + encodeURIComponent(c.text) : ""
        // (Large enough for any place there is for it here.)
        if (address !== "") Browser.previewImage(pictureKeys + pictureAsked, address, "", 2048)
    }
    Connections {
        target: Browser
        function onImagePreviewed(key, data, mime, bytes, width, height) {
            if (key === net.pictureKeys + net.pictureAsked) net.picture = {data: data, width: width, height: height}
        }
    }
    function childPath(path, key, inList) {
        return inList ? path + "[" + key + "]" : /^[A-Za-z_$][\w$]*$/.test(key) ? path + "." + key : path + "[" + JSON.stringify(key) + "]"
    }
    function keysOf(v) { return Array.isArray(v) ? v.map((_, i) => i) : Object.keys(v) }
    readonly property int mostKids: 1000
    // Which objects and lists to open, from the top down, while the rows stay at most
    // `rows` (the whole of a small answer; the top of a large one).
    function jsonOpened(rows) {
        const open = {}
        let count = 1
        const queue = [[json, "$"]]
        while (queue.length) {
            const [v, p] = queue.shift()
            if (v === null || typeof v !== "object") continue
            const keys = keysOf(v).slice(0, mostKids)
            if (keys.length === 0) continue
            if (p !== "$" && count + keys.length > rows) continue
            open[p] = true
            count += keys.length
            for (const k of keys) queue.push([v[k], childPath(p, k, Array.isArray(v))])
        }
        return open
    }
    function jsonToggle(path) {
        const next = Object.assign({}, jsonOpen)
        if (next[path]) delete next[path]; else next[path] = true
        jsonOpen = next
        jsonRev++
    }
    // A value in short: a string quoted, an object or list by what it starts with.
    function jsonShort(v, room) {
        if (v === null) return "null"
        const number = Pretty.jsonNumber(v)
        if (number !== null) return number
        if (typeof v === "string") return JSON.stringify(v.length > room ? v.substring(0, room) + "…" : v)
        if (typeof v !== "object") return String(v)
        const list = Array.isArray(v)
        if (room < 8) return list ? "[…]" : "{…}"
        const parts = []
        let used = 2
        for (const k of keysOf(v)) {
            const part = (list ? "" : (/^[A-Za-z_$][\w$]*$/.test(k) ? k : JSON.stringify(k)) + ": ") + jsonShort(v[k], 6)
            if (used + part.length > room) { parts.push("…"); break }
            parts.push(part)
            used += part.length + 2
        }
        return (list ? "[" : "{") + parts.join(", ") + (list ? "]" : "}")
    }
    // The tree's rows, each a value: its depth, key, type, what is shown of it.
    readonly property var jsonRows: {
        const _ = jsonRev
        if (json === undefined) return []
        const out = [], at = {}
        const walk = (v, key, path, depth, inList) => {
            const object = v !== null && typeof v === "object"
            const list = Array.isArray(v)
            const kids = object ? (list ? v.length : Object.keys(v).length) : 0
            const open = object && kids > 0 && !!jsonOpen[path]
            at[path] = v
            out.push({depth: depth, key: key, index: inList, path: path, kids: kids, open: open,
                      type: v === null ? "null" : list ? "array" : Pretty.jsonNumber(v) !== null ? "number" : typeof v,
                      text: !object ? jsonShort(v, 4000) : open ? (list ? "Array(" + kids + ")" : "Object") : (list ? "(" + kids + ") " : "") + jsonShort(v, 120)})
            if (!open) return
            const keys = keysOf(v)
            const n = Math.min(keys.length, mostKids)
            for (let i = 0; i < n; i++) walk(v[keys[i]], String(keys[i]), childPath(path, keys[i], list), depth + 1, list)
            if (keys.length > n) out.push({depth: depth + 1, note: (keys.length - n).toLocaleString(Qt.locale("en_US"), "f", 0) + " more not shown"})
        }
        walk(json, "", "$", 0, false)
        jsonAt = at
        return out
    }
    function shownText(text) { return text.length > mostShown ? text.substring(0, mostShown) : text }
    readonly property string contentNote: {
        const c = content, r = chosen
        if (!r) return ""
        if (r.blocked) return "Refused by the content blocker: nothing came back."
        if (r.error !== "") return "The request failed: " + r.error
        if (r.nid === "") return r.early ? "Asked before the tools were open: what came back was not kept. Reload the page to see it."
                                 : inPage(r.url) ? "In the page itself: nothing was asked of the network."
                                 : "The engine's network code said nothing of this one (answered from the cache, most likely): what came back is not kept here."
        if (!r.fin) return "The answer is still coming."
        if (r.cnid === "") return r.status === 304 ? "Not modified: the server sent nothing again, and the page used the copy it had, which the cache did not hand over."
                                                    : "The cache gave the answer while it was still receiving it: its content was not handed over."
        if (!c || !c.known) return "What came back is no longer kept (the tools keep the latest answers, up to 96 MiB)."
        if (c.length === 0) return "The answer has no content."
        if (/^image\//i.test(c.type || "") && c.base64 === undefined && c.text === undefined)
            return "The picture is larger than what the tools keep of one answer."
        return ""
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
                text: "Clear the list"
                display: QQC2.AbstractButton.IconOnly
                onClicked: { net.clear(); net.serial = Math.max(1, net.serial) }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            Kirigami.SearchField {
                // (Ctrl+F stays the window's.)
                focusSequences: []
                Layout.fillWidth: true
                placeholderText: "Filter addresses…"
                onTextChanged: net.filter = text.trim()
            }
            QQC2.CheckBox {
                text: "Keep on navigation"
                checked: net.preserve
                onToggled: net.preserve = checked
            }
        }
        // Which kinds are listed: any number of them.
        Flow {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            Layout.rightMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: [{text: "All", group: ""}, {text: "Pages", group: "doc"}, {text: "CSS", group: "css"}, {text: "Scripts", group: "js"},
                        {text: "Images", group: "img"}, {text: "Fonts", group: "font"}, {text: "Fetch, XHR", group: "fetch"}, {text: "Media", group: "media"},
                        {text: "Other", group: "other"}, {text: "Blocked", group: "blocked"}, {text: "In the page (data:)", group: "inpage"}]
                delegate: Kirigami.Chip {
                    required property var modelData
                    text: modelData.text
                    closable: false
                    checkable: true
                    readonly property bool on: modelData.group === "" ? net.groups.length === 0 : net.groups.includes(modelData.group)
                    checked: on
                    onClicked: { net.toggleGroup(modelData.group); checked = Qt.binding(() => on) }
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.SplitView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            orientation: Qt.Horizontal
            ColumnLayout {
                QQC2.SplitView.fillWidth: true
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 8
                spacing: 0
                // The columns' names, and over the timeline its times.
                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: heads.implicitHeight + Kirigami.Units.smallSpacing
                    RowLayout {
                        id: heads
                        anchors.verticalCenter: parent.verticalCenter
                        x: Kirigami.Units.smallSpacing
                        // (As wide as the rows under it: they keep clear of the list's scroll bar.)
                        width: parent.width - x * 2 - (viewBar.visible ? viewBar.width : 0)
                        spacing: Kirigami.Units.smallSpacing
                        HeadCell { Layout.fillWidth: true; text: "Name"; col: "name"; resizable: false }
                        HeadCell { visible: net.showMethod; Layout.preferredWidth: net.methodWidth; text: "Method"; col: "method" }
                        HeadCell { visible: net.showKind; Layout.preferredWidth: net.kindWidth; text: "For"; col: "kind" }
                        HeadCell { visible: net.showState; Layout.preferredWidth: net.stateWidth; text: "State"; col: "state" }
                        HeadCell { visible: net.showTime; Layout.preferredWidth: net.timeWidth; text: "Took"; col: "time"; alignRight: true }
                        Item {
                            id: ruler
                            visible: net.showLine
                            Layout.preferredWidth: net.lineWidth
                            Layout.fillHeight: true
                            // (A click sorts by when they started; the left edge sets its width.)
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: net.sortColumn("start") }
                            QQC2.Label {
                                visible: net.sortBy === "start"
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                font: Kirigami.Theme.smallFont
                                text: net.sortDown ? "▼" : "▲"
                            }
                            Edge { col: "line"; cellWidth: ruler.width; z: 1 }
                            clip: true
                            readonly property real each: net.niceStep(net.span)
                            Repeater {
                                model: Math.min(12, Math.floor(net.span / ruler.each) + 1)
                                delegate: Item {
                                    required property int index
                                    x: index * ruler.each / net.span * ruler.width
                                    height: ruler.height
                                    Rectangle { width: 1; height: parent.height; color: Kirigami.Theme.textColor; opacity: 0.2 }
                                    QQC2.Label { x: 3; anchors.verticalCenter: parent.verticalCenter; font: Kirigami.Theme.smallFont; opacity: 0.7; text: net.ms(index * ruler.each) }
                                }
                            }
                        }
                    }
                }
                Kirigami.Separator { Layout.fillWidth: true }
                ListView {
                    id: view
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    focus: true
                    model: reqs
                    boundsBehavior: Flickable.StopAtBounds
                    reuseItems: false
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: viewBar }
                    function step(by) {
                        for (let i = net.selected + by; i >= 0 && i < reqs.count; i += by)
                            if (reqs.get(i).hit) { net.selected = i; positionViewAtIndex(i, ListView.Contain); return }
                    }
                    Keys.onUpPressed: step(-1)
                    Keys.onDownPressed: step(1)
                    Keys.onEscapePressed: { if (net.selected >= 0) net.selected = -1; else net.dev.wt.focusPage() }
                    Kirigami.PlaceholderMessage {
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 4
                        visible: reqs.count - (net.groups.includes("inpage") ? 0 : net.inPageCount) === 0
                        icon.name: "network-connect"
                        text: "No requests yet"
                        explanation: "What the page asks for from now on is listed here. Reload the page to see all of it."
                        helpfulAction: Kirigami.Action { text: "Reload"; icon.name: "view-refresh"; onTriggered: if (net.dev.page) net.dev.page.reload() }
                    }
                    delegate: Item {
                        id: req
                        required property int index
                        required property string url
                        required property string method
                        required property string kind
                        required property bool main
                        required property bool blocked
                        required property bool early
                        required property bool done
                        required property bool fin
                        required property bool cached
                        required property real dur
                        required property real at
                        required property int status
                        required property string error
                        required property string etimes
                        required property string timing
                        required property int doc
                        required property bool hit
                        readonly property bool chosen: net.selected === index
                        readonly property bool bad: blocked || error !== "" || status >= 400
                        readonly property color ink: chosen ? Kirigami.Theme.highlightedTextColor : bad ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                        width: view.width - (viewBar.visible ? viewBar.width : 0)
                        height: hit ? cells.implicitHeight + Kirigami.Units.smallSpacing : 0
                        visible: hit
                        Rectangle {
                            anchors.fill: parent
                            color: req.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : req.index % 2 ? Qt.alpha(Kirigami.Theme.textColor, 0.03) : "transparent"
                        }
                        HoverHandler { id: hover }
                        TapHandler { onTapped: { view.forceActiveFocus(); net.selected = req.index } }
                        TapHandler { acceptedButtons: Qt.RightButton; onTapped: { net.selected = req.index; menu.url = req.url; menu.popup() } }
                        RowLayout {
                            id: cells
                            anchors.verticalCenter: parent.verticalCenter
                            x: Kirigami.Units.smallSpacing
                            width: parent.width - x * 2
                            spacing: Kirigami.Units.smallSpacing
                            Text {
                                Layout.fillWidth: true
                                elide: Text.ElideMiddle
                                textFormat: Text.PlainText
                                font.bold: req.main
                                color: req.ink
                                text: net.nameOf(req.url)
                            }
                            // Where it is from, when that is not the page's own site.
                            Text {
                                readonly property string host: net.hostOf(req.url)
                                visible: host !== "" && host !== net.pageHost && net.showKind
                                Layout.maximumWidth: cells.width * 0.25
                                elide: Text.ElideLeft
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.smallFont
                                color: req.ink
                                opacity: 0.6
                                text: host
                            }
                            Text { visible: net.showMethod; Layout.preferredWidth: net.methodWidth; elide: Text.ElideRight; color: req.ink; opacity: 0.8; text: req.early ? "–" : req.method }
                            Text { visible: net.showKind; Layout.preferredWidth: net.kindWidth; elide: Text.ElideRight; color: req.ink; opacity: 0.8; text: net.kindName(req.kind) }
                            Text { visible: net.showState; Layout.preferredWidth: net.stateWidth; elide: Text.ElideRight; color: req.ink; opacity: req.bad ? 1 : 0.8; text: net.stateOf(req) }
                            Text { visible: net.showTime; Layout.preferredWidth: net.timeWidth; horizontalAlignment: Text.AlignRight; color: req.ink; opacity: 0.8; text: net.ms(req.dur) }
                            Bars {
                                visible: net.showLine
                                Layout.preferredWidth: net.lineWidth
                                Layout.fillHeight: true
                                Layout.minimumHeight: Kirigami.Units.gridUnit * 0.9
                                // (Of the page that is shown: an earlier page's requests have another start.)
                                steps: req.doc === net.doc && !req.blocked ? net.stepsOf(req) : []
                                startAt: req.at
                                // (Not known how long it took: still under way, or answered from the cache.)
                                pending: req.doc === net.doc && !req.blocked && req.dur < 0
                            }
                        }
                    }
                }
            }
            // The chosen request, beside the list.
            ColumnLayout {
                visible: net.selected >= 0
                // (Its five parts want room: in narrow tools it takes most of the width,
                // and the list beside it is down to the names.)
                QQC2.SplitView.preferredWidth: Math.max(Kirigami.Units.gridUnit * 14, Math.min(net.width - Kirigami.Units.gridUnit * 7, Math.max(net.width * 0.6, Kirigami.Units.gridUnit * 24)))
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    KiteToolButton {
                        icon.name: "window-close"
                        text: "Close"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: net.selected = -1
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                    // The request's parts, as buttons that share the width there is
                    // (a tab bar keeps its tabs' widths, and in narrow tools the last
                    // was out of reach).
                    RowLayout {
                        id: parts
                        Layout.fillWidth: true
                        spacing: 0
                        Repeater {
                            model: ["Headers", "Preview", "Response", "Initiator", "Timing"]
                            delegate: KiteToolButton {
                                required property string modelData
                                required property int index
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0
                                Layout.maximumWidth: implicitWidth + Kirigami.Units.largeSpacing * 2
                                text: modelData
                                font: parts.width < Kirigami.Units.gridUnit * 24 ? Kirigami.Theme.smallFont : Kirigami.Theme.defaultFont
                                readonly property bool current: net.tab === index
                                checkable: true
                                checked: current
                                onClicked: { net.tab = index; checked = Qt.binding(() => current) }
                                Accessible.role: Accessible.PageTab
                            }
                        }
                        Item { Layout.fillWidth: true }
                    }
                }
                Kirigami.Separator { Layout.fillWidth: true }
                StackLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    currentIndex: net.tab
                    Lines { model: net.headerLines }
                    // Preview: a picture as a picture (SVG too), JSON as a tree to open and
                    // close, form data as fields, other text laid out and coloured.
                    Item {
                        id: preview
                        readonly property var c: net.content
                        readonly property bool picture: !!(c && c.known && (c.base64 || (net.textKind === "svg" && c.text)))
                        readonly property bool tree: net.textKind === "json" && net.json !== undefined
                        readonly property bool form: net.textKind === "form"
                        readonly property string laidOut: net.previewText
                        Image {
                            id: shownPicture
                            visible: preview.picture
                            anchors.fill: parent
                            anchors.margins: Kirigami.Units.largeSpacing
                            anchors.bottomMargin: pictureSays.height + Kirigami.Units.largeSpacing
                            // (Made smaller to fit, never larger than it is.)
                            fillMode: net.picture && (net.picture.width > width || net.picture.height > height) ? Image.PreserveAspectFit : Image.Pad
                            source: preview.picture && net.picture ? net.picture.data : ""
                            smooth: true
                            mipmap: true
                            horizontalAlignment: Image.AlignHCenter
                            verticalAlignment: Image.AlignVCenter
                        }
                        QQC2.Label {
                            id: pictureSays
                            visible: preview.picture
                            anchors.bottom: parent.bottom
                            anchors.horizontalCenter: parent.horizontalCenter
                            anchors.bottomMargin: Kirigami.Units.smallSpacing
                            font: Kirigami.Theme.smallFont
                            opacity: 0.7
                            textFormat: Text.PlainText
                            text: !preview.picture || !net.picture ? ""
                                  : (preview.c.kept < preview.c.length ? "Only its first " + net.bytes(preview.c.kept) + " were kept · " : "")
                                    + (net.picture.data ? net.picture.width + " × " + net.picture.height : "This can't be shown as a picture") + " · " + net.bytes(preview.c.length) + " · " + String(preview.c.type).split(";")[0]
                        }
                        // JSON as a tree.
                        ColumnLayout {
                            anchors.fill: parent
                            visible: preview.tree
                            spacing: 0
                            RowLayout {
                                Layout.fillWidth: true
                                Layout.leftMargin: Kirigami.Units.smallSpacing
                                spacing: 0
                                QQC2.Label {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    font: Kirigami.Theme.smallFont
                                    opacity: 0.75
                                    text: preview.tree ? "JSON · " + net.bytes(preview.c.length) : ""
                                }
                                KiteToolButton {
                                    icon.name: "expand"
                                    text: "Open All"
                                    display: QQC2.AbstractButton.IconOnly
                                    onClicked: { net.jsonOpen = net.jsonOpened(20000); net.jsonRev++ }
                                    QQC2.ToolTip.text: text
                                    QQC2.ToolTip.visible: hovered
                                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                                }
                                KiteToolButton {
                                    icon.name: "collapse"
                                    text: "Close All"
                                    display: QQC2.AbstractButton.IconOnly
                                    onClicked: { net.jsonOpen = {"$": true}; net.jsonRev++ }
                                    QQC2.ToolTip.text: text
                                    QQC2.ToolTip.visible: hovered
                                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                                }
                                KiteToolButton {
                                    icon.name: "edit-copy"
                                    text: "Copy the JSON, laid out"
                                    display: QQC2.AbstractButton.IconOnly
                                    onClicked: Browser.copyText(net.laidOutText("json", net.content.text))
                                    QQC2.ToolTip.text: text
                                    QQC2.ToolTip.visible: hovered
                                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                                }
                            }
                            Kirigami.Separator { Layout.fillWidth: true }
                            ListView {
                                id: tree
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                boundsBehavior: Flickable.StopAtBounds
                                model: preview.tree ? net.jsonRows : []
                                QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: treeBar }
                                delegate: Rectangle {
                                    id: node
                                    required property var modelData
                                    required property int index
                                    readonly property bool note: modelData.note !== undefined
                                    readonly property bool opens: !note && modelData.kids > 0
                                    width: tree.width - (treeBar.visible ? treeBar.width : 0)
                                    height: Math.max(keyText.implicitHeight, valueText.implicitHeight) + 4
                                    // (Every other row a little apart, for reading along.)
                                    color: rowMouse.containsMouse ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15)
                                           : index % 2 ? Qt.alpha(Kirigami.Theme.textColor, 0.035) : "transparent"
                                    Kirigami.Icon {
                                        id: arrow
                                        x: Kirigami.Units.smallSpacing + (node.note ? 0 : node.modelData.depth) * Kirigami.Units.gridUnit
                                        y: 2 + (keyText.implicitHeight - height) / 2
                                        width: Kirigami.Units.iconSizes.small * 0.75
                                        height: width
                                        visible: node.opens
                                        source: node.modelData.open ? "arrow-down" : "arrow-right"
                                    }
                                    Text {
                                        id: keyText
                                        x: arrow.x + arrow.width + 2 + (node.note ? node.modelData.depth * Kirigami.Units.gridUnit : 0)
                                        y: 2
                                        textFormat: Text.PlainText
                                        font.family: net.dev.mono
                                        font.italic: node.note
                                        color: node.note ? net.dev.dimColor : node.modelData.index ? net.dev.dimColor : net.dev.nameColor
                                        text: node.note ? node.modelData.note : node.modelData.depth === 0 ? "" : node.modelData.key + ": "
                                    }
                                    Text {
                                        id: valueText
                                        visible: !node.note
                                        x: keyText.x + keyText.width
                                        y: 2
                                        width: node.width - x - Kirigami.Units.largeSpacing
                                        textFormat: Text.PlainText
                                        font.family: net.dev.mono
                                        // (A long string wraps; the rest stays on its line.)
                                        wrapMode: !node.note && node.modelData.type === "string" ? Text.WrapAnywhere : Text.NoWrap
                                        maximumLineCount: 12
                                        elide: Text.ElideRight
                                        opacity: !node.note && node.opens && node.modelData.open ? 0.6 : 1
                                        color: node.note ? Kirigami.Theme.textColor
                                               : node.modelData.type === "string" ? net.dev.stringColor
                                               : node.modelData.type === "number" ? net.dev.numberColor
                                               : node.modelData.type === "boolean" || node.modelData.type === "null" ? net.dev.tagColor
                                               : Kirigami.Theme.textColor
                                        text: node.note ? "" : node.modelData.text
                                    }
                                    MouseArea {
                                        id: rowMouse
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                        cursorShape: node.opens ? Qt.PointingHandCursor : Qt.ArrowCursor
                                        onClicked: event => {
                                            if (node.note) return
                                            if (event.button === Qt.RightButton) { valueMenu.path = node.modelData.path; valueMenu.popup(); return }
                                            if (node.opens) net.jsonToggle(node.modelData.path)
                                        }
                                    }
                                }
                            }
                        }
                        // Form data as fields.
                        Lines {
                            visible: preview.form
                            anchors.fill: parent
                            model: {
                                if (!preview.form) return []
                                const fields = net.formFields(preview.c.text)
                                return [{h: "Form data (" + fields.length + ")"}].concat(fields.map(f => ({n: f[0], v: f[1]})))
                            }
                        }
                        // Other text, laid out.
                        KwebDevCode {
                            visible: preview.laidOut !== ""
                            anchors.fill: parent
                            dev: net.dev
                            text: preview.laidOut
                            kind: net.colourKind(net.textKind)
                        }
                        Kirigami.PlaceholderMessage {
                            visible: !preview.picture && !preview.tree && !preview.form && preview.laidOut === ""
                            anchors.centerIn: parent
                            width: parent.width - Kirigami.Units.gridUnit * 2
                            icon.name: "view-preview"
                            text: "Nothing to preview"
                            explanation: net.contentNote !== "" ? net.contentNote
                                         : preview.c && preview.c.known ? "Neither text nor a picture: " + PlainText.plain(preview.c.type || "no content type") + ", " + net.bytes(preview.c.length) + "." : ""
                        }
                        QQC2.Menu {
                            id: valueMenu
                            property string path: ""
                            QQC2.MenuItem {
                                text: "Copy Value"
                                icon.name: "edit-copy"
                                onTriggered: {
                                    const v = net.jsonAt[valueMenu.path]
                                    Browser.copyText(typeof v === "string" && Pretty.jsonNumber(v) === null ? v : Pretty.jsonWrite(v))
                                }
                            }
                            QQC2.MenuItem { text: "Copy Path"; icon.name: "edit-copy"; onTriggered: Browser.copyText(valueMenu.path) }
                        }
                    }
                    // Response: what came back, coloured, and laid out where it came
                    // minified ("Pretty print").
                    Item {
                        id: answer
                        readonly property var c: net.content
                        readonly property bool texty: !!(c && c.known && c.text !== undefined && c.text !== "")
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: 0
                            visible: answer.texty
                            RowLayout {
                                Layout.fillWidth: true
                                Layout.leftMargin: Kirigami.Units.smallSpacing
                                spacing: Kirigami.Units.smallSpacing
                                QQC2.Label {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    font: Kirigami.Theme.smallFont
                                    opacity: 0.75
                                    textFormat: Text.PlainText
                                    text: answer.texty ? net.kindTitle(net.textKind) + " · " + net.bytes(answer.c.length) + (String(answer.c.type || "") !== "" ? " · " + String(answer.c.type).split(";")[0] : "") : ""
                                }
                                QQC2.CheckBox {
                                    text: "Pretty print"
                                    visible: net.textKind !== "" && net.textKind !== "form"
                                    checked: net.answerPretty
                                    onToggled: net.answerPretty = checked
                                    QQC2.ToolTip.text: "Laid out a statement, element or value a line, indented (on by itself for what came minified)"
                                    QQC2.ToolTip.visible: hovered
                                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                                }
                                KiteToolButton {
                                    icon.name: "edit-copy"
                                    text: "Copy the text as shown"
                                    display: QQC2.AbstractButton.IconOnly
                                    onClicked: Browser.copyText(net.answerText)
                                    QQC2.ToolTip.text: text
                                    QQC2.ToolTip.visible: hovered
                                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                                }
                            }
                            Kirigami.Separator { Layout.fillWidth: true }
                            KwebDevCode {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                dev: net.dev
                                text: answer.texty ? net.shownText(net.answerText) : ""
                                kind: net.colourKind(net.textKind)
                            }
                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.margins: Kirigami.Units.smallSpacing
                                visible: answer.texty && (net.answerText.length > net.mostShown || answer.c.shown < answer.c.length)
                                wrapMode: Text.Wrap
                                font: Kirigami.Theme.smallFont
                                opacity: 0.7
                                text: answer.texty ? "The start of it: " + net.bytes(answer.c.length) + " in all." : ""
                            }
                        }
                        Kirigami.PlaceholderMessage {
                            visible: !answer.texty
                            anchors.centerIn: parent
                            width: parent.width - Kirigami.Units.gridUnit * 2
                            icon.name: "text-x-generic"
                            text: "No text to show"
                            explanation: net.contentNote !== "" ? net.contentNote
                                         : answer.c && answer.c.known ? "Not text: " + (answer.c.type || "no content type") + ", " + net.bytes(answer.c.length) + "." + (answer.c.base64 ? " See Preview." : "") : ""
                        }
                    }
                    Lines { model: net.initiatorLines }
                    // Timing: the steps, each with its bar.
                    Item {
                        id: timing
                        readonly property var r: net.chosen
                        readonly property var steps: r ? net.stepsOf(r) : []
                        readonly property real whole: steps.length ? Math.max(steps[steps.length - 1].to, r && r.dur > 0 ? r.dur : 0, 1) : 1
                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: Kirigami.Units.largeSpacing
                            spacing: Kirigami.Units.smallSpacing
                            QQC2.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                text: !timing.r ? "" : (timing.r.done || !timing.r.early ? "Started " + net.ms(timing.r.at) + " after the page" : "Asked before the tools were open")
                                      + (timing.r.dur >= 0 ? ", took " + net.ms(timing.r.dur) + "." : timing.r.blocked ? "; refused by the content blocker." : "; not ended yet.")
                            }
                            Repeater {
                                model: timing.steps
                                delegate: RowLayout {
                                    id: stepRow
                                    required property var modelData
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing
                                    QQC2.Label { Layout.preferredWidth: Math.min(Kirigami.Units.gridUnit * 10, timing.width * 0.4); elide: Text.ElideRight; text: stepRow.modelData.name }
                                    Item {
                                        Layout.fillWidth: true
                                        Layout.preferredHeight: Kirigami.Units.gridUnit
                                        Rectangle {
                                            x: stepRow.modelData.from / timing.whole * parent.width
                                            width: Math.max(2, (stepRow.modelData.to - stepRow.modelData.from) / timing.whole * parent.width)
                                            y: 3; height: parent.height - 6; radius: 1
                                            color: net.stepColors[stepRow.modelData.key]
                                        }
                                    }
                                    QQC2.Label { Layout.preferredWidth: Kirigami.Units.gridUnit * 4; horizontalAlignment: Text.AlignRight; text: net.ms(stepRow.modelData.to - stepRow.modelData.from) }
                                }
                            }
                            QQC2.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                font: Kirigami.Theme.smallFont
                                opacity: 0.7
                                text: !timing.r ? "" : timing.r.nid !== "" ? "As the engine's network code timed it. Looking up the name and connecting are part of the waiting: the engine does not time them apart."
                                      : timing.steps.length ? "By the page's own timings: the engine's network code said nothing of this request." : "Nothing is known of how long this took."
                            }
                            Item { Layout.fillHeight: true }
                        }
                    }
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label {
                Layout.fillWidth: true
                font: Kirigami.Theme.smallFont
                opacity: 0.75
                elide: Text.ElideRight
                text: {
                    const n = reqs.count - net.inPageCount
                    return n + (n === 1 ? " request" : " requests") + (net.blockedCount > 0 ? ", " + net.blockedCount + " blocked" : "")
                        + (net.inPageCount > 0 ? "; " + net.inPageCount + " more from inside the page (data:), listed apart" : "")
                }
            }
            QQC2.Label { visible: net.dclAt > 0; font: Kirigami.Theme.smallFont; color: "#2196f3"; text: "DOM ready " + net.ms(net.dclAt) }
            QQC2.Label { visible: net.loadAt > 0; font: Kirigami.Theme.smallFont; color: "#f44336"; text: "Loaded " + net.ms(net.loadAt) }
        }
    }
    // The right button on a line of name and value (headers, initiator): the value, the
    // name, the line, or all lines under its heading as "name: value".
    KwebDevCopyMenu { id: linesCopy }
    function linesMenu(model, index, target) {
        const all = model || []
        const r = all[index] || {}
        let from = index
        while (from > 0 && all[from].h === undefined) from--
        let to = index + 1
        while (to < all.length && all[to].h === undefined) to++
        const section = all.slice(from, to).filter(l => l.n !== undefined).map(l => l.n + ": " + (l.v !== undefined ? l.v : "")).join("\n")
        const items = []
        if (r.n !== undefined) {
            items.push({text: "Copy Value", icon: "edit-copy", copy: r.v !== undefined ? String(r.v) : ""})
            items.push({text: "Copy Name", icon: "edit-copy", copy: r.n})
            items.push({text: "Copy Line", icon: "edit-copy", copy: r.n + ": " + (r.v !== undefined ? r.v : "")})
        } else if (r.note !== undefined) {
            items.push({text: "Copy Note", icon: "edit-copy", copy: r.note})
        }
        // ("Copy Response headers", without the count the heading shows.)
        const part = all[from] && all[from].h !== undefined ? String(all[from].h).replace(/ \(\d+\)$/, "") : ""
        items.push({text: part !== "" ? "Copy " + part : "Copy All", icon: "edit-copy", copy: section})
        linesCopy.show(target, items)
    }
    QQC2.Menu {
        id: menu
        property string url: ""
        QQC2.MenuItem { text: "Copy Address"; icon.name: "edit-copy"; onTriggered: Browser.copyText(menu.url) }
        QQC2.MenuItem { text: "Open in a New Tab"; icon.name: "tab-new"; enabled: /^https?:/i.test(menu.url); onTriggered: net.dev.wt.window.openTab(menu.url, {background: true, openerTabId: net.dev.wt.tabId, container: net.dev.wt.container}) }
    }
}
