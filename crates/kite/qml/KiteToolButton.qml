import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kite
import "rowink.js" as RowInk

// A tool button whose monochrome icon stays readable while it's pressed. Some
// styles (Hello) fill a pressed flat button with the selection colour and turn
// the contents of their own buttons to the colour for selections; Qt Quick's
// desktop style hands the style the icon in one colour, the text colour, so
// Kite's stayed dark on a dark fill. This asks the style what it fills a
// pressed button with (DesktopStyle.pressedToolButton) and picks a colour that
// reads on it from the colour scheme (rowink.js). Buttons showing a picture
// say so with `picture`, and keep its colours.
QQC2.ToolButton {
    id: button
    // The icon's colour when not pressed; "transparent" for the style's own (the
    // text colour). Use this rather than icon.color.
    property color iconTint: "transparent"
    // The icon is a picture (an extension's, say), not a monochrome theme icon.
    // (Not read from icon.source: setting icon.color changes all of `icon`.)
    property bool picture: false

    // (With only an icon, what its tooltip says is its name for screen readers.)
    Accessible.name: text !== "" ? text : QQC2.ToolTip.text

    readonly property bool filled: down && enabled && !picture
    icon.color: filled ? inkFor(iconTint) : iconTint

    // The colour for something monochrome drawn on the button (an icon of its
    // own contentItem), `wanted` when not pressed.
    function inkFor(wanted) {
        const plain = Qt.colorEqual(wanted, "transparent") ? Kirigami.Theme.textColor : wanted
        return down && enabled ? RowInk.pressedInk(Kirigami.Theme, plain, DesktopStyle.pressedToolButton) : wanted
    }
}
