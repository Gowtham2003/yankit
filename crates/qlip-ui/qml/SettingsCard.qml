import QtQuick

// A titled group of settings rows.
Column {
    id: card
    property string title
    property string subtitle
    default property alias rows: body.data

    width: parent ? parent.width : 0
    spacing: 8

    Column {
        width: parent.width
        topPadding: 20
        leftPadding: 4
        spacing: 2
        Text {
            text: card.title
            color: Theme.headingColor
            font.pixelSize: 15
            font.weight: Font.Medium
        }
        Text {
            visible: card.subtitle !== ""
            width: parent.width - 8
            text: card.subtitle
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            wrapMode: Text.Wrap
        }
    }

    Rectangle {
        width: parent.width
        height: body.implicitHeight + 8
        radius: Theme.radiusCard
        color: Theme.cardColor
        border.width: Theme.frameWidth
        border.color: Theme.frameColor
        Column {
            id: body
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.topMargin: 4
        }
    }
}
