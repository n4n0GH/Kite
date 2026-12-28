import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kite
import "postscreen.js" as Post
import "postlogo.js" as Logo

// What a tab shows when its page crashed or could not be loaded: the screen a PC of the
// 1990s showed after its self-test. Kite's logo in letters at the top left (the user's
// drawing, coloured as the icon is: postlogo.js), what Kite and the machine are beside
// it, then what is known of the failure, printed line by line, and a prompt that takes
// a few words (RETRY, BACK, GO <address>, HELP, …).
// ZORK at the prompt plays Zork I (kite-core's zmachine.rs; Esc comes back).
// The words are postscreen.js's. "appearance.retroErrorScreens" switches it off.
Rectangle {
    id: screen
    // The WebTab it covers.
    required property var tab
    // "crash" or "load", and what is known of it (WebTab.crashInfo, WebTab.loadError).
    required property string kind
    required property var what

    color: "#000000"
    readonly property color ink: "#aaaaaa"
    readonly property var colours: ({hi: "#ffffff", bad: "#ff5555", ok: "#55ff55", dim: "#707070", sky: "#5599ff", bird: "#f2e6d0", beak: "#ffdd33"})
    readonly property var info: JSON.parse(Browser.postScreenInfo(!!(what && what.kweb)))
    readonly property string session: (tab.window.privateMode ? "private-" : "") + "tab" + tab.tabId
    readonly property real margin: Math.round(letter * 2)
    readonly property real letter: metrics.advanceWidth("M")
    readonly property int columns: Math.max(20, Math.floor((width - 2 * margin) / Math.max(1, letter)))
    // (Animations switched off for the desktop: everything is there at once.)
    readonly property bool still: Kirigami.Units.longDuration <= 1

    // The printout: its lines, how many are printed yet, and the memory count before them.
    property var lines: []
    property int shown: 0
    property real memoryShown: 0
    readonly property bool printed: shown >= lines.length && memoryShown >= info.memoryKb
    // What the prompt's words added since, and whether CLS took the rest away.
    property var said: []
    property bool cleared: false
    // The game: whether it is being played, its text so far, and its status line.
    property bool playing: false
    property string story: ""
    property var status: null
    property var typed: []
    property int typedAt: 0

    FontMetrics { id: metrics; font: body.font }

    function proxyText() {
        const mode = tab.app.setting("privacy.proxy")
        if (mode === "manual") return String(tab.app.setting("privacy.proxyType")).toUpperCase() + " " + tab.app.setting("privacy.proxyHost") + ":" + tab.app.setting("privacy.proxyPort")
        return mode === "none" ? "None" : "The system's, if it has one"
    }

    function build() {
        if (!what) return
        const at = new Date(what.at)
        lines = kind === "crash"
            ? Post.crashedTab({url: String(tab.url), title: tab.view.title, engine: info.engine, reason: what.reason, how: what.how,
                               livedMs: tab.loadStartedAt > 0 ? what.at - tab.loadStartedAt : -1, at: at, kiteKb: info.kiteKb, report: info.report})
            : Post.failedLoad({url: what.url, reason: what.reason, code: what.code, waitedMs: what.waitedMs,
                               at: at, proxy: proxyText(), engine: what.kweb ? "kweb" : "Chromium"})
        said = []
        cleared = false
        playing = false
        if (still) { memoryShown = info.memoryKb; shown = lines.length }
        else { shown = 0; memoryShown = 0; count.restart() }
    }
    onWhatChanged: build()
    Component.onCompleted: build()
    Component.onDestruction: Browser.postScreenGameEnd(session)

    // The memory counts up, then the lines come one by one.
    NumberAnimation { id: count; target: screen; property: "memoryShown"; from: 0; to: screen.info.memoryKb; duration: 650; onFinished: printer.start() }
    Timer { id: printer; interval: 32; repeat: true; onTriggered: { if (screen.shown < screen.lines.length) screen.shown++; else stop() } }
    function finishPrinting() {
        count.stop(); printer.stop()
        memoryShown = info.memoryKb
        shown = lines.length
    }

    function headLines() {
        return Post.head(info, new Date().getFullYear()).concat([Post.memoryLine(memoryShown, info.memoryKb)])
    }
    // (The head is beside the logo, above the rest: `top`. COPY takes it along, the
    // logo not.)
    readonly property var shownLines: cleared ? said : lines.slice(0, shown).concat(said)
    // The logo's letters: half the size of the text's, in squares (two letters wide, one
    // high); smaller where the screen is narrower than the drawing, or so low that the
    // drawing would take more than two fifths of it (what is known of the failure and
    // the prompt are to be seen without scrolling).
    readonly property int logoPixels: Math.max(3, Math.min(Math.round(body.font.pixelSize * 0.5),
                                                           Math.floor((width - 2 * margin) / Logo.WIDTH / 0.62),
                                                           Math.floor(height * 0.4 / Logo.ROWS.length / 1.2)))
    readonly property var storyLines: [[["[Zork I: Copyright (c) 2025 Microsoft, MIT License (LICENSE at the A:\\> prompt shows it).]", "dim"]],
                                       [["[Esc goes back to the start-up screen. SAVE and RESTORE keep one game.]", "dim"]], []].concat(story.replace(/\n?>$/, "").split("\n").map(l => [[l, ""]]))

    function say(more) { said = said.concat([[["A:\\>" + input.text, ""]]], more, [[]]) }

    function run(text) {
        if (text.trim() !== "") { typed = typed.concat([text]).slice(-50) }
        typedAt = typed.length
        if (playing) { tell(text); return }
        const c = Post.command(text)
        let out = c.lines
        // (What loads a page takes this screen away, at once or soon: nothing is said
        // after it, and nothing of the screen's is touched.)
        const t = tab
        switch (c.action) {
        case "retry": input.text = ""; t.view.reload(); t.crashed = false; return
        case "back":
            if (t.canGoBack) { input.text = ""; t.goBack(); return }
            out = [[["There is no page before this one.", ""]]]
            break
        case "go": {
            const url = Browser.addressToLoad(c.arg)
            if (!url) out = [[["That is no address.", ""]]]
            else if (Browser.isExternalUrl(url)) t.window.openExternal(url)
            else { input.text = ""; t.load(url); return }
            break
        }
        case "close": t.close(); return
        case "copy":
            copyReport()
            out = [[["A report of this is on the clipboard.", ""]]]
            break
        case "copyscreen":
            Browser.copyText((cleared ? [] : headLines().concat([[]])).concat(shownLines).map(Post.plain).join("\n"))
            out = [[["Copied.", ""]]]
            break
        case "report":
            if (info.report) tab.window.openTab("file://" + info.report, {background: false})
            else out = [[["There is no crash report.", ""]]]
            break
        case "setup": tab.app.showPreferences(); break
        case "clear": said = []; cleared = true; input.text = ""; return
        case "ver": out = Post.head(info, new Date().getFullYear()).filter(l => l.length > 0); break
        case "license":
            out = [[["Zork I, the story behind ZORK, is under this licence:", "hi"]], []].concat(String(info.storyLicense).trim().split("\n").map(l => [[l, ""]]))
            break
        case "game": input.text = ""; play(); return
        }
        say(out)
        input.text = ""
    }

    // ---- the game ----
    function play() {
        const r = JSON.parse(Browser.postScreenGame(session, "", true))
        // (One taken up again has nothing new to say: its text so far is still here.)
        if (r.text !== "" || story === "") story = r.text
        status = r.status
        playing = true
    }
    function tell(line) {
        const r = JSON.parse(Browser.postScreenGame(session, line, false))
        story = Post.tail(story + line + "\n" + r.text, 24000)
        status = r.status
        input.text = ""
        if (r.over) leave(true)
    }
    function leave(over) {
        playing = false
        if (over) { story = ""; said = said.concat([[["The game is over. Type ZORK for another, RETRY to load the page again.", ""]], []]) }
    }

    function takeFocus() { input.forceActiveFocus() }

    // The report for whoever looks into it: the rows of the printout, whole, with what the
    // tab knows and Rust adds (WebTab.copyErrorReport).
    function copyReport() {
        tab.copyErrorReport(kind === "crash" ? "a tab crashed" : "a page could not be loaded", Post.facts(lines), kind === "crash")
        copied.restart()
    }
    Timer { id: copied; interval: 2000 }

    // (Nothing under the screen takes the pointer or the wheel; a click anywhere is
    // for the prompt.)
    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; hoverEnabled: true; onWheel: wheel => wheel.accepted = true; onPressed: screen.takeFocus() }

    // The game's status line: where the player is, the score and the moves.
    Rectangle {
        id: statusBar
        visible: screen.playing && screen.status !== null
        width: parent.width; height: visible ? Math.ceil(metrics.height) + 4 : 0
        color: screen.ink
        Text {
            x: screen.margin; anchors.verticalCenter: parent.verticalCenter
            font: body.font; color: "#000000"; textFormat: Text.PlainText
            text: Post.gameStatus(screen.status, screen.columns)
        }
    }

    Flickable {
        id: flick
        anchors { top: statusBar.bottom; left: parent.left; right: parent.right; bottom: foot.top; margins: screen.margin; bottomMargin: 0 }
        contentWidth: width; contentHeight: column.height
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        // (With nothing to scroll it leaves the pointer alone: a click beside the
        // text is for the prompt, as everywhere on the screen.)
        interactive: contentHeight > height
        QQC2.ScrollBar.vertical: QQC2.ScrollBar { policy: flick.contentHeight > flick.height ? QQC2.ScrollBar.AsNeeded : QQC2.ScrollBar.AlwaysOff }
        // What is new is at the bottom: so is the view, whenever there is more.
        onContentHeightChanged: contentY = Math.max(0, contentHeight - height)
        onHeightChanged: contentY = Math.max(0, contentHeight - height)

        Column {
            id: column
            width: flick.width
            // The logo, and what Kite and the machine are: side by side where there is
            // room, the one over the other where not.
            Flow {
                id: top
                visible: !screen.playing && !screen.cleared
                width: parent.width
                spacing: Math.round(screen.letter * 3)
                bottomPadding: Math.round(metrics.height)
                Text {
                    id: logo
                    textFormat: Text.RichText
                    font.family: body.font.family
                    font.pixelSize: screen.logoPixels
                    FontMetrics { id: logoMetrics; font: logo.font }
                    // (A letter is half as wide as its line is high, or the globe is an egg.)
                    lineHeightMode: Text.FixedHeight
                    lineHeight: Math.max(1, Math.round(2 * logoMetrics.advanceWidth("M")))
                    color: screen.ink
                    text: "<div style=\"white-space: pre\">" + Post.rich(Logo.ROWS, screen.colours) + "</div>"
                }
                Text {
                    id: headText
                    // (Under the logo it starts at the left; beside it, at the logo's top.)
                    textFormat: Text.RichText
                    font: body.font
                    color: screen.ink
                    text: "<div style=\"white-space: pre\">" + Post.rich(screen.headLines(), screen.colours) + "</div>"
                }
            }
            TextEdit {
                id: body
                width: parent.width
                readOnly: true
                selectByMouse: true
                activeFocusOnPress: true
                wrapMode: TextEdit.Wrap
                textFormat: TextEdit.RichText
                color: screen.ink
                selectionColor: screen.ink; selectedTextColor: "#000000"
                font.family: "monospace"
                font.pixelSize: Math.max(13, Math.round(Kirigami.Theme.defaultFont.pixelSize * 1.15))
                text: "<div style=\"white-space: pre-wrap\">" + Post.rich(screen.playing ? screen.storyLines : screen.shownLines, screen.colours) + "</div>"
                // A click that selected nothing was for the prompt; what is typed while
                // a selection is looked at goes there too (Ctrl+C stays here).
                onActiveFocusChanged: if (activeFocus && selectedText === "") Qt.callLater(() => { if (body.selectedText === "") screen.takeFocus() })
                Keys.onPressed: event => {
                    if (event.matches(StandardKey.Copy) || event.matches(StandardKey.SelectAll)) return
                    screen.takeFocus()
                    if (event.text !== "" && event.text >= " " && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) { input.insert(input.cursorPosition, event.text); event.accepted = true }
                }
            }
            // (There from the start, to have the keys from the start: unseen and not
            // written to while the lines are still coming.)
            Row {
                opacity: screen.printed || screen.playing ? 1 : 0
                Text { font: body.font; color: screen.ink; textFormat: Text.PlainText; text: screen.playing ? ">" : "A:\\>" }
                TextInput {
                    id: input
                    width: Math.max(screen.letter * 2, column.width - x)
                    font: body.font
                    color: screen.colours.hi
                    selectionColor: screen.ink; selectedTextColor: "#000000"
                    selectByMouse: true
                    maximumLength: 200
                    readOnly: !(screen.printed || screen.playing)
                    inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase | Qt.ImhSensitiveData
                    // The cursor of such a screen: a line under the letter's place, blinking.
                    cursorDelegate: Item {
                        width: screen.letter; height: metrics.height
                        Rectangle {
                            width: parent.width; height: Math.max(2, Math.round(metrics.height / 8))
                            y: Math.round(metrics.ascent) + 1
                            color: screen.colours.hi
                            visible: input.activeFocus && !input.readOnly && blink.on
                        }
                        Timer { id: blink; property bool on: true; interval: 420; repeat: true; running: input.activeFocus; onTriggered: on = !on; onRunningChanged: on = true }
                        // (Shown while typing: it does not blink away under the hand.)
                        Connections { target: input; function onCursorPositionChanged() { blink.on = true; blink.restart() } }
                    }
                    onAccepted: if (!readOnly) screen.run(text)
                    Keys.onPressed: event => {
                        // (Nothing selected: the copy is of what this is all about.)
                        if (!screen.playing && event.matches(StandardKey.Copy) && input.selectedText === "" && body.selectedText === "") { screen.copyReport(); event.accepted = true; return }
                        // A key while the lines are still coming: all of them at once.
                        if (readOnly) {
                            if ([Qt.Key_Shift, Qt.Key_Control, Qt.Key_Alt, Qt.Key_Meta].indexOf(event.key) < 0 && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) { screen.finishPrinting(); event.accepted = true }
                        } else if (event.key === Qt.Key_Escape) {
                            if (screen.playing) screen.leave(false)
                            else input.text = ""
                            event.accepted = true
                        } else if (event.key === Qt.Key_Up && screen.typedAt > 0) {
                            screen.typedAt--; input.text = screen.typed[screen.typedAt]; event.accepted = true
                        } else if (event.key === Qt.Key_Down && screen.typedAt < screen.typed.length) {
                            screen.typedAt++; input.text = screen.typedAt < screen.typed.length ? screen.typed[screen.typedAt] : ""; event.accepted = true
                        } else if (event.key === Qt.Key_PageUp) {
                            flick.contentY = Math.max(0, flick.contentY - flick.height * 0.8); event.accepted = true
                        } else if (event.key === Qt.Key_PageDown) {
                            flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, flick.contentY + flick.height * 0.8)); event.accepted = true
                        }
                    }
                }
            }
        }
    }


    // The two lines at the very bottom of such a screen.
    Column {
        id: foot
        visible: !screen.playing && !screen.cleared
        height: visible ? implicitHeight + screen.margin / 2 : screen.margin / 2
        anchors { left: parent.left; right: parent.right; bottom: parent.bottom; leftMargin: screen.margin; rightMargin: screen.margin }
        Row {
            width: parent.width
            Text { font: body.font; color: screen.ink; textFormat: Text.PlainText; elide: Text.ElideRight; width: parent.width - copyButton.width; text: "Press F5 to RETRY, Ctrl+C to COPY a report, type HELP for more" }
            // The one thing here for the pointer: in reverse under it, as such a screen marks a choice.
            Rectangle {
                id: copyButton
                width: copyLabel.implicitWidth + screen.letter; height: copyLabel.implicitHeight
                color: copyPointer.containsMouse ? screen.ink : "transparent"
                activeFocusOnTab: false
                Accessible.role: Accessible.Button
                Accessible.name: "Copy a report of this"
                Accessible.onPressAction: screen.copyReport()
                Text {
                    id: copyLabel
                    anchors.centerIn: parent
                    font: body.font; textFormat: Text.PlainText
                    color: copyPointer.containsMouse ? "#000000" : screen.colours.hi
                    // (As wide either way: nothing beside it moves.)
                    text: copied.running ? "[   COPIED    ]" : "[ COPY REPORT ]"
                }
                MouseArea { id: copyPointer; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: { screen.copyReport(); screen.takeFocus() } }
            }
        }
        Text { font: body.font; color: screen.ink; textFormat: Text.PlainText; elide: Text.ElideRight; width: parent.width; text: Post.serial(screen.info, new Date(screen.what ? screen.what.at : 0)) }
    }
}
