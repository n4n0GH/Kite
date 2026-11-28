import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// The network list of kweb's developer tools (KwebDevTools.qml): what the page asks
// the network for.
//
// kweb says of a request that it starts (KwebView.requestStarted: address, method,
// what it is for, whether the content blocker refused it) and nothing of how it ends.
// How long it took is read from the page's own timings (performance entries), where
// the engine keeps them; the answer's status, headers and body are not known here.
// Requests from before the tools were opened are listed from those timings alone.
FocusScope {
    id: net

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { view.forceActiveFocus() }

    // Requests stay when the tab goes to another page.
    property bool preserve: false
    property string filter: ""
    // Which kinds are listed: "" all, or a group of `groupOf`, or "blocked".
    property string group: ""
    // Counts the documents the list has seen: timings are the latest one's.
    property int doc: 0
    property int serial: 0
    property int selected: -1
    property int blockedCount: 0
    property int inPageCount: 0
    property real lastStarted: 0
    property real navStarted: 0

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
        if (inPage(r.url) !== (group === "inpage")) return false
        if (group === "blocked" ? !r.blocked : group !== "" && group !== "inpage" && groupOf(r.kind) !== group) return false
        return filter === "" || r.url.toLowerCase().includes(filter.toLowerCase())
    }
    function refilter() { for (let i = 0; i < reqs.count; i++) { const hit = passes(reqs.get(i)); if (reqs.get(i).hit !== hit) reqs.setProperty(i, "hit", hit) } }
    onFilterChanged: refilter()
    onGroupChanged: refilter()
    function add(more) {
        const r = Object.assign({n: ++serial, url: "", method: "", kind: "", main: false, blocked: false, doc: doc, at: 0, dur: -1, size: 0, body: 0, status: 0,
                                 proto: "", early: false, done: false, timing: "", hit: true}, more)
        r.hit = passes(r)
        const atEnd = view.atYEnd
        reqs.append(r)
        if (r.blocked) blockedCount++
        else if (inPage(r.url)) inPageCount++
        else if (!r.done) waiting = true
        if (reqs.count > 5000) { reqs.remove(0, 500); selected = -1 }
        if (atEnd) Qt.callLater(view.positionViewAtEnd)
    }
    function clear() {
        reqs.clear()
        selected = -1
        blockedCount = 0
        inPageCount = 0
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
            net.add({url: url, method: method, kind: kind, main: main, blocked: blocked, at: now - net.navStarted})
        }
        function onLoadFinished(u) { settle.restart() }
    }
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
    Component.onCompleted: readTimings()
    function readTimings() {
        dev.call("perf", [], p => {
            if (!p) return
            // The tools were opened on a page that had loaded: its requests as the
            // timings have them.
            if (reqs.count === 0 && serial === 0) {
                const list = p.res.slice().sort((a, b) => a.s - b.s)
                if (p.nav) list.unshift(p.nav)
                for (const e of list) add(Object.assign({url: e.u, kind: e === p.nav ? "document" : kindOf(e.it), main: e === p.nav, early: true}, timed(e)))
                return
            }
            // The nth request for an address is the nth timing for it.
            const lists = {}, used = {}
            let left = 0
            for (const e of p.res) (lists[e.u] = lists[e.u] || []).push(e)
            for (let i = 0; i < reqs.count; i++) {
                const r = reqs.get(i)
                if (r.blocked || r.doc !== doc || inPage(r.url)) continue
                const u = r.url.split("#")[0]
                let e = null
                if (r.main) e = p.nav
                else { const k = used[u] || 0; e = (lists[u] || [])[k] || null; used[u] = k + 1 }
                if (r.done) continue
                if (!e) { left++; continue }
                const t = timed(e)
                for (const role in t) reqs.setProperty(i, role, t[role])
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
    function stateOf(r) { return r.blocked ? "blocked" : r.status > 0 ? String(r.status) : r.done ? "done" : "…" }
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
    // What is said of the chosen request, as lines of name and value.
    readonly property var details: {
        if (selected < 0 || selected >= reqs.count) return []
        const r = reqs.get(selected), out = []
        out.push(["Address", r.url])
        out.push(["Method", r.early ? "not known (asked before the tools were open)" : r.method])
        out.push(["For", kindName(r.kind) + (r.main ? " (the page itself)" : "")])
        out.push(["State", r.blocked ? "refused by the content blocker" : r.status > 0 ? "answered with " + r.status : r.done ? "done" : "not known yet"])
        if (r.done || !r.early) out.push(["Started", ms(r.at) + " after the page"])
        if (r.dur >= 0) out.push(["Took", ms(r.dur)])
        let t = null
        try { t = r.timing ? JSON.parse(r.timing) : null } catch (e) {}
        if (t) {
            if (t.dns > 0) out.push(["Looking up the name", ms(t.dns)])
            if (t.con > 0) out.push(["Connecting", ms(t.con) + (t.tls > 0 ? " (of it " + ms(t.tls) + " TLS)" : "")])
            if (t.rs > 0 && t.req > 0 && t.rs >= t.req) out.push(["Waiting for the answer", ms(t.rs - t.req)])
            if (t.re > 0 && t.rs > 0 && t.re >= t.rs) out.push(["Receiving", ms(t.re - t.rs)])
        }
        if (r.size > 0) out.push(["Over the network", bytes(r.size)])
        if (r.body > 0) out.push(["Content", bytes(r.body)])
        if (r.proto !== "") out.push(["Protocol", r.proto])
        const q = r.url.split("#")[0].split("?")[1]
        if (q) for (const part of q.split("&")) {
            if (part === "") continue
            const at = part.indexOf("=")
            let name = at < 0 ? part : part.substring(0, at), value = at < 0 ? "" : part.substring(at + 1)
            try { name = decodeURIComponent(name.replace(/\+/g, " ")); value = decodeURIComponent(value.replace(/\+/g, " ")) } catch (e) {}
            out.push(["?" + name, value])
        }
        return out
    }
    readonly property real methodWidth: Kirigami.Units.gridUnit * 3.2
    readonly property real kindWidth: Kirigami.Units.gridUnit * 3.6
    readonly property real stateWidth: Kirigami.Units.gridUnit * 3.6
    readonly property real timeWidth: Kirigami.Units.gridUnit * 4

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            QQC2.ToolButton {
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
            QQC2.ComboBox {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 8
                textRole: "text"
                model: [{text: "All", group: ""}, {text: "Pages, frames", group: "doc"}, {text: "Style sheets", group: "css"}, {text: "Scripts", group: "js"},
                        {text: "Images", group: "img"}, {text: "Fonts", group: "font"}, {text: "Fetch, XHR", group: "fetch"}, {text: "Media", group: "media"},
                        {text: "Other", group: "other"}, {text: "Blocked", group: "blocked"}, {text: "In the page (data:)", group: "inpage"}]
                onActivated: index => net.group = model[index].group
            }
            QQC2.CheckBox {
                text: "Keep on navigation"
                checked: net.preserve
                onToggled: net.preserve = checked
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        // The columns' names.
        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: heads.implicitHeight + Kirigami.Units.smallSpacing
            RowLayout {
                id: heads
                anchors.verticalCenter: parent.verticalCenter
                x: Kirigami.Units.smallSpacing
                width: parent.width - x * 2 - Kirigami.Units.gridUnit
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label { Layout.fillWidth: true; text: "Name"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
                QQC2.Label { Layout.preferredWidth: net.methodWidth; text: "Method"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
                QQC2.Label { Layout.preferredWidth: net.kindWidth; text: "For"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
                QQC2.Label { Layout.preferredWidth: net.stateWidth; text: "State"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
                QQC2.Label { Layout.preferredWidth: net.timeWidth; text: "Took"; font: Kirigami.Theme.smallFont; opacity: 0.7; horizontalAlignment: Text.AlignRight }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.SplitView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            orientation: Qt.Vertical
            ListView {
                id: view
                QQC2.SplitView.fillHeight: true
                QQC2.SplitView.minimumHeight: Kirigami.Units.gridUnit * 4
                clip: true
                focus: true
                model: reqs
                boundsBehavior: Flickable.StopAtBounds
                reuseItems: false
                QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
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
                    visible: reqs.count - (net.group === "inpage" ? 0 : net.inPageCount) === 0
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
                    required property real dur
                    required property int status
                    required property bool hit
                    readonly property bool chosen: net.selected === index
                    readonly property color ink: chosen ? Kirigami.Theme.highlightedTextColor : blocked ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                    width: view.width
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
                        width: parent.width - x * 2 - Kirigami.Units.gridUnit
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
                            visible: host !== "" && host !== net.pageHost
                            Layout.maximumWidth: cells.width * 0.3
                            elide: Text.ElideLeft
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.smallFont
                            color: req.ink
                            opacity: 0.6
                            text: host
                        }
                        Text { Layout.preferredWidth: net.methodWidth; elide: Text.ElideRight; color: req.ink; opacity: 0.8; text: req.early ? "–" : req.method }
                        Text { Layout.preferredWidth: net.kindWidth; elide: Text.ElideRight; color: req.ink; opacity: 0.8; text: net.kindName(req.kind) }
                        Text { Layout.preferredWidth: net.stateWidth; elide: Text.ElideRight; color: req.ink; opacity: req.blocked ? 1 : 0.8; text: net.stateOf(req) }
                        Text { Layout.preferredWidth: net.timeWidth; horizontalAlignment: Text.AlignRight; color: req.ink; opacity: 0.8; text: net.ms(req.dur) }
                    }
                }
            }
            // The chosen request.
            ColumnLayout {
                visible: net.selected >= 0
                QQC2.SplitView.preferredHeight: Math.min(net.height * 0.45, Kirigami.Units.gridUnit * 14)
                QQC2.SplitView.minimumHeight: Kirigami.Units.gridUnit * 4
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.smallSpacing
                    QQC2.Label { Layout.fillWidth: true; text: "Request"; font.bold: true }
                    QQC2.ToolButton {
                        icon.name: "edit-copy"
                        text: "Copy the address"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: if (net.selected >= 0) Browser.copyText(reqs.get(net.selected).url)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                    QQC2.ToolButton {
                        icon.name: "window-close"
                        text: "Close"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: net.selected = -1
                    }
                }
                Kirigami.Separator { Layout.fillWidth: true }
                ListView {
                    id: detailView
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    model: net.details
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
                    footer: QQC2.Label {
                        width: detailView.width
                        padding: Kirigami.Units.smallSpacing
                        wrapMode: Text.Wrap
                        font: Kirigami.Theme.smallFont
                        opacity: 0.7
                        text: "kweb doesn't say how a request ended: the answer's status, headers and content aren't known here. Times are the page's own, where the engine keeps them."
                    }
                    delegate: Item {
                        id: fact
                        required property var modelData
                        width: detailView.width
                        height: factValue.implicitHeight + 4
                        Text {
                            id: factName
                            x: Kirigami.Units.smallSpacing
                            y: 2
                            width: Kirigami.Units.gridUnit * 9
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            color: net.dev.nameColor
                            text: fact.modelData[0]
                        }
                        TextEdit {
                            id: factValue
                            x: factName.x + factName.width + Kirigami.Units.smallSpacing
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
                            text: fact.modelData[1]
                        }
                    }
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            font: Kirigami.Theme.smallFont
            opacity: 0.75
            elide: Text.ElideRight
            text: {
                const n = reqs.count - net.inPageCount
                return n + (n === 1 ? " request" : " requests") + (net.blockedCount > 0 ? ", " + net.blockedCount + " blocked" : "")
                    + (net.inPageCount > 0 ? "; " + net.inPageCount + " more from inside the page (data:), listed apart" : "")
            }
        }
    }
    QQC2.Menu {
        id: menu
        property string url: ""
        QQC2.MenuItem { text: "Copy Address"; icon.name: "edit-copy"; onTriggered: Browser.copyText(menu.url) }
        QQC2.MenuItem { text: "Open in a New Tab"; icon.name: "tab-new"; enabled: /^https?:/i.test(menu.url); onTriggered: net.dev.wt.window.openTab(menu.url, {background: true}) }
    }
}
