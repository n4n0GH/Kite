import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// A message or a question of a page that kweb shows (KwebView.dialogRequested): `alert`,
// `confirm` and `prompt`, and whether to leave a page that asks first (`beforeunload`). The page's script stands still until it is answered, so this lies
// over the page and takes what is meant for it; the rest of the window goes on as ever.
// What it says is the page's own text, so the page's name stands over it. `answered` says
// what became of it, once.
FocusScope {
    id: root
    // {id, kind ("alert", "confirm", "prompt", "leave"), origin, message, value, again}
    required property var request
    signal answered(bool accepted, string text, bool noMore)

    readonly property bool asksText: request.kind === "prompt"
    // The page's name as its address has it, with a port of its own ("example.org",
    // "localhost:8000"); none for a page that has no address to speak of.
    readonly property string site: (/^https?:\/\/(.+)$/.exec(request.origin) || ["", ""])[1]
    // (Kite's own words: a page has none for it.)
    readonly property bool leaves: request.kind === "leave"
    readonly property string title: leaves ? "Leave This Page?" : site ? site + " says" : "This page says"
    readonly property string words: leaves ? "What you have done on it may not be saved." : request.message

    function takeFocus() {
        if (asksText) { field.forceActiveFocus(); field.selectAll() }
        // (As by the Tab key: the button shows that it has the keyboard.)
        else buttons.standardButton(QQC2.DialogButtonBox.Ok).forceActiveFocus(Qt.TabFocusReason)
    }
    property bool done: false
    function answer(accepted) {
        if (done) return
        done = true
        answered(accepted, asksText && accepted ? field.text : "", noMore.checked)
    }

    anchors.fill: parent
    z: 1000
    Kirigami.Theme.colorSet: Kirigami.Theme.Window
    Kirigami.Theme.inherit: false
    Accessible.role: Accessible.Dialog
    Accessible.name: title
    Accessible.description: words

    // (Not for a key still held from what made the page ask.)
    Keys.onReturnPressed: event => { if (!event.isAutoRepeat) answer(!cancelFocused) }
    Keys.onEnterPressed: event => { if (!event.isAutoRepeat) answer(!cancelFocused) }
    Keys.onEscapePressed: answer(false)
    // Every other key ends here: one nobody takes goes to what an item is in, the page.
    Keys.onPressed: event => event.accepted = true
    Keys.onReleased: event => event.accepted = true
    readonly property bool cancelFocused: {
        const cancel = buttons.standardButton(QQC2.DialogButtonBox.Cancel)
        return !!cancel && cancel.activeFocus
    }

    // Over the page, which takes no pointer meanwhile.
    Rectangle {
        anchors.fill: parent
        color: "black"
        opacity: 0.3
    }
    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.AllButtons
        hoverEnabled: true
        onPressed: root.takeFocus()
        onWheel: wheel => wheel.accepted = true
    }

    Kirigami.ShadowedRectangle {
        id: card
        anchors.centerIn: parent
        width: Math.min(root.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 26)
        height: Math.min(root.height - Kirigami.Units.largeSpacing * 2, content.implicitHeight + Kirigami.Units.largeSpacing * 2)
        color: Kirigami.Theme.backgroundColor
        radius: Kirigami.Units.cornerRadius
        border.width: 1
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.2)
        shadow.size: Kirigami.Units.gridUnit
        shadow.color: Qt.rgba(0, 0, 0, 0.35)
        shadow.yOffset: 2

        ColumnLayout {
            id: content
            anchors.fill: parent
            anchors.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.largeSpacing

            Kirigami.Heading {
                Layout.fillWidth: true
                level: 3
                // (A long name keeps its end, which says whose it is.)
                elide: Text.ElideLeft
                textFormat: Text.PlainText
                text: root.title
            }
            QQC2.ScrollView {
                id: scroller
                visible: root.words !== ""
                Layout.fillWidth: true
                Layout.fillHeight: true
                // A long message scrolls; in a low page all of it gives way to the buttons.
                Layout.preferredHeight: Math.min(message.implicitHeight, Kirigami.Units.gridUnit * 16)
                Layout.minimumHeight: 0
                contentWidth: availableWidth
                QQC2.Label {
                    id: message
                    width: scroller.availableWidth
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: root.words
                }
            }
            QQC2.TextField {
                id: field
                visible: root.asksText
                Layout.fillWidth: true
                Accessible.name: root.request.message
                onAccepted: root.answer(true)
                Component.onCompleted: text = root.request.value
            }
            // From a page's second dialog on.
            QQC2.CheckBox {
                id: noMore
                visible: root.request.again
                Layout.fillWidth: true
                text: "Don't let this page show more dialogs"
            }
            QQC2.DialogButtonBox {
                id: buttons
                Layout.fillWidth: true
                padding: 0
                standardButtons: root.request.kind === "alert" ? QQC2.DialogButtonBox.Ok : QQC2.DialogButtonBox.Ok | QQC2.DialogButtonBox.Cancel
                onAccepted: root.answer(true)
                onRejected: root.answer(false)
                Component.onCompleted: if (root.leaves) {
                    standardButton(QQC2.DialogButtonBox.Ok).text = "Leave"
                    standardButton(QQC2.DialogButtonBox.Cancel).text = "Stay"
                }
            }
        }
    }
}
