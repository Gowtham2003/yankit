import QtQuick

// Filter chip (Material) / checkable tool button (Plasma).
Rectangle {
    id: chip
    property string label
    property string icon // before the label
    property bool selected
    property bool toggle // an on/off setting: always framed, with a check mark when on
    signal clicked

    implicitWidth: row.implicitWidth + (Theme.plasma ? 20 : 24)
    implicitHeight: Theme.chipHeight
    radius: Theme.radiusSmall
    color: selected ? Theme.selectedColor : (area.containsMouse ? Theme.surfaceContainerHighest : (Theme.glass ? Theme.veil(0.06) : "transparent"))
    border.width: toggle || Theme.glass || selected === Theme.plasma ? 1 : 0
    border.color: selected ? Theme.primary : Theme.frameColor
    Behavior on color { ColorAnimation { duration: Theme.animFast } }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 6
        ThemeIcon {
            visible: chip.selected && (chip.toggle || Theme.style === "material")
            icon: "check"
            size: 14
            color: Theme.fgSelected
            anchors.verticalCenter: parent.verticalCenter
        }
        ThemeIcon {
            visible: chip.icon !== ""
            icon: chip.icon
            size: 14
            color: chip.selected ? Theme.fgSelected : Theme.fgSurfaceVariant
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            textFormat: Text.PlainText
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
