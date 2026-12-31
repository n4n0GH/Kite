.pragma library
// Laying out minified scripts, style sheets, markup and JSON for kweb's developer tools
// (KwebDevSources.qml, KwebDevNetwork.qml, KwebDevStorage.qml): a statement or declaration a line, blocks indented by two
// spaces. Strings, template literals, comments and regular expressions are copied as
// they are (they are recognised, so a brace inside one is not taken for a block).
// Tested with node: sourcepretty.test.js. (Qt's JavaScript has no String.trimEnd.)

// Whether a text looks minified: long lines, few of them.
function looksMinified(text) {
    if (text.length < 400) return false
    const lines = text.split("\n")
    const longest = lines.reduce((m, l) => Math.max(m, l.length), 0)
    return longest > 300 && text.length / lines.length > 120
}

// Where a string that begins at `i` ends (the place after it).
function stringEnd(src, i) {
    let j = i + 1
    while (j < src.length && src[j] !== src[i] && src[j] !== "\n") j += src[j] === "\\" ? 2 : 1
    return j + 1
}
// Where a template literal that begins at `i` ends, with the code in its ${…}, which can
// hold others.
function templateEnd(src, i) {
    let j = i + 1
    while (j < src.length) {
        if (src[j] === "\\") j += 2
        else if (src[j] === "`") return j + 1
        else if (src[j] === "$" && src[j + 1] === "{") {
            let nest = 1
            j += 2
            while (j < src.length && nest > 0) {
                const c = src[j]
                if (c === '"' || c === "'") { j = stringEnd(src, j); continue }
                if (c === "`") { j = templateEnd(src, j); continue }
                if (c === "{") nest++
                else if (c === "}") nest--
                j++
            }
        } else j++
    }
    return src.length
}

// A script laid out.
function script(src) {
    let out = "", depth = 0, parens = 0, i = 0, line = "", lastSig = ""
    const n = src.length
    const ind = () => "  ".repeat(Math.max(0, depth))
    const flush = () => { const t = line.trim(); if (t !== "") out += ind() + t + "\n"; line = "" }
    // The brackets open around each block (those inside a block are counted anew: a callback's
    // statements are statements). And of each round one, whether what follows it is a
    // statement ("if (…)"), which can begin with a regular expression.
    const around = [], conditions = []
    let condition = false
    // Where a / starts a regular expression rather than a division.
    const regexMayStart = () => lastSig === "" || (lastSig === ")" && condition) || "(,=:[!&|?{};+-*%<>~^".includes(lastSig) || /(^|[^\w$])(return|typeof|case|do|else|in|of|new|delete|void|throw|instanceof|yield|await)$/.test(line.replace(/\s+$/, ""))
    while (i < n) {
        const c = src[i]
        // strings
        if (c === '"' || c === "'") {
            const j = stringEnd(src, i)
            line += src.substring(i, j); i = j; lastSig = c; continue
        }
        // template literals (with ${…} inside, nested to any depth)
        if (c === "`") {
            const j = templateEnd(src, i)
            line += src.substring(i, j); i = j; lastSig = "`"; continue
        }
        // comments
        if (c === "/" && src[i + 1] === "/") {
            let j = src.indexOf("\n", i); if (j < 0) j = n
            line += src.substring(i, j); flush(); i = j + 1; continue
        }
        if (c === "/" && src[i + 1] === "*") {
            let j = src.indexOf("*/", i + 2); j = j < 0 ? n : j + 2
            line += src.substring(i, j); i = j; continue
        }
        // regular expressions
        if (c === "/" && regexMayStart()) {
            let j = i + 1, inClass = false
            while (j < n && src[j] !== "\n") {
                if (src[j] === "\\") { j += 2; continue }
                if (src[j] === "[") inClass = true
                else if (src[j] === "]") inClass = false
                else if (src[j] === "/" && !inClass) break
                j++
            }
            j++
            while (j < n && /[a-z]/i.test(src[j])) j++
            line += src.substring(i, j); i = j; lastSig = "/"; continue
        }
        if (c === "\n" || c === "\r") {
            // (A line break of the source: kept, as it may end a statement.)
            if (parens === 0) flush(); else line += " "
            i++; continue
        }
        if (c === " " || c === "\t") {
            if (line !== "" && !line.endsWith(" ")) line += " "
            i++; continue
        }
        if (c === "(" || c === "[") parens++
        if ((c === ")" || c === "]") && parens > 0) parens--
        if (c === "(") conditions.push(/(^|[^\w$.])(if|while|for|with)\s*$/.test(line))
        if (c === ")") condition = conditions.pop() === true
        if (c === "{") {
            around.push(parens); parens = 0
            line += "{"; flush(); depth++; i++; lastSig = "{"; continue
        }
        if (c === "}") {
            flush(); depth--
            parens = around.pop() || 0
            // (`}` followed by what belongs to its line: `else`, `)`, `,`, `;`…)
            let j = i + 1
            while (j < n && (src[j] === " " || src[j] === "\t")) j++
            line = "}"; i++; lastSig = "}"
            const rest = src.substring(j, j + 8)
            if (!(/^[)\],;.]/.test(rest) || /^(else|catch|finally|while)\b/.test(rest))) flush()
            continue
        }
        if (c === ";" && parens === 0) {
            line += ";"; flush(); i++; lastSig = ";"; continue
        }
        line += c
        lastSig = c
        i++
    }
    flush()
    return out.replace(/\n$/, "")
}

// A style sheet laid out.
function sheet(src) {
    let out = "", depth = 0, i = 0, line = ""
    const n = src.length
    const ind = () => "  ".repeat(Math.max(0, depth))
    const flush = () => { const t = line.trim(); if (t !== "") out += ind() + t + "\n"; line = "" }
    let parens = 0
    // Whether what goes on from `k` is a declaration's value, not a nested rule's selector
    // ("a:hover{"): which of ; } { comes first.
    const isValue = k => {
        let nest = 0
        for (; k < n; k++) {
            const d = src[k]
            if (d === '"' || d === "'") k = stringEnd(src, k) - 1
            else if (d === "(") nest++
            else if (d === ")") nest--
            else if (nest <= 0 && (d === ";" || d === "}")) return true
            else if (nest <= 0 && d === "{") return false
        }
        return true
    }
    while (i < n) {
        const c = src[i]
        if (c === '"' || c === "'") {
            const j = stringEnd(src, i)
            line += src.substring(i, j); i = j; continue
        }
        if (c === "/" && src[i + 1] === "*") {
            let j = src.indexOf("*/", i + 2); j = j < 0 ? n : j + 2
            line += src.substring(i, j); i = j; continue
        }
        if (/\s/.test(c)) { if (line !== "" && !line.endsWith(" ")) line += " "; i++; continue }
        if (c === "(") parens++
        if (c === ")" && parens > 0) parens--
        if (c === "{") { line = line.replace(/\s+$/, "") + " {"; flush(); depth++; i++; continue }
        if (c === "}") { flush(); depth--; line = "}"; flush(); i++; continue }
        if (c === ";" && parens === 0) { line += ";"; flush(); i++; continue }
        if (c === ":" && depth > 0 && parens === 0 && !line.includes(":") && isValue(i + 1)) { line += ": "; i++; while (i < n && src[i] === " ") i++; continue }
        line += c
        i++
    }
    flush()
    return out.replace(/\n$/, "")
}

// JSON laid out, by its text: every number and string stays as it was written, and the keys
// in their order. (Read and written again, a long number would be rounded, keys that are
// numbers come first, and a key that is there twice be dropped.) With `compact` the other way
// around: without the spaces between its parts.
function json(src, compact) {
    let out = "", depth = 0, i = 0
    const n = src.length
    const br = () => { if (!compact) out += "\n" + "  ".repeat(Math.max(0, depth)) }
    while (i < n) {
        const c = src[i]
        if (c === '"') { const j = stringEnd(src, i); out += src.substring(i, j); i = j; continue }
        if (/\s/.test(c)) {
            // (Between two values, as in a file with one on each line.)
            if (c === "\n" && depth === 0 && out !== "" && !out.endsWith("\n")) out += "\n"
            i++; continue
        }
        if (c === "{" || c === "[") {
            let j = i + 1
            while (j < n && /\s/.test(src[j])) j++
            if (src[j] === "}" || src[j] === "]") { out += c + src[j]; i = j + 1; continue }
            out += c; depth++; br()
        } else if (c === "}" || c === "]") { depth--; br(); out += c }
        else if (c === ",") { out += c; br() }
        else if (c === ":") out += compact ? ":" : ": "
        else out += c
        i++
    }
    return out.replace(/\n$/, "")
}
function jsonCompact(src) { return json(src, true) }

// JSON read, with the numbers a script can't hold as they are written ("12345678901234567890",
// "1.0") kept as text behind a mark: jsonNumber gives that text (null for all else), and
// jsonWrite writes such a value.
const NUMBER = "\u0000number:"
function jsonRead(text) {
    return JSON.parse(String(text).replace(/"[^"\\]*(?:\\.[^"\\]*)*"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g,
        t => t[0] === '"' || String(Number(t)) === t ? t : JSON.stringify(NUMBER + t)))
}
function jsonNumber(v) { return typeof v === "string" && v.startsWith(NUMBER) ? v.substring(NUMBER.length) : null }
function jsonWrite(v) { return JSON.stringify(v, null, 2).replace(/"\\u0000number:([^"]*)"/g, "$1") }

// Markup laid out (HTML, or XML with xml set): an element a line, its content indented.
// An element with nothing in it but a little text stays on one line. What scripts and
// style sheets hold is laid out as they are; pre and textarea are kept as they came.
function markup(src, xml) {
    const VOID = /^(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr)$/i
    const RAW = /^(script|style|pre|textarea|title|xmp|plaintext)$/i
    const tokens = []
    let i = 0
    const n = src.length
    while (i < n) {
        if (src.startsWith("<!--", i)) {
            let j = src.indexOf("-->", i + 4); j = j < 0 ? n : j + 3
            tokens.push({t: "comment", s: src.substring(i, j)}); i = j; continue
        }
        if (src.startsWith("<![CDATA[", i)) {
            let j = src.indexOf("]]>", i); j = j < 0 ? n : j + 3
            tokens.push({t: "text", s: src.substring(i, j)}); i = j; continue
        }
        if (src[i] === "<" && /[a-zA-Z\/!?]/.test(src[i + 1] || "")) {
            // (A quoted value may hold a >.)
            let j = i + 1, q = ""
            while (j < n) {
                const c = src[j]
                if (q) { if (c === q) q = "" }
                else if (c === '"' || c === "'") q = c
                else if (c === ">") break
                j++
            }
            const s = src.substring(i, Math.min(n, j + 1))
            i = j + 1
            if (s[1] === "!" || s[1] === "?") { tokens.push({t: "decl", s: s}); continue }
            const m = s.match(/^<\/?\s*([^\s\/>]+)/)
            const name = m ? m[1] : ""
            if (s[1] === "/") { tokens.push({t: "close", s: s, name: name}); continue }
            const selfClosed = /\/\s*>$/.test(s) || (!xml && VOID.test(name))
            tokens.push({t: selfClosed ? "single" : "open", s: s, name: name})
            // What a raw element holds, as one piece, up to its end tag.
            if (!selfClosed && !xml && RAW.test(name)) {
                const end = src.toLowerCase().indexOf("</" + name.toLowerCase(), i)
                const k = end < 0 ? n : end
                tokens.push({t: "raw", s: src.substring(i, k), name: name.toLowerCase()})
                i = k
            }
            continue
        }
        let j = src.indexOf("<", i + 1)
        while (j >= 0 && !/[a-zA-Z\/!?]/.test(src[j + 1] || "")) j = src.indexOf("<", j + 1)
        if (j < 0) j = n
        tokens.push({t: "text", s: src.substring(i, j)}); i = j
    }
    let out = "", depth = 0, glue = false
    const ind = () => "  ".repeat(Math.max(0, depth))
    const put = s => { out += ind() + s + "\n" }
    const squash = s => s.replace(/\s+/g, " ").trim()
    for (let k = 0; k < tokens.length; k++) {
        const tk = tokens[k]
        if (tk.t === "text") { const s = squash(tk.s); if (s !== "") put(s); continue }
        if (tk.t === "comment" || tk.t === "decl" || tk.t === "single") { put(tk.s.trim()); continue }
        if (tk.t === "close") {
            depth--
            // (The end of a pre goes right after what it holds.)
            if (glue) { out += tk.s.trim() + "\n"; glue = false } else put(tk.s.trim())
            continue
        }
        if (tk.t === "raw") {
            let body = tk.s
            if (tk.name === "pre" || tk.name === "textarea" || tk.name === "xmp" || tk.name === "plaintext") { out = out.replace(/\n$/, "") + body; glue = true; continue }
            if (tk.name === "title") { const s = squash(body); if (s !== "") put(s); continue }
            body = tk.name === "style" ? sheet(body) : script(body)
            for (const line of body.split("\n")) if (line.trim() !== "") put(line)
            continue
        }
        // An open tag: with only a little text and its end after it, on one line.
        const a = tokens[k + 1], b = tokens[k + 2]
        if (a && b && b.t === "close" && b.name.toLowerCase() === tk.name.toLowerCase()) {
            const inner = a.t === "text" ? squash(a.s) : a.t === "raw" && a.name === "title" ? squash(a.s) : null
            if (inner !== null && inner.length + tk.s.length + b.s.length <= 120 && !inner.includes("\n")) { put(tk.s.trim() + inner + b.s.trim()); k += 2; continue }
        }
        if (a && a.t === "close" && a.name.toLowerCase() === tk.name.toLowerCase()) { put(tk.s.trim() + a.s.trim()); k += 1; continue }
        put(tk.s.trim())
        depth++
    }
    return out.replace(/\n$/, "")
}
