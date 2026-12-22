import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// The search field of a Settings page: for what is listed on that page, where the one above
// the sidebar is for all settings. Ctrl+F goes to it (PreferencesWindow.find).
//
// Not a Kirigami.SearchField as it is: each of those takes Ctrl+F for itself, and of two
// that take the same key Qt runs neither.
Kirigami.SearchField {
    focusSequences: []
    QQC2.ToolTip.visible: hovered && text.length === 0
    QQC2.ToolTip.text: "Search this page (Ctrl+F)"
}
