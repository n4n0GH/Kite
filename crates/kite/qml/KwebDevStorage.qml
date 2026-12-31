import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "sourcepretty.js" as Pretty

// The storage of kweb's developer tools (KwebDevTools.qml): what the page's site keeps
// in localStorage and sessionStorage, and its cookies, to look at, change and remove.
// A sidebar lists them by kind (Local Storage, Session Storage, Cookies) and name; the
// one chosen is shown in the middle, its value formatted where it is JSON, and saved
// with a button (a cookie until a date, or for the session).
//
// All of it is read and written through the page, as its own scripts would: so of the
// cookies only those scripts may see are here (not HttpOnly ones), by name and value
// alone (the page isn't told when one runs out), and a cookie set from here is for the
// whole site.
FocusScope {
    id: st

    // The tools (KwebDevTools).
    required property var dev
    property bool shown: false
    function takeFocus() { side.forceActiveFocus() }

    // As the script's storage() gives it: {origin, local, session, cookies: [[name, value], …], errors}.
    property var held: ({origin: "", local: [], session: [], cookies: [], errors: {}})
    property string heldText: ""
    property string filter: ""
    readonly property var areas: [{area: "local", title: "Local Storage"}, {area: "session", title: "Session Storage"}, {area: "cookies", title: "Cookies"}]
    // The sidebar's rows: each kind's heading, then its entries (those the filter lets
    // through), by name.
    readonly property var rows: {
        const out = [], f = filter.toLowerCase()
        for (const a of areas) {
            const list = held[a.area] || []
            out.push({kind: "group", area: a.area, title: a.title, count: list.length})
            for (const e of list)
                if (f === "" || e[0].toLowerCase().includes(f) || e[1].toLowerCase().includes(f))
                    out.push({kind: "item", area: a.area, key: e[0]})
        }
        return out
    }
    // The chosen entry: {area, key} (a cookie's name can be empty), or null; a new one
    // being made: {area, key: null}.
    property var selected: null
    readonly property var entry: {
        if (!selected || selected.key === null) return null
        return (held[selected.area] || []).find(e => e[0] === selected.key) || null
    }
    property string problem: ""
    property string saved: ""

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
    // The page writes to its storage whenever it likes, and says nothing of it. (Not
    // while something is being changed here.)
    Timer { interval: 2000; repeat: true; running: st.shown && st.visible && !editor.dirty; onTriggered: st.read() }
    Connections {
        target: st.dev
        function onGenerationChanged() { st.heldText = ""; st.selected = null; if (st.shown) st.read() }
    }
    function answer(r, then) {
        problem = !r ? "The page didn't answer." : r.ok === false ? r.why : ""
        if (problem === "" && then) then()
        heldText = ""
        read()
    }
    function choose(area, key) {
        if (editor.dirty && !(selected && selected.area === area && selected.key === key)) editor.dirty = false
        selected = {area: area, key: key}
        problem = ""
        saved = ""
    }
    // The right button on a row: an entry's name, value or both ("name=value"), and
    // removing it; on a kind's heading, all of its entries, a line each.
    KwebDevCopyMenu { id: rowCopy }
    function rowMenu(r) {
        const list = held[r.area] || []
        if (r.kind === "group") {
            rowCopy.show(null, [{text: "Copy All", icon: "edit-copy", copy: list.map(e => e[0] + "=" + e[1]).join("\n")}])
            return
        }
        const e = list.find(x => x[0] === r.key)
        if (!e) return
        rowCopy.show(null, [
            {text: "Copy Name", icon: "edit-copy", copy: e[0]},
            {text: "Copy Value", icon: "edit-copy", copy: e[1]},
            {text: "Copy Name and Value", icon: "edit-copy", copy: e[0] + "=" + e[1]},
            {text: "Remove", icon: "edit-delete", run: () => remove(r.area, r.key)}
        ])
    }
    function remove(area, key) {
        dev.call("storageRemove", [area, key], r => answer(r, () => { if (selected && selected.area === area && selected.key === key) selected = null }))
    }
    function step(by) {
        const items = rows.map((r, i) => [r, i]).filter(p => p[0].kind === "item")
        if (items.length === 0) return
        let at = items.findIndex(p => selected && p[0].area === selected.area && p[0].key === selected.key) + by
        at = Math.max(0, Math.min(items.length - 1, at))
        choose(items[at][0].area, items[at][0].key)
        side.positionViewAtIndex(items[at][1], ListView.Contain)
    }

    QQC2.SplitView {
        anchors.fill: parent
        orientation: Qt.Horizontal

        // ---- the sidebar ----
        ColumnLayout {
            QQC2.SplitView.preferredWidth: Math.max(Kirigami.Units.gridUnit * 11, st.width * 0.3)
            QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 8
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
                spacing: 2
                Kirigami.SearchField {
                    // (Ctrl+F stays the window's.)
                    focusSequences: []
                    Layout.fillWidth: true
                    placeholderText: "Filter…"
                    onTextChanged: st.filter = text.trim()
                }
                KiteToolButton {
                    icon.name: "view-refresh"
                    text: "Read again"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: { st.heldText = ""; st.read() }
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            ListView {
                id: side
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                focus: true
                boundsBehavior: Flickable.StopAtBounds
                reuseItems: false
                model: st.rows
                QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: sideBar }
                FontMetrics { id: metrics; font.family: st.dev.mono }
                Keys.onUpPressed: st.step(-1)
                Keys.onDownPressed: st.step(1)
                Keys.onDeletePressed: if (st.entry) st.remove(st.selected.area, st.selected.key)
                Keys.onReturnPressed: if (st.entry) valueEdit.forceActiveFocus()
                Keys.onEscapePressed: st.dev.wt.focusPage()
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool group: modelData.kind === "group"
                    readonly property bool chosen: !group && !!st.selected && st.selected.area === modelData.area && st.selected.key === modelData.key
                    width: side.width - (sideBar.visible ? sideBar.width : 0)
                    height: group ? groupLabel.implicitHeight + Kirigami.Units.smallSpacing * 2 : Math.round(metrics.height) + Kirigami.Units.smallSpacing * 2
                    Rectangle {
                        anchors.fill: parent
                        color: row.group ? Qt.alpha(Kirigami.Theme.textColor, 0.06)
                             : row.chosen ? Kirigami.Theme.highlightColor : hover.hovered ? Qt.alpha(Kirigami.Theme.highlightColor, 0.15) : "transparent"
                    }
                    HoverHandler { id: hover }
                    TapHandler { enabled: !row.group; onTapped: { side.forceActiveFocus(); st.choose(row.modelData.area, row.modelData.key) } }
                    TapHandler { acceptedButtons: Qt.RightButton; onTapped: st.rowMenu(row.modelData) }
                    // A kind's heading, how many it has, and a button to add one.
                    RowLayout {
                        visible: row.group
                        anchors.fill: parent
                        anchors.leftMargin: Kirigami.Units.smallSpacing
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label {
                            id: groupLabel
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            font.bold: true
                            text: row.group ? row.modelData.title : ""
                        }
                        QQC2.Label {
                            text: row.group ? String(row.modelData.count) : ""
                            opacity: 0.6
                            font: Kirigami.Theme.smallFont
                        }
                        KiteToolButton {
                            icon.name: "edit-clear-all"
                            text: "Remove all of " + (row.group ? row.modelData.title : "")
                            display: QQC2.AbstractButton.IconOnly
                            visible: row.group && row.modelData.count > 0
                            implicitHeight: groupLabel.implicitHeight + 4
                            implicitWidth: implicitHeight
                            onClicked: st.dev.call("storageClear", [row.modelData.area], r => st.answer(r, () => { if (st.selected && st.selected.area === row.modelData.area) st.selected = null }))
                            QQC2.ToolTip.text: row.group && row.modelData.area === "cookies" ? "Remove all cookies listed here" : text
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }
                        KiteToolButton {
                            icon.name: "list-add"
                            text: "Add to " + (row.group ? row.modelData.title : "")
                            display: QQC2.AbstractButton.IconOnly
                            implicitHeight: groupLabel.implicitHeight + 4
                            implicitWidth: implicitHeight
                            onClicked: { st.choose(row.modelData.area, null); nameField.forceActiveFocus() }
                            QQC2.ToolTip.text: text
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }
                    }
                    // An entry, by its name.
                    Text {
                        visible: !row.group
                        x: Kirigami.Units.gridUnit
                        width: parent.width - x - Kirigami.Units.smallSpacing
                        anchors.verticalCenter: parent.verticalCenter
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        font.family: st.dev.mono
                        color: row.chosen ? Kirigami.Theme.highlightedTextColor : st.dev.nameColor
                        font.italic: !row.group && row.modelData.key === ""
                        text: row.group ? "" : row.modelData.key === "" ? "(no name)" : row.modelData.key
                    }
                }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            QQC2.Label {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                elide: Text.ElideMiddle
                text: st.held.origin || ""
            }
        }

        // ---- the chosen entry ----
        Item {
            id: editor
            QQC2.SplitView.fillWidth: true
            // Changed here and not saved yet.
            property bool dirty: false
            onDirtyChanged: if (dirty) st.saved = ""
            // A new entry (its kind is the chosen one's).
            readonly property bool making: !!st.selected && st.selected.key === null
            readonly property string areaTitle: st.selected ? (st.areas.find(a => a.area === st.selected.area) || {title: ""}).title : ""
            // Whether the value is JSON (an object or a list), shown formatted then.
            readonly property bool isJson: !!st.entry && /^\s*[\[{]/.test(st.entry[1]) && readsAsJson(st.entry[1])
            function readsAsJson(t) { try { JSON.parse(t); return true } catch (e) { return false } }
            property bool formatted: true
            // The entry's text in the fields: when another is chosen, or when the page
            // changed it and nothing here is unsaved.
            function load() {
                if (dirty) return
                nameField.text = st.entry ? st.entry[0] : ""
                valueEdit.text = !st.entry ? "" : isJson && formatted ? Pretty.json(st.entry[1]) : st.entry[1]
                expiresField.text = ""
                dirty = false
            }
            Connections {
                target: st
                function onSelectedChanged() { editor.dirty = false; editor.load() }
                function onEntryChanged() { editor.load() }
            }
            // (Switched: shown afresh, what was changed and not saved let go.)
            onFormattedChanged: { dirty = false; load() }
            // What is to be written: the value as it is in the field (JSON shown formatted
            // is written back without the spaces between its parts, if it still is JSON).
            function valueToSave() {
                const t = valueEdit.text
                return !isJson || !formatted ? t : readsAsJson(t) ? Pretty.jsonCompact(t) : null
            }
            function isSave(event) { return event.key === Qt.Key_S && (event.modifiers & Qt.ControlModifier) && !(event.modifiers & Qt.ShiftModifier) }
            function save() {
                if (!st.selected) return
                const area = st.selected.area, was = st.selected.key
                const name = nameField.text
                if (name === "" && area !== "cookies") { st.problem = "An entry needs a name."; nameField.forceActiveFocus(); return }
                const value = valueToSave()
                if (value === null) { st.problem = "That is no longer JSON: correct it, or switch off “Formatted” to save it as text."; return }
                st.dev.call("storageSet", [area, name, value, was === null ? null : was, area === "cookies" ? expiresField.text.trim() : ""], r => st.answer(r, () => {
                    editor.dirty = false
                    st.selected = {area: area, key: name}
                    st.saved = "Saved."
                }))
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: !st.selected || (!st.entry && !editor.making)
                icon.name: "folder-database"
                text: !st.selected ? "Choose an entry to see it" : "That entry is gone"
                explanation: st.held.errors && st.selected && st.held.errors[st.selected.area] ? "The page may not use this storage: " + st.held.errors[st.selected.area] : ""
            }

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Kirigami.Units.largeSpacing
                visible: !!st.entry || editor.making
                spacing: Kirigami.Units.smallSpacing
                // Where it is kept.
                QQC2.Label {
                    text: editor.making ? "New in " + editor.areaTitle : editor.areaTitle
                    font: Kirigami.Theme.smallFont
                    opacity: 0.7
                }
                QQC2.TextField {
                    id: nameField
                    Keys.onShortcutOverride: event => event.accepted = editor.isSave(event)
                    Keys.onPressed: event => { if (editor.isSave(event)) { editor.save(); event.accepted = true } }
                    Layout.fillWidth: true
                    font.family: st.dev.mono
                    font.bold: true
                    placeholderText: "Name"
                    onTextEdited: editor.dirty = true
                    onAccepted: valueEdit.forceActiveFocus()
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    QQC2.Label {
                        text: "Value"
                        font: Kirigami.Theme.smallFont
                        opacity: 0.7
                    }
                    Item { Layout.fillWidth: true }
                    QQC2.Label {
                        visible: !!st.entry
                        font: Kirigami.Theme.smallFont
                        opacity: 0.6
                        text: st.entry ? st.entry[1].length.toLocaleString(Qt.locale("en_US"), "f", 0) + " characters" : ""
                    }
                    QQC2.CheckBox {
                        visible: editor.isJson
                        text: "Formatted"
                        checked: editor.formatted
                        onToggled: editor.formatted = checked
                        QQC2.ToolTip.text: "Shown indented as JSON; saved without the spaces between its parts"
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }
                QQC2.ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    // (The room left, not its text's height: the buttons below stay in view.)
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 3
                    Layout.minimumHeight: Kirigami.Units.gridUnit * 2
                    QQC2.TextArea {
                        id: valueEdit
                        font.family: st.dev.mono
                        wrapMode: TextEdit.WrapAnywhere
                        selectByMouse: true
                        placeholderText: "Value"
                        onTextChanged: if (activeFocus) editor.dirty = true
                        background: Rectangle {
                            color: Kirigami.Theme.backgroundColor
                            border.color: valueEdit.activeFocus ? Kirigami.Theme.highlightColor : Qt.alpha(Kirigami.Theme.textColor, 0.2)
                            radius: 3
                        }
                        // Ctrl+S saves (taken from the window, whose Ctrl+S saves the page).
                        Keys.onShortcutOverride: event => event.accepted = editor.isSave(event)
                        Keys.onPressed: event => { if (editor.isSave(event)) { editor.save(); event.accepted = true } }
                    }
                }
                // A cookie: until when it is kept (empty: for the session).
                RowLayout {
                    visible: !!st.selected && st.selected.area === "cookies"
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.Label { text: "Keep until" }
                    QQC2.TextField {
                        id: expiresField
                        Keys.onShortcutOverride: event => event.accepted = editor.isSave(event)
                        Keys.onPressed: event => { if (editor.isSave(event)) { editor.save(); event.accepted = true } }
                        Layout.fillWidth: true
                        font.family: st.dev.mono
                        placeholderText: "the end of the session (or a date: " + new Date(Date.now() + 365 * 86400000).toISOString().substring(0, 10) + ")"
                        onTextEdited: editor.dirty = true
                    }
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: text !== ""
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    color: st.problem !== "" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor
                    text: st.problem !== "" ? st.problem : st.saved
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.Button {
                        icon.name: "document-save"
                        text: editor.making ? "Add" : "Save"
                        highlighted: editor.dirty
                        enabled: editor.dirty || editor.making
                        onClicked: editor.save()
                        QQC2.ToolTip.text: "Write it to the page's " + (st.selected && st.selected.area === "cookies" ? "cookies" : "storage") + " (Ctrl+S)"
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                    QQC2.Button {
                        icon.name: "edit-undo"
                        text: "Revert"
                        enabled: editor.dirty && !editor.making
                        onClicked: { editor.dirty = false; editor.load(); st.problem = "" }
                    }
                    Item { Layout.fillWidth: true }
                    QQC2.Button {
                        icon.name: "edit-delete"
                        text: "Delete"
                        visible: !editor.making
                        onClicked: st.remove(st.selected.area, st.selected.key)
                    }
                }
            }
        }
    }
}
