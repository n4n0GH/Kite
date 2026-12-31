import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "plaintext.js" as PlainText

// Extensions on the toolbar (like Firefox's unified extensions button):
// buttons of the extensions pinned to the toolbar (browser actions, with
// badge), and the "Extensions" puzzle button opening a panel with all
// add-ons and the active plugins. Unpinned extensions ("extensions.unpinned") live in that panel;
// their action runs from there, and their popup opens under the puzzle
// button, placed like a toolbar button's.
RowLayout {
    id: root
    property var win
    property var actions: []
    spacing: 0

    readonly property var unpinned: win.app.liveSettings["extensions.unpinned"] || []
    function isPinned(extId) { return !unpinned.includes(extId) }
    function setPinned(extId, pinned) {
        const list = unpinned.filter(e => e !== extId)
        if (!pinned) list.push(extId)
        Browser.setSetting("extensions.unpinned", JSON.stringify(list))
    }
    function actionFor(extId) { return actions.find(a => a.ext === extId) || null }

    // Where an extension's popup opens: its toolbar button, or the puzzle
    // button for extensions kept in the panel.
    function buttonFor(extId) {
        for (let i = 0; i < rep.count; ++i) if (rep.itemAt(i).modelData === extId) return rep.itemAt(i)
        return puzzle
    }
    // Clicking an extension's button (or its row in the panel).
    function trigger(action, anchor) {
        extMenu.close()
        const tabId = win.currentTab ? win.currentTab.tabId : -1
        if (action.popup) win.openPageActionPopup(action, anchor)
        else Extensions.actionClicked(action.ext, "browserAction", tabId)
    }

    // The pinned extensions, by id, and the same list for as long as the same ones are
    // pinned. A Repeater makes all its buttons anew with every list it is given, and an
    // extension's open popup goes with its button: one changing its icon or title while
    // its popup was open closed it (Bitwarden does while logging in, which cut that short).
    property var pinnedIds: []
    readonly property var pinnedNow: actions.filter(a => isPinned(a.ext)).map(a => a.ext)
    onPinnedNowChanged: if (JSON.stringify(pinnedNow) !== JSON.stringify(pinnedIds)) pinnedIds = pinnedNow

    Repeater {
        id: rep
        model: root.pinnedIds
        delegate: KiteToolButton {
            id: btn
            required property string modelData
            // (Empty for the moment between an extension going and the list following.)
            // ("ext", not "action": a button has an action of its own.)
            readonly property var ext: root.actionFor(modelData) || ({})
            // As tall as the toolbar, like its other buttons and the address bar.
            Layout.fillHeight: true
            // Drawn pressed in while its popup is open.
            readonly property bool popupOpen: root.win.extensionPopupAt === btn
            checkable: popupOpen
            checked: popupOpen
            // (A click on a checkable button switches it by itself; it follows the popup again.)
            onToggled: checked = Qt.binding(() => btn.popupOpen)
            enabled: ext.enabled !== false
            icon.source: ext.icon || ""
            icon.name: ext.icon ? "" : "kite-extension"
            picture: !!ext.icon
            display: QQC2.AbstractButton.IconOnly
            text: ext.title || ""
            QQC2.ToolTip.text: PlainText.tipText(ext.title || "")
            QQC2.ToolTip.visible: hovered && !popupOpen
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            onClicked: root.trigger(ext, btn)
            TapHandler { acceptedButtons: Qt.RightButton; onTapped: { panel.close(); root.openMenu(btn.modelData, true, true, btn, 0, btn.height) } }
            Badge { action: btn.ext }
        }
    }

    KiteToolButton {
        id: puzzle
        icon.name: "kite-extension"
        display: QQC2.AbstractButton.IconOnly
        text: "Extensions"
        Layout.fillHeight: true
        // Pressed in while its panel is open, or the popup of an extension kept in the panel.
        readonly property bool popupOpen: panel.opened || root.win.extensionPopupAt === puzzle
        checkable: true
        checked: popupOpen
        onToggled: checked = Qt.binding(() => puzzle.popupOpen)
        QQC2.ToolTip.text: "Extensions"; QQC2.ToolTip.visible: hovered && !popupOpen; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: {
            extMenu.close()
            // An extension's popup opened from the panel sits on this button:
            // a click swaps it for the panel.
            if (root.win.closeExtensionPopupAt(puzzle)) panel.open()
            else panel.opened ? panel.close() : panel.open()
        }
    }

    // ---- the extensions panel --------------------------------------------
    QQC2.Popup {
        id: panel
        parent: puzzle
        // Right-aligned with the puzzle button, like extension popups.
        x: puzzle.width - width
        y: puzzle.height
        width: Kirigami.Units.gridUnit * 20
        padding: Kirigami.Units.smallSpacing
        // Presses on the puzzle button toggle the panel (its own click).
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutsideParent
        // It takes the keyboard, for Esc; the page has it back afterwards.
        focus: true
        property var exts: []
        // Installed, whether allowed in this window or not.
        property int installed: 0
        // Plugins may have been switched elsewhere since it was last open.
        property int pluginStates: 0
        readonly property var activePlugins: { pluginStates; return root.win.app.plugins.filter(p => root.win.app.pluginEnabled(p)) }
        // With "Enable WebExtensions" off, there is nothing of theirs to show here.
        readonly property bool extensionsOn: root.win.app.liveSettings["extensions.enabled"] !== false
        onClosed: {
            extMenu.close()
            // (Removing an extension from its menu closes the panel for the dialog, which needs the keyboard.)
            if (root.win.currentTab && !removeDialog.visible) root.win.currentTab.focusPage()
        }
        onAboutToShow: {
            pluginStates++
            const all = JSON.parse(Extensions.list()).filter(e => !e.broken)
            installed = all.length
            exts = all.filter(e => !root.win.privateMode || e.allowPrivate)
        }

        contentItem: ColumnLayout {
            spacing: 0
            // Kite's own optional features: only those that are on, as there may be many
            // installed, and to their settings. Settings has the rest, and the switches.
            SectionTitle { text: "Plugins" }
            QQC2.Label {
                visible: panel.activePlugins.length === 0
                text: "No plugins are on"
                opacity: 0.7
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
            }
            Repeater {
                model: panel.activePlugins
                delegate: RowLayout {
                    id: pluginRow
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.smallSpacing
                    Layout.rightMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing
                    Kirigami.Icon {
                        source: pluginRow.modelData.icon
                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                        Layout.preferredHeight: Layout.preferredWidth
                    }
                    QQC2.Label { text: pluginRow.modelData.name; textFormat: Text.PlainText; Layout.fillWidth: true; elide: Text.ElideRight }
                    KiteToolButton {
                        visible: !!pluginRow.modelData.settingsPage
                        icon.name: "configure"
                        display: QQC2.AbstractButton.IconOnly
                        text: PlainText.buttonText("Configure " + pluginRow.modelData.name)
                        onClicked: {
                            panel.close()
                            root.win.app.showPluginSettings(pluginRow.modelData)
                        }
                        QQC2.ToolTip.text: PlainText.tipText("Configure " + pluginRow.modelData.name); QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }
            }
            ManageButton { text: "Manage Plugins"; onManage: root.win.app.showPreferences("extensions") }
            Kirigami.Separator { visible: panel.extensionsOn; Layout.fillWidth: true; Layout.topMargin: Kirigami.Units.smallSpacing }
            SectionTitle { visible: panel.extensionsOn; text: "Extensions" }
            QQC2.Label {
                visible: panel.extensionsOn && panel.exts.length === 0
                text: panel.installed === 0 ? "No extensions installed"
                    : "No extensions have permission to run in this private window. To allow one, choose Manage Extensions and turn on Private windows in its details."
                wrapMode: Text.Wrap
                opacity: 0.7
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.smallSpacing
            }
            ListView {
                visible: panel.extensionsOn
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 20)
                clip: true
                model: panel.exts
                delegate: QQC2.ItemDelegate {
                    id: row
                    required property var modelData
                    readonly property var act: root.actionFor(modelData.id)
                    readonly property bool pinned: root.isPinned(modelData.id)
                    width: ListView.view.width
                    enabled: modelData.enabled
                    onClicked: {
                        panel.close()
                        if (act) root.trigger(act, root.buttonFor(modelData.id))
                        else if (modelData.optionsUrl) root.win.openTab(modelData.optionsUrl, {background: false})
                        else root.win.app.showAddons("installed")
                    }
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        Item {
                            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                            Layout.preferredHeight: Layout.preferredWidth
                            Kirigami.Icon {
                                anchors.fill: parent
                                source: row.act && row.act.icon ? row.act.icon : row.modelData.icon || "kite-extension"
                            }
                            Badge { action: row.act }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            QQC2.Label { textFormat: Text.PlainText; text: row.modelData.name; Layout.fillWidth: true; elide: Text.ElideRight }
                            QQC2.Label {
                                visible: text !== ""
                                textFormat: Text.PlainText
                                text: row.act && row.act.title && row.act.title !== row.modelData.name ? row.act.title : ""
                                font: Kirigami.Theme.smallFont
                                opacity: 0.7
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                            }
                        }
                        KiteToolButton {
                            visible: !!row.act
                            icon.name: row.pinned ? "window-unpin" : "window-pin"
                            display: QQC2.AbstractButton.IconOnly
                            text: row.pinned ? "Unpin from Toolbar" : "Pin to Toolbar"
                            onClicked: root.setPinned(row.modelData.id, !row.pinned)
                            QQC2.ToolTip.text: text; QQC2.ToolTip.visible: hovered; QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }
                        KiteToolButton {
                            icon.name: "overflow-menu"
                            display: QQC2.AbstractButton.IconOnly
                            text: "More"
                            // (Pinning has its own button here.)
                            onClicked: root.openMenu(row.modelData.id, row.pinned, false, this, 0, height)
                        }
                    }
                }
            }
            ManageButton { visible: panel.extensionsOn; text: "Manage Extensions"; onManage: root.win.app.showAddons("installed") }
        }
    }

    // An extension's context menu (toolbar button, or "⋯" in the panel):
    // one shared, modal menu, so only one is ever open and a click elsewhere
    // just closes it (like a native context menu).
    // Always given the item it opens at: popup() reparents the menu, and a
    // parent that went away (a panel row) would leave it unusable.
    function openMenu(extId, pinned, canPin, item, x, y) {
        extMenu.close()
        extMenu.extId = extId
        extMenu.pinned = pinned
        extMenu.canPin = canPin
        extMenu.popup(item, x, y)
    }
    QQC2.Menu {
        id: extMenu
        property string extId
        property bool pinned
        property bool canPin: true
        modal: true
        dim: false
        QQC2.MenuItem {
            visible: extMenu.canPin
            height: visible ? implicitHeight : 0
            text: extMenu.pinned ? "Unpin from Toolbar" : "Pin to Toolbar"
            icon.name: extMenu.pinned ? "window-unpin" : "window-pin"
            onTriggered: root.setPinned(extMenu.extId, !extMenu.pinned)
        }
        QQC2.MenuItem {
            text: "Options"; icon.name: "settings-configure"
            enabled: Extensions.optionsUrl(extMenu.extId) !== ""
            onTriggered: root.win.openTab(Extensions.optionsUrl(extMenu.extId), {background: false})
        }
        QQC2.MenuItem {
            text: "Remove Extension"; icon.name: "edit-delete"
            onTriggered: {
                panel.close()
                const ext = JSON.parse(Extensions.list()).find(e => e.id === extMenu.extId)
                removeDialog.extId = extMenu.extId
                removeDialog.extName = ext ? ext.name : "this extension"
                removeDialog.open()
            }
        }
    }
    Kirigami.PromptDialog {
        id: removeDialog
        property string extId
        property string extName
        parent: root.win.contentItem
        title: "Remove " + extName + "?"
        subtitle: "The extension and its data will be removed."
        standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
        onAccepted: {
            const u = Extensions.uninstall(extId)
            if (u !== "") root.win.app.openUrl(u, "tab")
        }
        onClosed: if (root.win.currentTab) root.win.currentTab.focusPage()
    }

    // A section of the panel: its title, and under its list the way to where it's managed.
    component SectionTitle: Kirigami.Heading {
        level: 4
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
    }
    component ManageButton: QQC2.Button {
        signal manage()
        icon.name: "configure"
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.smallSpacing
        onClicked: { panel.close(); manage() }
    }

    // A browser action's badge (e.g. uBlock Origin's blocked-request count).
    component Badge: Rectangle {
        property var action
        visible: !!action && action.badgeText !== undefined && action.badgeText !== null && action.badgeText !== ""
        anchors { right: parent.right; bottom: parent.bottom; rightMargin: 1; bottomMargin: 1 }
        height: badgeLabel.implicitHeight + 1
        width: Math.max(height, badgeLabel.implicitWidth + 4)
        radius: 3
        color: action && action.badgeBg || "#d92626"
        QQC2.Label {
            id: badgeLabel
            anchors.centerIn: parent
            textFormat: Text.PlainText
            text: parent.action && parent.action.badgeText || ""
            color: parent.action && parent.action.badgeFg || "white"
            font.pixelSize: Kirigami.Units.gridUnit * 0.55
            font.bold: true
        }
    }
}
