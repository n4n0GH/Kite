import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// Before Widevine is downloaded: what it is, whose, how large, and Google's terms. Its
// "Download" is the only thing that starts it (crates/kite/src/widevine.rs).
QuestionWindow {
    id: dlg
    readonly property var widevine: JSON.parse(_json)
    property string _json: "{}"
    units: 30
    leastUnits: 26
    spacing: Kirigami.Units.largeSpacing
    title: "Download Widevine"

    function show() {
        _json = Browser.widevineState()
        comeUp()
    }

    RowLayout {
        spacing: Kirigami.Units.largeSpacing
        Kirigami.Icon { source: "download"; Layout.preferredWidth: Kirigami.Units.iconSizes.large; Layout.preferredHeight: Layout.preferredWidth }
        Kirigami.Heading {
            level: 3
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "Download Widevine from Google?"
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: "Films on streaming sites are protected, and this module of Google's decrypts them. Kite may not bring it along. Version " + dlg.widevine.offered + ", " + (dlg.widevine.size / 1000000).toFixed(0) + " MB, is downloaded from Google's servers, checked to be the file that Firefox downloads too, and kept in Kite's data folder for all profiles."
    }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: "It is closed software: it runs inside Kite, and what it does cannot be looked into. Sites may still refuse to play here, or show lower resolutions than in Chrome. It can be removed again in the settings, under Web Engine."
    }
    QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; text: "Google's terms (Kite has no agreement of its own with Google):"; font.bold: true }
    QQC2.Frame {
        Layout.fillWidth: true
        QQC2.Label {
            id: terms
            width: parent.width
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            font: Kirigami.Theme.smallFont
            // (Its lines are broken for a terminal: only the empty ones count.)
            text: Browser.widevineLicense().trim().split(/\n\s*\n/).map(p => p.replace(/\s*\n\s*/g, " ")).join("\n\n")
        }
    }
    RowLayout {
        Layout.alignment: Qt.AlignRight
        QQC2.Button { text: "Cancel"; icon.name: "dialog-cancel"; onClicked: dlg.visible = false }
        QQC2.Button { text: "Download"; icon.name: "download"; highlighted: true; enabled: dlg.armed; onClicked: { dlg.visible = false; Browser.downloadWidevine() } }
    }
}
