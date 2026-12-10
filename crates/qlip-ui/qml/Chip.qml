import QtQuick

// Material 3 filter chip.
Rectangle {
    id: chip
    property string label
    property bool selected
    signal clicked

    implicitWidth: row.implicitWidth + 24
    implicitHeight: 32
    radius: Theme.radiusSmall
    color: selected ? Theme.secondaryContainer : (area.containsMouse ? Theme.surfaceContainerHighest : "transparent")
    border.width: selected ? 0 : 1
    border.color: Theme.outlineVariant
    Behavior on color { ColorAnimation { duration: Theme.animFast } }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 6
        Text {
            visible: chip.selected
            text: "✓"
            color: Theme.fgSecondaryContainer
            font.pixelSize: 13
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            text: chip.label
            color: chip.selected ? Theme.fgSecondaryContainer : Theme.fgSurfaceVariant
            font.pixelSize: 13
            font.weight: Font.Medium
            anchors.verticalCenter: parent.verticalCenter
        }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: chip.clicked()
    }
}
