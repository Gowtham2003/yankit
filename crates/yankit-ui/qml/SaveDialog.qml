import QtQuick
import QtQuick.Window
import dev.yankit

// Where to save an entry as a file. Its own window: the popup is gone by then.
Window {
    id: win
    required property ClipModel clips
    property var entryId
    property bool exists // there is such a file: ask before replacing it
    property string error

    title: "Save as"
    width: 560
    height: Math.ceil(column.implicitHeight) + 48
    color: Theme.windowColor
    flags: Qt.Dialog
    visible: false
    // Really closing the last window would end the popup's process.
    onClosing: close => {
        close.accepted = false;
        visible = false;
    }

    function ask(id, path) {
        entryId = id;
        exists = false;
        error = "";
        field.text = path;
        visible = true;
        raise();
        requestActivate();
        // The name without its folder and extension.
        field.input.forceActiveFocus();
        field.input.select(path.lastIndexOf("/") + 1, path.lastIndexOf("."));
    }
    function save() {
        const r = clips.saveAs(entryId, field.text, exists);
        exists = r === "exists";
        error = exists ? "There is a file with this name already." : r;
        if (r === "")
            visible = false;
    }

    Column {
        id: column
        x: 24
        y: 24
        width: parent.width - 48
        spacing: 12
        PathField {
            id: field
            save: true
            suffix: "txt"
            filters: ["All files (*)"]
            onTextChanged: win.exists = false
            onAccepted: win.save()
            onRejected: win.visible = false
        }
        Text {
            width: parent.width
            text: win.error || "The ending decides what it becomes: .txt, .html or .md, and .png for images."
            textFormat: Text.PlainText
            color: win.error !== "" ? Theme.error : Theme.fgSurfaceVariant
            font.pixelSize: 13
            wrapMode: Text.Wrap
        }
        Row {
            anchors.right: parent.right
            spacing: 8
            TonalButton {
                text: "Cancel"
                onClicked: win.visible = false
            }
            TonalButton {
                text: win.exists ? "Replace the file" : "Save"
                filled: true
                danger: win.exists
                onClicked: win.save()
            }
        }
    }
}
