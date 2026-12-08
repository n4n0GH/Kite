.pragma library
// Laying out minified scripts and style sheets for the Sources of kweb's developer tools
// (KwebDevSources.qml): a statement or declaration a line, blocks indented by two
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

// A script laid out.
function script(src) {
    let out = "", depth = 0, parens = 0, i = 0, line = "", lastSig = ""
    const n = src.length
    const ind = () => "  ".repeat(Math.max(0, depth))
    const flush = () => { const t = line.trim(); if (t !== "") out += ind() + t + "\n"; line = "" }
    // Where a / starts a regular expression rather than a division.
    const regexMayStart = () => lastSig === "" || "(,=:[!&|?{};+-*%<>~^".includes(lastSig) || /(^|[^\w$])(return|typeof|case|do|else|in|of|new|delete|void|throw|instanceof|yield|await)$/.test(line.replace(/\s+$/, ""))
    while (i < n) {
        const c = src[i]
        // strings
        if (c === '"' || c === "'") {
            let j = i + 1
            while (j < n && src[j] !== c && src[j] !== "\n") j += src[j] === "\\" ? 2 : 1
            line += src.substring(i, j + 1); i = j + 1; lastSig = c; continue
        }
        // template literals (with ${…} inside, nested to any depth)
        if (c === "`") {
            let j = i + 1, nest = 0
            while (j < n) {
                if (src[j] === "\\") { j += 2; continue }
                if (nest === 0 && src[j] === "`") break
                if (src[j] === "$" && src[j + 1] === "{") { nest++; j += 2; continue }
                if (nest > 0 && src[j] === "}") nest--
                j++
            }
            line += src.substring(i, j + 1); i = j + 1; lastSig = "`"; continue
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
        if (c === "{") {
            line += "{"; flush(); depth++; i++; lastSig = "{"; continue
        }
        if (c === "}") {
            flush(); depth--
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
    while (i < n) {
        const c = src[i]
        if (c === '"' || c === "'") {
            let j = i + 1
            while (j < n && src[j] !== c && src[j] !== "\n") j += src[j] === "\\" ? 2 : 1
            line += src.substring(i, j + 1); i = j + 1; continue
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
        if (c === ":" && depth > 0 && parens === 0 && !line.includes(":")) { line += ": "; i++; while (i < n && src[i] === " ") i++; continue }
        line += c
        i++
    }
    flush()
    return out.replace(/\n$/, "")
}
