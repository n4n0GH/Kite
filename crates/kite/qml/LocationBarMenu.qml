import QtQuick
import QtQuick.Controls as QQC2

// The address bar's right-click menu: what the desktop style has for every text field, and
// Falkon's Paste and Go and Clear All (GitHub issue #16). LocationBar.openMenu makes one each
// time, and it goes when it closes: the keys shown in it are shortcuts of the whole window
// for as long as it is there.
QQC2.Menu {
    id: menu
    required property var field
    // What was selected, and whether the field had the keyboard, before the menu took it.
    required property int selectionStart
    required property int selectionEnd
    required property bool wasActive
    readonly property bool selected: selectionEnd > selectionStart
    // What was picked: done once the field has the keyboard back.
    property var picked: null

    onClosed: {
        if (picked || wasActive) {
            field.forceActiveFocus()
            field.select(selectionStart, selectionEnd)
        }
        field.menuOpen = false
        if (picked) picked()
        Qt.callLater(() => menu.destroy())
    }

    component Entry: QQC2.MenuItem {
        id: entry
        property string symbol
        property var keys
        property var run
        action: QQC2.Action {
            text: entry.text
            icon.name: entry.symbol
            shortcut: entry.keys
        }
        onTriggered: menu.picked = run
    }

    Entry { text: "Undo"; symbol: "edit-undo-symbolic"; keys: StandardKey.Undo; enabled: menu.field.canUndo; run: () => menu.field.undo() }
    Entry { text: "Redo"; symbol: "edit-redo-symbolic"; keys: StandardKey.Redo; enabled: menu.field.canRedo; run: () => menu.field.redo() }
    QQC2.MenuSeparator {}
    Entry { text: "Cut"; symbol: "edit-cut-symbolic"; keys: StandardKey.Cut; enabled: menu.selected; run: () => menu.field.cut() }
    Entry { text: "Copy"; symbol: "edit-copy-symbolic"; keys: StandardKey.Copy; enabled: menu.selected; run: () => menu.field.copy() }
    Entry { text: "Paste"; symbol: "edit-paste-symbolic"; keys: StandardKey.Paste; enabled: menu.field.canPaste; run: () => menu.field.paste() }
    Entry { text: "Paste and Go"; symbol: "go-jump-locationbar"; keys: "Ctrl+Shift+V"; enabled: menu.field.canPaste; run: () => menu.field.pasteAndGo() }
    Entry { text: "Delete"; symbol: "edit-delete-symbolic"; keys: StandardKey.Delete; enabled: menu.selected; run: () => menu.field.remove(menu.selectionStart, menu.selectionEnd) }
    Entry { text: "Clear All"; symbol: "edit-clear-all-symbolic"; enabled: menu.field.length > 0; run: () => menu.field.clearAll() }
    QQC2.MenuSeparator {}
    Entry { text: "Select All"; symbol: "edit-select-all-symbolic"; keys: StandardKey.SelectAll; enabled: menu.field.length > 0; run: () => menu.field.focusAndSelect() }
}
