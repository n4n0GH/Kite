import QtQuick
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

// What Kite's small question windows have in common: they are as high as what is in them, and
// Esc closes them, which each takes for its "no" (onClosing).
Window {
    id: question
    default property alias content: column.data
    property alias spacing: column.spacing
    // How wide it is, in grid units; and at least.
    property real units: 24
    property real leastUnits: units
    width: Kirigami.Units.gridUnit * units
    height: column.implicitHeight + Kirigami.Units.gridUnit * 2
    // (No smaller than what is in it: its buttons were cut off.)
    minimumWidth: Kirigami.Units.gridUnit * leastUnits
    minimumHeight: column.implicitHeight + Kirigami.Units.gridUnit * 2
    flags: Qt.Dialog
    modality: Qt.ApplicationModal
    color: Kirigami.Theme.backgroundColor

    // For a "yes" that matters: not before the question has been up for a moment, so a click
    // meant for something else, which the window came up under, doesn't answer it.
    property bool armed: false
    property Timer _arming: Timer { interval: 1000; onTriggered: question.armed = true }
    function comeUp() {
        armed = false
        visible = true; raise(); requestActivate()
        _arming.restart()
    }

    Shortcut { sequences: [StandardKey.Cancel]; onActivated: question.close() }

    ColumnLayout {
        id: column
        anchors { fill: parent; margins: Kirigami.Units.gridUnit }
    }
}
