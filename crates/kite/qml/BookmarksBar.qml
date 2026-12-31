import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "plaintext.js" as PlainText

// Falkon's BookmarksToolbar: the "Bookmarks Toolbar" folder as buttons,
// sub-folders as menus.
QQC2.ToolBar {
    id: bar
    property var win
    PrivateColors { target: bar; active: win.purple; palette: win.purpleColors.chrome }
    property var items: []
    function reload() { items = JSON.parse(Browser.bookmarkTree(JSON.parse(Browser.bookmarkRoots()).toolbar)) }
    Component.onCompleted: reload()
    Connections { target: Browser; function onBookmarksChanged() { bar.reload() } }
    implicitHeight: visible ? flow.implicitHeight + Kirigami.Units.smallSpacing : 0

    function open(url, mods) { win.openBookmark(url, mods) }

    RowLayout {
        id: flow
        anchors.fill: parent
        spacing: 0
        Repeater {
            model: bar.items
            delegate: Loader {
                required property var modelData
                sourceComponent: modelData.type === "separator" ? sepComp : modelData.type === "folder" ? folderComp : urlComp
                property var node: modelData
            }
        }
        QQC2.Label {
            visible: bar.items.length === 0
            text: "Bookmark pages into the “Bookmarks Toolbar” folder to see them here."
            opacity: 0.6
            font: Kirigami.Theme.smallFont
            Layout.leftMargin: Kirigami.Units.largeSpacing
        }
        Item { Layout.fillWidth: true }
        KiteToolButton {
            icon.name: "bookmarks-organize"
            display: QQC2.AbstractButton.IconOnly
            text: "Show All Bookmarks"
            onClicked: bar.win.app.showLibrary("bookmarks")
            QQC2.ToolTip.text: text; QQC2.ToolTip.visible: hovered
        }
    }

    Component { id: sepComp; Kirigami.Separator { height: Kirigami.Units.gridUnit; width: 1 } }
    Component {
        id: urlComp
        KiteToolButton {
            id: ub
            // (A long name ends in "…". The style's button would show the middle of it.)
            readonly property TextMetrics name: TextMetrics {
                text: ub.parent.node.title || ub.parent.node.url
                font: ub.font
                elide: Text.ElideRight
                elideWidth: Kirigami.Units.gridUnit * 8
            }
            text: PlainText.buttonText(name.elidedText)
            Accessible.name: name.text
            icon.name: "text-html"
            display: QQC2.AbstractButton.TextBesideIcon
            ClickKeys { id: keys }
            onClicked: bar.open(parent.node.url, keys.take())
            TapHandler { acceptedButtons: Qt.MiddleButton; onTapped: bar.win.openTab(parent.parent.node.url, {background: true}) }
            QQC2.ToolTip.text: PlainText.tipText((parent.node.title ? parent.node.title + "\n" : "") + Browser.shownUrl(parent.node.url || ""))
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
    }
    Component {
        id: folderComp
        KiteToolButton {
            id: fb
            text: PlainText.buttonText(parent.node.title)
            icon.name: "folder-bookmark"
            display: QQC2.AbstractButton.TextBesideIcon
            // (Not `bar: bar` below: in a component of its own that is the menu's own property.)
            readonly property var strip: bar
            onClicked: folderMenu.popup(fb, 0, fb.height)
            BookmarkFolderMenu { id: folderMenu; folderId: fb.parent.node.id; bar: fb.strip }
        }
    }
}
