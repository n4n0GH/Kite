import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "devicesizes.js" as Sizes

// The device sizes of kweb's developer tools: the page shown at a device's size, for
// seeing how a layout answers to it. WebTab.qml gives the page's view that size (so
// the page's media queries, `innerWidth` and layout are the device's for real), its
// pixel ratio and its screen, and fits it into the tab; this lies over the tab's page
// area with the bar to choose the size by and the handles to drag it by. Where it has
// nothing, the pointer goes through to the page.
Item {
    id: device

    // The tab (WebTab), and where the page is shown in this item ({x, y, w, h, scale}).
    property var wt: null
    property var placed: null
    readonly property real barHeight: bar.height
    readonly property var size: wt ? wt.deviceSize : ({w: 375, h: 667, dpr: 2, ua: "", touch: false})
    function set(size, keep) { if (wt) wt.setDeviceSize(size, keep) }
    // The size with some of it changed.
    function change(part, keep) { set(Object.assign({}, size, part), keep) }

    anchors.fill: parent

    QQC2.ToolBar {
        id: bar
        width: parent.width
        position: QQC2.ToolBar.Header
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing
            QQC2.ComboBox {
                id: which
                Layout.preferredWidth: Math.min(Kirigami.Units.gridUnit * 10, device.width * 0.24)
                model: ["Responsive"].concat(Sizes.DEVICES.map(d => d.name))
                currentIndex: Sizes.deviceOf(device.size) + 1
                onActivated: index => {
                    if (index > 0) { const d = Sizes.DEVICES[index - 1]; device.set({w: d.w, h: d.h, dpr: d.dpr, ua: d.ua, touch: d.touch}, true) }
                    currentIndex = Qt.binding(() => Sizes.deviceOf(device.size) + 1)
                }
                Accessible.name: "Device"
            }
            QQC2.SpinBox {
                id: wide
                from: Sizes.LEAST; to: Sizes.MOST
                editable: true
                value: device.size.w
                onValueModified: device.change({w: value}, true)
                onActiveFocusChanged: if (activeFocus) contentItem.selectAll()
                Accessible.name: "Width"
                QQC2.ToolTip.text: "Width, in the page's pixels"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.Label { text: "×" }
            QQC2.SpinBox {
                id: tall
                from: Sizes.LEAST; to: Sizes.MOST
                editable: true
                value: device.size.h
                onValueModified: device.change({h: value}, true)
                onActiveFocusChanged: if (activeFocus) contentItem.selectAll()
                Accessible.name: "Height"
                QQC2.ToolTip.text: "Height, in the page's pixels"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ToolButton {
                icon.name: "object-rotate-right"
                text: "Turn (portrait and landscape)"
                display: QQC2.AbstractButton.IconOnly
                onClicked: device.set(Sizes.turned(device.size), true)
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ComboBox {
                id: ratio
                // (The device's own where it isn't one of the list.)
                readonly property var ratios: Sizes.RATIOS.indexOf(device.size.dpr) >= 0 ? Sizes.RATIOS : Sizes.RATIOS.concat([device.size.dpr]).sort((a, b) => a - b)
                Layout.preferredWidth: Kirigami.Units.gridUnit * 5.5
                model: ratios.map(r => "DPR " + r)
                currentIndex: ratios.indexOf(device.size.dpr)
                onActivated: index => {
                    device.change({dpr: ratios[index]}, true)
                    currentIndex = Qt.binding(() => ratios.indexOf(device.size.dpr))
                }
                Accessible.name: "Device pixel ratio"
                QQC2.ToolTip.text: "Device pixels to one of the page's (devicePixelRatio)"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ComboBox {
                id: agent
                Layout.preferredWidth: Kirigami.Units.gridUnit * 6.5
                model: Sizes.AGENTS.map(a => "UA: " + a.title)
                currentIndex: Math.max(0, Sizes.AGENTS.findIndex(a => a.id === device.size.ua))
                onActivated: index => {
                    device.change({ua: Sizes.AGENTS[index].id}, true)
                    currentIndex = Qt.binding(() => Math.max(0, Sizes.AGENTS.findIndex(a => a.id === device.size.ua)))
                }
                Accessible.name: "User agent"
                QQC2.ToolTip.text: "The user agent sites are sent: Kite's own, or a device's browser's (Safari on an iPhone or iPad, Chrome on Android). The page is loaded again when it changes."
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.ToolButton {
                icon.name: "input-touchpad"
                text: "Touch screen: the left mouse button is a finger (the page is loaded again)"
                display: QQC2.AbstractButton.IconOnly
                checkable: true
                checked: device.size.touch
                onClicked: { device.change({touch: !device.size.touch}, true); checked = Qt.binding(() => device.size.touch) }
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                opacity: 0.75
                text: device.placed && device.placed.scale < 0.999 ? "Shown at " + Math.round(device.placed.scale * 100) + " %" : ""
            }
            QQC2.ToolButton {
                icon.name: "window-close"
                text: "Leave Device Sizes"
                display: QQC2.AbstractButton.IconOnly
                onClicked: if (device.wt) device.wt.deviceMode = false
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
    }

    // The handles: at the page's right edge, its lower edge, and the corner between.
    component Handle: Rectangle {
        id: handle
        // Which way it resizes: across (1, 0), down (0, 1), both (1, 1).
        property int across: 0
        property int down: 0
        color: grab.pressed || grab.containsMouse ? Kirigami.Theme.highlightColor : Qt.alpha(Kirigami.Theme.textColor, 0.35)
        radius: 2
        MouseArea {
            id: grab
            anchors.fill: parent
            anchors.margins: -4
            hoverEnabled: true
            preventStealing: true
            cursorShape: handle.across && handle.down ? Qt.SizeFDiagCursor : handle.across ? Qt.SizeHorCursor : Qt.SizeVerCursor
            property var from: null
            property point start
            property real scaleAt: 1
            onPressed: mouse => { from = device.size; start = mapToItem(device, mouse.x, mouse.y); scaleAt = device.placed ? device.placed.scale : 1 }
            onPositionChanged: mouse => {
                if (!pressed || !from) return
                const p = mapToItem(device, mouse.x, mouse.y)
                // (Shown at the scale it had when taken hold of, so that it doesn't
                // jump as the page is made smaller to fit.)
                device.set(Sizes.dragged(from, handle.across ? p.x - start.x : 0, handle.down ? p.y - start.y : 0, scaleAt), false)
            }
            onReleased: { from = null; device.set(device.size, true) }
            onCanceled: from = null
        }
    }
    Handle {
        visible: !!device.placed
        across: 1
        x: device.placed ? device.placed.x + device.placed.w + 4 : 0
        y: device.placed ? device.barHeight + device.placed.y + device.placed.h / 2 - height / 2 : 0
        width: 4
        height: Kirigami.Units.gridUnit * 2.5
    }
    Handle {
        visible: !!device.placed
        down: 1
        x: device.placed ? device.placed.x + device.placed.w / 2 - width / 2 : 0
        y: device.placed ? device.barHeight + device.placed.y + device.placed.h + 4 : 0
        width: Kirigami.Units.gridUnit * 2.5
        height: 4
    }
    Handle {
        visible: !!device.placed
        across: 1
        down: 1
        x: device.placed ? device.placed.x + device.placed.w + 2 : 0
        y: device.placed ? device.barHeight + device.placed.y + device.placed.h + 2 : 0
        width: 8
        height: 8
    }
}
