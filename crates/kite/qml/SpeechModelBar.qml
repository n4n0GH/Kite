import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.kite

// Over a page that would turn speech into text and has no model for it on this computer
// (WebTab.qml, `speechFor`): asks whether one may be downloaded, with its size, and shows how
// far that is. The page waits meanwhile, and goes on by itself once the model is there.
Kirigami.InlineMessage {
    id: bar
    property var tab: null
    readonly property var app: tab.app
    readonly property var wish: tab.speechFor
    readonly property var models: wish && app.speech ? app.speech.models.filter(m => wish.models.includes(m.id)) : []
    // ("over": called off, here or in Settings.)
    readonly property string phase: !wish || !wish.allowed ? "ask" : models.some(m => m.running) ? "running" : models.every(m => m.whole) ? "there" : models.some(m => m.error !== "") ? "failed" : "over"
    onPhaseChanged: if (phase === "over") Qt.callLater(() => { if (bar && bar.phase === "over") bar.close() })
    function close() { tab.speechFor = null }
    readonly property double whole: models.reduce((n, m) => n + m.size, 0)
    // (What came before a break in the line is still there.)
    readonly property double missing: models.reduce((n, m) => n + m.size - m.there, 0)
    readonly property double got: models.reduce((n, m) => n + (m.whole ? m.size : m.running ? m.done : 0), 0)
    visible: true
    type: phase === "failed" ? Kirigami.MessageType.Error : phase === "there" ? Kirigami.MessageType.Positive : Kirigami.MessageType.Information
    icon.name: phase === "ask" ? "audio-input-microphone" : ""
    text: {
        if (phase === "running") return "Downloading the speech model from Mozilla: " + app.formatBytes(got) + " of " + app.formatBytes(whole)
        if (phase === "there") return wish.again ? "The speech model is there now. Start again on the page." : "The speech model is there now."
        if (phase === "failed") return "The speech model couldn't be downloaded: " + tab.escapeHtml((models.find(m => m.error !== "") || {error: ""}).error)
        return "<b>" + tab.escapeHtml(wish ? wish.origin : "") + "</b> wants to turn speech into text. Kite does that on this computer, with a model from Mozilla that has to be downloaded once (" + app.formatBytes(missing) + ")."
    }
    // (Said, and gone again.)
    Timer { interval: 5000; running: bar.phase === "there"; onTriggered: bar.close() }
    actions: [
        Kirigami.Action {
            visible: bar.phase === "ask"
            text: "Download"
            icon.name: "download"
            onTriggered: bar.tab.allowSpeechModels()
        },
        Kirigami.Action {
            visible: bar.phase === "ask"
            text: "Not Now"
            icon.name: "dialog-cancel"
            onTriggered: bar.tab.refuseSpeechModels()
        },
        Kirigami.Action {
            visible: bar.phase === "running"
            text: "Cancel"
            icon.name: "dialog-cancel"
            onTriggered: { for (const m of bar.models) Browser.stopSpeechDownload(m.id); bar.close() }
        },
        Kirigami.Action {
            visible: bar.phase === "failed"
            text: "Try Again"
            icon.name: "view-refresh"
            onTriggered: { const missing = bar.models.filter(m => !m.whole); bar.tab.speechFor = Object.assign({}, bar.wish, {again: true}); for (const m of missing) Browser.downloadSpeechModel(m.id); bar.app.readSpeech() }
        },
        Kirigami.Action {
            visible: bar.phase === "failed" || bar.phase === "there"
            text: "Close"
            onTriggered: bar.close()
        }
    ]
}
