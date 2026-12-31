import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

// A page's tooltip (the title of what the pointer rests on), letter for letter: KwebPage's,
// and in place of QtWebEngine's own (cpp/qmlguard.h), which sets `text` and the place and
// opens it. The style's tooltip takes its text for markup, and a page could have a picture
// fetched by it. Its look only is taken over here, from the template: made from the style's
// own, that one's label is there as well, with the text in it, whatever it is given to show.
T.ToolTip {
    id: tip
    objectName: "toolTip"
    Kirigami.Theme.colorSet: Kirigami.Theme.Tooltip
    Kirigami.Theme.inherit: false
    z: Kirigami.OverlayZStacking.z
    delay: 1000
    timeout: 1500
    margins: 6
    padding: 6
    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset, Math.ceil(implicitContentWidth) + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset, Math.ceil(implicitContentHeight) + topPadding + bottomPadding)
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent | T.Popup.CloseOnReleaseOutsideParent
    enter: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Kirigami.Units.longDuration; easing.type: Easing.OutCubic } }
    exit: Transition { NumberAnimation { property: "opacity"; from: 1; to: 0; duration: Kirigami.Units.longDuration; easing.type: Easing.OutCubic } }
    contentItem: Item {
        implicitWidth: Math.min(words.widest, words.contentWidth)
        implicitHeight: words.implicitHeight
        QQC2.Label {
            id: words
            // (As wide as the style's: a long address is broken anywhere.)
            readonly property real widest: Kirigami.Units.gridUnit * 14
            text: tip.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font: tip.font
            onLineLaidOut: line => { if (line.implicitWidth > widest) line.width = widest }
        }
    }
    background: Kirigami.ShadowedRectangle {
        radius: Kirigami.Units.cornerRadius
        color: Kirigami.Theme.backgroundColor
        Kirigami.Theme.colorSet: Kirigami.Theme.Tooltip
        shadow { yOffset: 4; size: 16; color: Qt.rgba(0, 0, 0, 0.2) }
        border { width: 1; color: Kirigami.ColorUtils.linearInterpolation(color, Kirigami.Theme.textColor, Kirigami.Theme.frameContrast) }
    }
}
