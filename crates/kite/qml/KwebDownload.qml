import QtQuick
import QtWebEngine
import org.kde.kite

// A download of a kweb page's (crates/kweb/src/downloads.rs), standing in for QtWebEngine's
// WebEngineDownloadRequest: what Main.onDownloadRequested and the downloads panel read and
// call is here under the same names, so a kweb download goes the way of any other (where
// it goes, asking, the panel, the notification). The engine has the file on its way
// already; accept() names its place. It cannot be paused (the response keeps coming):
// `canPause` is false and the panel shows no button for it. One that broke off is
// fetched again by resume(), as QtWebEngine's are. The engine is asked by the download's
// number (Browser.kwebDownload), not through the page, which may be gone by then.
QtObject {
    id: download

    // The KwebView the page is shown in (its tab's `view`), and the engine's number.
    required property var page
    required property string kwebId

    property url url
    property string mimeType
    property string suggestedFileName
    property string downloadFileName: suggestedFileName
    property string downloadDirectory
    property real totalBytes: -1
    property real receivedBytes: 0
    property int state: WebEngineDownloadRequest.DownloadRequested
    property bool isFinished: false
    readonly property bool isPaused: false
    readonly property bool canPause: false
    readonly property bool isSavePageDownload: false
    readonly property int savePageFormat: WebEngineDownloadRequest.UnknownSaveFormat
    readonly property var view: page
    property string interruptReasonString: ""
    // (Of QtWebEngine's reasons the two kweb tells apart: the network, the file.)
    property int interruptReason: WebEngineDownloadRequest.NoReason

    function accept() {
        if (state !== WebEngineDownloadRequest.DownloadRequested) return
        if (Browser.kwebDownload("accept", kwebId, downloadDirectory + "/" + downloadFileName) !== "1") {
            // (It broke off before it had a place, or has none it can be written to.)
            _refused = JSON.parse(Browser.kwebDownload("state", kwebId, "")).state === "failed" ? "failed" : "failed_file"
            if (_refused === "failed_file") Browser.kwebDownload("cancel", kwebId, "")
        }
        state = WebEngineDownloadRequest.DownloadInProgress
        // (What it comes to is told from the timer, not from here: whoever accepts it
        // listens for that after accepting, as QtWebEngine's are only heard of later. One
        // that had no place told it here, was heard by nobody, and stayed under way.)
        watch.running = true
    }
    // (Also for one that broke off: what the engine kept of its file goes with it.)
    function cancel() {
        if (isFinished) return
        Browser.kwebDownload("cancel", kwebId, "")
        watch.running = false
        state = WebEngineDownloadRequest.DownloadCancelled
        isFinished = true
        Browser.kwebDownload("forget", kwebId, "")
    }
    function pause() {}
    // One that broke off is fetched again: the rest of it, where the server allows that,
    // else from its start. If the engine cannot ask for it again it stays interrupted.
    function resume() {
        if (isFinished || state !== WebEngineDownloadRequest.DownloadInterrupted) return
        if (Browser.kwebDownload("retry", kwebId, "") !== "1") return
        state = WebEngineDownloadRequest.DownloadInProgress
        watch.running = true
    }

    // Why the engine would not write it where it was to go ("failed", "failed_file"; "": it does).
    property string _refused: ""
    // How far it is, from the engine.
    function follow() {
        const s = JSON.parse(Browser.kwebDownload("state", kwebId, ""))
        if (_refused) s.state = _refused
        // (Fetched again from its start, its size may be another, or not known now.)
        totalBytes = s.total
        receivedBytes = s.received
        if (s.state === "complete") {
            state = WebEngineDownloadRequest.DownloadCompleted
            isFinished = true
        } else if (s.state === "failed" || s.state === "failed_file" || s.state === "unknown") {
            interruptReasonString = s.state === "failed_file" ? "The file could not be written" : "The download failed"
            interruptReason = s.state === "failed_file" ? WebEngineDownloadRequest.FileFailed : WebEngineDownloadRequest.NetworkFailed
            state = WebEngineDownloadRequest.DownloadInterrupted
        } else if (s.state === "cancelled") {
            state = WebEngineDownloadRequest.DownloadCancelled
            isFinished = true
        }
        // (One that broke off is kept by the engine, to go on from: until cancel().)
        if (isFinished || state === WebEngineDownloadRequest.DownloadInterrupted) watch.running = false
        if (isFinished) Browser.kwebDownload("forget", kwebId, "")
    }
    property Timer watch: Timer {
        interval: 250
        repeat: true
        onTriggered: download.follow()
    }
}
