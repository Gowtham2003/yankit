import QtQuick

// Filled / tonal button (Material) or framed push button (Plasma).
Rectangle {
    id: button
    property string text
    property bool filled
    property bool danger
    signal clicked

    implicitWidth: label.implicitWidth + (Theme.plasma ? 24 : 32)
    implicitHeight: Theme.controlHeight
    radius: Theme.pill(height)
    color: filled ? Theme.primary : (danger ? Theme.errorContainer : (Theme.plasma ? Theme.surfaceContainerHigh : Theme.secondaryContainer))
    border.width: Theme.frameWidth
    border.color: area.containsMouse || filled ? Theme.primary : (danger ? Theme.error : Theme.frameColor)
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
        color: button.filled ? Theme.fgPrimary : (button.danger ? Theme.fgErrorContainer : (Theme.plasma ? Theme.fgSurface : Theme.fgSecondaryContainer))
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: button.clicked()
    }
}
