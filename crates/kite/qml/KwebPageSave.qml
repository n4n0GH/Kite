import QtQuick
import QtWebEngine
import org.kde.kite

// A page kweb shows, being saved complete or as MHTML (KwebPage.qml savePage): a job of
// Kite's (pagesave.rs) that fetches its pictures, style sheets, scripts and fonts and
// writes the page. It answers as QtWebEngine's downloads do, so Kite's downloads list and
// notices take it as one (Main.startDownload). It can't be paused.
QtObject {
    id: save
    required property string jobId
    property url url
    readonly property string mimeType: savePageFormat === WebEngineDownloadRequest.MimeHtmlSaveFormat ? "multipart/related" : "text/html"
    property string suggestedFileName: downloadFileName
    property string downloadFileName
    property string downloadDirectory
    property real totalBytes: -1
    property real receivedBytes: 0
    property int state: WebEngineDownloadRequest.DownloadRequested
    property bool isFinished: false
    readonly property bool isPaused: false
    readonly property bool canPause: false
    readonly property bool isSavePageDownload: true
    property int savePageFormat: WebEngineDownloadRequest.CompleteHtmlSaveFormat
    readonly property var view: null
    property string interruptReasonString: ""

    function accept() {
        if (state !== WebEngineDownloadRequest.DownloadRequested) return
        state = WebEngineDownloadRequest.DownloadInProgress
        watch.running = true
    }
    function cancel() {
        if (isFinished) return
        Browser.cancelPageSave(jobId)
    }
    function pause() {}
    function resume() {}

    function follow() {
        const s = JSON.parse(Browser.pageSaveState(jobId))
        receivedBytes = s.received || 0
        if (!s.done) return
        watch.running = false
        if (!s.ok) interruptReasonString = s.error === "cancelled" ? "" : (s.error || "The page could not be saved")
        state = s.ok ? WebEngineDownloadRequest.DownloadCompleted
              : s.error === "cancelled" ? WebEngineDownloadRequest.DownloadCancelled : WebEngineDownloadRequest.DownloadInterrupted
        if (s.ok) totalBytes = receivedBytes
        isFinished = true
    }
    property Timer watch: Timer { interval: 300; repeat: true; onTriggered: save.follow() }
}
