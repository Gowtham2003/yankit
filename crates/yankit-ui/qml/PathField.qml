import QtQuick
import QtQuick.Window

// A file name to type, or to choose in the desktop's file dialog.
Item {
    id: field
    property alias text: input.text
    property alias input: input.input
    property bool save // a new file, not one that exists
    property string suffix: "yankit"
    property var filters: null // those of the file dialog, if not for histories
    signal accepted
    signal rejected

    width: parent ? parent.width : 0
    height: input.height

    function choose() {
        if (!picker.item) {
            picker.source = "FilePicker.qml";
            if (!picker.item)
                return;
            picker.item.fileMode = save ? 1 /* SaveFile */ : 0 /* OpenFile */;
            picker.item.defaultSuffix = save ? suffix : "";
            if (filters)
                picker.item.nameFilters = filters;
        }
        picker.item.open();
    }

    InputField {
        id: input
        anchors.left: parent.left
        anchors.right: browse.visible ? browse.left : parent.right
        anchors.rightMargin: browse.visible ? 8 : 0
        placeholder: "~/history.yankit"
        onAccepted: field.accepted()
        Keys.onEscapePressed: field.rejected()
    }
    TonalButton {
        id: browse
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        visible: picker.status !== Loader.Error
        text: "Browse…"
        onClicked: field.choose()
    }
    Loader {
        id: picker
    }
    Connections {
        target: picker.item
        function onPicked(path) {
            input.text = path;
            input.input.forceActiveFocus();
        }
    }
}
