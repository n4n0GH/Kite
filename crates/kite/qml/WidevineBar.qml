import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.kite

// Over a page that would play protected video and found no Widevine (WebTab.qml,
// `widevineFor`): offers to download it, shows how far that is, and loads the page again
// once it is there (the page has had its answer: no).
Kirigami.InlineMessage {
    id: bar
    property var tab: null
    readonly property var app: tab.app
    readonly property var widevine: app.widevine
    readonly property string phase: widevine.running ? "running" : widevine.from !== "" ? "there" : widevine.error !== "" ? "failed" : "ask"
    visible: true
    type: phase === "failed" ? Kirigami.MessageType.Error : phase === "there" ? Kirigami.MessageType.Positive : Kirigami.MessageType.Information
    icon.name: phase === "ask" ? "dialog-question" : ""
    text: {
        if (phase === "running") return "Downloading Widevine from Google: " + (widevine.total > 0 ? Math.floor(widevine.done * 100 / widevine.total) : 0) + " %"
        if (phase === "there") return "Widevine is there now. The page has to be loaded again to play with it."
        if (phase === "failed") return "Widevine couldn't be downloaded: " + tab.escapeHtml(widevine.error)
        return "<b>" + tab.escapeHtml(tab.widevineFor ? tab.widevineFor.origin : "") + "</b> asks for Widevine, Google's module for protected video (DRM), which isn't on this computer."
    }
    function close() { tab.widevineFor = null }
    actions: [
        Kirigami.Action {
            visible: bar.phase === "ask" || bar.phase === "failed"
            text: bar.phase === "failed" ? "Try Again…" : "Download…"
            icon.name: "download"
            onTriggered: bar.app.askWidevine()
        },
        Kirigami.Action {
            visible: bar.phase === "there"
            text: "Reload Page"
            icon.name: "view-refresh"
            onTriggered: { const t = bar.tab; bar.close(); t.view.reload() }
        },
        Kirigami.Action {
            visible: bar.phase === "running"
            text: "Cancel"
            icon.name: "dialog-cancel"
            onTriggered: Browser.stopWidevineDownload()
        },
        Kirigami.Action {
            visible: bar.phase !== "running"
            text: bar.phase === "there" ? "Close" : "Not Now"
            onTriggered: { if (bar.phase !== "there") bar.app.putOffWidevine(bar.tab.widevineFor.host); bar.close() }
        },
        Kirigami.Action {
            visible: bar.phase === "ask"
            text: "Never Ask"
            icon.name: "dialog-cancel"
            onTriggered: { Browser.setSetting("engine.offerWidevine", "false"); bar.close() }
        }
    ]
}
