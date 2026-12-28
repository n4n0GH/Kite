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

// What a video's file is called: "Title [id].mp4" (ytdlp.rs). The id, by which it is known
// again if the title or the ending has changed meanwhile; and the title, for people.
function idOf(path) {
    const m = /\[([^\[\]]+)\]\.[^.\/]+$/.exec(String(path))
    return m ? m[1] : String(path)
}
function nameOf(path) {
    const s = String(path)
    return s.substring(s.lastIndexOf("/") + 1).replace(/\s*\[[^\[\]]+\]\.[^.]+$/, "")
}

// A file's type, for its icon in the list of downloads.
function mimeOf(path) {
    const types = {mp4: "video/mp4", webm: "video/webm", mkv: "video/x-matroska", mov: "video/quicktime",
                   m4a: "audio/mp4", mp3: "audio/mpeg", opus: "audio/ogg", ogg: "audio/ogg", aac: "audio/aac"}
    return types[String(path).split(".").pop().toLowerCase()] || "video/mp4"
}

// Whether what yt-dlp says went wrong is the connection, so that trying again by itself
// can help. (A video that is gone, or shown only to some, stays so.)
function worthAnotherTry(message) {
    return /timed out|timeout|connection|network|name resolution|resolve host|HTTP Error 5\d\d|IncompleteRead|bytes read/i.test(String(message))
}
// And that in plain words (yt-dlp has the system's: "[Errno 101] …").
function plainly(message) {
    if (!worthAnotherTry(message)) return message
    const server = /HTTP Error (5\d\d)/i.exec(message)
    return server ? "The site couldn't send it just now (error " + server[1] + ")." : "The connection was lost."
}
