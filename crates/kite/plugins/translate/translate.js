.pragma library
// Plain logic of the Translate plugin, tested with node (translate.test.js).

// The language to translate into by default: the one of `locale` (Qt's name, "de_DE",
// "zh_TW") among the model `codes` there are, else English.
function defaultTarget(locale, codes) {
    const name = String(locale || "")
    const lang = name.split(/[_.@-]/)[0].toLowerCase()
    let tag = lang
    if (lang === "zh") tag = /_(TW|HK|MO)|Hant/i.test(name) ? "zh-Hant" : "zh-Hans"
    if (lang === "no") tag = "nb"
    return codes.indexOf(tag) >= 0 ? tag : "en"
}

// "23 MB", "800 KB".
function size(bytes) {
    if (bytes >= 1e6) return Math.round(bytes / 1e6) + " MB"
    return Math.max(1, Math.round(bytes / 1e3)) + " KB"
}

// The text to translate: trimmed, at most `max` characters (the engine's own limit is
// higher; this keeps a stray select-all of a long page in bounds), and whether it was cut.
function clip(text, max) {
    const t = String(text || "").trim()
    return t.length > max ? {text: t.substring(0, max), cut: true} : {text: t, cut: false}
}

// Where the panel goes in an area `areaW`×`areaH`: below the point (x, y) if it fits,
// else above it, kept inside the area with a margin.
function place(x, y, panelW, panelH, areaW, areaH, margin) {
    let px = Math.min(Math.max(margin, x - panelW / 2), Math.max(margin, areaW - panelW - margin))
    let py = y + margin
    if (py + panelH > areaH - margin) py = Math.max(margin, y - panelH - margin)
    return {x: Math.round(px), y: Math.round(py)}
}
