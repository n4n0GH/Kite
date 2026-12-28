.pragma library
// Video Download: the rules, without QML (tested with node: ytdl.test.js).

// Whether an address shows a single YouTube video or a post on X (so the button
// appears): its canonical address, or "" otherwise. The runner (ytdlp.rs) makes the
// same address again in Rust before anything runs; this is only for the UI. (Whether
// a post has a video, its address doesn't say: yt-dlp does, when asked.)
function videoUrl(url) {
    const s = String(url)
    const post = /^https?:\/\/(?:www\.|mobile\.|m\.)?(?:x|twitter)\.com\/(?:i\/web|[^\/?#]+)\/status\/([1-9]\d{0,18})(?=$|[\/?#])(?:\/video\/([1-9])(?=$|[\/?#]))?/i.exec(s)
    if (post) return "https://x.com/i/status/" + post[1] + (post[2] ? "/video/" + post[2] : "")
    const id = /^https?:\/\/(?:www\.|m\.|music\.)?youtube\.com\/watch\?(?:[^#]*&)?v=([\w-]{11})(?![\w-])/i.exec(s)
        || /^https?:\/\/(?:www\.|m\.)?youtube\.com\/(?:shorts|live)\/([\w-]{11})(?![\w-])/i.exec(s)
        || /^https?:\/\/youtu\.be\/([\w-]{11})(?![\w-])/i.exec(s)
    return id ? "https://www.youtube.com/watch?v=" + id[1] : ""
}

// The video's name from its tab's title ("Name - YouTube"; on X "Name on X: “What the
// post says https://t.co/abc” / X", in the language X is in).
function titleOf(tabTitle) {
    const t = String(tabTitle || "").replace(/^\(\d+\)\s*/, "").replace(/\s+-\s+YouTube$/, "").trim()
    if (!/(^| \/ )X$/.test(t)) return t
    const post = t.replace(/ ?\/? ?X$/, "").replace(/\s*https:\/\/t\.co\/\w+/g, "")
    const parts = /^(.+?) \S+ X\s?: ["“„«]\s?(.*?)\s?["”“»]$/.exec(post)
    return (parts ? parts[1] + (parts[2] ? ": " + parts[2] : "") : post).trim()
}

// What can be chosen, in Settings and before a download.
const QUALITIES = [
    {k: "best", t: "Best available"},
    {k: "1080", t: "Up to 1080p"},
    {k: "720", t: "Up to 720p"},
    {k: "480", t: "Up to 480p"},
    {k: "audio", t: "Audio only"},
]

// "12.3 MB" and the like.
function size(bytes) {
    const units = ["B", "KB", "MB", "GB"]
    let n = Number(bytes) || 0, i = 0
    while (n >= 1000 && i < units.length - 1) { n /= 1000; i++ }
    return (i ? n.toFixed(1) : String(Math.round(n))) + " " + units[i]
}
