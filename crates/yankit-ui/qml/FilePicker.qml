import QtQuick
import QtQuick.Dialogs

// The desktop's file dialog. Loaded only when asked for: some distributions
// package QtQuick.Dialogs separately, and the path can be typed instead.
FileDialog {
    signal picked(string path)

    nameFilters: ["yankit history (*.yankit)", "All files (*)"]
    onAccepted: picked(decodeURIComponent(String(selectedFile).replace(/^file:\/\//, "")))
}
