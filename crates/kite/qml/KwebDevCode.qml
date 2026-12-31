import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Text to read in kweb's developer tools (Sources, and the network's Preview and
// Response): its lines numbered, selectable, and coloured by KDE's syntax highlighting
// (KwebDevHighlight.qml, where the module is there).
//
// It is shown in blocks of lines, a list of which only those in sight (and a little
// around) are made: colouring and laying out a long text whole held the window still
// for seconds (a minified script laid out, 860,000 characters: no colours after six
// seconds, the window not answering), so long code was shown without colours. Each
// block is coloured by itself, from its own start (a comment or string that runs over
// a block's first line is coloured as code there). Text is selected within a block;
// the menu copies all of it.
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
    // A block longer than this is not coloured (a minified script not laid out: its
    // one line is the block).
    property int mostColoured: 60000
    // More for the right button's menu, from the panel ({text, icon, copy | run}).
    property var moreItems: []
    // A line marked (from 1; 0: none), as one a console line points to.
    property int markLine: 0
    onTextChanged: { markLine = 0; widest = 0 }

    readonly property int blockLines: 250
    // The blocks: {first: its first line's number, count, text}.
    readonly property var blocks: {
        const lines = text === "" ? [] : text.split("\n")
        const out = []
        for (let i = 0; i < lines.length; i += blockLines) {
            const part = lines.slice(i, i + blockLines)
            out.push({first: i + 1, count: part.length, text: part.join("\n")})
        }
        return out
    }
    // The numbers' column, as wide as the last number needs.
    readonly property int lineCount: blocks.length === 0 ? 0 : blocks[blocks.length - 1].first + blocks[blocks.length - 1].count - 1
    // The widest block made so far, for scrolling sideways.
    property real widest: 0

    // Brings line `n` (from 1) into sight, a third of the way down, and marks it.
    function goToLine(n) {
        if (n <= 0 || n > lineCount) return
        markLine = n
        const b = Math.floor((n - 1) / blockLines)
        list.positionViewAtIndex(b, ListView.Beginning)
        const item = list.itemAtIndex(b)
        if (item) list.contentY = Math.max(list.originY, Math.min(list.originY + list.contentHeight - list.height, item.y + item.lineY(n) - list.height / 3))
        list.contentX = 0
    }

    ListView {
        id: list
        // (In here: a ScrollView takes a Flickable for its content only when that is all
        // it holds.)
        KwebDevCopyMenu { id: codeMenu }
        TextMetrics { id: digitMetrics; font.family: view.dev.mono; text: "9".repeat(Math.max(1, String(view.lineCount).length)) }
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.AutoFlickIfNeeded
        contentWidth: Math.max(width, view.widest)
        cacheBuffer: 1500
        reuseItems: false
        model: view.blocks.length
        delegate: Item {
            id: block
            required property int index
            readonly property var part: view.blocks[index] || {first: 1, count: 0, text: ""}
            readonly property bool firstBlock: index === 0
            readonly property bool lastBlock: index === view.blocks.length - 1
            width: Math.max(list.width, row.implicitWidth)
            height: row.implicitHeight
            // Where a line of this block is, from its top.
            function lineY(n) {
                let at = 0
                for (let i = part.first; i < n && at >= 0; i++) {
                    at = part.text.indexOf("\n", at)
                    if (at >= 0) at++
                }
                return row.topPadding + code.positionToRectangle(Math.max(0, at)).y
            }
            // (Also when a block that is there gets another text.)
            readonly property real wide: row.implicitWidth
            onWideChanged: view.widest = Math.max(view.widest, wide)
            Component.onCompleted: view.widest = Math.max(view.widest, wide)
            // (Behind the text.)
            Rectangle {
                visible: view.markLine >= block.part.first && view.markLine < block.part.first + block.part.count
                width: parent.width
                // (Again once the block's text is laid out: before, every line is at its top.)
                y: visible && code.contentHeight > 0 ? block.lineY(view.markLine) : 0
                height: digitMetrics.height
                color: Qt.alpha(Kirigami.Theme.highlightColor, 0.25)
            }
            Row {
                id: row
                spacing: Kirigami.Units.largeSpacing
                leftPadding: Kirigami.Units.smallSpacing
                topPadding: block.firstBlock ? Kirigami.Units.smallSpacing : 0
                bottomPadding: block.lastBlock ? Kirigami.Units.smallSpacing : 0
                rightPadding: Kirigami.Units.largeSpacing
                Text {
                    width: digitMetrics.advanceWidth
                    horizontalAlignment: Text.AlignRight
                    textFormat: Text.PlainText
                    font.family: view.dev.mono
                    color: view.dev.dimColor
                    text: {
                        let out = String(block.part.first)
                        for (let i = 1; i < block.part.count; i++) out += "\n" + (block.part.first + i)
                        return out
                    }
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
                    text: block.part.text
                }
            }
            Loader {
                active: view.kind !== "" && block.part.text !== "" && block.part.text.length <= view.mostColoured
                source: "KwebDevHighlight.qml"
                onLoaded: {
                    item.target = code
                    item.kind = Qt.binding(() => view.kind)
                    item.dark = Qt.binding(() => Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark)
                }
            }
            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: codeMenu.show(code, [{text: "Copy All", icon: "edit-copy", copy: view.text}].concat(view.moreItems), false)
            }
        }
    }
}
