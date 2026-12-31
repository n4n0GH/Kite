import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "designgrid.js" as Grid
import "sourcemap.js" as SourceMap

// Developer tools for a tab's page while kweb shows it (KwebPage.qml): a console, the
// element tree with styles, the network's requests, storage and sources. QtWebEngine's
// pages have Chromium's tools; these are Kite's own, shown in the same place (WebTab.qml,
// "developer tools") and written in QML.
//
// What they know of the page they ask it: a script of theirs (src/js/kweb_devtools.js)
// is put into world 2 of the document when they open, and into each document after.
// Its functions are called with runJavaScript and answer in JSON; what happens by itself
// comes as a message from that world (KwebView.worldMessage), which the page can neither
// read nor write. The console's code runs in the page's own world (runFormatted) and
// the outcome is described by that script. While the tools are closed nothing of this
// is in the page, and closing them takes it out again.
//
// Nothing is added to the page's DOM: the box around a node is drawn here, over the page.
FocusScope {
    id: tools

    // The WebTab.
    required property var wt
    // The page (a KwebPage), while kweb shows the tab.
    readonly property var page: wt.shownByKweb ? wt.view : null
    readonly property int world: 2
    readonly property string script: Browser.kwebDevToolsScript()
    // The document the tools look at: counts up when the tab shows another. (A new
    // document has a new world, and the script in it a new token.)
    property int generation: 0
    property string docToken: ""
    // What the script says by itself: {ev: "picked" | "hover" | "dom" | "settled" | "source", …}.
    signal said(var m)

    // ---- source maps ----
    // The maps of the page's scripts and style sheets, by the file's address (or
    // "script#3" for one in the page): {state: "loading" | "ok" | "none" | "error",
    // map (sourcemap.js's), error}. Loaded when the console or Sources asks, once each;
    // forgotten with the document.
    property var maps: ({})
    property int mapsReq: 0
    property var mapsAsked: ({})
    // A map came (or turned out not to be there).
    signal mapsUpdated()
    function mapKey(kind, i, url) { return url !== "" ? url : kind + "#" + i }
    // The map of a file by its address, or null (not loaded, or none).
    function mapOf(url) {
        const e = maps[url]
        return e && e.state === "ok" ? e.map : null
    }
    // Loads a file's map: one of the page's (kind and index) or one by its address.
    function loadMap(kind, i, url) {
        const key = mapKey(kind, i, url)
        if (maps[key]) return
        maps[key] = {state: "loading", map: null, error: ""}
        const req = ++mapsReq
        mapsAsked[req] = key
        call("sourceMap", [kind, i, url, req], r => {
            if (!r) finishMap(req, {error: "The page didn't answer."})
            else if (r.error || r.none) finishMap(req, r)
        })
    }
    function finishMap(req, m) {
        const key = mapsAsked[req]
        if (key === undefined) return
        delete mapsAsked[req]
        const e = maps[key]
        if (!e) return
        if (m.map !== undefined) {
            const map = SourceMap.parse(m.map, m.mapUrl)
            e.state = map ? "ok" : "error"
            e.map = map
            e.error = map ? "" : "It is no source map."
        } else {
            e.state = m.none ? "none" : "error"
            e.error = m.error || ""
        }
        mapsUpdated()
    }
    onSaid: m => { if (m.ev === "sourcemap") finishMap(m.req, m) }
    // The tab loads another page (a request for the page itself went out).
    signal navigating(string url)

    readonly property string mono: "monospace"
    // Colours for code, from the theme: they follow a light or a dark one. Those of the
    // user's scheme for views, as the panes of code are (`codeColors`): not the purple
    // of a private window, which the tools' bar and the rest of the window have.
    Item {
        id: codeColors
        Kirigami.Theme.colorSet: Kirigami.Theme.View
        Kirigami.Theme.inherit: false
    }
    readonly property color codeBackground: codeColors.Kirigami.Theme.backgroundColor
    readonly property color codeText: codeColors.Kirigami.Theme.textColor
    readonly property color tagColor: codeColors.Kirigami.Theme.visitedLinkColor
    readonly property color nameColor: codeColors.Kirigami.Theme.neutralTextColor
    readonly property color stringColor: codeColors.Kirigami.Theme.positiveTextColor
    readonly property color numberColor: codeColors.Kirigami.Theme.linkColor
    readonly property color dimColor: codeColors.Kirigami.Theme.disabledTextColor
    readonly property color errorColor: codeColors.Kirigami.Theme.negativeTextColor
    function valueColor(kind) {
        switch (kind) {
        case "string": return stringColor
        case "number": case "bigint": case "boolean": return numberColor
        case "undefined": case "null": return dimColor
        case "node": return tagColor
        case "error": return errorColor
        case "symbol": return nameColor
        default: return codeText
        }
    }

    // Split view: clicking into a tab's tools makes its pane the active one.
    onActiveFocusChanged: if (activeFocus && wt.window.split) wt.window.activatePane(wt.pane)

    // ---- asking the page ----
    // Calls a function of the tools' script: `then` gets what it answers, or null when
    // it has no answer (the node is gone, the page was replaced meanwhile). In a
    // document the script isn't in yet, it is put there first.
    function call(method, args, then) {
        const p = page
        if (!p) { if (then) then(null); return }
        let list = ""
        for (let i = 0; i < args.length; i++) list += (i ? "," : "") + JSON.stringify(args[i] === undefined ? null : args[i])
        // (The numbers in what is asked are those of the document the tools know: another one,
        // which came meanwhile, isn't asked with them.)
        const ask = "__kdt." + method + "(" + list + ")"
        const asked = method === "hello" || docToken === "" ? ask : "(__kdt.token===" + JSON.stringify(docToken) + "?" + ask + ":'__kdt_other')"
        const code = "Object.prototype.hasOwnProperty.call(globalThis,'__kdt')?" + asked + ":'__kdt_missing'"
        const answer = r => {
            let v = null
            if (r === "__kdt_other") Qt.callLater(tools.sync)
            else if (typeof r === "string" && r !== "__kdt_missing") { try { v = JSON.parse(r) } catch (e) {} }
            if (v && v.failed !== undefined) { console.warn("kweb developer tools:", method, "failed:", v.failed); v = null }
            if (then) then(v)
        }
        p.runJavaScript(code, world, r => {
            if (r !== "__kdt_missing") { answer(r); return }
            p.runJavaScript(script, world, () => {
                Qt.callLater(tools.sync)
                p.runJavaScript(code, world, answer)
            })
        })
    }
    // Finds out whether the document is still the one the tools know.
    function sync() { call("hello", [], meet) }
    function meet(r) {
        if (!r || r.token === docToken) return
        // (Another document's maps are another's; the first the tools see is the one
        // they were asked for in, answers to come included.)
        if (docToken !== "") { maps = {}; mapsAsked = {} }
        docToken = r.token
        generation++
    }
    // Evaluates code in the page's own world, for the console: `then` gets {ok: the
    // value described} or {err: {message, stack, …}}, or null when nothing came back.
    function evaluate(code, then) {
        const p = page
        if (!p) { then(null); return }
        // (The describing function must be there first, and what it numbers be of the document
        // the tools know.)
        call("hello", [], is => {
            meet(is)
            p.runFormatted(code, world, r => {
                let v = null
                if (typeof r === "string") { try { v = JSON.parse(r) } catch (e) {} }
                then(v)
            })
        })
    }

    Connections {
        target: tools.page
        ignoreUnknownSignals: true
        function onWorldMessage(world, top, url, level, text) {
            if (world !== tools.world || level !== "kite-devtools" || !top) return
            let m = null
            try { m = JSON.parse(text) } catch (e) { return }
            if (!m || typeof m.ev !== "string") return
            if (m.ev === "hover") tools.showBox(m.box)
            else if (m.ev === "picked") tools.picked(m.id)
            else if (m.ev === "shown") {
                // Back or Forward to a page that was kept: it comes without a load. (Known
                // before or not, it is read afresh: nothing was watched in it meanwhile.)
                tools.page.consoleLines = []
                tools.docToken = "left"
                tools.navigating(tools.page.url.toString())
                tools.sync()
            }
            tools.said(m)
        }
        function onRequestStarted(url, method, kind, main, blocked) { if (main) tools.navigating(url) }
        function onLoadFinished(u) { tools.sync() }
        // (The page is there to be looked at before all of it has loaded.)
        function onLoadProgressChanged() { if (tools.page && tools.page.loadProgress >= 60) tools.sync() }
    }
    Component.onCompleted: { sync(); syncGuides() }
    // (Another document: what was being chosen in the last one is over.)
    onGenerationChanged: { picking = false; hideBox(); if (measurer) { measurer.first = null; measurer.moved() } }
    Component.onDestruction: {
        hideBox()
        if (guides) { guides.destroy(); guides = null }
        if (measurer) { measurer.destroy(); measurer = null }
        // Nothing of the tools stays in the page. (In one kept for Back their script does,
        // which does nothing by itself.)
        if (page) page.runJavaScript("Object.prototype.hasOwnProperty.call(globalThis,'__kdt')&&__kdt.bye()", world)
    }

    // ---- the box around a node, over the page ----
    // Drawn by the tools on top of the page's picture: the page has no part in it.
    property var overlay: null
    property int boxAsked: 0
    function showBox(box) {
        const p = page
        if (!box || !p) { hideBox(); return }
        if (!overlay) overlay = overlayComponent.createObject(p)
        overlay.box = box
    }
    function hideBox() {
        boxAsked = 0
        if (overlay) { overlay.destroy(); overlay = null }
    }
    function highlight(node) {
        if (picking) return
        boxAsked = node
        call("box", [node], b => { if (boxAsked === node) showBox(b) })
    }
    function unhighlight(node) { if (!picking && (node === undefined || boxAsked === node)) hideBox() }
    // What lies between a rectangle and the one inside it by `inset`: four strips.
    component Ring: Item {
        id: ring
        property var inset: [0, 0, 0, 0]
        property color color
        Rectangle { color: ring.color; width: ring.width; height: Math.min(ring.height, ring.inset[0]) }
        Rectangle { color: ring.color; y: ring.height - height; width: ring.width; height: Math.min(ring.height, ring.inset[2]) }
        Rectangle { color: ring.color; y: ring.inset[0]; width: Math.min(ring.width, ring.inset[3]); height: Math.max(0, ring.height - ring.inset[0] - ring.inset[2]) }
        Rectangle { color: ring.color; x: ring.width - width; y: ring.inset[0]; width: Math.min(ring.width, ring.inset[1]); height: Math.max(0, ring.height - ring.inset[0] - ring.inset[2]) }
    }
    Component {
        id: overlayComponent
        Item {
            id: over
            // {x, y, w, h: the border box in the page's CSS pixels; m, b, p: margins,
            // borders and padding as [top, right, bottom, left]; name}
            property var box: null
            readonly property real zoom: parent && parent.zoomFactor ? parent.zoomFactor : 1
            readonly property var m: box && box.m ? box.m.map(v => Math.max(0, v)) : [0, 0, 0, 0]
            readonly property var b: box && box.b ? box.b : [0, 0, 0, 0]
            readonly property var p: box && box.p ? box.p : [0, 0, 0, 0]
            anchors.fill: parent
            clip: true
            z: 100
            visible: box !== null
            Item {
                id: scaled
                // (The page's CSS pixels: zoomed as the page is.)
                scale: over.zoom
                transformOrigin: Item.TopLeft
                Ring {
                    x: over.box ? over.box.x - over.m[3] : 0
                    y: over.box ? over.box.y - over.m[0] : 0
                    width: over.box ? over.box.w + over.m[1] + over.m[3] : 0
                    height: over.box ? over.box.h + over.m[0] + over.m[2] : 0
                    inset: over.m
                    color: Qt.rgba(0.97, 0.6, 0.2, 0.45)
                }
                Ring {
                    id: borderBox
                    x: over.box ? over.box.x : 0
                    y: over.box ? over.box.y : 0
                    width: over.box ? over.box.w : 0
                    height: over.box ? over.box.h : 0
                    inset: over.b
                    color: Qt.rgba(0.98, 0.85, 0.3, 0.55)
                }
                Ring {
                    x: borderBox.x + over.b[3]
                    y: borderBox.y + over.b[0]
                    width: Math.max(0, borderBox.width - over.b[1] - over.b[3])
                    height: Math.max(0, borderBox.height - over.b[0] - over.b[2])
                    inset: over.p
                    color: Qt.rgba(0.45, 0.75, 0.4, 0.45)
                }
                Rectangle {
                    x: borderBox.x + over.b[3] + over.p[3]
                    y: borderBox.y + over.b[0] + over.p[0]
                    width: Math.max(0, borderBox.width - over.b[1] - over.b[3] - over.p[1] - over.p[3])
                    height: Math.max(0, borderBox.height - over.b[0] - over.b[2] - over.p[0] - over.p[2])
                    color: Qt.rgba(0.3, 0.6, 0.95, 0.4)
                }
            }
            // Which node it is and how large: above it, or below, or inside at its top.
            Rectangle {
                id: tip
                readonly property real boxTop: over.box ? (over.box.y - over.m[0]) * over.zoom : 0
                readonly property real boxBottom: over.box ? (over.box.y + over.box.h + over.m[2]) * over.zoom : 0
                visible: over.box !== null
                x: Math.max(2, Math.min(over.width - width - 2, over.box ? over.box.x * over.zoom : 0))
                y: boxTop - height - 4 >= 0 ? boxTop - height - 4 : boxBottom + height + 4 <= over.height ? boxBottom + 4 : Math.max(2, Math.min(over.height - height - 2, boxTop + 4))
                width: tipText.implicitWidth + Kirigami.Units.smallSpacing * 2
                height: tipText.implicitHeight + Kirigami.Units.smallSpacing
                radius: 3
                color: Kirigami.Theme.backgroundColor
                border.color: Qt.alpha(Kirigami.Theme.textColor, 0.3)
                Text {
                    id: tipText
                    anchors.centerIn: parent
                    font.family: tools.mono
                    font.pointSize: Kirigami.Theme.smallFont.pointSize
                    color: Kirigami.Theme.textColor
                    textFormat: Text.PlainText
                    text: over.box ? over.box.name + "  " + tools.px(over.box.w) + " × " + tools.px(over.box.h) : ""
                }
            }
        }
    }
    // ---- rulers and layout grids over the page ----
    // For checking a layout (KwebDevGuides.qml): rulers, a column grid, a square grid,
    // baseline rows. What is on is a setting, so it is the same in every tab and stays
    // from one time to the next; it is drawn while the tools are open.
    property bool rulers: !!wt.app.setting("devtools.rulers")
    property string columnGrid: String(wt.app.setting("devtools.columns") || "off")
    property string customColumns: String(wt.app.setting("devtools.customColumns") || "12 24 24 0")
    property int squareGrid: Number(wt.app.setting("devtools.squareGrid")) || 0
    property int baselineRows: Number(wt.app.setting("devtools.baseline")) || 0
    property string gridColor: String(wt.app.setting("devtools.gridColor") || "#ff00c8")
    // Guides dragged out of the rulers (the page's pixels): this tab's, while the tools
    // are open.
    property var guidesAcross: []
    property var guidesUpright: []
    readonly property bool anyGuides: guidesAcross.length + guidesUpright.length > 0
    readonly property bool guidesOn: rulers || columnGrid !== "off" || squareGrid > 0 || baselineRows > 0 || anyGuides
    readonly property var guideKeys: ({"devtools.rulers": "rulers", "devtools.columns": "columnGrid", "devtools.customColumns": "customColumns",
                                       "devtools.squareGrid": "squareGrid", "devtools.baseline": "baselineRows", "devtools.gridColor": "gridColor"})
    function setGuide(key, value) { Browser.setSetting("devtools." + key, JSON.stringify(value)) }
    function clearGuides() { guidesAcross = []; guidesUpright = [] }
    function noGuides() { setGuide("rulers", false); setGuide("columns", "off"); setGuide("squareGrid", 0); setGuide("baseline", 0); clearGuides() }
    Connections {
        target: Browser
        function onSettingChanged(key, json) {
            const name = tools.guideKeys[key]
            if (name) { try { tools[name] = JSON.parse(json) } catch (e) {} }
        }
    }
    property var guides: null
    // The overlay is there while something of it is on, over the page that is shown.
    function syncGuides() {
        const p = page
        if (guides && (!guidesOn || guides.parent !== p)) { guides.destroy(); guides = null }
        if (guidesOn && p && !guides) guides = guidesComponent.createObject(p)
    }
    onGuidesOnChanged: syncGuides()
    onPageChanged: { syncGuides(); syncMeasure() }

    // ---- measuring over the page ----
    // PixelSnap's way (KwebDevMeasure.qml): distances to the edges around the pointer,
    // a box drawn around what is in it, the gaps between two elements. While it is on,
    // the pointer is the tool's.
    property bool measuring: false
    property var measurer: null
    function setMeasuring(on) {
        if (on === measuring) return
        if (on) setPicking(false)
        measuring = on
        syncMeasure()
    }
    function syncMeasure() {
        const p = page
        if (measurer && (!measuring || measurer.parent !== p)) { measurer.destroy(); measurer = null }
        if (measuring && p && !measurer) measurer = measureComponent.createObject(p)
    }
    Component {
        id: measureComponent
        KwebDevMeasure {
            dev: tools
            mono: tools.mono
            onDone: tools.setMeasuring(false)
        }
    }
    Component {
        id: guidesComponent
        KwebDevGuides {
            mono: tools.mono
            rulers: tools.rulers
            columns: tools.columnGrid
            customColumns: tools.customColumns
            square: tools.squareGrid
            baselineRows: tools.baselineRows
            ink: tools.gridColor
            guidesAcross: tools.guidesAcross
            guidesUpright: tools.guidesUpright
            onEdited: (across, upright) => { tools.guidesAcross = across; tools.guidesUpright = upright }
        }
    }
    QQC2.Menu {
        id: guidesMenu
        QQC2.MenuItem {
            text: "Rulers"
            checkable: true
            checked: tools.rulers
            onTriggered: { tools.setGuide("rulers", !tools.rulers); checked = Qt.binding(() => tools.rulers) }
        }
        QQC2.MenuSeparator {}
        QQC2.Menu {
            title: "Columns"
            Repeater {
                model: [{id: "off", title: "None"}].concat(Grid.PRESETS)
                delegate: QQC2.MenuItem {
                    required property var modelData
                    readonly property bool on: tools.columnGrid === modelData.id
                    text: modelData.id === "custom" ? "Custom (" + (c => c.columns + " columns, gutter " + c.gutter + ")")(Grid.custom(tools.customColumns)) : modelData.title
                    checkable: true
                    checked: on
                    onTriggered: { tools.setGuide("columns", modelData.id); checked = Qt.binding(() => on) }
                }
            }
            QQC2.MenuSeparator {}
            QQC2.MenuItem { text: "Set Custom Columns…"; onTriggered: customDialog.open() }
        }
        QQC2.Menu {
            title: "Square Grid"
            Repeater {
                model: [0, 8, 10, 16, 20, 50, 100]
                delegate: QQC2.MenuItem {
                    required property int modelData
                    readonly property bool on: tools.squareGrid === modelData
                    text: modelData === 0 ? "None" : modelData + " px"
                    checkable: true
                    checked: on
                    onTriggered: { tools.setGuide("squareGrid", modelData); checked = Qt.binding(() => on) }
                }
            }
        }
        QQC2.Menu {
            title: "Baseline Rows"
            Repeater {
                model: [0, 4, 8, 12, 24]
                delegate: QQC2.MenuItem {
                    required property int modelData
                    readonly property bool on: tools.baselineRows === modelData
                    text: modelData === 0 ? "None" : modelData + " px"
                    checkable: true
                    checked: on
                    onTriggered: { tools.setGuide("baseline", modelData); checked = Qt.binding(() => on) }
                }
            }
        }
        QQC2.Menu {
            title: "Colour"
            Repeater {
                model: [{c: "#ff00c8", title: "Magenta"}, {c: "#00b7ff", title: "Cyan"}, {c: "#ff3b30", title: "Red"}, {c: "#00c853", title: "Green"}, {c: "#ff9500", title: "Orange"}]
                delegate: QQC2.MenuItem {
                    required property var modelData
                    readonly property bool on: tools.gridColor.toLowerCase() === modelData.c
                    text: modelData.title
                    checkable: true
                    checked: on
                    onTriggered: { tools.setGuide("gridColor", modelData.c); checked = Qt.binding(() => on) }
                }
            }
        }
        QQC2.MenuSeparator {}
        QQC2.MenuItem {
            text: tools.anyGuides ? "Clear Guides (" + (tools.guidesAcross.length + tools.guidesUpright.length) + ")" : "Clear Guides"
            enabled: tools.anyGuides
            onTriggered: tools.clearGuides()
        }
        QQC2.MenuItem { text: "Turn All Off"; enabled: tools.guidesOn; onTriggered: tools.noGuides() }
    }
    // A column grid of one's own.
    QQC2.Dialog {
        id: customDialog
        title: "Custom Columns"
        modal: true
        anchors.centerIn: parent
        standardButtons: QQC2.Dialog.Ok | QQC2.Dialog.Cancel
        onAboutToShow: {
            const c = Grid.custom(tools.customColumns)
            customCount.value = c.columns; customGutter.value = c.gutter; customMargin.value = c.margin; customMax.value = c.max
        }
        // (The keyboard starts in the first field, and Enter is OK.)
        onOpened: customCount.forceActiveFocus()
        function take(box) { box.value = box.valueFromText(box.contentItem.text, box.locale) }
        function acceptTyped() { for (const b of [customCount, customGutter, customMargin, customMax]) take(b); accept() }
        onAccepted: {
            tools.setGuide("customColumns", [customCount.value, customGutter.value, customMargin.value, customMax.value].join(" "))
            tools.setGuide("columns", "custom")
        }
        contentItem: GridLayout {
            columns: 2
            columnSpacing: Kirigami.Units.largeSpacing
            rowSpacing: Kirigami.Units.smallSpacing
            Keys.onReturnPressed: customDialog.acceptTyped()
            Keys.onEnterPressed: customDialog.acceptTyped()
            QQC2.Label { text: "Columns:"; Layout.alignment: Qt.AlignRight }
            QQC2.SpinBox { id: customCount; from: 1; to: 48; editable: true; onActiveFocusChanged: if (activeFocus) contentItem.selectAll() }
            QQC2.Label { text: "Gutter (px):"; Layout.alignment: Qt.AlignRight }
            QQC2.SpinBox { id: customGutter; from: 0; to: 400; editable: true; onActiveFocusChanged: if (activeFocus) contentItem.selectAll() }
            QQC2.Label { text: "Margin at each side (px):"; Layout.alignment: Qt.AlignRight }
            QQC2.SpinBox { id: customMargin; from: 0; to: 2000; editable: true; onActiveFocusChanged: if (activeFocus) contentItem.selectAll() }
            QQC2.Label { text: "Widest (px, 0 for no limit):"; Layout.alignment: Qt.AlignRight }
            QQC2.SpinBox { id: customMax; from: 0; to: 10000; stepSize: 10; editable: true; onActiveFocusChanged: if (activeFocus) contentItem.selectAll() }
        }
    }

    // A length as the box model shows it: whole where it is, else to two places.
    function px(v) { return String(Math.round(v * 100) / 100) }

    // ---- choosing an element in the page ----
    property bool picking: false
    function setPicking(on) {
        if (on === picking) return
        if (on) setMeasuring(false)
        picking = on
        if (!on) hideBox()
        call("pick", [on], r => { if (on && r !== true) picking = false })
        // (The pointer is on its way to the page, and Escape there ends it.)
        if (on) wt.focusPage()
    }
    function picked(node) {
        picking = false
        hideBox()
        if (node > 0) reveal(node)
    }
    // Shows a node in the element tree.
    function reveal(node) {
        bar.currentIndex = 1
        elements.reveal(node)
    }
    // "Inspect Element" of the page's menu: the element that was clicked, which the
    // tab had the script note before the tools came (WebTab.inspectElement).
    function inspectMarked() {
        bar.currentIndex = 1
        call("marked", [], node => { if (node > 0) elements.reveal(node) })
    }
    // A script's place (a console line's): its file in Sources, at that line.
    function openSource(url, line) {
        bar.currentIndex = 4
        sources.openAt(url, line)
    }
    // A node shown as a value in the console.
    function logNode(node) {
        bar.currentIndex = 0
        call("nodeValue", [node], d => { if (d) con.addValue(d) })
    }
    // The keyboard, when the tools are shown or asked for again.
    function takeFocus() {
        forceActiveFocus()
        stack.children[bar.currentIndex].takeFocus()
    }

    Rectangle { anchors.fill: parent; color: Kirigami.Theme.backgroundColor }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        // One bar for all of it: the element picker, the tools' parts, and at the right
        // where the tools are docked and the button that closes them (which Chromium's
        // tools have in a bar of the tab's, WebTab.qml).
        QQC2.ToolBar {
            id: bar
            Layout.fillWidth: true
            position: QQC2.ToolBar.Header
            // Which part is shown.
            property int currentIndex: 0
            readonly property var parts: [
                {text: "Console", icon: "utilities-terminal"},
                {text: "Elements", icon: "format-text-code"},
                {text: "Network", icon: "network-wired"},
                {text: "Storage", icon: "server-database"},
                {text: "Sources", icon: "code-context"},
                {text: "Performance", icon: "office-chart-line"},
            ]
            // The parts have their names beside their icons while there is room for
            // that (2). Docked at the side there mostly is not: then the part that is
            // shown has its name and the others their icons alone (1), and where even
            // that does not fit, icons alone (0).
            readonly property real taken: picker.implicitWidth + guidesButton.implicitWidth + measureButton.implicitWidth + deviceButton.implicitWidth + places.implicitWidth + leftPadding + rightPadding
                                          + (parts.length + 5) * Kirigami.Units.smallSpacing + Kirigami.Units.largeSpacing
            readonly property real nameOfCurrent: namedParts.count > currentIndex && namedParts.itemAt(currentIndex)
                                                  ? namedParts.itemAt(currentIndex).implicitWidth : 0
            readonly property int names: width <= 0 || taken + named.implicitWidth <= width ? 2
                                         : taken + nameOfCurrent + (parts.length - 1) * picker.implicitWidth <= width ? 1 : 0
            // (What the parts' buttons come to with their names: never shown.)
            Row {
                id: named
                visible: false
                Repeater {
                    id: namedParts
                    model: bar.parts
                    delegate: KiteToolButton {
                        required property var modelData
                        icon.name: modelData.icon
                        text: modelData.text
                        display: QQC2.AbstractButton.TextBesideIcon
                    }
                }
            }
            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing
                KiteToolButton {
                    id: picker
                    icon.name: "edit-select"
                    text: "Choose an element in the page"
                    display: QQC2.AbstractButton.IconOnly
                    down: tools.picking
                    onClicked: tools.setPicking(!tools.picking)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                KiteToolButton {
                    id: guidesButton
                    icon.name: "tool-measure"
                    text: "Rulers and Layout Grids"
                    display: QQC2.AbstractButton.IconOnly
                    down: tools.guidesOn || guidesMenu.visible
                    onClicked: guidesMenu.popup(guidesButton, 0, guidesButton.height)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered && !guidesMenu.visible
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                KiteToolButton {
                    id: measureButton
                    icon.name: "snap-guideline"
                    text: "Measure: from the pointer to the edges around it; drag a box around something; click an element, then point at another for the space between them"
                    display: QQC2.AbstractButton.IconOnly
                    down: tools.measuring
                    onClicked: tools.setMeasuring(!tools.measuring)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                KiteToolButton {
                    id: deviceButton
                    icon.name: "smartphone"
                    text: "Device Sizes: show the page at a phone's, a tablet's or any size"
                    display: QQC2.AbstractButton.IconOnly
                    down: tools.wt.deviceMode
                    onClicked: tools.wt.deviceMode = !tools.wt.deviceMode
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                Kirigami.Separator { Layout.fillHeight: true; Layout.topMargin: Kirigami.Units.smallSpacing; Layout.bottomMargin: Kirigami.Units.smallSpacing }
                Repeater {
                    model: bar.parts
                    delegate: KiteToolButton {
                        required property var modelData
                        required property int index
                        icon.name: modelData.icon
                        text: modelData.text
                        readonly property bool current: bar.currentIndex === index
                        readonly property bool named: bar.names === 2 || (bar.names === 1 && current)
                        display: named ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
                        // The part that is shown is the button that is on. (A click
                        // chooses a part and cannot switch it off: what a click has done
                        // to `checked` is put right again.)
                        checkable: true
                        checked: current
                        onClicked: { bar.currentIndex = index; checked = Qt.binding(() => current) }
                        Accessible.role: Accessible.PageTab
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered && !named
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }
                Item { Layout.fillWidth: true }
                RowLayout {
                    id: places
                    spacing: Kirigami.Units.smallSpacing
                    Repeater {
                        model: [
                            {place: "right", text: "Dock to Right", icon: "view-split-left-right"},
                            {place: "bottom", text: "Dock to Bottom", icon: "view-split-top-bottom"},
                            {place: "window", text: "Open in a Window", icon: "window-new"},
                        ]
                        delegate: KiteToolButton {
                            required property var modelData
                            icon.name: modelData.icon
                            text: modelData.text
                            display: QQC2.AbstractButton.IconOnly
                            down: tools.wt.devToolsPlace === modelData.place
                            onClicked: tools.wt.setDevToolsPlace(modelData.place)
                            QQC2.ToolTip.text: text
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }
                    }
                    KiteToolButton {
                        icon.name: "window-close"
                        text: "Close Developer Tools"
                        display: QQC2.AbstractButton.IconOnly
                        // (In a window of their own, the window's close button does that.)
                        visible: tools.wt.devToolsPlace !== "window"
                        onClicked: tools.wt.closeDevTools()
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }
            }
        }
        StackLayout {
            id: stack
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: bar.currentIndex
            onCurrentIndexChanged: if (tools.activeFocus) Qt.callLater(tools.takeFocus)
            KwebDevConsole { id: con; dev: tools; shown: bar.currentIndex === 0 }
            KwebDevElements { id: elements; dev: tools; shown: bar.currentIndex === 1 }
            KwebDevNetwork { id: network; dev: tools; shown: bar.currentIndex === 2 }
            KwebDevStorage { id: storage; dev: tools; shown: bar.currentIndex === 3 }
            KwebDevSources { id: sources; dev: tools; shown: bar.currentIndex === 4 }
            KwebDevPerformance { id: performance; dev: tools; shown: bar.currentIndex === 5 }
        }
    }
}
