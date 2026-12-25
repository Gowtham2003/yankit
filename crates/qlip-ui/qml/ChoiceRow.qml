import QtQuick

// One of several choices in a dialog: a radio button with an explanation.
Rectangle {
    id: option
    property string label
    property string sub
    property bool chosen
    signal picked

    width: parent ? parent.width : 0
    height: 56
    radius: Theme.radiusMedium
    color: chosen ? Theme.secondaryContainer : (optArea.containsMouse ? Theme.surfaceContainerHighest : "transparent")

    Rectangle {
        id: radio
        anchors.left: parent.left
        anchors.leftMargin: 14
        anchors.verticalCenter: parent.verticalCenter
        width: 20
        height: 20
        radius: 10
        color: "transparent"
        border.width: 2
        border.color: option.chosen ? Theme.primary : Theme.outline
        Rectangle {
            anchors.centerIn: parent
            width: 10
            height: 10
            radius: 5
            color: Theme.primary
            visible: option.chosen
        }
    }
    Column {
        anchors.left: radio.right
        anchors.leftMargin: 14
        anchors.right: parent.right
        anchors.rightMargin: 14
        anchors.verticalCenter: parent.verticalCenter
        spacing: 2
        Text {
            width: parent.width
            text: option.label
            color: option.chosen ? Theme.fgSecondaryContainer : Theme.fgSurface
            font.pixelSize: 14
            font.weight: Font.Medium
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            text: option.sub
            color: option.chosen ? Theme.fgSecondaryContainer : Theme.fgSurfaceVariant
            font.pixelSize: 12
            elide: Text.ElideRight
        }
    }
    MouseArea {
        id: optArea
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: option.picked()
    }
}
