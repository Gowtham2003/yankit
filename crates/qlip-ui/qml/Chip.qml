import QtQuick

// Filter chip (Material) / checkable tool button (Plasma).
Rectangle {
    id: chip
    property string label
    property bool selected
    signal clicked

    implicitWidth: row.implicitWidth + (Theme.plasma ? 20 : 24)
    implicitHeight: Theme.chipHeight
    radius: Theme.radiusSmall
    color: selected ? Theme.selectedColor : (area.containsMouse ? Theme.surfaceContainerHighest : (Theme.glass ? Theme.veil(0.06) : "transparent"))
    border.width: Theme.glass || selected === Theme.plasma ? 1 : 0
    border.color: selected ? Theme.primary : Theme.frameColor
    Behavior on color { ColorAnimation { duration: Theme.animFast } }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 6
        Text {
            visible: chip.selected && Theme.style === "material"
            text: "✓"
            color: Theme.fgSelected
            font.pixelSize: 13
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            text: chip.label
            color: chip.selected ? Theme.fgSelected : Theme.fgSurfaceVariant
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
