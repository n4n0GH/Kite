import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.kite

// Help → About Kite (Main.showAbout): KDE's own About page, as its applications show it,
// in a window of its own. What it shows is told in `aboutData`, in the shape of a
// KAboutData, which Kite has none of: the logo, the version, the licence with its text, the
// links, and under "Libraries in use" what Kite is built on, after what Kirigami says of Qt
// and KDE Frameworks.
ManagerWindow {
    id: w
    title: "About Kite"
    width: Kirigami.Units.gridUnit * 30
    height: Kirigami.Units.gridUnit * 34
    minimumWidth: Kirigami.Units.gridUnit * 20
    minimumHeight: Kirigami.Units.gridUnit * 16
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.ToolBar

    readonly property string version: Qt.application.version
    // (Asked for when the window is made, so it tells which engine shows pages now.)
    readonly property string engine: Browser.engineInfo()

    pageStack.initialPage: Kirigami.AboutPage {
        aboutData: ({
            displayName: "Kite",
            componentName: "kite",
            productName: "kite",
            desktopFileName: "io.github.n4n0gh.kite",
            programLogo: "qrc:/qt/qml/org/kde/kite/icons/io.github.n4n0gh.kite.svg",
            version: w.version,
            shortDescription: "KDE web browser with Firefox extension support",
            copyrightStatement: "© 2026 Kite contributors",
            homepage: "https://github.com/n4n0GH/Kite",
            bugAddress: "https://github.com/n4n0GH/Kite/issues",
            otherText: "",
            licenses: [{
                name: "GNU General Public License, version 3 or later",
                spdx: "GPL-3.0-or-later",
                text: Browser.licenseText()
            }],
            // (Each line of it is whole as it is: a name without a version of its own.)
            components: w.engine.split("\n").map(line => ({name: line, version: ""})),
            authors: [],
            credits: [],
            translators: []
        })
        // (Its links open as tabs: Main.showAbout, cpp/weblinks.h.)

        // For a bug report.
        actions: [
            Kirigami.Action {
                text: copied.running ? "Copied" : "Copy Version Info"
                icon.name: copied.running ? "dialog-ok-apply" : "edit-copy"
                onTriggered: {
                    Browser.copyText("Kite " + w.version + "\n" + w.engine)
                    copied.restart()
                }
            }
        ]
    }
    // How long the button says that it copied.
    Timer { id: copied; interval: 2000 }
}
