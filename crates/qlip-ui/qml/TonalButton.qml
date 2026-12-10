import QtQuick

// Material 3 filled / tonal button.
Rectangle {
    id: button
    property string text
    property bool filled
    property bool danger
    signal clicked

    implicitWidth: label.implicitWidth + 32
    implicitHeight: 36
    radius: height / 2
    color: filled ? Theme.primary : (danger ? Theme.errorContainer : Theme.secondaryContainer)
    opacity: enabled ? 1 : 0.4

    Rectangle {
        anchors.fill: parent
        radius: parent.radius
        color: label.color
        opacity: area.pressed ? 0.16 : (area.containsMouse ? 0.08 : 0)
    }

    Text {
        id: label
        anchors.centerIn: parent
        text: button.text
        font.pixelSize: 13
        font.weight: Font.Medium
        color: button.filled ? Theme.fgPrimary : (button.danger ? Theme.fgErrorContainer : Theme.fgSecondaryContainer)
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: button.clicked()
    }
}
