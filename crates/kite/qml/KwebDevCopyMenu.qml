import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kite

// What can be copied from where the right button was pressed in kweb's developer tools
// (work.txt 2026-12-15: there was nothing): the text selected there, if any; what the
// panel names ("Copy Value", "Copy Message"…) and does ("Open in Sources"); and Select
// All for a text. Each panel shows it with show(text, items).
QQC2.Menu {
    id: m
    // The text the selection is of (a TextEdit), or null.
    property var target: null
    // The panel's entries: {text, icon, copy: what to copy} or {text, icon, run: a
    // function}.
    property var items: []
    // (The selection when the menu opened: choosing an entry can take it away.)
    property string picked: ""
    // Whether Select All is offered (not where the text is in parts, as long code is).
    property bool selectable: true
    function show(target, items, selectable) {
        m.target = target || null
        m.selectable = selectable !== false
        m.picked = target && target.selectedText ? target.selectedText : ""
        m.items = items || []
        popup()
    }
    QQC2.MenuItem {
        text: "Copy"
        icon.name: "edit-copy"
        enabled: m.picked !== ""
        onTriggered: Browser.copyText(m.picked)
    }
    Instantiator {
        model: m.items
        delegate: QQC2.MenuItem {
            required property var modelData
            text: modelData.text
            icon.name: modelData.icon || ""
            enabled: modelData.run !== undefined || (modelData.copy !== undefined && modelData.copy !== "")
            onTriggered: {
                if (modelData.run) modelData.run()
                else Browser.copyText(modelData.copy)
            }
        }
        onObjectAdded: (i, item) => m.insertItem(1 + i, item)
        onObjectRemoved: (i, item) => m.removeItem(item)
    }
    QQC2.MenuSeparator {
        visible: m.target !== null && m.selectable
        height: visible ? implicitHeight : 0
    }
    QQC2.MenuItem {
        text: "Select All"
        icon.name: "edit-select-all"
        visible: m.target !== null && m.selectable
        height: visible ? implicitHeight : 0
        onTriggered: {
            m.target.forceActiveFocus()
            m.target.selectAll()
        }
    }
}
