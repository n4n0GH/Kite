import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// In a field that shows an address: keeps in view whose page it is. That is what the site's
// name ends in ("www.bank.example.a-long-name.evil.example" is evil.example's), and a name can
// be longer than the field. Then the field shows the name's end, with "…" before it; else the
// address from its beginning. (Not while the user is in the field.)
Item {
    id: inView
    required property QQC2.TextField field
    // (The user is in the field's menu: what is selected stays in view.)
    property bool held: false
    readonly property bool resting: !field.activeFocus && !held
    readonly property int hostEnd: { const m = /^[a-z][a-z0-9+.-]*:\/\/[^\/?#]*/i.exec(field.text); return m ? m[0].length : 0 }
    readonly property real room: field.width - field.leftPadding - field.rightPadding
    readonly property bool cut: resting && hostEnd > 0 && room > 0 && metrics.advanceWidth(field.text.substring(0, hostEnd)) > room

    // (Setting the text or the width moves the field's view too: after that.)
    function show() {
        if (!resting) return
        field.cursorPosition = 0
        if (cut) field.cursorPosition = hostEnd
    }
    onCutChanged: show()
    onRoomChanged: show()
    onHostEndChanged: show()
    onRestingChanged: show()
    Connections { target: inView.field; function onTextChanged() { inView.show() } }
    Component.onCompleted: show()

    parent: field
    anchors { left: parent.left; leftMargin: parent.leftPadding; top: parent.top; bottom: parent.bottom }
    width: dots.width
    visible: cut
    FontMetrics { id: metrics; font: inView.field.font }
    Rectangle {
        id: dots
        anchors.verticalCenter: parent.verticalCenter
        width: more.implicitWidth + Kirigami.Units.smallSpacing
        height: more.implicitHeight
        color: inView.field.palette.base
        Text { id: more; textFormat: Text.PlainText; text: "…"; font: inView.field.font; color: inView.field.palette.text }
    }
}
