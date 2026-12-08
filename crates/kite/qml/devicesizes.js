.pragma library
// The device sizes of kweb's developer tools (KwebDevDeviceBar.qml, WebTab.qml): the
// devices to choose from, and how a page of a device's size is fitted into the tab.
// Sizes are the page's CSS pixels (a device's viewport, upright), `dpr` its device
// pixels to one of them. Tested with node: devicesizes.test.js. (Qt's JavaScript has
// no String.trimEnd, trimStart, replaceAll or at.)

// (`ua`: whose user agent it sends, see userAgent(); `touch`: a touch screen.)
var DEVICES = [
    {name: "iPhone SE", w: 375, h: 667, dpr: 2, kind: "phone", ua: "iphone", touch: true},
    {name: "iPhone 15", w: 393, h: 852, dpr: 3, kind: "phone", ua: "iphone", touch: true},
    {name: "iPhone 15 Pro Max", w: 430, h: 932, dpr: 3, kind: "phone", ua: "iphone", touch: true},
    {name: "Pixel 8", w: 412, h: 915, dpr: 2.625, kind: "phone", ua: "android", touch: true},
    {name: "Galaxy S24", w: 360, h: 780, dpr: 3, kind: "phone", ua: "android", touch: true},
    {name: "iPad Mini", w: 768, h: 1024, dpr: 2, kind: "tablet", ua: "ipad", touch: true},
    {name: "iPad Air", w: 820, h: 1180, dpr: 2, kind: "tablet", ua: "ipad", touch: true},
    {name: "iPad Pro 12.9″", w: 1024, h: 1366, dpr: 2, kind: "tablet", ua: "ipad", touch: true},
    {name: "Laptop", w: 1366, h: 768, dpr: 1, kind: "computer", ua: "", touch: false},
    {name: "Laptop, HiDPI", w: 1440, h: 900, dpr: 2, kind: "computer", ua: "", touch: false},
    {name: "Desktop 1080p", w: 1920, h: 1080, dpr: 1, kind: "computer", ua: "", touch: false},
]
// The user agents to send: "" is Kite's own.
var AGENTS = [
    {id: "", title: "Kite's own"},
    {id: "iphone", title: "iPhone"},
    {id: "ipad", title: "iPad"},
    {id: "android", title: "Android"},
]
var RATIOS = [1, 1.5, 2, 2.625, 3]
var LEAST = 200
var MOST = 4000

function clampSide(v) { return isFinite(v) ? Math.max(LEAST, Math.min(MOST, Math.round(v))) : LEAST }
function clampRatio(v) { return isFinite(v) && v > 0 ? Math.max(0.5, Math.min(4, Math.round(v * 1000) / 1000)) : 1 }

// A size from its setting, "width height ratio agent touch|mouse" (the last one used):
// {w, h, dpr, ua, touch}.
function parse(text) {
    const n = String(text || "").split(/[\s,x×]+/).filter(p => p !== "").map(Number)
    if (n.length < 2 || !isFinite(n[0]) || !isFinite(n[1])) return {w: 375, h: 667, dpr: 2, ua: "iphone", touch: true}
    const words = String(text).toLowerCase().split(/\s+/)
    return {w: clampSide(n[0]), h: clampSide(n[1]), dpr: clampRatio(n[2]), ua: agentOf(words[3]), touch: words[4] === "touch"}
}
function format(size) {
    return clampSide(size.w) + " " + clampSide(size.h) + " " + clampRatio(size.dpr) + " " + (agentOf(size.ua) || "own") + " " + (size.touch ? "touch" : "mouse")
}
// A user agent's id, "" (Kite's own) for anything else.
function agentOf(id) { return AGENTS.some(a => a.id !== "" && a.id === id) ? id : "" }

// The user agent a device sends: its own browser's (Safari on an iPhone or iPad,
// Chrome on Android, as they say it today), "" for Kite's own. Chrome's version is
// reckoned from the date (140 was current in September 2025, a new one every four
// weeks); iOS has said "18_6" since Safari 26, whose version goes with the year.
function userAgent(id, now) {
    const date = new Date(now)
    if (id === "iphone" || id === "ipad") {
        const safari = Math.max(26, date.getUTCFullYear() - 2000 + (date.getUTCMonth() >= 8 ? 1 : 0))
        return "Mozilla/5.0 (" + (id === "iphone" ? "iPhone; CPU iPhone OS 18_6" : "iPad; CPU OS 18_6")
            + " like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/" + safari + ".0 Mobile/15E148 Safari/604.1"
    }
    if (id === "android") {
        const chrome = Math.max(140, 140 + Math.floor((now - Date.UTC(2025, 8, 2)) / (28 * 86400000)))
        return "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/" + chrome + ".0.0.0 Mobile Safari/537.36"
    }
    return ""
}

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
function turned(size) { return Object.assign({}, size, {w: size.h, h: size.w}) }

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
    return Object.assign({}, size, {w: clampSide(size.w + 2 * dx / s), h: clampSide(size.h + dy / s)})
}
