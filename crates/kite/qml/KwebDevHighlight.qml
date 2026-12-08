import QtQuick
import org.kde.syntaxhighlighting

// Colours for the text kweb's developer tools show (KwebDevCode.qml),
// by KDE's syntax highlighting (Kate's). A file of its own, made by a Loader: where the
// module isn't there, the Loader fails and the text is shown plain, the rest as it was.
Item {
    id: root
    // The TextEdit to colour, what it holds ("doc", "xml", "script", "sheet" or "json"), and whether the
    // ground is dark.
    property var target: null
    property string kind: "script"
    property bool dark: false
    SyntaxHighlighter {
        textEdit: root.target
        definition: ({doc: "HTML", xml: "XML", sheet: "CSS", json: "JSON"})[root.kind] || "JavaScript"
        theme: Repository.defaultTheme(root.dark ? Repository.DarkTheme : Repository.LightTheme)
    }
}
