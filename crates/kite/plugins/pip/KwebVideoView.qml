import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// A page's video alone in the picture-in-picture window, as kweb hands it over: its
// picture, and play/pause, mute and a time bar while the pointer is on it. A click plays or
// pauses, a drag moves the window; the keys are those of the page's own video controls.
Item {
    id: root
    // The page (KwebPage.qml) and the window.
    property var page: null
    property var pip: null
    readonly property var video: page ? page.videoState : ({})
    readonly property bool live: video.duration === -1
    readonly property bool seekable: !live && video.duration > 0
    function toggle() { if (page) page.videoCommand(video.paused || video.ended ? "play" : "pause") }
    function seekTo(second) { if (page && seekable) page.videoCommand("seek", Math.max(0, Math.min(second, video.duration))) }
    function clock(seconds) {
        const s = Math.max(0, Math.floor(seconds || 0)), two = n => String(n).padStart(2, "0")
        return s >= 3600 ? Math.floor(s / 3600) + ":" + two(Math.floor(s / 60) % 60) + ":" + two(s % 60) : Math.floor(s / 60) + ":" + two(s % 60)
    }
    // Shown a while after a key too, which says what it did.
    property bool keyed: false
    Timer { id: keyedOver; interval: 1500; onTriggered: root.keyed = false }
    readonly property bool controls: (pip && pip.pointerIn) || keyed || slider.pressed

    focus: true
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_K) toggle()
        else if (event.key === Qt.Key_Left) seekTo(video.time - 5)
        else if (event.key === Qt.Key_Right) seekTo(video.time + 5)
        else if (event.key === Qt.Key_M) page.videoCommand(video.muted ? "unmute" : "mute")
        else return
        event.accepted = true
        keyed = true
        keyedOver.restart()
    }

    KwebVideo { anchors.fill: parent; page: root.page }
    TapHandler { onTapped: root.toggle() }
    DragHandler { target: null; onActiveChanged: if (active && root.pip) root.pip.startSystemMove() }

    Rectangle {
        anchors { bottom: parent.bottom; left: parent.left; right: parent.right }
        height: bar.implicitHeight + Kirigami.Units.smallSpacing * 2
        gradient: Gradient {
            GradientStop { position: 0; color: "transparent" }
            GradientStop { position: 1; color: Qt.rgba(0, 0, 0, 0.75) }
        }
        opacity: root.controls ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: Kirigami.Units.shortDuration } }
        // (A click beside the buttons is not one on the video.)
        TapHandler {}
        RowLayout {
            id: bar
            anchors { fill: parent; margins: Kirigami.Units.smallSpacing }
            KiteToolButton {
                objectName: "pipPlay"
                focusPolicy: Qt.NoFocus
                icon.name: root.video.paused || root.video.ended ? "media-playback-start" : "media-playback-pause"
                iconTint: "white"
                onClicked: root.toggle()
                QQC2.ToolTip.text: root.video.paused || root.video.ended ? "Play" : "Pause"; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.Slider {
                id: slider
                Layout.fillWidth: true
                visible: root.seekable
                focusPolicy: Qt.NoFocus
                from: 0
                to: root.seekable ? root.video.duration : 1
                // The hand's place while it is held, the video's otherwise.
                onMoved: seek.restart()
                Binding on value { when: !slider.pressed && !seek.running; value: root.video.time || 0 }
                Timer { id: seek; interval: 60; onTriggered: root.seekTo(slider.value) }
            }
            Item { Layout.fillWidth: true; visible: !root.seekable }
            QQC2.Label {
                textFormat: Text.PlainText
                text: root.live ? "Live" : root.clock(slider.pressed ? slider.value : root.video.time) + (root.width >= Kirigami.Units.gridUnit * 20 ? " / " + root.clock(root.video.duration) : "")
                color: "white"
                font.features: { "tnum": 1 }
            }
            KiteToolButton {
                objectName: "pipMute"
                focusPolicy: Qt.NoFocus
                icon.name: root.video.muted ? "audio-volume-muted" : "audio-volume-high"
                iconTint: "white"
                onClicked: root.page.videoCommand(root.video.muted ? "unmute" : "mute")
                QQC2.ToolTip.text: root.video.muted ? "Unmute" : "Mute"; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
    }
}
