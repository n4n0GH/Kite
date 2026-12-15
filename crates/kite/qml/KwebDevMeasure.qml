import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.kite

// Measuring over a page (kweb's developer tools, KwebDevTools.qml), as PixelSnap does
// on a Mac: what is measured is what is drawn, in the page's CSS pixels.
//
// - Pointing: lines from the pointer to where the colour around it ends, left and
//   right, up and down, and how far apart those edges are (width × height).
// - Dragging: a box, which when let go shrinks to what is drawn inside it (its
//   background left out), with its size.
// - Clicking an element, then pointing at another: how far apart they are (the gaps
//   between their boxes; where one is in the other, from edge to edge).
// Escape takes away what is shown, and then ends measuring; so does the right button.
//
// The edges are found in a picture of the page taken when measuring starts and again
// after a scroll (PixelEdges, cpp/pixeledges.h). While measuring, the pointer is the
// tool's: the page sees no hovering and no clicks.
Item {
    id: measure

    required property var dev
    property string mono: "monospace"
    property color ink: "#ff2d55"
    readonly property color elementInk: "#0a84ff"
    signal done()

    anchors.fill: parent
    z: 100
    focus: true

    readonly property real zoom: parent && parent.zoomFactor > 0 ? parent.zoomFactor : 1
    readonly property var scrolled: parent && parent.scrolled ? parent.scrolled : null
    readonly property real sx: scrolled ? scrolled.x : 0
    readonly property real sy: scrolled ? scrolled.y : 0
    // How different a colour must be to make an edge (of 255, in any channel).
    readonly property int tolerance: 10

    // What is shown (the view's pixels; elements' boxes in the page's window, CSS px).
    property var ray: null          // {x, y, left, right, top, bottom}
    property point pointer: Qt.point(-1, -1)
    property var dragFrom: null     // {x, y}
    property var drawn: null        // {x, y, w, h}: the box drawn (snapped once let go)
    property bool snapped: false
    property var first: null        // the element clicked: its box
    property var second: null       // the element pointed at after it
    property bool shooting: false

    PixelEdges { id: edges }

    // ---- the picture ----
    function shoot() {
        if (!parent || width <= 0 || height <= 0) return
        shooting = true
        parent.grabToImage(r => {
            edges.take(r.image, measure.width, measure.height)
            measure.shooting = false
            if (measure.pointer.x >= 0) measure.pointAt(measure.pointer.x, measure.pointer.y)
        })
    }
    Timer { id: reshoot; interval: 250; onTriggered: measure.shoot() }
    // (Scrolled or resized: what was measured has moved.)
    function moved() {
        edges.clear()
        ray = null
        drawn = null
        second = null
        reshoot.restart()
        if (first) dev.call("box", [first.id], b => { if (b && measure.first) { b.id = measure.first.id; measure.first = b } else measure.first = null })
    }
    onSxChanged: moved()
    onSyChanged: moved()
    onZoomChanged: moved()
    onWidthChanged: moved()
    onHeightChanged: moved()
    Component.onCompleted: { forceActiveFocus(); shoot() }

    // ---- the pointer ----
    property bool asking: false
    property var askNext: null
    function pointAt(x, y) {
        pointer = Qt.point(x, y)
        if (first) {
            // (One question at a time: the last place asked for comes next.)
            if (asking) { askNext = {x: x, y: y}; return }
            asking = true
            dev.call("boxAt", [x / zoom, y / zoom], b => {
                asking = false
                measure.second = b && measure.first && b.id !== measure.first.id ? b : null
                const n = measure.askNext
                measure.askNext = null
                if (n) measure.pointAt(n.x, n.y)
            })
            return
        }
        const r = edges.ready ? edges.rays(x, y, tolerance) : null
        ray = r && r.left !== undefined ? Object.assign({x: x, y: y}, r) : null
    }
    function clicked(x, y) {
        dev.call("boxAt", [x / zoom, y / zoom], b => {
            measure.drawn = null
            measure.second = null
            measure.first = b && !(measure.first && measure.first.id === b.id) ? b : null
            if (!measure.first) measure.pointAt(x, y)
        })
    }
    // Escape: what is shown goes; with nothing shown, measuring ends.
    function back() {
        if (drawn || first) { drawn = null; first = null; second = null; pointAt(pointer.x, pointer.y); return }
        done()
    }
    Keys.onEscapePressed: back()

    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        cursorShape: Qt.CrossCursor
        onPressed: m => {
            measure.forceActiveFocus()
            if (m.button === Qt.RightButton) { measure.done(); return }
            measure.dragFrom = {x: m.x, y: m.y}
        }
        onPositionChanged: m => {
            if (measure.dragFrom && pressed) {
                const f = measure.dragFrom
                if (Math.abs(m.x - f.x) + Math.abs(m.y - f.y) < 4 && !measure.drawn) return
                measure.snapped = false
                measure.first = null
                measure.second = null
                measure.ray = null
                measure.drawn = {x: Math.min(f.x, m.x), y: Math.min(f.y, m.y), w: Math.abs(m.x - f.x), h: Math.abs(m.y - f.y)}
                measure.pointer = Qt.point(m.x, m.y)
                return
            }
            measure.pointAt(m.x, m.y)
        }
        onReleased: m => {
            const f = measure.dragFrom
            measure.dragFrom = null
            if (!f) return
            if (Math.abs(m.x - f.x) + Math.abs(m.y - f.y) < 4) { measure.clicked(m.x, m.y); return }
            const d = measure.drawn
            if (!d) return
            const s = edges.ready ? edges.snap(Qt.rect(d.x, d.y, d.w, d.h), measure.tolerance) : Qt.rect(d.x, d.y, d.w, d.h)
            measure.drawn = {x: s.x, y: s.y, w: s.width, h: s.height}
            measure.snapped = edges.ready
        }
        // (The press taken away, as by a window coming up: no box.)
        onCanceled: { if (measure.dragFrom && !measure.snapped) measure.drawn = null; measure.dragFrom = null }
        onExited: { measure.ray = null; measure.second = null; measure.pointer = Qt.point(-1, -1) }
    }

    // ---- the drawing ----
    // A length in the page's CSS pixels, as the tools write them.
    function css(v) { return String(Math.round(v / zoom * 100) / 100) }
    // From an element's box (the page's window, CSS px) to the view.
    function view(b) { return b ? {x: b.x * zoom, y: b.y * zoom, w: b.w * zoom, h: b.h * zoom} : null }
    // The lines between two boxes (the view's): {x1, y1, x2, y2, len, dashed}.
    function gaps(a, b) {
        const aL = a.x, aR = a.x + a.w, aT = a.y, aB = a.y + a.h
        const bL = b.x, bR = b.x + b.w, bT = b.y, bB = b.y + b.h
        const out = []
        const h = bL >= aR ? [aR, bL] : aL >= bR ? [bR, aL] : null
        const v = bT >= aB ? [aB, bT] : aT >= bB ? [bB, aT] : null
        const overlapY = Math.min(aB, bB) > Math.max(aT, bT)
        const overlapX = Math.min(aR, bR) > Math.max(aL, bL)
        if (h) {
            const y = overlapY ? (Math.max(aT, bT) + Math.min(aB, bB)) / 2 : aT + a.h / 2
            out.push({x1: h[0], y1: y, x2: h[1], y2: y, len: h[1] - h[0]})
            // (Not level with the other box: a dashed line up or down to it.)
            if (!overlapY) {
                const end = h[1] === bL ? bL : bR
                out.push({x1: end, y1: y, x2: end, y2: y < bT ? bT : bB, dashed: true})
            }
        }
        if (v) {
            const x = overlapX ? (Math.max(aL, bL) + Math.min(aR, bR)) / 2 : aL + a.w / 2
            out.push({x1: x, y1: v[0], x2: x, y2: v[1], len: v[1] - v[0]})
            if (!overlapX) {
                const end = v[1] === bT ? bT : bB
                out.push({x1: x, y1: end, x2: x < bL ? bL : bR, y2: end, dashed: true})
            }
        }
        if (!h && !v) {
            // One in the other (or overlapping): from each edge to the other's.
            const cx = (Math.max(aL, bL) + Math.min(aR, bR)) / 2, cy = (Math.max(aT, bT) + Math.min(aB, bB)) / 2
            if (aL !== bL) out.push({x1: Math.min(aL, bL), y1: cy, x2: Math.max(aL, bL), y2: cy, len: Math.abs(aL - bL)})
            if (aR !== bR) out.push({x1: Math.min(aR, bR), y1: cy, x2: Math.max(aR, bR), y2: cy, len: Math.abs(aR - bR)})
            if (aT !== bT) out.push({x1: cx, y1: Math.min(aT, bT), x2: cx, y2: Math.max(aT, bT), len: Math.abs(aT - bT)})
            if (aB !== bB) out.push({x1: cx, y1: Math.min(aB, bB), x2: cx, y2: Math.max(aB, bB), len: Math.abs(aB - bB)})
        }
        return out
    }

    onRayChanged: sheet.requestPaint()
    onDrawnChanged: sheet.requestPaint()
    onFirstChanged: sheet.requestPaint()
    onSecondChanged: sheet.requestPaint()
    onShootingChanged: sheet.requestPaint()
    onInkChanged: sheet.requestPaint()

    Canvas {
        id: sheet
        anchors.fill: parent
        visible: !measure.shooting
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            const m = measure
            const font = "11px " + m.mono
            const crisp = v => Math.round(v) + 0.5
            // A label: a rounded pill with white text, kept inside the view.
            const label = (text, x, y) => {
                ctx.font = font
                const w = ctx.measureText(text).width + 10, h = 17
                const lx = Math.max(2, Math.min(width - w - 2, x - w / 2)), ly = Math.max(2, Math.min(height - h - 2, y - h / 2))
                ctx.fillStyle = m.ink
                ctx.beginPath()
                ctx.roundedRect(lx, ly, w, h, 4, 4)
                ctx.fill()
                ctx.fillStyle = "white"
                ctx.textBaseline = "middle"
                ctx.fillText(text, lx + 5, ly + h / 2 + 0.5)
            }
            // A measured line, with a short stroke across each end.
            const line = (x1, y1, x2, y2, colour, dashed) => {
                ctx.strokeStyle = colour
                ctx.lineWidth = 1
                ctx.setLineDash(dashed ? [3, 3] : [])
                ctx.beginPath()
                if (y1 === y2) {
                    ctx.moveTo(x1, crisp(y1)); ctx.lineTo(x2, crisp(y1))
                    if (!dashed) { ctx.moveTo(crisp(x1), y1 - 4); ctx.lineTo(crisp(x1), y1 + 4); ctx.moveTo(crisp(x2 - 1), y1 - 4); ctx.lineTo(crisp(x2 - 1), y1 + 4) }
                } else {
                    ctx.moveTo(crisp(x1), y1); ctx.lineTo(crisp(x1), y2)
                    if (!dashed) { ctx.moveTo(x1 - 4, crisp(y1)); ctx.lineTo(x1 + 4, crisp(y1)); ctx.moveTo(x1 - 4, crisp(y2 - 1)); ctx.lineTo(x1 + 4, crisp(y2 - 1)) }
                }
                ctx.stroke()
                ctx.setLineDash([])
            }
            const outline = (b, colour, fill, dashed) => {
                ctx.fillStyle = Qt.rgba(colour.r, colour.g, colour.b, fill)
                ctx.fillRect(b.x, b.y, b.w, b.h)
                ctx.strokeStyle = colour
                ctx.lineWidth = 1
                ctx.setLineDash(dashed ? [4, 3] : [])
                ctx.strokeRect(crisp(b.x), crisp(b.y), Math.max(0, Math.round(b.w) - 1), Math.max(0, Math.round(b.h) - 1))
                ctx.setLineDash([])
            }

            // Between two elements.
            if (m.first) {
                const a = m.view(m.first)
                outline(a, m.elementInk, 0.12, false)
                label(m.first.name + "  " + m.css(a.w) + " × " + m.css(a.h), a.x + a.w / 2, a.y - 12 < 2 ? a.y + a.h + 12 : a.y - 12)
                if (m.second) {
                    const b = m.view(m.second)
                    outline(b, m.elementInk, 0.06, true)
                    for (const g of m.gaps(a, b)) {
                        line(g.x1, g.y1, g.x2, g.y2, m.ink, !!g.dashed)
                        if (!g.dashed) label(m.css(g.len), (g.x1 + g.x2) / 2 + (g.y1 === g.y2 ? 0 : 18), (g.y1 + g.y2) / 2 - (g.y1 === g.y2 ? 12 : 0))
                    }
                }
                return
            }
            // A box drawn.
            if (m.drawn) {
                const d = m.drawn
                outline(d, m.ink, m.snapped ? 0.12 : 0.06, !m.snapped)
                label(m.css(d.w) + " × " + m.css(d.h), d.x + d.w / 2, d.y + d.h + 14 > height - 2 ? d.y - 14 : d.y + d.h + 14)
                return
            }
            // From the pointer to the edges around it.
            const r = m.ray
            if (r) {
                line(r.left, r.y, r.right, r.y, m.ink, false)
                line(r.x, r.top, r.x, r.bottom, m.ink, false)
                const text = m.css(r.right - r.left) + " × " + m.css(r.bottom - r.top)
                ctx.font = font
                const w = ctx.measureText(text).width + 10
                label(text, r.x + 14 + w / 2 > width ? r.x - 14 - w / 2 : r.x + 14 + w / 2, r.y + 20 > height ? r.y - 20 : r.y + 20)
            }
        }
    }
}
