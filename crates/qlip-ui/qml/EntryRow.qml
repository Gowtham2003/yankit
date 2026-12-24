import QtQuick

// One history row. Hover selects; click copies.
Item {
    id: row
    required property int index
    required property var entryId
    required property string kind
    required property string preview
    required property string age
    required property bool pinned
    required property var thumb
    required property string sourceUrl
    required property string sizeText
    required property var uses

    readonly property bool current: ListView.isCurrentItem
    signal hovered(point globalPos)
    signal activated

    implicitHeight: Theme.rowHeight

    Rectangle {
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        radius: Theme.radiusMedium
        color: row.current ? Theme.secondaryContainer : "transparent"
        border.width: row.current ? Theme.frameWidth : 0
        border.color: Theme.primary
        Behavior on color { ColorAnimation { duration: Theme.animFast } }
    }

    KindIcon {
        id: icon
        anchors.left: parent.left
        anchors.leftMargin: 18
        anchors.verticalCenter: parent.verticalCenter
        kind: row.kind
        preview: row.preview
        thumb: row.thumb ?? ""
    }

    Text {
        anchors.left: icon.right
        anchors.leftMargin: Theme.gap + 2
        anchors.right: meta.left
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        text: row.preview
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 1
        font.pixelSize: 14
        font.family: row.kind === "code" ? Theme.monoFamily : Qt.application.font.family
        color: row.current ? Theme.fgSecondaryContainer : Theme.fgSurface
    }

    Row {
        id: meta
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        spacing: 8
        ThemeIcon {
            visible: row.pinned
            glyph: "★"
            icon: "window-pin"
            color: Theme.primary
            glyphSize: 14
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            text: row.age
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            anchors.verticalCenter: parent.verticalCenter
        }
    }

    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onPositionChanged: mouse => row.hovered(mapToGlobal(mouse.x, mouse.y))
        onClicked: row.activated()
    }
}
