import QtQuick
import org.kde.kirigami as Kirigami
import "designgrid.js" as Grid

// Rulers and layout grids over a page, for checking a layout (kweb's developer tools,
// KwebDevTools.qml): rulers along the top and the left in the page's CSS pixels, a
// column grid (Bootstrap's, Material Design's, the 960 Grid's, or one's own), a square
// grid and baseline rows. Drawn by the tools on top of the page's picture: the page has
// no part in it and can't tell, and the pointer goes through to the page.
//
// And guides: lines to measure against, dragged out of a ruler (down from the top one
// for a line across, right from the left one for an upright line), dragged again to
// move them, and back onto the ruler to take them away. They are at places of the
// page, so they scroll with it, and come to rest on whole pixels, or on a line of a
// grid that is shown when one is near. (The rulers and a narrow strip along each guide
// take the pointer for that; everything else goes through to the page.)
//
// Made as a child of the page's view (KwebPage), whose zoom and scroll position it
// follows: the rulers and the square grid go with the page as it scrolls, the columns
// stay where the page's width puts them.
Item {
    id: guides

    // The tools' font for numbers.
    property string mono: "monospace"
    property bool rulers: false
    // "off" or one of designgrid.js's presets, and the custom one's numbers.
    property string columns: "off"
    property string customColumns: "12 24 24 0"
    // The square grid's and the baseline rows' size, 0 for none.
    property int square: 0
    property int baselineRows: 0
    property color ink: "#ff00c8"
    // The guides: the y of each line across, the x of each upright one (the page's
    // pixels). Kept by the tools, which hear of a change by `edited`.
    property var guidesAcross: []
    property var guidesUpright: []
    signal edited(var across, var upright)
    // (Cyan, as design tools have them; magenta where the grids are cyan.)
    readonly property color guideInk: Math.abs(ink.r - 0) < 0.1 && ink.b > 0.9 ? "#ff00c8" : "#00c8ff"
    // The guide being dragged: {upright, from: its place in its list (-1: a new one),
    // value: where it is in the page, pos: where in the view}.
    property var dragged: null
    function dragTo(upright, from, pos) {
        const raw = pos / zoom + (upright ? sx : sy)
        dragged = {upright: upright, from: from, pos: pos, value: Grid.snap(raw, upright, 5 / zoom, square, baselineRows, grid)}
    }
    // Let go: on a ruler (or off the view) it is taken away, else it stays there.
    function drop() {
        const d = dragged
        dragged = null
        if (!d) return
        const gone = d.pos < Math.max(thick, 1) || d.pos > (d.upright ? width : height)
        const next = Grid.withGuide(d.upright ? guidesUpright : guidesAcross, d.from, gone ? null : d.value)
        edited(d.upright ? guidesAcross : next, d.upright ? next : guidesUpright)
    }

    anchors.fill: parent
    clip: true
    z: 99

    readonly property real zoom: parent && parent.zoomFactor > 0 ? parent.zoomFactor : 1
    readonly property var scrolled: parent && parent.scrolled ? parent.scrolled : null
    readonly property real sx: scrolled ? scrolled.x : 0
    readonly property real sy: scrolled ? scrolled.y : 0
    // The page's width in its own pixels, and its column grid.
    readonly property real pageWidth: width / zoom
    readonly property var grid: columns === "off" ? null : Grid.columns(columns, pageWidth, customColumns)
    readonly property real thick: rulers ? Math.round(Kirigami.Units.gridUnit * 1.1) : 0
    // Where the pointer is, in the page's pixels (-1: not over the page).
    readonly property real px: hover.hovered ? Math.round(hover.point.position.x / zoom + sx) : -1
    readonly property real py: hover.hovered ? Math.round(hover.point.position.y / zoom + sy) : -1

    function repaint() { lines.requestPaint(); topRuler.requestPaint(); leftRuler.requestPaint() }
    onZoomChanged: repaint()
    onSxChanged: repaint()
    onSyChanged: repaint()
    onWidthChanged: repaint()
    onHeightChanged: repaint()
    onRulersChanged: repaint()
    onGridChanged: repaint()
    onSquareChanged: repaint()
    onBaselineRowsChanged: repaint()
    onInkChanged: repaint()

    // (Sees where the pointer is without taking it from the page.)
    HoverHandler { id: hover; blocking: false }

    // The grids.
    Canvas {
        id: lines
        anchors.fill: parent
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            const z = guides.zoom, w = width, h = height
            const ink = guides.ink
            const tint = a => Qt.rgba(ink.r, ink.g, ink.b, a)
            // A line a pixel wide at a place, sharp.
            const vline = x => { const p = Math.round(x) + 0.5; ctx.moveTo(p, 0); ctx.lineTo(p, h) }
            const hline = y => { const p = Math.round(y) + 0.5; ctx.moveTo(0, p); ctx.lineTo(w, p) }
            ctx.lineWidth = 1
            // The square grid: its lines at the page's multiples of its size, every
            // few of them stronger. (Left out where they would be a blur.)
            const s = guides.square
            if (s > 0 && s * z >= 3) {
                const major = Grid.majorEvery(s)
                for (const strong of [false, true]) {
                    ctx.beginPath()
                    for (let i = Math.floor(guides.sx / s); (i * s - guides.sx) * z <= w; i++) if ((i % major === 0) === strong) vline((i * s - guides.sx) * z)
                    for (let i = Math.floor(guides.sy / s); (i * s - guides.sy) * z <= h; i++) if ((i % major === 0) === strong) hline((i * s - guides.sy) * z)
                    ctx.strokeStyle = tint(strong ? 0.42 : 0.16)
                    ctx.stroke()
                }
            }
            // Baseline rows.
            const b = guides.baselineRows
            if (b > 0 && b * z >= 3) {
                ctx.beginPath()
                for (let i = Math.floor(guides.sy / b); (i * b - guides.sy) * z <= h; i++) hline((i * b - guides.sy) * z)
                ctx.strokeStyle = Qt.rgba(0, 0.6, 0.9, 0.3)
                ctx.stroke()
            }
            // The columns: each one tinted, with a line at each of its sides.
            const g = guides.grid
            if (g) {
                ctx.fillStyle = tint(0.1)
                ctx.beginPath()
                for (let i = 0; i < g.count; i++) {
                    const x0 = (g.left + i * (g.width + g.gutter) - guides.sx) * z, x1 = x0 + g.width * z
                    if (x1 < 0 || x0 > w) continue
                    ctx.fillRect(Math.round(x0), 0, Math.round(x1) - Math.round(x0), h)
                    vline(x0)
                    vline(x1 - 1)
                }
                ctx.strokeStyle = tint(0.45)
                ctx.stroke()
            }
        }
    }

    // The ruler along the top: a number at every step, short lines between.
    Canvas {
        id: topRuler
        visible: guides.rulers
        x: guides.thick
        width: guides.width - x
        height: guides.thick
        onPaint: guides.paintRuler(getContext("2d"), width, height, guides.sx + x / guides.zoom, false)
    }
    Canvas {
        id: leftRuler
        visible: guides.rulers
        y: guides.thick
        width: guides.thick
        height: guides.height - y
        onPaint: guides.paintRuler(getContext("2d"), height, width, guides.sy + y / guides.zoom, true)
    }
    // A ruler `length` long and `thick` wide whose start is at `from` of the page, the
    // one at the left turned on its side.
    function paintRuler(ctx, length, thick, from, upright) {
        ctx.reset()
        if (!rulers) return
        const z = zoom
        const text = Kirigami.Theme.textColor
        const steps = Grid.rulerSteps(z)
        if (upright) { ctx.translate(thick, 0); ctx.rotate(Math.PI / 2) }
        // (Drawn as if along the top, then turned: `length` across, `thick` down.)
        ctx.fillStyle = Qt.alpha(Kirigami.Theme.backgroundColor, 0.88)
        ctx.fillRect(0, 0, length, thick)
        ctx.strokeStyle = Qt.alpha(text, 0.55)
        ctx.lineWidth = 1
        ctx.beginPath()
        ctx.moveTo(0, upright ? 0.5 : thick - 0.5)
        ctx.lineTo(length, upright ? 0.5 : thick - 0.5)
        const edge = upright ? 0 : thick
        const toward = upright ? 1 : -1
        for (let i = Math.floor(from / steps.tick); ; i++) {
            const v = i * steps.tick
            const at = (v - from) * z
            if (at > length) break
            if (at < 0) continue
            const whole = v % steps.label === 0, half = v % (steps.label / 2) === 0
            const p = Math.round(at) + 0.5
            ctx.moveTo(p, edge)
            ctx.lineTo(p, edge + toward * thick * (whole ? 1 : half ? 0.5 : 0.28))
        }
        ctx.stroke()
        ctx.fillStyle = Qt.alpha(text, 0.9)
        ctx.font = Math.max(8, Math.round(thick * 0.5)) + "px " + mono
        ctx.textBaseline = "top"
        for (let i = Math.floor(from / steps.label); ; i++) {
            const v = i * steps.label
            const at = (v - from) * z
            if (at > length) break
            if (at < -60) continue
            // (The number beside its line; on its side for the ruler at the left.)
            if (upright) ctx.fillText(String(v), Math.round(at) + 3, thick * 0.42)
            else ctx.fillText(String(v), Math.round(at) + 3, 1)
        }
    }
    // The corner the rulers share.
    Rectangle {
        visible: guides.rulers
        width: guides.thick
        height: guides.thick
        color: Qt.alpha(Kirigami.Theme.backgroundColor, 0.88)
        Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Qt.alpha(Kirigami.Theme.textColor, 0.55) }
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Qt.alpha(Kirigami.Theme.textColor, 0.55) }
    }
    // Where the pointer is, on each ruler.
    Rectangle {
        visible: guides.rulers && hover.hovered && hover.point.position.x >= guides.thick
        x: Math.round(hover.point.position.x)
        width: 1
        height: guides.thick
        color: Kirigami.Theme.highlightColor
    }
    Rectangle {
        visible: guides.rulers && hover.hovered && hover.point.position.y >= guides.thick
        y: Math.round(hover.point.position.y)
        width: guides.thick
        height: 1
        color: Kirigami.Theme.highlightColor
    }

    // ---- guides ----
    // A guide: its line, its place in numbers, and the strip it is dragged by.
    component Guide: Item {
        id: guide
        property bool upright: false
        // Its place in its list (-1: one being pulled out of a ruler) and in the page.
        property int from: -1
        property real at: 0
        readonly property bool moving: !!guides.dragged && guides.dragged.upright === upright && guides.dragged.from === from
        readonly property real value: moving ? guides.dragged.value : at
        readonly property real pos: Math.round((value - (upright ? guides.sx : guides.sy)) * guides.zoom)
        x: upright ? pos : 0
        y: upright ? 0 : pos
        width: upright ? 1 : guides.width
        height: upright ? guides.height : 1
        Rectangle { anchors.fill: parent; color: guides.guideInk }
        Rectangle {
            x: guide.upright ? 3 : guides.thick + 3
            y: guide.upright ? guides.thick + 3 : -height - 2
            width: place.implicitWidth + 6
            height: place.implicitHeight + 2
            radius: 2
            color: guides.guideInk
            opacity: guide.moving ? 1 : 0.85
            Text {
                id: place
                anchors.centerIn: parent
                font.family: guides.mono
                font.pointSize: Kirigami.Theme.smallFont.pointSize
                color: "black"
                textFormat: Text.PlainText
                text: (guide.upright ? "x " : "y ") + String(Math.round(guide.value * 100) / 100)
            }
        }
        MouseArea {
            enabled: guide.from >= 0
            x: guide.upright ? -3 : guides.thick
            y: guide.upright ? guides.thick : -3
            width: guide.upright ? 7 : guide.width - x
            height: guide.upright ? guide.height - y : 7
            cursorShape: guide.upright ? Qt.SplitHCursor : Qt.SplitVCursor
            preventStealing: true
            // (Moved once the pointer has gone a little way: a click leaves it where it is.)
            property real pressedAt: 0
            property bool pulled: false
            function where(mouse) { const p = mapToItem(guides, mouse.x, mouse.y); return guide.upright ? p.x : p.y }
            onPressed: mouse => { pressedAt = where(mouse); pulled = false }
            onPositionChanged: mouse => {
                if (!pressed) return
                const at = where(mouse)
                if (!pulled && Math.abs(at - pressedAt) < 3) return
                pulled = true
                guides.dragTo(guide.upright, guide.from, at)
            }
            onReleased: { if (pulled) guides.drop(); pulled = false }
            onCanceled: { guides.dragged = null; pulled = false }
        }
    }
    Repeater {
        model: guides.guidesAcross
        delegate: Guide { required property real modelData; required property int index; upright: false; from: index; at: modelData }
    }
    Repeater {
        model: guides.guidesUpright
        delegate: Guide { required property real modelData; required property int index; upright: true; from: index; at: modelData }
    }
    // The one being pulled out of a ruler.
    Guide {
        visible: !!guides.dragged && guides.dragged.from === -1
        upright: !!guides.dragged && guides.dragged.upright
        from: -1
    }
    // The rulers, to pull guides out of: down from the top one, right from the left one.
    MouseArea {
        visible: guides.rulers
        x: guides.thick
        width: guides.width - x
        height: guides.thick
        cursorShape: Qt.SplitVCursor
        preventStealing: true
        onPressed: mouse => guides.dragTo(false, -1, mouse.y)
        onPositionChanged: mouse => { if (pressed) guides.dragTo(false, -1, mouse.y) }
        onReleased: guides.drop()
        onCanceled: guides.dragged = null
    }
    MouseArea {
        visible: guides.rulers
        y: guides.thick
        width: guides.thick
        height: guides.height - y
        cursorShape: Qt.SplitHCursor
        preventStealing: true
        onPressed: mouse => guides.dragTo(true, -1, mouse.x)
        onPositionChanged: mouse => { if (pressed) guides.dragTo(true, -1, mouse.x) }
        onReleased: guides.drop()
        onCanceled: guides.dragged = null
    }

    // What is drawn, and where the pointer is: at the bottom, out of the way.
    Rectangle {
        id: says
        readonly property string where: guides.px >= 0 ? "x " + guides.px + "  y " + guides.py : ""
        readonly property string what: [guides.grid ? Grid.describe(guides.grid) : guides.columns !== "off" ? "The page is too narrow for the columns" : "",
                                        guides.square > 0 ? "grid " + guides.square : "",
                                        guides.baselineRows > 0 ? "baseline " + guides.baselineRows : ""].filter(t => t !== "").join("  ·  ")
        visible: label.text !== ""
        x: guides.thick + Kirigami.Units.smallSpacing
        y: guides.height - height - Kirigami.Units.smallSpacing
        width: label.implicitWidth + Kirigami.Units.smallSpacing * 2
        height: label.implicitHeight + Kirigami.Units.smallSpacing
        radius: 3
        color: Qt.alpha(Kirigami.Theme.backgroundColor, 0.9)
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.3)
        Text {
            id: label
            anchors.centerIn: parent
            font.family: guides.mono
            font.pointSize: Kirigami.Theme.smallFont.pointSize
            color: Kirigami.Theme.textColor
            textFormat: Text.PlainText
            text: [says.where, says.what].filter(t => t !== "").join("   ")
        }
    }
}
