import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "devperf.js" as Perf

// The performance part of kweb's developer tools (KwebDevTools.qml): how much of the
// processor and of memory this tab takes, and how many pictures of it are painted a
// second, sampled once a second while the part is shown, with the last minute of each
// as a small graph.
//
// All pages of a site run in one process (or all pages in Kite's own, where the user has
// switched that off), so a tab's share of the processor is that of its script thread, which
// runs the page's scripts, its styling and its layout: the page's tools script tells its id
// (__kwebPerformance, the engine's) and Kite reads the thread's processor time from /proc
// (Browser.devStats). Pages of the same site in other tabs can share that thread and its
// JavaScript heap: the part says how many documents do. Not counted for the tab: its
// workers, decoded pictures, and the painting and styling helpers tabs share (they are in
// the figures of Kite in all).
FocusScope {
    id: perf

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { forceActiveFocus() }
    // The figures' tiles, for copying all of them.
    property var tiles: []
    KwebDevCopyMenu { id: figureCopy }
    // `one`: the figure the right button was on ("" for none).
    function figureMenu(one) {
        // (The background below a figure gets the same press after it: its menu stays.)
        if (one === "" && figureCopy.visible) return
        const items = []
        if (one !== "") items.push({text: "Copy Figure", icon: "edit-copy", copy: one})
        items.push({text: "Copy All Figures", icon: "edit-copy", copy: allFigures()})
        figureCopy.show(null, items)
    }
    // Every figure shown, a line each, as the part shows them.
    function allFigures() {
        const out = tiles.map(t => t.title + ": " + t.value)
        if (now) {
            out.push("Elements: " + Perf.count(now.nodes))
            out.push("Frames in it: " + Perf.count(now.iframes))
            out.push("Loaded: " + Perf.count(now.resources) + (now.resources === 1 ? " file, " : " files, ") + Perf.bytes(now.transferred) + " over the network")
            if (now.siteKb) out.push("Memory of its site's process: " + Perf.bytes(now.siteKb * 1024))
            out.push("Kite in all, processor: " + (rateNow ? Perf.percent(rateNow.kite) + " of one core (" + now.cores + " cores)" : "–"))
            out.push("Kite in all, memory: " + Perf.bytes(now.rssKb * 1024))
            if (now.processes) out.push("Kite in all, processes: " + processesText())
        }
        return out.join("\n")
    }

    function processesText() { return "Kite's own and " + now.processes + " for pages, one for each site" }

    // The last sample, the rates since the one before, and the history of each figure.
    property var last: null
    property var now: null
    property var rateNow: null
    property var cpuHistory: []
    property var heapHistory: []
    property var fpsHistory: []

    function reset() {
        last = null; now = null; rateNow = null
        cpuHistory = []; heapHistory = []; fpsHistory = []
    }
    function sampleOnce() {
        const p = dev.page
        if (!p) return
        dev.call("stats", [], page => {
            if (!page || !perf.dev.page) return
            let kite = null
            try { kite = JSON.parse(Browser.devStats(page.thread || 0)) } catch (e) { return }
            const s = Perf.sample(page, kite, perf.dev.page.framesShown())
            const r = Perf.rates(perf.now, s)
            perf.last = perf.now
            perf.now = s
            perf.rateNow = r
            if (r) {
                perf.cpuHistory = Perf.pushed(perf.cpuHistory, r.thread)
                perf.fpsHistory = Perf.pushed(perf.fpsHistory, r.fps)
            }
            perf.heapHistory = Perf.pushed(perf.heapHistory, s.page / (1024 * 1024))
        })
    }
    onShownChanged: if (shown) { reset(); sampleOnce() }
    Timer { interval: 1000; repeat: true; running: perf.shown && perf.visible; onTriggered: perf.sampleOnce() }
    Connections {
        target: perf.dev
        // (Another document: its figures start afresh.)
        function onGenerationChanged() { perf.reset(); if (perf.shown) perf.sampleOnce() }
    }

    // One figure: its name, its value, a line below, and its last minute as a line.
    component Tile: Rectangle {
        id: tile
        property string title
        property string value
        property string note
        property var history: []
        property real least: 1
        property string unit: ""
        property int decimals: 0
        Component.onCompleted: perf.tiles.push(tile)
        // (The right button: this figure, or all of them.)
        TapHandler { acceptedButtons: Qt.RightButton; onTapped: perf.figureMenu(tile.title + ": " + tile.value) }
        Layout.fillWidth: true
        // (The tiles of a row as tall as each other, their graphs at the bottom.)
        Layout.fillHeight: true
        Layout.preferredWidth: Kirigami.Units.gridUnit * 14
        implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
        radius: Kirigami.Units.cornerRadius
        color: Kirigami.Theme.alternateBackgroundColor
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.12)
        ColumnLayout {
            id: column
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing
            QQC2.Label { text: tile.title; color: Kirigami.Theme.disabledTextColor; Layout.fillWidth: true; elide: Text.ElideRight }
            QQC2.Label { text: tile.value; font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.8; font.weight: Font.DemiBold }
            QQC2.Label { text: tile.note; color: Kirigami.Theme.disabledTextColor; wrapMode: Text.Wrap; Layout.fillWidth: true; visible: text !== "" }
            Item { Layout.fillHeight: true }
            Item {
                id: graphBox
                visible: tile.history.length > 0
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 3.5
                readonly property real scaleMax: Perf.scaleTop(tile.history, tile.least)
                // Which sample the pointer is over (-1: none).
                property int hoverIndex: -1
                Canvas {
                    id: graph
                    anchors.fill: parent
                    anchors.topMargin: scaleLabel.height
                    readonly property color lineColor: Kirigami.Theme.highlightColor
                    readonly property color gridColor: Qt.alpha(Kirigami.Theme.textColor, 0.1)
                    onPaint: {
                        const g = getContext("2d")
                        g.reset()
                        const list = tile.history, w = width, h = height, top = graphBox.scaleMax
                        // The baseline and the scale's top, faint.
                        g.strokeStyle = gridColor; g.lineWidth = 1
                        g.beginPath(); g.moveTo(0, h - 0.5); g.lineTo(w, h - 0.5); g.moveTo(0, 0.5); g.lineTo(w, 0.5); g.stroke()
                        // The line, of what was known: a gap where a sample had no value.
                        const x = i => w - (list.length - 1 - i) * (w / (Perf.KEPT - 1))
                        const y = v => h - 1 - (h - 2) * Math.min(1, v / top)
                        g.strokeStyle = lineColor; g.lineWidth = 2; g.lineJoin = "round"; g.lineCap = "round"
                        g.beginPath()
                        let drawing = false
                        for (let i = 0; i < list.length; i++) {
                            if (list[i] === null || list[i] === undefined) { drawing = false; continue }
                            if (drawing) g.lineTo(x(i), y(list[i])); else g.moveTo(x(i), y(list[i]))
                            drawing = true
                        }
                        g.stroke()
                        // The sample under the pointer.
                        const i = graphBox.hoverIndex
                        if (i >= 0 && i < list.length && list[i] !== null) {
                            g.strokeStyle = gridColor; g.lineWidth = 1
                            g.beginPath(); g.moveTo(x(i), 0); g.lineTo(x(i), h); g.stroke()
                            g.fillStyle = lineColor
                            g.beginPath(); g.arc(x(i), y(list[i]), 4, 0, 2 * Math.PI); g.fill()
                        }
                    }
                    Connections {
                        target: tile
                        function onHistoryChanged() { graph.requestPaint() }
                    }
                }
                // The scale's top, at the right.
                QQC2.Label {
                    id: scaleLabel
                    anchors.right: parent.right; anchors.top: parent.top
                    text: graphBox.scaleMax + tile.unit
                    font.pointSize: Kirigami.Theme.smallFont.pointSize
                    color: Kirigami.Theme.disabledTextColor
                }
                MouseArea {
                    anchors.fill: parent
                    hoverEnabled: true
                    onPositionChanged: mouse => {
                        const n = tile.history.length, step = width / (Perf.KEPT - 1)
                        const i = n - 1 - Math.round((width - mouse.x) / step)
                        graphBox.hoverIndex = i >= 0 && i < n ? i : -1
                        graph.requestPaint()
                    }
                    onExited: { graphBox.hoverIndex = -1; graph.requestPaint() }
                }
                QQC2.ToolTip {
                    visible: graphBox.hoverIndex >= 0
                    readonly property var v: graphBox.hoverIndex >= 0 ? tile.history[graphBox.hoverIndex] : null
                    text: (v === null || v === undefined ? "–" : Number(v).toFixed(tile.decimals) + tile.unit) + ", "
                          + (tile.history.length - 1 - graphBox.hoverIndex) + " s ago"
                }
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
        TapHandler { acceptedButtons: Qt.RightButton; onTapped: perf.figureMenu("") }
    }
    QQC2.ScrollView {
        id: scroller
        anchors.fill: parent
        contentWidth: availableWidth
        ColumnLayout {
            width: scroller.availableWidth
            spacing: Kirigami.Units.largeSpacing
            Item { Layout.preferredHeight: 1 }
            Kirigami.PlaceholderMessage {
                Layout.fillWidth: true
                visible: !perf.now
                text: "Measuring…"
                explanation: "The figures come once a second while this part is shown."
            }
            GridLayout {
                visible: !!perf.now
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                columns: Math.max(1, Math.floor(width / (Kirigami.Units.gridUnit * 15)))
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: Kirigami.Units.largeSpacing

                Tile {
                    title: "Processor, this tab"
                    value: perf.rateNow ? Perf.percent(perf.rateNow.thread) : "–"
                    note: "Its script thread (scripts, styles, layout), in per cent of one core"
                    history: perf.cpuHistory
                    least: 10
                    unit: " %"
                    decimals: 1
                }
                Tile {
                    title: "JavaScript memory, this page"
                    value: perf.now ? Perf.bytes(perf.now.page) : "–"
                    note: !perf.now ? ""
                          : perf.now.documents > 1
                          ? "Its own objects, their contents and compiled code; " + Perf.bytes(perf.now.heap) + " for the "
                            + perf.now.documents + " documents on its script thread (pages of the site and their frames)"
                          : "Its own objects, their contents and compiled code; " + Perf.bytes(perf.now.heap) + " on its script thread"
                    history: perf.heapHistory
                    least: 10
                    unit: " MB"
                    decimals: 1
                }
                Tile {
                    title: "Frames per second"
                    value: perf.rateNow && perf.rateNow.fps !== null ? String(Math.round(perf.rateNow.fps)) : "–"
                    note: "Pictures of the page painted; none while nothing in it changes"
                    history: perf.fpsHistory
                    least: 60
                    unit: ""
                    decimals: 0
                }
            }
            Kirigami.FormLayout {
                visible: !!perf.now
                Layout.fillWidth: true
                Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "This page" }
                QQC2.Label {
                    Kirigami.FormData.label: "Elements:"
                    text: perf.now ? Perf.count(perf.now.nodes) : ""
                }
                QQC2.Label {
                    Kirigami.FormData.label: "Frames in it:"
                    text: perf.now ? Perf.count(perf.now.iframes) : ""
                }
                QQC2.Label {
                    Kirigami.FormData.label: "Loaded:"
                    text: perf.now ? Perf.count(perf.now.resources) + (perf.now.resources === 1 ? " file, " : " files, ") + Perf.bytes(perf.now.transferred) + " over the network" : ""
                }
                QQC2.Label {
                    // (Only where the site has a process of its own.)
                    visible: !!perf.now && perf.now.siteKb > 0
                    Kirigami.FormData.label: "Its site's process:"
                    text: perf.now ? Perf.bytes(perf.now.siteKb * 1024) + " of memory, all of the site's pages" : ""
                }
                Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "Kite in all" }
                QQC2.Label {
                    Kirigami.FormData.label: "Processor:"
                    text: perf.rateNow ? Perf.percent(perf.rateNow.kite) + " of one core (" + (perf.now ? perf.now.cores : 1) + " cores)" : "–"
                }
                QQC2.Label {
                    Kirigami.FormData.label: "Memory:"
                    text: perf.now ? Perf.bytes(perf.now.rssKb * 1024) : ""
                }
                QQC2.Label {
                    visible: !!perf.now && perf.now.processes > 0
                    Kirigami.FormData.label: "Processes:"
                    text: perf.now ? perf.processesText() : ""
                }
                QQC2.Label {
                    Kirigami.FormData.label: ""
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 26
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.disabledTextColor
                    text: "All tabs, the window, and what pages share: painting, decoded pictures, workers."
                }
            }
            Item { Layout.preferredHeight: Kirigami.Units.largeSpacing }
        }
    }
}
