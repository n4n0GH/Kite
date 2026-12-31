import QtQuick
import QtQuick.Controls as QQC2
import "plaintext.js" as PlainText

// A field's suggestions (its <datalist>) on a page QtWebEngine shows, in place of its own
// list (cpp/qmlguard.h), which takes the page's text for markup. QtWebEngine sets
// `controller` and `itemHeight`, and opens and closes it.
QQC2.Popup {
    id: root
    closePolicy: QQC2.Popup.NoAutoClose

    property var controller: null
    property int itemHeight: 0
    signal selected(int index)
    signal accepted()
    function setCurrentIndex(index) { list.currentIndex = index }

    ListView {
        id: list
        anchors.fill: parent
        clip: true
        model: root.controller ? root.controller.model : null
        currentIndex: -1
        delegate: QQC2.ItemDelegate {
            required property var model
            required property int index
            width: ListView.view.width
            height: root.itemHeight
            text: PlainText.plain(model.display)
            highlighted: ListView.isCurrentItem
            onHoveredChanged: if (hovered) root.selected(index)
            onClicked: root.accepted()
        }
    }
}
