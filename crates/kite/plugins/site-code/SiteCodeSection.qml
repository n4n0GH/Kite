import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// The site's own CSS and JavaScript, in its page of Settings → Site Settings (the
// "siteSettings" item of plugin.json). The page calls load(site) with what is stored
// for the site, reads `changed` for its Apply button and calls save(host) on Apply.
// Main.qml's siteScripts adds them to the site's pages while the plugin is on.
ColumnLayout {
    id: root
    property var app
    property var plugin
    property string host: ""
    property var site: ({})
    spacing: Kirigami.Units.smallSpacing

    function load(s) {
        site = s
        css.text = s.css || ""
        js.text = s.js || ""
    }
    readonly property bool changed: css.text !== (site.css || "") || js.text !== (site.js || "")
    function save(h) {
        Browser.setSiteText(h, "css", css.text)
        Browser.setSiteText(h, "js", js.text)
    }

    SettingsSectionHeader { text: "Custom CSS" }
    SettingsHint { Layout.maximumWidth: -1; text: "Added to every page of this site. Use !important to override the site's own styles." }
    QQC2.ScrollView {
        Layout.fillWidth: true
        Layout.preferredHeight: Kirigami.Units.gridUnit * 9
        QQC2.TextArea { id: css; font.family: "monospace"; wrapMode: TextEdit.NoWrap; placeholderText: "body { font-size: 110% !important; }" }
    }
    SettingsSectionHeader { text: "Custom JavaScript" }
    SettingsHint { Layout.maximumWidth: -1; text: "Runs in every page of this site once it has loaded, with the same access as the site's own scripts. Only add code you trust." }
    QQC2.ScrollView {
        Layout.fillWidth: true
        Layout.preferredHeight: Kirigami.Units.gridUnit * 9
        QQC2.TextArea { id: js; font.family: "monospace"; wrapMode: TextEdit.NoWrap; placeholderText: "document.querySelector('#banner')?.remove()" }
    }
}
