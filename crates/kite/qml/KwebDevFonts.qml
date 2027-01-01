// The font viewer of kweb's developer tools, in the side of Elements under "Fonts":
// the faces the chosen element's text is drawn with (the engine's own list,
// __kwebUsedFonts: what was drawn, fallbacks included), each shown in itself, and the
// element's font properties as sliders and fields that change the page as they move
// (set on the element's own style, as the computed style's values are). Below, the
// faces of the whole page on demand.
//
// A web font is shown in itself from its file as the page fetches it (from the
// page's cache: no download of the tools' own): a process of its own draws a few words
// in it, as Kite opens no font of a page's in its own. A system font is shown by its
// family, which Qt finds the same way.

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

ColumnLayout {
    id: fonts

    required property var dev
    required property var el

    // {faces, props, sample} of the chosen element, and the page's faces once asked for.
    property var info: null
    property var pageFaces: null
    property bool pageAsked: false
    // Web fonts' files as data: addresses, by address (a few, the last ones asked).
    property var fontFiles: ({})
    property var fontOrder: []
    property int fontReq: 0
    property var fontAsked: ({})

    spacing: Kirigami.Units.smallSpacing
    visible: !!info && (info.faces.length > 0 || !!info.props)

    function read() {
        const nid = el.selected
        if (!nid) { info = null; return }
        dev.call("fonts", [nid, false], r => { if (el.selected === nid) info = r })
        if (pageAsked) readPage()
    }
    function readPage() {
        pageAsked = true
        dev.call("fonts", [0, true], r => { pageFaces = r ? r.faces : [] })
    }
    function clear() {
        info = null
        pageFaces = null
        pageAsked = false
        // (A page that has gone answers nothing any more.)
        fontAsked = ({})
        samplesWaiting = ({})
    }

    // A web font's file for its preview: once, then kept.
    function askFile(url) {
        if (!url || fontFiles[url] !== undefined || fontAsked[url]) return
        const req = ++fontReq
        const a = Object.assign({}, fontAsked)
        a[url] = req
        fontAsked = a
        dev.call("fontData", [url, req], null)
    }
    Connections {
        target: fonts.dev
        function onSaid(m) {
            if (m.ev !== "fontData") return
            let url = ""
            for (const k in fonts.fontAsked) if (fonts.fontAsked[k] === m.req) url = k
            if (url === "") return
            const files = Object.assign({}, fonts.fontFiles)
            files[url] = m.error ? "" : m.data
            const order = fonts.fontOrder.filter(u => u !== url).concat([url])
            // (Not without end: the oldest go, and are fetched again if need be.)
            const asked = Object.assign({}, fonts.fontAsked)
            while (order.length > 12) {
                const old = order.shift()
                delete files[old]
                delete asked[old]
            }
            fonts.fontAsked = asked
            fonts.fontOrder = order
            fonts.fontFiles = files
            const waiting = fonts.samplesWaiting[url] || []
            delete fonts.samplesWaiting[url]
            for (const wish of waiting) fonts.drawSample(wish)
        }
    }

    // ---- web fonts shown in themselves ----
    // What was drawn, by what was wished for (the font's address, and what
    // Browser.drawFontSample is told): {data, width, height}, data "" if it is no font.
    property var samples: ({})
    property var sampleOrder: []
    // (Each asking has a name that no other tools' has: theirs may be a private window's.)
    readonly property string sampleKeys: "font " + Math.random() + " "
    property int sampleReq: 0
    property var samplesBegun: ({})   // what was wished for → its asking's number
    property var samplesWaiting: ({})
    function askSample(wish) {
        if (wish === "" || samples[wish] !== undefined || samplesBegun[wish]) return
        const url = JSON.parse(wish)[0]
        if (fontFiles[url] !== undefined) { drawSample(wish); return }
        const waiting = samplesWaiting[url] || []
        if (waiting.indexOf(wish) < 0) samplesWaiting[url] = waiting.concat([wish])
        askFile(url)
    }
    function drawSample(wish) {
        if (samples[wish] !== undefined || samplesBegun[wish]) return
        const [url, sample] = JSON.parse(wish)
        if (!fontFiles[url]) { keepSample(wish, {data: "", width: 0, height: 0}); return }
        samplesBegun[wish] = ++sampleReq
        Browser.drawFontSample(sampleKeys + sampleReq, fontFiles[url], JSON.stringify(sample))
    }
    function keepSample(wish, drawn) {
        const all = Object.assign({}, samples), order = sampleOrder.concat([wish])
        all[wish] = drawn
        while (order.length > 200) delete all[order.shift()]
        sampleOrder = order
        samples = all
    }
    Connections {
        target: Browser
        function onFontSampleDrawn(key, data, width, height) {
            if (!key.startsWith(fonts.sampleKeys)) return
            const req = Number(key.slice(fonts.sampleKeys.length))
            const wish = Object.keys(fonts.samplesBegun).find(w => fonts.samplesBegun[w] === req)
            if (wish === undefined) return
            delete fonts.samplesBegun[wish]
            fonts.keepSample(wish, {data: data, width: width, height: height})
        }
    }

    // ---- changing the element's font as the controls move ----
    property string liveName: ""
    property string liveValue: ""
    Timer {
        id: liveTimer
        interval: 40
        onTriggered: fonts.sendLive()
    }
    function live(name, value) {
        liveName = name
        liveValue = value
        if (!liveTimer.running) liveTimer.start()
    }
    function sendLive() {
        if (liveName === "") return
        const n = liveName, v = liveValue
        liveName = ""
        dev.call("setComputed", [el.selected, n, v], null)
    }
    // The control was let go: what it says is set, and the side read again.
    function settle() {
        liveTimer.stop()
        if (liveName === "") { el.describe(); return }
        const n = liveName, v = liveValue
        liveName = ""
        el.setComputed(n, v, false)
    }

    // ---- values ----
    readonly property var props: info && info.props ? info.props : ({})
    readonly property var face: info && info.faces.length ? info.faces[0] : null
    function px(value) {
        const m = /^(-?[\d.]+)px$/.exec(String(value || "").trim())
        return m ? Number(m[1]) : NaN
    }
    function short(n) { return String(Math.round(n * 100) / 100) }
    function axisOf(f, tag) {
        if (!f) return null
        for (const a of f.axes) if (a.tag === tag) return a
        return null
    }
    function variationOf(f, tag, otherwise) {
        if (f) for (const v of f.variations) if (v[0] === tag) return v[1]
        return otherwise
    }
    readonly property real size: { const v = px(props["font-size"]); return isNaN(v) ? 16 : v }
    // The axes that have no property of their own: set with font-variation-settings.
    readonly property var customAxes: face ? face.axes.filter(a => ["wght", "wdth", "ital", "slnt"].indexOf(a.tag) < 0) : []
    function variationSettings(tag, value) {
        const parts = []
        for (const a of customAxes) {
            const v = a.tag === tag ? value : variationOf(face, a.tag, a.default)
            parts.push('"' + a.tag + '" ' + short(v))
        }
        return parts.join(", ")
    }

    // A row of the editor: a name, a slider and a field for any value.
    component EditRow: RowLayout {
        id: row
        property string label
        property string prop
        property real from: 0
        property real to: 100
        property real step: 1
        property real value: 0
        property string shown
        // The value the slider sets: as CSS; what the field shows of it while it moves;
        // what is set of what is typed.
        property var css: v => fonts.short(v) + "px"
        property var display: v => css(v)
        property var typed: t => t
        // A bare number typed in the field is taken as pixels.
        property bool pixels: true
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing
        QQC2.Label {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            elide: Text.ElideRight
            textFormat: Text.PlainText
            text: row.label
        }
        QQC2.Slider {
            id: slider
            Layout.fillWidth: true
            from: row.from
            to: row.to
            // (Snapped here: a step size of the slider's own draws a tick for each.)
            readonly property real snapped: row.step > 0 ? Math.round(value / row.step) * row.step : value
            value: row.value
            onMoved: fonts.live(row.prop, row.css(snapped))
            onPressedChanged: if (!pressed) fonts.settle()
        }
        QQC2.TextField {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            font.family: fonts.dev.mono
            text: slider.pressed ? row.display(slider.snapped) : row.shown
            onAccepted: fonts.el.setComputed(row.prop, row.typed(text), row.pixels)
        }
    }

    // ---- the editor ----
    EditRow {
        label: "Size"
        prop: "font-size"
        from: 1
        to: Math.max(100, Math.ceil(fonts.size * 2))
        step: 0.5
        value: fonts.size
        shown: fonts.props["font-size"] || ""
    }
    EditRow {
        readonly property real now: fonts.px(fonts.props["line-height"])
        label: "Line height"
        prop: "line-height"
        from: 0
        to: Math.max(Math.ceil(fonts.size * 3), isNaN(now) ? 0 : Math.ceil(now * 1.5))
        step: 0.5
        value: isNaN(now) ? fonts.size * 1.2 : now
        shown: fonts.props["line-height"] || ""
    }
    EditRow {
        readonly property real now: fonts.px(fonts.props["letter-spacing"])
        label: "Spacing"
        prop: "letter-spacing"
        from: -Math.ceil(fonts.size / 2)
        to: Math.ceil(fonts.size)
        step: 0.1
        value: isNaN(now) ? 0 : now
        shown: fonts.props["letter-spacing"] || ""
    }
    EditRow {
        readonly property var axis: fonts.axisOf(fonts.face, "wght")
        label: "Weight"
        prop: "font-weight"
        from: axis ? axis.min : 100
        to: axis ? axis.max : 900
        step: axis ? 1 : 100
        value: Number(fonts.props["font-weight"]) || 400
        shown: fonts.props["font-weight"] || ""
        css: v => String(Math.round(v))
        pixels: false
    }
    EditRow {
        readonly property var axis: fonts.axisOf(fonts.face, "wdth")
        visible: !!axis
        label: "Width"
        prop: "font-stretch"
        from: axis ? axis.min : 50
        to: axis ? axis.max : 200
        step: 1
        value: parseFloat(fonts.props["font-stretch"]) || 100
        shown: fonts.props["font-stretch"] || ""
        css: v => fonts.short(v) + "%"
        pixels: false
    }
    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        QQC2.Label {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 5
            text: "Italic"
        }
        QQC2.Switch {
            checked: /^(italic|oblique)/.test(fonts.props["font-style"] || "")
            onToggled: fonts.el.setComputed("font-style", checked ? "italic" : "normal", false)
        }
        Item { Layout.fillWidth: true }
    }
    // The main face's other axes (optical size, grade, …).
    Repeater {
        model: fonts.customAxes
        delegate: EditRow {
            required property var modelData
            label: modelData.name || modelData.tag
            prop: "font-variation-settings"
            from: modelData.min
            to: modelData.max
            step: modelData.max - modelData.min > 10 ? 1 : 0.01
            value: fonts.variationOf(fonts.face, modelData.tag, modelData.default)
            shown: fonts.short(value)
            css: v => fonts.variationSettings(modelData.tag, v)
            display: v => fonts.short(v)
            // (The field takes the axis's number.)
            typed: t => isNaN(Number(t)) || t.trim() === "" ? t : fonts.variationSettings(modelData.tag, Number(t))
            pixels: false
        }
    }

    // ---- the faces ----
    QQC2.Label {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing
        leftPadding: Kirigami.Units.smallSpacing
        font.bold: true
        text: fonts.info && fonts.info.faces.length ? "Fonts used" : "No text drawn in this element"
        opacity: fonts.info && fonts.info.faces.length ? 1 : 0.7
    }
    Repeater {
        model: fonts.info ? fonts.info.faces : []
        delegate: FaceCard { sample: fonts.info && fonts.info.sample ? fonts.info.sample : "" }
    }
    QQC2.Button {
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        flat: true
        icon.name: fonts.pageFaces ? "view-refresh" : "font"
        text: fonts.pageFaces ? "All fonts on the page (" + fonts.pageFaces.length + ")" : "Show all fonts on the page"
        onClicked: fonts.readPage()
    }
    Repeater {
        model: fonts.pageFaces || []
        delegate: FaceCard { sample: "" }
    }

    KwebDevCopyMenu { id: faceMenu }

    // A face: shown in itself, its names, where it is from, what it is drawn as.
    component FaceCard: Rectangle {
        id: card
        required property var modelData
        property string sample
        readonly property bool web: modelData.source === "web"
        readonly property int size: Math.round(Kirigami.Units.gridUnit * 1.3)
        readonly property real ratio: Screen.devicePixelRatio
        readonly property color ink: Kirigami.Theme.textColor
        readonly property string wish: !web ? "" : JSON.stringify([modelData.location, {
            texts: [sample, modelData.name || "", modelData.family || ""],
            size: size * ratio,
            variations: modelData.variations,
            color: [Math.round(ink.r * 255), Math.round(ink.g * 255), Math.round(ink.b * 255)],
            widest: Math.round(1600 * ratio)
        }])
        readonly property var drawn: web ? fonts.samples[wish] : undefined
        onWishChanged: fonts.askSample(wish)
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        implicitHeight: lines.implicitHeight + Kirigami.Units.smallSpacing * 2
        radius: 4
        color: Qt.alpha(Kirigami.Theme.textColor, 0.04)
        border.color: Qt.alpha(Kirigami.Theme.textColor, 0.12)
        Component.onCompleted: fonts.askSample(wish)
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: {
                const d = card.modelData, items = []
                if (d.location) items.push({text: card.web ? "Copy Address" : "Copy File Path", icon: "edit-copy", copy: d.location})
                items.push({text: "Copy Font Name", icon: "edit-copy", copy: d.name || d.family})
                items.push({text: "Copy as font-family", icon: "edit-copy", copy: "font-family: \"" + d.family + "\";"})
                faceMenu.show(card, items, false)
            }
        }
        ColumnLayout {
            id: lines
            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            spacing: 2
            // The face drawn: the element's text, else its name. (A web font's in a picture:
            // nothing until that is there, and the desktop's font if it is none.)
            Item {
                visible: card.web && !(card.drawn && card.drawn.data === "")
                Layout.fillWidth: true
                implicitHeight: card.drawn ? Math.ceil(card.drawn.height / card.ratio) : Math.ceil(card.size * 1.25)
                clip: true
                Image {
                    source: card.drawn ? card.drawn.data : ""
                    width: card.drawn ? card.drawn.width / card.ratio : 0
                    height: card.drawn ? card.drawn.height / card.ratio : 0
                }
                Accessible.role: Accessible.StaticText
                Accessible.name: card.sample !== "" ? card.sample : (card.modelData.name || card.modelData.family)
            }
            Text {
                visible: !card.web || !!(card.drawn && card.drawn.data === "")
                Layout.fillWidth: true
                elide: Text.ElideRight
                textFormat: Text.PlainText
                color: Kirigami.Theme.textColor
                font.family: card.modelData.family
                font.weight: Math.max(1, Math.min(1000, card.modelData.weight))
                font.italic: card.modelData.style !== "normal"
                font.pixelSize: card.size
                text: card.sample !== "" ? card.sample : (card.modelData.name || card.modelData.family)
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    font.bold: true
                    textFormat: Text.PlainText
                    text: card.modelData.name || card.modelData.family
                }
                QQC2.Label {
                    font: Kirigami.Theme.smallFont
                    opacity: 0.7
                    text: card.web ? "web font" : card.modelData.source === "data" ? "made by script" : "system"
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                opacity: 0.8
                textFormat: Text.PlainText
                text: {
                    const d = card.modelData, parts = []
                    if (d.family && d.family !== d.name) parts.push("“" + d.family + "”")
                    parts.push(Math.round(d.weight) + (d.style !== "normal" ? " " + d.style : "") + (d.width !== 100 ? " " + d.width + "%" : ""))
                    parts.push(d.sizes.map(s => fonts.short(s) + "px").join(", "))
                    parts.push(d.characters + (d.characters === 1 ? " character" : " characters"))
                    return parts.join(" · ")
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                visible: card.modelData.axes.length > 0
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                opacity: 0.8
                textFormat: Text.PlainText
                text: "Variable: " + card.modelData.axes.map(a => {
                    const v = fonts.variationOf(card.modelData, a.tag, a.default)
                    return a.tag + " " + fonts.short(a.min) + "–" + fonts.short(a.max) + " (" + fonts.short(v) + ")"
                }).join(", ")
            }
            Text {
                Layout.fillWidth: true
                visible: card.modelData.location !== ""
                elide: Text.ElideMiddle
                textFormat: Text.PlainText
                font.family: fonts.dev.mono
                font.pixelSize: Kirigami.Theme.smallFont.pixelSize > 0 ? Kirigami.Theme.smallFont.pixelSize : Math.round(Kirigami.Theme.smallFont.pointSize * 4 / 3)
                color: fonts.dev.dimColor
                text: card.modelData.location
            }
        }
    }
}
