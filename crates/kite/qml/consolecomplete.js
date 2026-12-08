.pragma library
// Completion for the console of kweb's developer tools (KwebDevConsole.qml): what is
// being typed, and the names that fit it. Tested with node: consolecomplete.test.js.
// (Qt's JavaScript has no String.trimEnd, trimStart, replaceAll or at.)

var KEYWORDS = ["async", "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete",
                  "do", "else", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "let",
                  "new", "null", "of", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "undefined",
                  "var", "void", "while", "yield"]

// What the text before the cursor is completing: {path: the names of the value whose
// names are wanted ([] for the page's global), prefix: the start of the name typed,
// start: where that starts, dotted: whether after a dot}. null where nothing is to be
// completed: inside a string or a comment, after a number, after a call's ")".
function context(before) {
    if (insideStringOrComment(before)) return null
    const m = before.match(/[A-Za-z_$][\w$]*$/)
    const prefix = m ? m[0] : ""
    const start = before.length - prefix.length
    let rest = before.substring(0, start)
    // (A name right after a digit is part of a number: 1e5, 0x1f.)
    if (prefix !== "" && /[0-9.]$/.test(rest) && !/\.$/.test(rest)) return null
    const dot = rest.match(/(\?\.|\.)\s*$/)
    if (!dot) {
        // A name on its own: of the page's global (not a property written after a ".").
        if (/[\w$]$/.test(rest)) return null
        return {path: [], prefix: prefix, start: start, dotted: false}
    }
    rest = rest.substring(0, rest.length - dot[0].length)
    // A literal before the dot: its kind's prototype ("abc". is String.prototype's).
    const kind = literalBefore(rest)
    if (kind) return {path: [kind, "prototype"], prefix: prefix, start: start, dotted: true}
    // The chain before the dot, read from its end: names, and [number] or ["string"].
    const path = []
    for (;;) {
        rest = rest.replace(/\s+$/, "")
        let p = rest.match(/\[\s*(\d+|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')\s*\]$/)
        if (p) {
            let key = p[1]
            if (key[0] === "'") key = '"' + key.substring(1, key.length - 1).replace(/"/g, '\\"') + '"'
            if (key[0] === '"') { try { key = JSON.parse(key) } catch (e) { return null } }
            path.unshift(String(key))
            rest = rest.substring(0, rest.length - p[0].length)
            continue
        }
        p = rest.match(/[A-Za-z_$][\w$]*$/)
        if (!p) return null
        path.unshift(p[0])
        rest = rest.substring(0, rest.length - p[0].length)
        const before = rest.match(/(\?\.|\.)\s*$/)
        if (before) { rest = rest.substring(0, rest.length - before[0].length); continue }
        // (The chain starts with a name; one after a number or a word char is not one.)
        if (/[\w$)\]]\s*$/.test(rest) && !/\b(return|typeof|in|of|new|delete|void|await|yield|case)\s*$/.test(rest)) return null
        break
    }
    // (`this` and `globalThis`, `window` and `self` lead to the page's global.)
    if (/^(globalThis|window|self|this)$/.test(path[0])) path.shift()
    return {path: path, prefix: prefix, start: start, dotted: true}
}

// The kind of the literal the text ends with: "String", "Array", "Number", "BigInt",
// "RegExp"; "" where it ends with something else.
function literalBefore(text) {
    const t = text.replace(/\s+$/, "")
    if (/["'`]$/.test(t)) return "String"
    if (/(^|[^\w$.])(\d*\.\d+(e[+-]?\d+)?|\d+e[+-]?\d+|0[xX][\da-fA-F]+|0[bB][01]+|0[oO][0-7]+)$/.test(t)) return "Number"
    if (/(^|[^\w$.])\d+n$/.test(t)) return "BigInt"
    // (A regular expression where a value starts, not a division.)
    if (/(^|[(,=:[!&|?{};+\-*%<>~^]|\b(return|typeof|case|in|of)\s)\s*\/(?:[^\/\\\n[]|\\.|\[(?:[^\]\\]|\\.)*\])+\/[a-z]*$/.test(t)) return "RegExp"
    if (/]$/.test(t)) {
        // The [ that opens it: a list where a value starts, not an index after one.
        let depth = 0, i = t.length - 1
        for (; i >= 0; i--) {
            const c = t[i]
            if (c === "]" || c === ")" || c === "}") depth++
            else if (c === "[" || c === "(" || c === "{") { depth--; if (depth === 0) break }
        }
        if (i < 0 || t[i] !== "[") return ""
        const lead = t.substring(0, i).replace(/\s+$/, "")
        if (lead === "" || !/[\w$)\]"'`]$/.test(lead) || /\b(return|typeof|in|of|case|yield|await|void|delete)$/.test(lead)) return "Array"
    }
    return ""
}

// What a name declared in `code` (the code being typed, not run yet) holds, read from
// what it is set to: {path: where its names are found (as context()'s), keys: its own
// names where it is set to an object literal}. null where that can't be told.
function infer(code, name) {
    const re = new RegExp("(?:^|[^\\w$.])(?:let|const|var)\\s+" + name.replace(/\$/g, "\\$") + "\\s*=\\s*", "g")
    let m, at = -1
    while ((m = re.exec(code)) !== null) at = m.index + m[0].length
    if (at < 0) {
        // A function or class it names.
        if (new RegExp("(?:^|[^\\w$.])(?:async\\s+)?function\\*?\\s+" + name.replace(/\$/g, "\\$") + "\\s*\\(").test(code)) return {path: ["Function", "prototype"], keys: []}
        if (new RegExp("(?:^|[^\\w$.])class\\s+" + name.replace(/\$/g, "\\$") + "\\b").test(code)) return {path: ["Function", "prototype"], keys: []}
        return null
    }
    const v = code.substring(at)
    if (/^["'`]/.test(v)) return {path: ["String", "prototype"], keys: []}
    if (/^-?(\d|\.\d)/.test(v)) return {path: [/^-?\d+n/.test(v) ? "BigInt" : "Number", "prototype"], keys: []}
    if (/^\[/.test(v)) return {path: ["Array", "prototype"], keys: []}
    if (/^\/[^\/*]/.test(v)) return {path: ["RegExp", "prototype"], keys: []}
    if (/^(true|false)\b/.test(v)) return {path: ["Boolean", "prototype"], keys: []}
    if (/^(async\s+)?(function\b|\([^)]*\)\s*=>|[\w$]+\s*=>)/.test(v)) return {path: ["Function", "prototype"], keys: []}
    if (/^\{/.test(v)) return {path: ["Object", "prototype"], keys: objectKeys(v)}
    let n = v.match(/^new\s+([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)/)
    if (n) return {path: n[1].split(".").concat(["prototype"]), keys: []}
    // A chain of names with no call in it (document.body): what it leads to.
    n = v.match(/^([A-Za-z_$][\w$]*(?:\s*\??\.\s*[A-Za-z_$][\w$]*)*)\s*(?:[;\n,)]|$)/)
    if (n && !/^(null|undefined|this)$/.test(n[1])) {
        const path = n[1].split(/\s*\??\.\s*/)
        if (/^(globalThis|window|self)$/.test(path[0])) path.shift()
        return {path: path, keys: []}
    }
    return null
}

// The names an object literal (at the start of the text) gives its object.
function objectKeys(v) {
    const keys = []
    let depth = 0, i = 0, expectKey = false, q = ""
    for (; i < v.length; i++) {
        const c = v[i]
        if (q) { if (c === "\\") i++; else if (c === q) q = ""; continue }
        if (c === '"' || c === "'" || c === "`") {
            if (depth === 1 && expectKey) {
                let j = i + 1
                while (j < v.length && v[j] !== c) j += v[j] === "\\" ? 2 : 1
                const after = v.substring(j + 1).match(/^\s*:/)
                if (after) { keys.push(v.substring(i + 1, j)); expectKey = false; i = j; continue }
            }
            q = c
            continue
        }
        if (c === "{" || c === "[" || c === "(") { depth++; if (depth === 1) expectKey = true; continue }
        if (c === "}" || c === "]" || c === ")") { depth--; if (depth === 0) break; continue }
        if (depth === 1 && c === ",") { expectKey = true; continue }
        if (depth === 1 && expectKey && /[A-Za-z_$]/.test(c)) {
            const m = v.substring(i).match(/^(?:(?:async|get|set|static)\s+)?\*?\s*([A-Za-z_$][\w$]*)\s*([:,(}]|$)/)
            if (m) keys.push(m[1])
            expectKey = false
        }
    }
    return keys
}

// Whether the end of the text is inside a string, a template literal's text, or a
// comment (a rough reading: good enough to keep completion quiet there).
function insideStringOrComment(s) {
    // (The braces open in each template's ${…}, innermost last.)
    let q = "", i = 0
    const templates = []
    while (i < s.length) {
        const c = s[i]
        if (q === "//") { if (c === "\n") q = ""; i++; continue }
        if (q === "/*") { if (c === "*" && s[i + 1] === "/") { q = ""; i += 2; continue } i++; continue }
        if (q !== "") {
            if (c === "\\") { i += 2; continue }
            if (c === q) q = ""
            else if (q === "`" && c === "$" && s[i + 1] === "{") { q = ""; templates.push(0); i += 2; continue }
            i++
            continue
        }
        if (templates.length > 0 && c === "{") templates[templates.length - 1]++
        else if (templates.length > 0 && c === "}") {
            if (templates[templates.length - 1] === 0) { templates.pop(); q = "`"; i++; continue }
            templates[templates.length - 1]--
        }
        if (c === '"' || c === "'" || c === "`") q = c
        else if (c === "/" && s[i + 1] === "/") { q = "//"; i++ }
        else if (c === "/" && s[i + 1] === "*") { q = "/*"; i++ }
        i++
    }
    return q !== ""
}

// The names that fit what is typed, best first: those that start with it as typed,
// then those that start with it in other case, then those that hold it; within each,
// own names (`first`, a Set) and then by name, those starting with "_" last. [{n, f}] where f
// is 1 for a function.
function rank(names, prefix, limit, first) {
    const p = prefix.toLowerCase()
    // (A Set: an object would hold "toString" already.)
    const out = [], seen = new Set()
    for (const e of names) {
        const n = e[0]
        if (seen.has(n) || n === prefix) continue
        seen.add(n)
        const l = n.toLowerCase()
        const score = prefix === "" ? 0 : n.startsWith(prefix) ? 0 : l.startsWith(p) ? 1 : p.length >= 2 && l.includes(p) ? 2 : -1
        if (score < 0) continue
        out.push({n: n, f: e[1] ? 1 : 0, s: score, o: first && first.has(n) ? 0 : 1, u: n[0] === "_" ? 1 : 0})
    }
    out.sort((a, b) => a.s - b.s || a.o - b.o || a.u - b.u || (a.n < b.n ? -1 : a.n > b.n ? 1 : 0))
    return out.slice(0, limit).map(e => ({n: e.n, f: e.f}))
}

// The names the console's own code declared at its top level (let, const, class: not
// on the page's global, so not found there).
function declared(code) {
    const out = []
    const re = /(?:^|[;\n{}])\s*(?:let|const|var|class|function\*?|async\s+function\*?)\s+([A-Za-z_$][\w$]*)/g
    let m
    while ((m = re.exec(code)) !== null) out.push(m[1])
    const destructured = /(?:^|[;\n])\s*(?:let|const|var)\s*[{\[]([^}\]]*)[}\]]\s*=/g
    while ((m = destructured.exec(code)) !== null)
        for (const part of m[1].split(",")) { const n = part.split(":").pop().split("=")[0].replace(/[.\s]/g, ""); if (/^[A-Za-z_$][\w$]*$/.test(n)) out.push(n) }
    return out
}
