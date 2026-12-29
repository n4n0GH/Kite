import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

// permissions.request() prompt; or, with `req.refused`, that Kite has nothing to give there.
Window {
    id: dlg
    property var req: ({})
    property var callback: null
    width: Kirigami.Units.gridUnit * 24
    height: layout.implicitHeight + Kirigami.Units.gridUnit * 2
    // (No smaller than what is in it: its buttons were cut off.)
    minimumWidth: Kirigami.Units.gridUnit * 24
    minimumHeight: layout.implicitHeight + Kirigami.Units.gridUnit * 2
    readonly property bool refused: !!req.refused
    title: refused ? "Permission Not Supported" : "Extension Permission Request"
    flags: Qt.Dialog
    modality: Qt.ApplicationModal
    color: Kirigami.Theme.backgroundColor
    function ask(r, cb) { req = r; callback = cb; visible = true; raise(); requestActivate() }
    function answer(ok) { const cb = callback; callback = null; visible = false; if (cb) cb(ok) }
    onClosing: answer(false)
    ColumnLayout {
        id: layout
        anchors { fill: parent; margins: Kirigami.Units.gridUnit }
        Kirigami.Heading { textFormat: Text.PlainText; level: 3; Layout.fillWidth: true; wrapMode: Text.Wrap; text: (dlg.req.name || "An extension") + (dlg.refused ? " can't set a proxy in Kite." : " requests additional permissions.") }
        QQC2.Label {
            visible: dlg.refused; Layout.fillWidth: true; wrapMode: Text.Wrap
            text: "It asked for the permission to control the proxy, which Kite doesn't support. With a proxy set in the extension, for a container for example, pages would still load over your normal connection."
        }
        QQC2.Label { visible: dlg.refused; Layout.fillWidth: true; wrapMode: Text.Wrap; text: "A proxy for all of Kite can be set in Settings → Privacy." }
        QQC2.Label { visible: !dlg.refused; text: "It wants to:" }
        Repeater {
            model: dlg.refused ? [] : (dlg.req.warnings && dlg.req.warnings.length) ? dlg.req.warnings : (dlg.req.permissions || [])
            delegate: QQC2.Label { textFormat: Text.PlainText; required property string modelData; text: "• " + modelData; Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
        RowLayout {
            Layout.alignment: Qt.AlignRight
            QQC2.Button { text: dlg.refused ? "OK" : "Deny"; onClicked: dlg.answer(false) }
            QQC2.Button { visible: !dlg.refused; text: "Allow"; highlighted: true; onClicked: dlg.answer(true) }
        }
    }
}
