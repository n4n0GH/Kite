.pragma library
// The arithmetic of the performance part of kweb's developer tools
// (KwebDevPerformance.qml): rates from two samples, the history kept for the small
// graphs, and how figures are written. Tested with node: devperf.test.js. (Qt's
// JavaScript has no String.trimEnd, trimStart, replaceAll or at.)

// How many samples the graphs keep: a minute at one a second.
var KEPT = 60

// One sample: what the page's tools script answered (stats(): thread, page, heap, documents,
// nodes, frames, resources, transferred), what Kite answered (Browser.devStats: thread
// and kite processor time in ms, rssKb, siteKb, processes, cores, at in ms), and the view's
// frames shown.
function sample(page, kite, frames) {
    return {at: kite.at, threadMs: kite.thread, kiteMs: kite.kite, rssKb: kite.rssKb || 0, siteKb: kite.siteKb || 0, processes: kite.processes || 0, cores: kite.cores || 1,
            frames: frames, thread: page.thread || 0, page: page.page || 0, heap: page.heap || 0, documents: page.documents || 0,
            nodes: page.nodes || 0, iframes: page.frames || 0, resources: page.resources || 0, transferred: page.transferred || 0}
}

// Rates between two samples: processor use of the thread and of Kite in all, each in
// per cent of one core (as top has it), and frames a second. Null where they can't be
// told: the first sample, another thread (a new document on another script thread),
// or no time between them.
function rates(before, now) {
    if (!before || !now) return null
    const ms = now.at - before.at
    if (!(ms > 0)) return null
    const sameThread = before.thread === now.thread && now.threadMs !== null && before.threadMs !== null
    return {
        thread: sameThread ? Math.max(0, (now.threadMs - before.threadMs) / ms * 100) : null,
        kite: now.kiteMs !== null && before.kiteMs !== null ? Math.max(0, (now.kiteMs - before.kiteMs) / ms * 100) : null,
        fps: now.frames >= before.frames ? (now.frames - before.frames) * 1000 / ms : null,
    }
}

// A history with one more value, no longer than KEPT.
function pushed(list, value) {
    const out = list.slice(Math.max(0, list.length - KEPT + 1))
    out.push(value)
    return out
}

function percent(v) {
    if (v === null || v === undefined) return "–"
    return (v < 10 ? v.toFixed(1) : String(Math.round(v))) + " %"
}

function bytes(n) {
    if (!(n >= 0)) return "–"
    if (n < 1024) return n + " B"
    const units = ["KB", "MB", "GB"]
    let v = n / 1024, i = 0
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++ }
    return (v < 10 ? v.toFixed(1) : String(Math.round(v))) + " " + units[i]
}

function count(n) {
    return String(Math.round(n || 0)).replace(/\B(?=(\d{3})+(?!\d))/g, ",")
}

// The top of a graph's scale: the greatest value kept, rounded up to a figure that
// reads well, never below `least`.
function scaleTop(list, least) {
    let top = least
    for (const v of list) if (v !== null && v > top) top = v
    const step = Math.pow(10, Math.floor(Math.log10(top)))
    for (const m of [1, 2, 2.5, 5, 10]) if (top <= m * step) return m * step
    return top
}
