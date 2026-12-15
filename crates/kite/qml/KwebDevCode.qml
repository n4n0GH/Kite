import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Text to read in kweb's developer tools (Sources, and the network's Preview and
// Response): its lines numbered, selectable, and coloured by KDE's syntax highlighting
// (KwebDevHighlight.qml, where the module is there and the text isn't long).
QQC2.ScrollView {
    id: view
    // (Code is on the background of the user's scheme for views: in a private window
    // too, not its purple.)
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    background: Rectangle { color: view.dev.codeBackground }

    // The tools (KwebDevTools), the text, and what it is: "doc" (HTML), "xml", "script",
    // "sheet", "json", or "" (plain, no colours).
    required property var dev
    property string text: ""
    property string kind: ""
    property int mostColoured: 200000
    // More for the right button's menu, from the panel ({text, icon, copy | run}).
    property var moreItems: []
    // A line marked (from 1; 0: none), as one a console line points to.
    property int markLine: 0

    // Brings line `n` (from 1) into sight, a third of the way down, and marks it.
    function goToLine(n) {
        if (n <= 0) return
        let at = 0
        for (let i = 1; i < n && at >= 0; i++) {
            at = text.indexOf("\n", at)
            if (at >= 0) at++
        }
        if (at < 0) return
        const r = code.positionToRectangle(at)
        markLine = n
        markBar.y = lines.topPadding + r.y
        markBar.height = r.height
        flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, markBar.y - flick.height / 3))
        flick.contentX = 0
    }
    onTextChanged: markLine = 0

    readonly property string numbers: {
        const body = text
        let n = 1
        for (let i = body.indexOf("\n"); i >= 0; i = body.indexOf("\n", i + 1)) n++
        if (body === "" || n > 30000) return ""
        let out = "1"
        for (let i = 2; i <= n; i++) out += "\n" + i
        return out
    }

    Flickable {
        id: flick
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: lines.width
        contentHeight: lines.height
        // (In here: a ScrollView takes a Flickable for its content only when that is all
        // it holds.)
        KwebDevCopyMenu { id: codeMenu }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: codeMenu.show(code, [{text: "Copy All", icon: "edit-copy", copy: view.text}].concat(view.moreItems))
        }
        // (Behind the text.)
        Rectangle {
            id: markBar
            visible: view.markLine > 0
            x: 0
            width: Math.max(flick.width, lines.width)
            color: Qt.alpha(Kirigami.Theme.highlightColor, 0.25)
        }
        Row {
            id: lines
            spacing: Kirigami.Units.largeSpacing
            leftPadding: Kirigami.Units.smallSpacing
            topPadding: Kirigami.Units.smallSpacing
            bottomPadding: Kirigami.Units.smallSpacing
            rightPadding: Kirigami.Units.largeSpacing
            Text {
                visible: text !== ""
                horizontalAlignment: Text.AlignRight
                textFormat: Text.PlainText
                font.family: view.dev.mono
                color: view.dev.dimColor
                text: view.numbers
            }
            TextEdit {
                id: code
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                font.family: view.dev.mono
                color: view.dev.codeText
                selectedTextColor: Kirigami.Theme.highlightedTextColor
                selectionColor: Kirigami.Theme.highlightColor
                text: view.text
            }
        }
    }
    Loader {
        active: view.kind !== "" && view.text !== "" && view.text.length <= view.mostColoured
        source: "KwebDevHighlight.qml"
        onLoaded: {
            item.target = code
            item.kind = Qt.binding(() => view.kind)
            item.dark = Qt.binding(() => Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark)
        }
    }
}
