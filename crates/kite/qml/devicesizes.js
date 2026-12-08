.pragma library
// The device sizes of kweb's developer tools (KwebDevDeviceBar.qml, WebTab.qml): the
// devices to choose from, and how a page of a device's size is fitted into the tab.
// Sizes are the page's CSS pixels (a device's viewport, upright), `dpr` its device
// pixels to one of them. Tested with node: devicesizes.test.js. (Qt's JavaScript has
// no String.trimEnd, trimStart, replaceAll or at.)

var DEVICES = [
    {name: "iPhone SE", w: 375, h: 667, dpr: 2, kind: "phone"},
    {name: "iPhone 15", w: 393, h: 852, dpr: 3, kind: "phone"},
    {name: "iPhone 15 Pro Max", w: 430, h: 932, dpr: 3, kind: "phone"},
    {name: "Pixel 8", w: 412, h: 915, dpr: 2.625, kind: "phone"},
    {name: "Galaxy S24", w: 360, h: 780, dpr: 3, kind: "phone"},
    {name: "iPad Mini", w: 768, h: 1024, dpr: 2, kind: "tablet"},
    {name: "iPad Air", w: 820, h: 1180, dpr: 2, kind: "tablet"},
    {name: "iPad Pro 12.9″", w: 1024, h: 1366, dpr: 2, kind: "tablet"},
    {name: "Laptop", w: 1366, h: 768, dpr: 1, kind: "computer"},
    {name: "Laptop, HiDPI", w: 1440, h: 900, dpr: 2, kind: "computer"},
    {name: "Desktop 1080p", w: 1920, h: 1080, dpr: 1, kind: "computer"},
]
var RATIOS = [1, 1.5, 2, 2.625, 3]
var LEAST = 200
var MOST = 4000

function clampSide(v) { return isFinite(v) ? Math.max(LEAST, Math.min(MOST, Math.round(v))) : LEAST }
function clampRatio(v) { return isFinite(v) && v > 0 ? Math.max(0.5, Math.min(4, Math.round(v * 1000) / 1000)) : 1 }

// A size from its setting, "width height ratio" (the last one used): {w, h, dpr}.
function parse(text) {
    const n = String(text || "").split(/[\s,x×]+/).filter(p => p !== "").map(Number)
    if (n.length < 2 || !isFinite(n[0]) || !isFinite(n[1])) return {w: 375, h: 667, dpr: 2}
    return {w: clampSide(n[0]), h: clampSide(n[1]), dpr: clampRatio(n[2])}
}
function format(size) { return clampSide(size.w) + " " + clampSide(size.h) + " " + clampRatio(size.dpr) }

// The device a size is, upright or on its side: its place in DEVICES, -1 for none
// (a size of one's own).
function deviceOf(size) {
    for (let i = 0; i < DEVICES.length; i++) {
        const d = DEVICES[i]
        if (Math.abs(d.dpr - size.dpr) > 0.001) continue
        if ((d.w === size.w && d.h === size.h) || (d.w === size.h && d.h === size.w)) return i
    }
    return -1
}
// What a size is called: its device's name (and that it is on its side), or "Responsive".
function nameOf(size) {
    const i = deviceOf(size)
    if (i < 0) return "Responsive"
    const d = DEVICES[i]
    return d.name + (d.w !== d.h && d.w === size.h && d.w !== size.w ? ", turned" : "")
}
function turned(size) { return {w: size.h, h: size.w, dpr: size.dpr} }

// How a page of a size is shown in the room there is: {scale: 1 or less, so that all
// of it fits with `margin` around; x, y: where its top left corner goes; w, h: how
// large it is shown}.
function fit(size, roomW, roomH, margin) {
    const m = margin || 0
    const scale = Math.max(0.05, Math.min(1, (roomW - 2 * m) / size.w, (roomH - 2 * m) / size.h))
    const w = size.w * scale, h = size.h * scale
    return {scale: scale, w: w, h: h, x: Math.round(Math.max(m, (roomW - w) / 2)), y: Math.round(Math.max(m, (roomH - h) / 2))}
}

// The page's size after an edge of it was dragged by so much on the screen (`dx` to
// the right, `dy` down; it is shown at `scale` and stays centred, so its width grows by
// twice what the edge moved).
function dragged(size, dx, dy, scale) {
    const s = scale > 0 ? scale : 1
    return {w: clampSide(size.w + 2 * dx / s), h: clampSide(size.h + dy / s), dpr: size.dpr}
}
