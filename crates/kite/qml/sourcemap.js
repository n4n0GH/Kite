.pragma library
// Source maps (version 3, https://tc39.es/ecma426/) for kweb's developer tools: which
// line of which original file (TypeScript, a module before bundling) a place in a
// script or style sheet as the page has it was made from. Sources lists the originals
// (KwebDevSources.qml); the console shows its lines' places and the frames of stacks
// there (KwebDevConsole.qml).
// Tested with node: sourcemap.test.js.

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
const B64_VALUE = (() => { const v = {}; for (let i = 0; i < B64.length; i++) v[B64[i]] = i; return v })()

// An address resolved against another (a map's sources against the map's own address,
// a map's address against its script's). Without a base, or for an absolute one, as it is.
function resolve(url, base) {
    if (!base || /^[a-z][a-z0-9+.-]*:/i.test(url)) return url
    const m = String(base).match(/^([a-z][a-z0-9+.-]*:)(\/\/[^\/?#]*)?([^?#]*)/i)
    if (!m) return url
    const scheme = m[1], host = m[2] || ""
    if (url.startsWith("//")) return scheme + url
    let path
    if (url.startsWith("/")) path = url
    else {
        const dir = m[3].replace(/[^\/]*$/, "")
        path = dir + url
    }
    // (Dots taken out of the path; what follows ? or # kept.)
    const q = path.search(/[?#]/)
    const tail = q >= 0 ? path.substring(q) : ""
    const parts = (q >= 0 ? path.substring(0, q) : path).split("/")
    const out = []
    for (let i = 0; i < parts.length; i++) {
        const p = parts[i]
        if (p === ".") continue
        if (p === "..") { if (out.length > 1) out.pop(); continue }
        out.push(p)
    }
    if (parts[parts.length - 1] === "." || parts[parts.length - 1] === "..") out.push("")
    return scheme + host + out.join("/") + tail
}

// The `mappings` string as lines of segments: [generated column, source, line, column,
// name] (all from 0; a segment of one number maps to nothing), each line's in order.
// The generated column starts again on each line; the rest carry on from the last.
function decodeMappings(text) {
    const lines = []
    let src = 0, srcLine = 0, srcCol = 0, name = 0
    for (const lineText of String(text).split(";")) {
        const line = []
        let genCol = 0
        for (const segText of lineText.split(",")) {
            if (segText === "") continue
            const seg = []
            let value = 0, shift = 0
            for (let i = 0; i < segText.length; i++) {
                const d = B64_VALUE[segText[i]]
                if (d === undefined) break
                value += (d & 31) << shift
                if (d & 32) { shift += 5; continue }
                seg.push(value & 1 ? -(value >>> 1) : value >>> 1)
                value = 0
                shift = 0
            }
            if (seg.length === 0) continue
            genCol += seg[0]
            const out = [genCol]
            if (seg.length >= 4) {
                src += seg[1]; srcLine += seg[2]; srcCol += seg[3]
                out.push(src, srcLine, srcCol)
                if (seg.length >= 5) { name += seg[4]; out.push(name) }
            }
            line.push(out)
        }
        line.sort((a, b) => a[0] - b[0])
        lines.push(line)
    }
    return lines
}

// A map read from its JSON text, the address it came from (or that of the script, for
// one in it), as {sources: [address], contents: [text or null], names, lines, sections};
// null where it is no map.
function parse(text, mapUrl) {
    let raw
    try { raw = typeof text === "string" ? JSON.parse(text.replace(/^\)\]\}'[^\n]*\n/, "")) : text } catch (e) { return null }
    if (!raw || typeof raw !== "object") return null
    // An index map: maps for parts of the file, each from a line and column on.
    if (Array.isArray(raw.sections)) {
        const sections = []
        for (const s of raw.sections) {
            const sub = s.map ? parse(s.map, mapUrl) : null
            if (sub && s.offset) sections.push({line: s.offset.line || 0, column: s.offset.column || 0, map: sub})
        }
        const sources = [], contents = []
        for (const s of sections) s.map.sources.forEach((u, i) => { if (!sources.includes(u)) { sources.push(u); contents.push(s.map.contents[i]) } })
        return {sources, contents, names: [], lines: [], sections}
    }
    if (typeof raw.mappings !== "string" || !Array.isArray(raw.sources)) return null
    const root = raw.sourceRoot ? String(raw.sourceRoot).replace(/\/?$/, "/") : ""
    const sources = raw.sources.map(s => resolve(root + (s === null ? "" : String(s)), mapUrl))
    const contents = sources.map((_, i) => Array.isArray(raw.sourcesContent) && typeof raw.sourcesContent[i] === "string" ? raw.sourcesContent[i] : null)
    return {sources, contents, names: Array.isArray(raw.names) ? raw.names : [], lines: decodeMappings(raw.mappings), sections: null}
}

// Where `line` (from 1) and `column` (from 1, as the engine counts them) of the
// generated file came from: {source: address, index, line (from 1), column (from 1),
// name}, or null where it maps to nothing.
function lookup(map, line, column) {
    if (!map) return null
    if (map.sections) {
        let hit = null
        for (const s of map.sections) {
            if (line - 1 > s.line || (line - 1 === s.line && column - 1 >= s.column)) hit = s
            else break
        }
        if (!hit) return null
        const sub = hit.map
        const l = line - hit.line, c = line - 1 === hit.line ? column - hit.column : column
        const found = lookup(sub, l, c)
        if (found) found.index = map.sources.indexOf(found.source)
        return found
    }
    const segs = map.lines[line - 1]
    if (!segs || segs.length === 0) return null
    const col = Math.max(0, column - 1)
    // The last segment at or before the column (the first, for one before them all).
    let lo = 0, hi = segs.length - 1, at = -1
    while (lo <= hi) {
        const mid = (lo + hi) >> 1
        if (segs[mid][0] <= col) { at = mid; lo = mid + 1 } else hi = mid - 1
    }
    if (at < 0) at = 0
    const s = segs[at]
    if (s.length < 4) return null
    return {source: map.sources[s[1]], index: s[1], line: s[2] + 1, column: s[3] + 1, name: s.length >= 5 ? map.names[s[4]] : undefined}
}

// The address of a script's or style sheet's map, from its text (the last
// "sourceMappingURL" comment) or its answer's SourceMap header; "" where it has none.
function mapAddress(text, header) {
    if (header) return String(header).trim()
    const t = String(text || "")
    const re = /(?:\/\/|\/\*)[#@][ \t]+sourceMappingURL=([^\s'"*]+)[ \t]*(?:\*\/)?[ \t]*$/gm
    let m, last = ""
    while ((m = re.exec(t)) !== null) last = m[1]
    return last
}

// A stack's text with each frame ("name@address:line:column") that a map knows
// followed by where it came from: "  → original.ts:12:5". `mapOf(address)` gives the
// map of an address, or null.
function mapStack(text, mapOf) {
    return String(text).split("\n").map(l => {
        const m = l.match(/@(.+):(\d+):(\d+)\s*$/)
        if (!m) return l
        const map = mapOf(m[1])
        const at = map ? lookup(map, Number(m[2]), Number(m[3])) : null
        if (!at) return l
        return l + "  → " + shortName(at.source) + ":" + at.line + ":" + at.column
    }).join("\n")
}

// An original file's name as shown: its address's path past the scheme and site, or
// what a bundler calls it ("webpack://app/src/x.ts": src/x.ts).
function shortName(url) {
    const m = String(url).match(/^[a-z][a-z0-9+.-]*:\/\/([^\/?#]*)\/?([^?#]*)/i)
    if (!m) return url
    const path = m[2].replace(/^\.\//, "")
    return path || m[1]
}
