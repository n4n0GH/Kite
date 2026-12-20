import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

// "Copy Details" on an error page of Kite's: a report of it for whoever looks into it
// (WebTab.copyErrorReport). Says for a moment that it is done.
QQC2.Button {
    id: button
    signal copy()
    Layout.alignment: Qt.AlignHCenter
    flat: true
    icon.name: done.running ? "dialog-ok" : "edit-copy"
    text: done.running ? "Copied" : "Copy Details"
    onClicked: { copy(); done.restart() }
    Timer { id: done; interval: 2000 }
}
