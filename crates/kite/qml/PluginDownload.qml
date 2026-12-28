import QtQuick
import QtWebEngine

// A download a plugin does itself, with a program or a way of its own (Main.addDownload;
// Video Download's are yt-dlp's), standing in for QtWebEngine's WebEngineDownloadRequest as
// KwebDownload.qml does for kweb's: under the same names, so it is in the downloads panel,
// the Library, the desktop's jobs and the notifications like any other.
//
// The plugin's item for the whole browser does the work, and is asked by
// pauseDownload(download), resumeDownload(download) (also for one that failed, and one of
// an earlier run) and cancelDownload(download). It tells how it goes with progress(),
// complete() and fail(). Asked by the plugin's id, not kept: it goes when it is turned off.
QtObject {
    id: download

    required property var app
    // The plugin's id, and what it needs to know to go on in a later run (kept in the list).
    required property string by
    property string how: ""
    // Its place in the list of downloads (0: a new one).
    property int recordId: 0

    property url url
    property string mimeType
    readonly property string suggestedFileName: downloadFileName
    property string downloadFileName
    property string downloadDirectory
    property real totalBytes: -1
    property real receivedBytes: 0
    // Whether totalBytes is only about right.
    property bool totalIsEstimate: false
    // What it is doing while the sizes don't tell ("Starting…").
    property string note: ""
    property int state: WebEngineDownloadRequest.DownloadRequested
    property bool isFinished: false
    property bool isPaused: false
    readonly property bool canPause: true
    readonly property bool isSavePageDownload: false
    readonly property int savePageFormat: WebEngineDownloadRequest.UnknownSaveFormat
    readonly property var view: null
    // (Of QtWebEngine's reasons, two: the network, which is worth another try, and what
    // another try won't change.)
    property int interruptReason: WebEngineDownloadRequest.NoReason
    property string interruptReasonString: ""

    // ---- for Kite ----------------------------------------------------------------
    function _plugin() { return app.pluginAppItem(by) }
    function accept() { if (state === WebEngineDownloadRequest.DownloadRequested) state = WebEngineDownloadRequest.DownloadInProgress }
    function cancel() {
        if (isFinished) return
        const plugin = _plugin()
        if (plugin) plugin.cancelDownload(download)
        isPaused = false
        state = WebEngineDownloadRequest.DownloadCancelled
        isFinished = true
    }
    function pause() {
        const plugin = _plugin()
        if (!plugin || isPaused || state !== WebEngineDownloadRequest.DownloadInProgress) return
        isPaused = true
        plugin.pauseDownload(download)
    }
    // Paused, or broken off. (Without its plugin it stays as it is.)
    function resume() {
        const plugin = _plugin()
        if (!plugin || isFinished || !(isPaused || state === WebEngineDownloadRequest.DownloadInterrupted)) return
        isPaused = false
        state = WebEngineDownloadRequest.DownloadInProgress
        plugin.resumeDownload(download)
    }

    // ---- for the plugin ------------------------------------------------------------
    function progress(received, total, estimate) {
        if (state !== WebEngineDownloadRequest.DownloadInProgress) return
        totalIsEstimate = estimate
        totalBytes = total > 0 ? total : -1
        receivedBytes = received
    }
    // The file is there, as `path` (its name may have become another), with `size` bytes.
    function complete(path, size) {
        if (isFinished) return
        moved(path)
        note = ""
        isPaused = false
        totalIsEstimate = false
        totalBytes = size
        receivedBytes = size
        state = WebEngineDownloadRequest.DownloadCompleted
        isFinished = true
    }
    function moved(path) {
        const at = path.lastIndexOf("/")
        downloadDirectory = path.substring(0, at)
        downloadFileName = path.substring(at + 1)
    }
    // It broke off: why, for the user, and whether trying again by itself can help. (Not
    // from inside resumeDownload(): Kite is not listening yet, Qt.callLater then.)
    function fail(why, again) {
        if (isFinished || state !== WebEngineDownloadRequest.DownloadInProgress) return
        note = ""
        isPaused = false
        interruptReasonString = why
        interruptReason = again ? WebEngineDownloadRequest.NetworkFailed : WebEngineDownloadRequest.ServerForbidden
        state = WebEngineDownloadRequest.DownloadInterrupted
    }
}
