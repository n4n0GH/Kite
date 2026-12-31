import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "ytdl.js" as Ytdl

// Video Download in a browser window: on the page of a YouTube video or of a post on
// X, a button in the address bar (only while yt-dlp is installed), and its popup to
// choose the quality and start. From there on the video is one of Kite's downloads
// (YouTubeDownloadApp.qml), in the toolbar's downloads panel and the Library.
Item {
    id: root
    property var win
    property var app
    property var plugin

    // The plugin's item for the whole browser (made along with this one).
    property var store: null
    Component.onCompleted: Qt.callLater(() => root.store = root.app.pluginAppItem(root.plugin.id))

    readonly property var tab: win.currentTab
    readonly property string video: tab ? Ytdl.videoUrl(tab.url) : ""
    readonly property bool available: !!store && store.program !== "" && video !== ""
    // What became of this video, if it was asked for this session.
    readonly property var job: { if (!store || !video) return null; store.jobs; return store.findFor(video, win.privateMode) }
    readonly property bool looking: !!job && job.state === "looking"
    readonly property bool coming: !!job && (job.state === "running" || job.state === "paused")
    readonly property bool done: !!job && job.state === "done"
    readonly property bool failed: !!job && job.state === "failed"
    // It is in the list of downloads now, which is where to look: the popup has done its part.
    onComingChanged: if (coming) popup.close()

    // The address bar's button (BrowserWindow.pluginLocationButtons). The list
    // changes only when the button comes or goes; what it says follows the
    // download through its functions.
    readonly property var locationButtons: available ? [{
        icon: "download",
        text: () => root.looking ? "Looking for the video…"
            : root.coming ? (root.job.state === "paused" ? "Download paused" : "Downloading: " + root.percent(root.job.download) + "%")
            : root.done ? "Downloaded" : "Download this video",
        highlighted: () => root.looking || root.coming || root.done,
        run: button => root.openPopup(button)
    }] : []

    function percent(d) { return d && d.totalBytes > 0 ? Math.min(100, Math.floor(d.receivedBytes * 100 / d.totalBytes)) : 0 }

    function runAction(id) {
        if (id !== "youtube-download.download") return
        if (!store || store.program === "") { win.toast("Video Download: yt-dlp isn't installed", plugin.icon); return }
        if (!video) { win.toast("Video Download: this is neither a YouTube video nor a post on X", plugin.icon); return }
        if (looking || coming) { win.toast("This video is being downloaded", plugin.icon); return }
        const title = Ytdl.titleOf(tab.title)
        if (download(app.pluginSetting(plugin, "quality"))) win.toast(title ? "Downloading “" + title + "”" : "Downloading the video", plugin.icon)
    }
    function download(quality) {
        if (store.start(video, Ytdl.titleOf(tab.title), quality, win.privateMode)) return true
        win.toast("Video Download: yt-dlp didn't start", plugin.icon)
        return false
    }

    function openPopup(button) {
        popup.parent = button
        popup.x = button.width - popup.width
        popup.y = button.height + Kirigami.Units.smallSpacing
        quality.currentIndex = Math.max(0, Ytdl.QUALITIES.findIndex(q => q.k === app.pluginSetting(plugin, "quality")))
        popup.open()
    }
    // The toolbar's downloads panel; the Library's page where that button was taken off.
    function showDownloads() {
        popup.close()
        if (win.downloadsButton) win.downloadsButton.clicked()
        else app.showLibrary("downloads")
    }

    QQC2.Popup {
        id: popup
        width: Kirigami.Units.gridUnit * 20
        padding: Kirigami.Units.largeSpacing
        // (What goes wrong with this video is said here while it is open.)
        readonly property string about: opened ? root.video : ""
        onAboutChanged: if (root.store) root.store.watched = about
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading {
                level: 4
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: root.job ? root.job.title : root.tab ? Ytdl.titleOf(root.tab.title) : ""
            }

            // Not started, or failed: what to save.
            RowLayout {
                visible: !root.job || root.failed
                QQC2.Label { text: "Quality:" }
                QQC2.ComboBox {
                    id: quality
                    Layout.fillWidth: true
                    model: Ytdl.QUALITIES
                    textRole: "t"
                    valueRole: "k"
                }
            }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: root.failed
                type: Kirigami.MessageType.Error
                // (It can have a site's own words in it, and this item takes markup.)
                text: root.job ? "<span>" + root.job.error.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/\n/g, "<br>") + "</span>" : ""
            }
            QQC2.Label {
                Layout.fillWidth: true
                visible: !!root.store && !root.store.ffmpeg && (!root.job || root.failed)
                wrapMode: Text.Wrap
                opacity: 0.7
                font: Kirigami.Theme.smallFont
                text: "Without ffmpeg, the best quality with video and sound in one file (often 720p)."
            }

            // Not in the list of downloads yet: yt-dlp takes a few seconds to find it.
            RowLayout {
                visible: root.looking
                QQC2.BusyIndicator { running: root.looking && popup.visible; Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium; Layout.preferredHeight: Layout.preferredWidth }
                QQC2.Label { Layout.fillWidth: true; text: "Looking for the video…" }
            }
            QQC2.Label {
                Layout.fillWidth: true
                visible: root.coming
                wrapMode: Text.Wrap
                text: "This video is in your downloads."
            }

            // Saved.
            QQC2.Label {
                Layout.fillWidth: true
                visible: root.done
                wrapMode: Text.Wrap
                text: {
                    if (!root.done) return ""
                    const name = "“" + root.job.file.substring(root.job.file.lastIndexOf("/") + 1) + "”"
                    return (root.job.files > 1 ? root.job.files + " videos saved, the last as " + name
                          : root.job.files > 0 ? "Saved as " + name
                          : "It was saved before, as " + name + ", and is left as it is. For another quality, move or rename that file first") + "."
                        + (root.job.error ? "\n" + root.job.error : "")
                }
                textFormat: Text.PlainText
            }

            RowLayout {
                Layout.alignment: Qt.AlignRight
                QQC2.Button {
                    visible: !root.job || root.failed
                    text: root.job ? "Try Again" : "Download"
                    icon.name: "download"
                    onClicked: root.download(quality.currentValue)
                }
                QQC2.Button {
                    visible: root.looking
                    text: "Stop"
                    icon.name: "process-stop"
                    onClicked: root.store.stopLooking(root.video)
                }
                QQC2.Button {
                    visible: root.coming
                    text: "Show Downloads"
                    icon.name: "download"
                    onClicked: root.showDownloads()
                }
                QQC2.Button {
                    visible: root.done
                    text: "Show in Folder"
                    icon.name: "folder-open"
                    onClicked: { root.store.showFolder(root.job.file); popup.close() }
                }
                QQC2.Button {
                    visible: root.done
                    text: "Open"
                    icon.name: "document-open-symbolic"
                    onClicked: { root.store.showFile(root.job.file); popup.close() }
                }
                QQC2.Button {
                    visible: root.done
                    text: "Download Again"
                    icon.name: "view-refresh"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: root.store.forget(root.video)
                    QQC2.ToolTip.text: text; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }
    }
}
