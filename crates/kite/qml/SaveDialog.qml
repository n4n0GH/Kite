import QtQuick
import QtQuick.Dialogs
import org.kde.kite

// A "save as" question. Main.askSaveAs makes one for each question, and it removes
// itself once answered. Made anew each time, as one asked again goes wrong where
// dialogs come from the desktop portal (in the Flatpak): it then proposes the file
// picked the time before, whatever name it was given since.
FileDialog {
    id: dlg
    property var answered: null    // (path, the index of the kind of file picked)
    property var cancelled: null
    fileMode: FileDialog.SaveFile
    onAccepted: {
        if (answered) answered(Browser.localPath(selectedFile), selectedNameFilter.index)
        destroy()
    }
    onRejected: {
        if (cancelled) cancelled()
        destroy()
    }
}
