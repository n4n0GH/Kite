import QtQuick

// The keys held as the button it is in was last pressed with the mouse, which a button's
// `clicked` doesn't tell (Ctrl for a new tab, say).
PointHandler {
    property int _held: 0
    acceptedButtons: Qt.LeftButton
    onActiveChanged: if (active) _held = point.modifiers
    // Taken once: a click by keyboard after it has none.
    function take() { const held = _held; _held = 0; return held }
}
