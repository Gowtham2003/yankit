import QtQuick

// Material 3 filled text field (single line), with an optional unit suffix.
Rectangle {
    id: field
    property alias text: input.text
    property alias input: input
    property alias validator: input.validator
    property string placeholder
    property string suffix
    property bool mono
    property bool error // drawn in the error color
    readonly property bool acceptable: input.acceptableInput
    signal textEdited
    signal accepted

    implicitWidth: 200
    implicitHeight: 40
    radius: Theme.radiusSmall
    color: Theme.surfaceContainerHighest
    border.width: field.error || input.activeFocus ? 2 : 1
    border.color: field.error ? Theme.error : (input.activeFocus ? Theme.primary : Theme.outlineVariant)
    opacity: enabled ? 1 : 0.38

    TextInput {
        id: input
        anchors.left: parent.left
        anchors.right: suffixText.visible ? suffixText.left : parent.right
        anchors.leftMargin: 12
        anchors.rightMargin: suffixText.visible ? 6 : 12
        anchors.verticalCenter: parent.verticalCenter
        color: Theme.fgSurface
        selectionColor: Theme.primaryContainer
        selectedTextColor: Theme.fgPrimaryContainer
        font.pixelSize: 14
        font.family: field.mono ? Theme.monoFamily : Qt.application.font.family
        clip: true
        selectByMouse: true
        onTextEdited: field.textEdited()
        onAccepted: field.accepted()

        Text {
            anchors.fill: parent
            verticalAlignment: Text.AlignVCenter
            visible: input.text === "" && !input.activeFocus
            text: field.placeholder
            color: Theme.fgSurfaceVariant
            opacity: 0.8
            font: input.font
            elide: Text.ElideRight
        }
    }

    Text {
        id: suffixText
        anchors.right: parent.right
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        visible: field.suffix !== ""
        text: field.suffix
        color: Theme.fgSurfaceVariant
        font.pixelSize: 13
    }

    MouseArea {
        // Clicks on the padding or the suffix focus the input too.
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton
        cursorShape: Qt.IBeamCursor
        propagateComposedEvents: true
        onPressed: mouse => {
            input.forceActiveFocus();
            mouse.accepted = false;
        }
    }
}
