import QtQuick
import org.kde.kite
import "ytdl.js" as Ytdl

// Video Download (YouTube and X) for the whole browser: has the yt-dlp-only runner
// (YtDownloader) save videos, each of them a download in Kite's own list
// (Main.addDownload, PluginDownload.qml), where it is followed, paused, cancelled and
// tried again like any other. So they go on whichever window or tab they were started
// from. Turning the plugin off, or quitting, stops them; what they have so far stays,
// and trying them again goes on from there.
Item {
    id: root
    property var app
    property var plugin

    // yt-dlp's path ("" when it isn't installed; the button appears only when it
    // is), and whether ffmpeg is there (to join the best video and audio). The
    // runner reports both; checked again when Settings asks, so installing needs
    // no restart.
    property string program: ""
    property bool ffmpeg: false
    function recheck() { engine.checkTools() }

    function folder() { return app.pluginSetting(plugin, "folder") || app.setting("downloads.directory") }

    // What was asked for this session, newest last, by the video's or post's address:
    // {url, title, quality, folder, inPrivate, state ("looking": yt-dlp is finding out about
    // it | "running" | "paused" | "done" | "failed"), download (the one under way, or null),
    // files (how many were saved: a post on X can have several videos), file (the last
    // one), already (it was there before), error}.
    // Replaced, not changed in place, so what shows them follows.
    property var jobs: []
    function find(url) {
        for (let i = jobs.length - 1; i >= 0; --i) if (jobs[i].url === url) return jobs[i]
        return null
    }
    // The one a window of its kind may know of: what a private window saved is nothing to the
    // others.
    function findFor(url, inPrivate) { const j = find(url); return j && j.inPrivate === inPrivate ? j : null }
    Connections { target: root.app; function onPrivateOver() { root.jobs = root.jobs.filter(j => !j.inPrivate || root.under(j)) } }
    function update(url, changes) { jobs = jobs.map(j => j.url === url ? Object.assign({}, j, changes) : j) }
    function forget(url) { const j = find(url); if (j && !under(j)) _drop(url) }
    // Whether it is still under way.
    function under(job) { return job.state === "looking" || job.state === "running" || job.state === "paused" }

    // By address: its downloads that haven't ended (one, or those of a post that failed);
    // the one yt-dlp is at; whether yt-dlp runs for it, was told to stop, and is to be
    // started again once it has.
    property var _open: ({})
    property var _now: ({})
    property var _runs: ({})
    property var _stopped: ({})
    property var _again: ({})

    // The address whose popup is open: what goes wrong is said there then, not by the desktop.
    property string watched: ""

    // Starts saving the video at `url`. False if it is under way, or yt-dlp doesn't start.
    // The runner checks the URL and quality itself (and builds yt-dlp's arguments), so what
    // reaches it here is only ever asked for, never trusted.
    function start(url, title, quality, inPrivate) {
        const old = find(url)
        if (!program || (old && under(old))) return false
        // One that failed is gone on with, in its place in the list.
        const failed = (_open[url] || []).find(d => !d.isFinished)
        if (failed) {
            failed.how = quality
            app.retryDownload(failed.recordId)
            return true
        }
        jobs = jobs.filter(j => j.url !== url).concat([{url: url, title: title || url, quality: quality, folder: folder(), inPrivate: !!inPrivate,
            state: "looking", download: null, files: 0, file: "", already: false, error: ""}])
        _open[url] = []
        if (_launch(url)) return true
        _drop(url)
        return false
    }
    // Stops one that is still being looked for (a download is cancelled in the list).
    function stopLooking(url) {
        const j = find(url)
        if (!j || j.state !== "looking") return
        _halt(url)
        engine.discard(url)
        _drop(url)
    }

    function _launch(url) {
        const j = find(url)
        // (Still ending from before: as soon as it has.)
        if (_runs[url]) { _again[url] = true; return true }
        if (!engine.start(url, j.quality, j.folder)) return false
        _runs[url] = true
        delete _stopped[url]
        return true
    }
    function _halt(url) {
        delete _again[url]
        delete _now[url]
        if (_runs[url]) _stopped[url] = true
    }
    function _drop(url) {
        jobs = jobs.filter(j => j.url !== url)
        delete _open[url]
        delete _now[url]
    }
    function _add(j, path) {
        const at = path.lastIndexOf("/")
        // (In the place of the same one that failed in an earlier run.)
        const before = JSON.parse(Browser.downloads()).find(r => r.by === plugin.id && r.state === "interrupted" && r.url === j.url && r.private === j.inPrivate
            && !app.failedDownloads[r.id] && Ytdl.idOf(r.path) === Ytdl.idOf(path))
        const d = app.addDownload(plugin, {recordId: before ? before.id : 0, url: j.url, how: j.quality, mimeType: Ytdl.mimeOf(path),
            downloadDirectory: path.substring(0, at), downloadFileName: path.substring(at + 1)}, j.inPrivate)
        _open[j.url].push(d)
        return d
    }
    function _fail(url, downloads, message) {
        for (const d of downloads) d.fail(Ytdl.plainly(message), Ytdl.worthAnotherTry(message))
        // (One that is tried again by itself is still under way, to the list as here.)
        const waiting = downloads.some(d => app.downloadsWaiting[d.recordId])
        update(url, {state: waiting ? "running" : "failed", error: Ytdl.plainly(message)})
    }

    // ---- asked by a download in the list (PluginDownload.qml) ---------------------
    function pauseDownload(download) {
        const url = String(download.url)
        _halt(url)
        engine.stop(url)
        update(url, {state: "paused"})
    }
    function resumeDownload(download) {
        const url = String(download.url)
        // (One of an earlier run, or from before the plugin was turned off.)
        if (!find(url)) {
            jobs = jobs.concat([{url: url, title: Ytdl.nameOf(download.downloadFileName), quality: download.how, folder: download.downloadDirectory, inPrivate: app._privateDownloads.includes(download),
                state: "running", download: null, files: 0, file: "", already: false, error: ""}])
            _open[url] = []
        }
        if (!_open[url].includes(download)) _open[url].push(download)
        update(url, {state: "running", quality: download.how, download: download, error: ""})
        download.note = "Starting…"
        if (!_launch(url)) Qt.callLater(() => root._fail(url, [download], "yt-dlp didn't start."))
    }
    // (With those of a post that were still to come: which they are only yt-dlp knows.)
    function cancelDownload(download) {
        const url = String(download.url)
        if (!(_open[url] || []).includes(download)) return
        _halt(url)
        engine.discard(url)
        _drop(url)
    }

    YtDownloader {
        id: engine
        onTools: (found, version, hasFfmpeg) => { root.program = found; root.ffmpeg = hasFfmpeg }
        onBegun: (url, path, there) => {
            const j = root.find(url)
            if (!j || root._stopped[url]) return
            // (The one before it came to nothing, and yt-dlp went on to the next.)
            const before = root._now[url]
            if (before) before.fail(j.error || "yt-dlp couldn't save this video.", false)
            delete root._now[url]
            if (there) { root.update(url, {download: null}); return }
            let d = root._open[url].find(x => !x.isFinished && Ytdl.idOf(x.downloadFileName) === Ytdl.idOf(path))
            if (d) d.moved(path)
            else d = root._add(j, path)
            d.note = "Starting…"
            root._now[url] = d
            root.update(url, {state: "running", download: d})
        }
        onProgress: (url, done, total, exact) => {
            const d = root._now[url]
            if (!d) return
            d.progress(done, total, !exact)
            // (All there; ffmpeg joins picture and sound.)
            d.note = exact && total > 0 && done >= total ? "Finishing…" : done > 0 ? "" : d.note
        }
        onSaved: (url, path, size, already) => {
            const j = root.find(url)
            if (!j) return
            const d = root._now[url] || root._open[url].find(x => !x.isFinished && Ytdl.idOf(x.downloadFileName) === Ytdl.idOf(path)) || (already ? null : root._add(j, path))
            delete root._now[url]
            if (d) {
                d.mimeType = Ytdl.mimeOf(path)
                d.complete(path, size)
                root._open[url] = root._open[url].filter(x => x !== d)
            }
            root.update(url, {file: path, files: j.files + (d ? 1 : 0), already: j.already || !d, download: null})
        }
        onFailed: (url, message) => { if (!root._stopped[url]) root.update(url, {error: message}) }
        onFinished: (url, code) => {
            delete root._runs[url]
            delete root._stopped[url]
            const again = root._again[url]
            delete root._again[url]
            const j = root.find(url)
            if (!j || (j.state === "paused" && !again)) return
            const open = root._open[url].filter(d => !d.isFinished)
            if (again) {
                root.update(url, {error: ""})
                if (!root._launch(url)) root._fail(url, open, "yt-dlp didn't start.")
                return
            }
            delete root._now[url]
            const message = j.error || "yt-dlp stopped with code " + code + "."
            if (open.length > 0) { root._fail(url, open, message); return }
            // (Some of a post's videos are better than none: then what went wrong is said too.)
            root.update(url, {state: j.file ? "done" : "failed", error: j.file && !j.error ? "" : Ytdl.plainly(message), download: null})
            if (!j.file || j.error) root._tell(j, Ytdl.plainly(message))
        }
    }
    Component.onCompleted: engine.checkTools()
    // Turned off: what is under way has failed then, and can be tried again when it is on.
    Component.onDestruction: {
        if (!app || app.quitting) return
        for (const url of Object.keys(_open)) for (const d of _open[url]) d.fail("Video Download was turned off.", false)
    }

    // What went wrong where there is no download in the list to say it.
    function _tell(job, message) {
        if (watched === job.url) return
        if (app.setting("downloads.notifications") && (!job.inPrivate || app.setting("privacy.privateNotifications")))
            app.showNotification("Video not saved", (job.inPrivate ? "" : job.title + "\n") + message, "", null, null, [], app.setting("downloads.notificationTimeout"))
        else if (app.activeWindow) app.activeWindow.toast("Video not saved: " + message, plugin.icon)
    }

    function showFile(path) { Qt.openUrlExternally(root.app.fileUrl(path)) }
    function showFolder(path) { root.app.showInFolder(path) }
}
