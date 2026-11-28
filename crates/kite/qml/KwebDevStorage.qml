import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// The storage of kweb's developer tools (KwebDevTools.qml): what the page's site keeps
// in localStorage and sessionStorage, and its cookies, to look at, change and remove.
//
// All of it is read and written through the page, as its own scripts would: so of the
// cookies only those scripts may see are here (not HttpOnly ones), by name and value
// alone, and a cookie that is set from here is the session's, for the whole site.
FocusScope {
    id: st

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { view.forceActiveFocus() }

    // "local", "session" or "cookies".
    property string area: "local"
    // As the script's storage() gives it: {origin, local, session, cookies: [[name, value], …], errors}.
    property var held: ({origin: "", local: [], session: [], cookies: [], errors: {}})
    property string heldText: ""
    property string filter: ""
    readonly property var entries: {
        const list = held[area] || []
        const f = filter.toLowerCase()
        return f === "" ? list : list.filter(e => e[0].toLowerCase().includes(f) || e[1].toLowerCase().includes(f))
    }
    // The chosen entry, by its name (null: none; a cookie's name can be empty).
    property var selected: null
    // The entry being rewritten, and which part of it: "key" or "value".
    property var editing: null
    property string editPart: "value"
    property bool adding: false
    property string problem: ""

    function read() {
        dev.call("storage", [], r => {
            if (!r) return
            // (Only when something changed: the list isn't made anew under the pointer.)
            const text = JSON.stringify(r)
            if (text === heldText) return
            heldText = text
            held = r
        })
    }
    onShownChanged: if (shown) read()
    // The page writes to its storage whenever it likes, and says nothing of it.
    Timer { interval: 2000; repeat: true; running: st.shown && st.visible && st.editing === null && !st.adding; onTriggered: st.read() }
    Connections {
        target: st.dev
        function onGenerationChanged() { st.heldText = ""; st.selected = null; st.editing = null; if (st.shown) st.read() }
    }
    function answer(r) {
        problem = !r ? "The page didn't answer." : r.ok === false ? r.why : ""
        read()
    }
    function put(key, value, was) {
        if (key === "" && area !== "cookies") { problem = "An entry needs a name."; return }
        dev.call("storageSet", [area, key, value, was === undefined ? null : was], answer)
        selected = key
    }
    function remove(key) { dev.call("storageRemove", [area, key], answer); selected = null }
    function commit(entry, text) {
        const part = editPart
        editing = null
        view.forceActiveFocus()
        if (part === "key") { if (text !== entry[0]) put(text, entry[1], entry[0]) }
        else if (text !== entry[1]) put(entry[0], text, entry[0])
    }
    function step(by) {
        const list = entries
        let i = list.findIndex(e => e[0] === selected) + by
        if (list.length === 0) return
        i = Math.max(0, Math.min(list.length - 1, i))
        selected = list[i][0]
        view.positionViewAtIndex(i, ListView.Contain)
    }
    readonly property real keyWidth: Math.max(Kirigami.Units.gridUnit * 6, width * 0.32)

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        QQC2.TabBar {
            id: areas
            Layout.fillWidth: true
            onCurrentIndexChanged: { st.area = ["local", "session", "cookies"][currentIndex]; st.selected = null; st.editing = null; st.adding = false; st.problem = "" }
            QQC2.TabButton { text: "Local Storage (" + st.held.local.length + ")"; width: implicitWidth }
            QQC2.TabButton { text: "Session Storage (" + st.held.session.length + ")"; width: implicitWidth }
            QQC2.TabButton { text: "Cookies (" + st.held.cookies.length + ")"; width: implicitWidth }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            Kirigami.SearchField {
                // (Ctrl+F stays the window's.)
                focusSequences: []
                Layout.fillWidth: true
                placeholderText: "Filter…"
                onTextChanged: st.filter = text.trim()
            }
            QQC2.ToolButton {
                icon.name: "list-add"
                text: "Add"
                onClicked: { st.adding = true; newKey.text = ""; newValue.text = ""; newKey.forceActiveFocus() }
            }
            QQC2.ToolButton {
                icon.name: "edit-delete"
                text: "Remove"
                display: QQC2.AbstractButton.IconOnly
                enabled: st.selected !== null
                onClicked: st.remove(st.selected)
                QQC2.ToolTip.text: "Remove the chosen entry (Delete)"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ToolButton {
                icon.name: "edit-clear-all"
                text: "Remove All"
                display: QQC2.AbstractButton.IconOnly
                enabled: (st.held[st.area] || []).length > 0
                onClicked: st.dev.call("storageClear", [st.area], st.answer)
                QQC2.ToolTip.text: st.area === "cookies" ? "Remove all cookies listed here" : "Remove everything in this storage"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ToolButton {
                icon.name: "view-refresh"
                text: "Read again"
                display: QQC2.AbstractButton.IconOnly
                onClicked: { st.heldText = ""; st.read() }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
        // A new entry: its name, its value, Enter.
        RowLayout {
            visible: st.adding
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            Layout.rightMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            function done() {
                if (newKey.text === "" && st.area !== "cookies") { newKey.forceActiveFocus(); return }
                st.adding = false
                st.put(newKey.text, newValue.text)
                view.forceActiveFocus()
            }
            QQC2.TextField {
                id: newKey
                Layout.preferredWidth: st.keyWidth
                font.family: st.dev.mono
                placeholderText: "Name"
                onAccepted: newValue.forceActiveFocus()
                Keys.onEscapePressed: { st.adding = false; view.forceActiveFocus() }
            }
            QQC2.TextField {
                id: newValue
                Layout.fillWidth: true
                font.family: st.dev.mono
                placeholderText: "Value"
                onAccepted: parent.done()
                Keys.onEscapePressed: { st.adding = false; view.forceActiveFocus() }
            }
            QQC2.Button { text: "Add"; onClicked: parent.done() }
        }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            visible: text !== ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: Kirigami.Theme.neutralTextColor
            text: st.problem !== "" ? st.problem : st.held.errors && st.held.errors[st.area] ? "The page may not use this storage: " + st.held.errors[st.area] : ""
        }
        Kirigami.Separator { Layout.fillWidth: true }
        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: nameHead.implicitHeight + Kirigami.Units.smallSpacing
            QQC2.Label { id: nameHead; x: Kirigami.Units.smallSpacing; anchors.verticalCenter: parent.verticalCenter; text: "Name"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
            QQC2.Label { x: st.keyWidth + Kirigami.Units.smallSpacing * 2; anchors.verticalCenter: parent.verticalCenter; text: "Value"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            id: view
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            focus: true
            boundsBehavior: Flickable.StopAtBounds
            reuseItems: false
            model: st.entries
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            FontMetrics { id: metrics; font.family: st.dev.mono }
            Keys.onUpPressed: st.step(-1)
            Keys.onDownPressed: st.step(1)
            Keys.onDeletePressed: if (st.selected !== null) st.remove(st.selected)
            Keys.onReturnPressed: if (st.selected !== null) { st.editPart = "value"; st.editing = st.selected }
            Keys.onEnterPressed: if (st.selected !== null) { st.editPart = "value"; st.editing = st.selected }
            Keys.onEscapePressed: st.dev.wt.focusPage()
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: view.count === 0
                text: st.filter !== "" ? "Nothing matches the filter" : st.area === "cookies" ? "No cookies the page's scripts can see" : "Nothing is kept here"
                explanation: st.held.origin ? "For " + st.held.origin : ""
            }
            delegate: Item {
                id: entry
                required property var modelData
                required property int index
                readonly property bool chosen: st.selected === modelData[0]
                readonly property bool edited: st.editing === modelData[0]
                readonly property color ink: chosen ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                width: view.width
                height: Math.round(metrics.height) + Kirigami.Units.smallSpacing * 2
                Rectangle {
                    anchors.fill: parent
                    color: entry.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : entry.index % 2 ? Qt.alpha(Kirigami.Theme.textColor, 0.03) : "transparent"
                }
                HoverHandler { id: hover }
                TapHandler {
                    onTapped: { view.forceActiveFocus(); st.selected = entry.modelData[0] }
                    // A double click rewrites the part it is on.
                    onDoubleTapped: (point, button) => { st.selected = entry.modelData[0]; st.editPart = point.position.x < valueText.x ? "key" : "value"; st.editing = entry.modelData[0] }
                }
                Text {
                    id: keyText
                    x: Kirigami.Units.smallSpacing
                    width: st.keyWidth
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !(entry.edited && st.editPart === "key")
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    font.family: st.dev.mono
                    color: entry.chosen ? entry.ink : st.dev.nameColor
                    text: entry.modelData[0]
                }
                Text {
                    id: valueText
                    x: st.keyWidth + Kirigami.Units.smallSpacing * 2
                    width: parent.width - x - Kirigami.Units.gridUnit
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !(entry.edited && st.editPart === "value")
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    font.family: st.dev.mono
                    color: entry.ink
                    // (One line of it: the whole is there to be edited.)
                    text: entry.modelData[1].length > 500 ? entry.modelData[1].substring(0, 500).replace(/\s+/g, " ") + "…" : entry.modelData[1].replace(/\s+/g, " ")
                }
                Loader {
                    active: entry.edited
                    x: st.editPart === "key" ? keyText.x : valueText.x
                    width: st.editPart === "key" ? keyText.width : valueText.width
                    anchors.verticalCenter: parent.verticalCenter
                    sourceComponent: QQC2.TextField {
                        font.family: st.dev.mono
                        topPadding: 0
                        bottomPadding: 0
                        implicitHeight: entry.height
                        text: st.editPart === "key" ? entry.modelData[0] : entry.modelData[1]
                        Component.onCompleted: { forceActiveFocus(); selectAll() }
                        onAccepted: st.commit(entry.modelData, text)
                        Keys.onEscapePressed: { st.editing = null; view.forceActiveFocus() }
                        onActiveFocusChanged: if (!activeFocus && st.editing === entry.modelData[0]) st.editing = null
                    }
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            font: Kirigami.Theme.smallFont
            opacity: 0.75
            wrapMode: Text.Wrap
            text: (st.held.origin ? st.held.origin + " — " : "") + (st.area === "cookies"
                ? "the cookies the page's scripts can see. One set or changed here is kept for the session, for the whole site."
                : "double-click a name or a value to change it.")
        }
    }
}
