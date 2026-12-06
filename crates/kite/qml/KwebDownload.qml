import QtQuick
import QtWebEngine

// A download of a kweb page's (crates/kweb/src/downloads.rs), standing in for QtWebEngine's
// WebEngineDownloadRequest: what Main.onDownloadRequested and the downloads panel read and
// call is here under the same names, so a kweb download goes the way of any other (where
// it goes, asking, the panel, the notification). The engine has the file on its way
// already; accept() names its place. It cannot be paused (the response keeps coming):
// `canPause` is false and the panel shows no button for it.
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

    function accept() {
        if (state !== WebEngineDownloadRequest.DownloadRequested) return
        if (!page.acceptDownload(kwebId, downloadDirectory + "/" + downloadFileName)) {
            interruptReasonString = "The file could not be written"
            state = WebEngineDownloadRequest.DownloadInterrupted
            return
        }
        state = WebEngineDownloadRequest.DownloadInProgress
        // (What it comes to is told from the timer, not from here: whoever accepts it
        // listens for that after accepting, as QtWebEngine's are only heard of later.)
        watch.running = true
    }
    function cancel() {
        if (isFinished) return
        page.cancelDownload(kwebId)
        watch.running = false
        state = WebEngineDownloadRequest.DownloadCancelled
        isFinished = true
        page.forgetDownload(kwebId)
    }
    function pause() {}
    function resume() {}

    // How far it is, from the engine.
    function follow() {
        const s = page.downloadState(kwebId)
        if (s.total >= 0) totalBytes = s.total
        receivedBytes = s.received
        if (s.state === "complete") {
            state = WebEngineDownloadRequest.DownloadCompleted
            isFinished = true
        } else if (s.state === "failed" || s.state === "unknown") {
            interruptReasonString = "The download failed"
            state = WebEngineDownloadRequest.DownloadInterrupted
        } else if (s.state === "cancelled") {
            state = WebEngineDownloadRequest.DownloadCancelled
            isFinished = true
        }
        if (isFinished || state === WebEngineDownloadRequest.DownloadInterrupted) {
            watch.running = false
            page.forgetDownload(kwebId)
        }
    }
    property Timer watch: Timer {
        interval: 250
        repeat: true
        onTriggered: download.follow()
    }
}
