.pragma library
// What the start-up screen of a crashed tab or a failed page load says (PostScreen.qml):
// a screen after the self-test of a 1990s PC, with Kite's logo in letters at the top
// left, what is known of the failure line by line, and a prompt that takes a few words.
// Here: the words. Lines are lists of [text, tone] pieces; a tone is one of "" (the
// screen's grey), "hi" (white), "bad" (red), "ok" (green), "dim", or a colour by itself
// ("#5ac": the logo's letters, postlogo.js).

function pad2(n) { return (n < 10 ? "0" : "") + n }

// "2026-12-11 13:30:02" of a Date.
function stamp(d) {
    return d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate()) + " " + pad2(d.getHours()) + ":" + pad2(d.getMinutes()) + ":" + pad2(d.getSeconds())
}

// A length of time for reading: "0.4 s", "15.0 s", "3 min 20 s", "2 h 5 min".
function duration(ms) {
    if (!(ms >= 0)) return ""
    const s = ms / 1000
    if (s < 60) return s.toFixed(1) + " s"
    if (s < 3600) return Math.floor(s / 60) + " min " + Math.floor(s % 60) + " s"
    return Math.floor(s / 3600) + " h " + Math.floor((s % 3600) / 60) + " min"
}

// The server of an address: {scheme, host, port}; the port is the scheme's when the
// address names none.
function serverOf(url) {
    const m = /^([a-z][a-z0-9+.-]*):\/\/(?:[^@\/?#]*@)?(\[[^\]]*\]|[^:\/?#]*)(?::(\d+))?/i.exec(String(url))
    if (!m) return {scheme: "", host: "", port: 0}
    const scheme = m[1].toLowerCase()
    const ports = {http: 80, https: 443, ws: 80, wss: 443, ftp: 21}
    return {scheme: scheme, host: m[2], port: m[3] ? Number(m[3]) : (ports[scheme] || 0)}
}

// What kind of failure the engine's words tell of. kweb says it in the network
// library's words ("… tcp connect error to 10.0.0.1:443: deadline has elapsed"),
// QtWebEngine in Chromium's names ("ERR_CONNECTION_TIMED_OUT") with a number.
// {kind, label, says}: the row's label and what it says.
function classify(reason, code) {
    const r = String(reason || "")
    const is = re => re.test(r)
    if (is(/deadline has elapsed|timed out|TIMED_OUT|os error 110\b/i) || code === -118 || code === -7)
        return {kind: "timeout", label: "Connection", says: "No answer (connection timed out)"}
    if (is(/dns error|failed to lookup|Name or service not known|NAME_NOT_RESOLVED|No address associated|Temporary failure in name resolution/i) || code === -105 || code === -137)
        return {kind: "dns", label: "Name lookup", says: "Not found (no server of that name)"}
    if (is(/refused|os error 111\b/i) || code === -102)
        return {kind: "refused", label: "Connection", says: "Refused by the server"}
    if (is(/unreachable|os error 10[01]\b|os error 113\b|INTERNET_DISCONNECTED|NETWORK_CHANGED|ADDRESS_UNREACHABLE|NETWORK_ACCESS_DENIED/i) || code === -106 || code === -109)
        return {kind: "unreachable", label: "Network", says: "Unreachable (is this computer online?)"}
    if (is(/proxy|TUNNEL_CONNECTION_FAILED|SOCKS/i))
        return {kind: "proxy", label: "Proxy", says: "Failed"}
    if (is(/reset|os error 104\b|broken pipe|os error 32\b|unexpected eof|IncompleteMessage|connection closed|CONNECTION_CLOSED|EMPTY_RESPONSE|SendRequest|canceled/i) || code === -101 || code === -100 || code === -324)
        return {kind: "closed", label: "Connection", says: "Closed by the server before it answered"}
    if (is(/bad port|UNSAFE_PORT/i) || code === -312)
        return {kind: "port", label: "Port", says: "Not allowed (kept for other services)"}
    if (is(/too many redirects|TOO_MANY_REDIRECTS|redirect/i) || code === -310)
        return {kind: "redirects", label: "Redirects", says: "Too many, or one that leads nowhere"}
    if (is(/tls|ssl|certificate|handshake|ERR_SSL|ERR_CERT|corrupt message|fatal alert|peer is incompatible/i) || (code <= -107 && code >= -117))
        return {kind: "secure", label: "Secure connection", says: "Could not be made"}
    if (is(/unsupported scheme|UNKNOWN_URL_SCHEME/i) || code === -301 || code === -302)
        return {kind: "scheme", label: "Address", says: "Of a kind Kite cannot load"}
    if (is(/decompression|CONTENT_DECODING|content.length|INVALID_RESPONSE|HTTP2_PROTOCOL|parse error|invalid HTTP/i))
        return {kind: "answer", label: "Answer", says: "Not understood (damaged or cut short)"}
    return {kind: "other", label: "Load", says: "Failed"}
}

// Whether a site that failed so over https may still be there over http. (What the certificate is
// to blame for doesn't come here.)
function httpMayHelp(reason, code) {
    const r = String(reason || "")
    // An answer the server did give (Chromium has its status for a code), or a load that was
    // called off or refused here.
    if (code > 0 || [-3, -20, -22, -27].indexOf(code) >= 0 || /\b(abort|cancelled|blocked)/i.test(r)) return false
    switch (classify(r, code).kind) {
    case "dns": case "port": case "scheme":
        return false
    // One host alone, as a firewall says it of a port; not the whole network.
    case "unreachable":
        return /os error 113\b|ADDRESS_UNREACHABLE/i.test(r) || code === -109
    // The proxy is there, but couldn't get to the server's https port.
    case "proxy":
        return /tunnel/i.test(r)
    }
    // (With "redirects": https that sends back to http goes round for ever with HTTPS-only.)
    return true
}

// "Label ............ value": the label padded with dots to one width.
function row(label, value, tone) {
    const dots = Math.max(3, 20 - label.length)
    return [["  " + label + " " + ".".repeat(dots) + " ", ""], [String(value), tone || ""]]
}

// The screen's head, beside the logo: what Kite is, its engine, and the machine.
// `info`: {version, engine, cpu, memoryKb} (Browser.postScreenInfo); `year`: for the
// copyright line.
function head(info, year) {
    const lines = [
        [["Kite Modular Browser v" + info.version + ", An Open Web Ally", "hi"]],
        [["Copyright (C) 2026" + (year > 2026 ? "-" + String(year).substring(2) : "") + ", Kite, GPL-3.0-or-later", ""]],
        [],
        [[info.engine, ""]],
        [],
    ]
    if (info.cpu) lines.push([[info.cpu, ""]])
    return lines
}

// The memory line, counting: `shownKb` of `totalKb` so far.
function memoryLine(shownKb, totalKb) {
    const done = shownKb >= totalKb
    return [["Memory Test : " + String(Math.floor(done ? totalKb : shownKb)).padStart(String(totalKb).length) + "K" + (done ? " OK" : ""), ""]]
}

// A failed page load. `e`: {url, reason, code, waitedMs, at (Date), proxy, engine}.
function failedLoad(e) {
    const what = classify(e.reason, e.code)
    const server = serverOf(e.url)
    const lines = [
        [["Kite Plug and Play Page Loader", "hi"]],
        [["Loading " + e.url, ""]],
    ]
    if (server.host) lines.push(row("Server", server.host + (server.port ? ", port " + server.port : "")))
    // (The address that was tried, where the engine says it.)
    const tried = /\bto (\[[0-9a-f:.]+\]:\d+|\d+\.\d+\.\d+\.\d+:\d+)/i.exec(String(e.reason || ""))
    if (tried && !tried[1].startsWith(server.host + ":")) lines.push(row("Tried", tried[1]))
    lines.push(row(what.label, what.says, "bad"))
    if (e.waitedMs >= 0) lines.push(row("Waited", duration(e.waitedMs)))
    lines.push(row("Proxy", e.proxy || "None"))
    if (e.reason) lines.push(row(e.engine + " says", e.reason + (e.code ? " (" + e.code + ")" : "")))
    lines.push(row("Time", stamp(e.at)))
    lines.push([])
    lines.push([["PAGE LOAD FAILURE, TYPE RETRY AND PRESS ENTER", "hi"]])
    return lines
}

// A crashed tab. `e`: {url, title, engine, reason, how, livedMs, at (Date), kiteKb,
// report}. kweb's `reason` is what the page's thread said as it ended, with the place
// in the engine's code in brackets after it; QtWebEngine has `how` (its process
// "crashed", "was killed", "ended abnormally") and an exit code in `reason`.
function crashedTab(e) {
    const lines = [
        [["Kite Tab Integrity Check", "hi"]],
        [["Checking " + e.url, ""]],
    ]
    if (e.title && e.title !== e.url) lines.push(row("Title", e.title))
    lines.push(row("Engine", e.engine))
    const m = /^([\s\S]*) \(([^()]+:\d+:\d+)\)$/.exec(String(e.reason || ""))
    if (e.how) lines.push(row("Page process", e.how.charAt(0).toUpperCase() + e.how.substring(1) + (e.reason ? " (" + e.reason + ")" : ""), "bad"))
    else {
        lines.push(row("Page thread", "Halted", "bad"))
        if (m) { lines.push(row("Cause", m[1])); lines.push(row("At", m[2])) }
        else if (e.reason) lines.push(row("Cause", e.reason))
    }
    if (e.livedMs >= 0) lines.push(row("Page lived", duration(e.livedMs)))
    if (e.kiteKb > 0) lines.push(row("Kite's memory", e.kiteKb + "K"))
    if (e.report) lines.push(row("Report", e.report))
    lines.push(row("Time", stamp(e.at)))
    lines.push(row("Other tabs", e.how ? "Not affected" : "Not affected (pages this one opened went with it)", "ok"))
    lines.push([])
    lines.push([["TAB HALTED, TYPE RETRY AND PRESS ENTER", "hi"]])
    return lines
}

// What the rows among these lines say, as pairs of a label and a value: for the report that
// copying gives (errorreport.rs).
function facts(lines) {
    const out = []
    for (const line of lines) {
        const label = line.length === 2 ? /^  (.+?) \.{3,} $/.exec(line[0][0]) : null
        if (label) out.push([label[1], line[1][0]])
    }
    return out
}

// The line at the very bottom, after the BIOS's: date, engine and version in one word.
function serial(info, d) {
    const engine = String(info.engine || "").split(/[ ,(]/)[0].toUpperCase()
    return pad2(d.getMonth() + 1) + "/" + pad2(d.getDate()) + "/" + d.getFullYear() + "-" + engine + "-" + String(info.engineVersion || "0").replace(/[^0-9.]/g, "") + "-KITE" + String(info.version || "").replace(/\D/g, "") + "-00"
}

const HELP = [
    ["RETRY", "load the page again (also RELOAD, or F5)"],
    ["BACK", "go back to the page before"],
    ["GO <address>", "load another address, or search for words"],
    ["CLOSE", "close this tab"],
    ["COPY", "copy a report of this, for whoever looks into it (or Ctrl+C)"],
    ["COPY SCREEN", "copy what this screen says"],
    ["REPORT", "open the crash report (after a crash)"],
    ["SETUP", "open Kite's settings"],
    ["CLS", "clear the screen"],
    ["VER", "say what this is"],
]

function help() {
    const lines = [[["This screen understands:", ""]]]
    for (const h of HELP) lines.push([["  " + h[0].padEnd(14), "hi"], [h[1], ""]])
    return lines
}

// What a typed line asks for: {action, arg, lines}. Actions: "retry", "back", "go",
// "close", "copy", "copyscreen", "report", "setup", "clear", "ver", "game", "license", "" (only `lines`
// to print).
function command(input) {
    const text = String(input).trim().replace(/\s+/g, " ")
    if (text === "") return {action: "", lines: []}
    const space = text.indexOf(" ")
    const verb = (space < 0 ? text : text.substring(0, space)).toLowerCase()
    const rest = space < 0 ? "" : text.substring(space + 1)
    switch (verb) {
    case "retry": case "reload": case "r": case "again": case "refresh":
        return {action: "retry", lines: []}
    case "back": case "b":
        return {action: "back", lines: []}
    case "go": case "open": case "load":
        if (rest === "") return {action: "", lines: [[["GO where? Give an address, as in GO example.org", ""]]]}
        return {action: "go", arg: rest, lines: []}
    case "close": case "exit": case "bye":
        return {action: "close", lines: []}
    case "copy":
        return {action: /^(screen|text|all)$/i.test(rest) ? "copyscreen" : "copy", lines: []}
    case "report":
        return {action: "report", lines: []}
    case "setup": case "settings":
        return {action: "setup", lines: []}
    case "cls": case "clear":
        return {action: "clear", lines: []}
    case "help": case "?": case "h": case "dir":
        return {action: "", lines: help()}
    case "ver": case "version":
        return {action: "ver", lines: []}
    case "zork": case "zork1":
        return {action: "game", lines: []}
    // (The licence the game's story comes under.)
    case "license": case "licence":
        return {action: "license", lines: []}
    case "play":
        if (rest === "" || /^zork ?(1|i)?$/i.test(rest)) return {action: "game", lines: []}
        break
    // (Zork's own answers to the old magic words: a way in for those who try them.)
    case "xyzzy": case "plugh":
        return {action: "", lines: [[["A hollow voice says \"Fool.\"", ""]]]}
    }
    return {action: "", lines: [[["I don't know the word \"" + verb + "\". Type HELP for the words I know.", ""]]]}
}

// A line of pieces as plain text.
function plain(line) { return line.map(p => p[0]).join("") }

// Lines as rich text for a text box that keeps spaces: each piece in its tone's colour.
function rich(lines, colours) {
    const escape = s => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    const colour = tone => tone && (tone.charAt(0) === "#" ? tone : colours[tone])
    return lines.map(line => line.map(p => colour(p[1]) ? "<span style=\"color:" + colour(p[1]) + "\">" + escape(p[0]) + "</span>" : escape(p[0])).join("")).join("\n")
}

// The status line of the game: the place at the left, score and moves at the right.
function gameStatus(status, columns) {
    if (!status) return ""
    const right = status.time ? "Time: " + status.first + ":" + pad2(status.second) : "Score: " + status.first + "  Moves: " + status.second
    const left = " " + status.place
    const gap = Math.max(2, columns - left.length - right.length - 1)
    return left + " ".repeat(gap) + right + " "
}

// The end of a long text: its last `keep` characters, from a line's start.
function tail(text, keep) {
    if (text.length <= keep) return text
    const cut = text.indexOf("\n", text.length - keep)
    return cut < 0 ? text.substring(text.length - keep) : text.substring(cut + 1)
}
