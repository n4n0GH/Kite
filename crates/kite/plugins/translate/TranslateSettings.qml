import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite
import "translate.js" as T

// Settings → Plugins & Extensions → Translate: the language to translate into, whether
// to ask before downloading, and the models on this computer, to remove.
ColumnLayout {
    id: root
    property var app
    property var plugin
    spacing: Kirigami.Units.largeSpacing

    // (A translator of its own: the page works with the plugin off too. It loads no
    // models; the plugin's own one is told when one is removed.)
    Translator {
        id: translator
        onLanguages: (json, error) => { root.languages = JSON.parse(json); root.listed = true; root.error = error }
    }
    property var languages: []
    property bool listed: false
    property string error: ""
    property var installed: []
    function refresh() { installed = JSON.parse(translator.installed()) }
    Component.onCompleted: { refresh(); translator.listLanguages() }

    readonly property string desktopTarget: T.defaultTarget(Qt.locale().name, languages.map(l => l.code))

    SettingsSectionHeader { text: "Translating" }
    SettingsForm {
        QQC2.ComboBox {
            Kirigami.FormData.label: "Translate into:"
            textRole: "name"
            valueRole: "code"
            wheelEnabled: false
            enabled: root.listed
            model: [{code: "", name: "Your desktop's language" + (root.languages.length > 0 ? " (" + translator.languageName(root.desktopTarget) + ")" : "")}].concat(root.languages)
            onModelChanged: currentIndex = Math.max(0, indexOfValue(root.app.pluginSetting(root.plugin, "target")))
            onActivated: root.app.setPluginSetting(root.plugin, "target", currentValue)
        }
        SettingsHint { visible: root.error !== ""; text: "Mozilla's list of languages couldn't be read: " + root.error }
        SettingsHint { text: "What the panel starts with; it can be changed there for each selection." }
        QQC2.CheckBox {
            Kirigami.FormData.label: "Downloads:"
            text: "Ask before downloading models"
            checked: root.app.pluginSetting(root.plugin, "askBeforeDownload")
            onToggled: root.app.setPluginSetting(root.plugin, "askBeforeDownload", checked)
        }
        SettingsHint { text: "Translating needs Mozilla's models for the two languages, about 20 to 25 MB each way, from Mozilla's servers, the ones Firefox uses. Between two languages other than English, it goes through English and needs two." }
    }

    SettingsSectionHeader { text: "On This Computer" }
    QQC2.Label {
        Layout.fillWidth: true
        visible: root.installed.length === 0
        wrapMode: Text.Wrap
        opacity: 0.7
        text: "No models yet."
    }
    Repeater {
        model: root.installed
        SettingsListRow {
            Layout.fillWidth: true
            RowLayout {
                Kirigami.Icon { source: "translate"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
                QQC2.Label {
                    Layout.fillWidth: true
                    text: translator.languageName(modelData.src) + " → " + translator.languageName(modelData.trg)
                }
                QQC2.Label { opacity: 0.7; text: T.size(modelData.bytes) }
                SettingsRowButton {
                    icon.name: "edit-delete"
                    text: "Remove"
                    onClicked: {
                        translator.remove(modelData.src, modelData.trg)
                        const store = root.app.pluginAppItem(root.plugin.id)
                        if (store) store.forget()
                        root.refresh()
                    }
                }
            }
        }
    }
    SettingsHint {
        visible: root.installed.length > 0
        text: "In all " + T.size(root.installed.reduce((n, m) => n + m.bytes, 0)) + ", shared by all profiles. Translating happens on this computer: the text never leaves it."
    }
}
