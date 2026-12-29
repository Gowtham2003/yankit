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
    required property string tagText
    required property string noteText
    required property string keyText
    required property bool hiddenEntry
    required property string markup // a regex match, escaped by the model

    readonly property bool current: ListView.isCurrentItem
    signal hovered(point globalPos)
    signal activated
    signal dragStarted(var area)

    implicitHeight: Theme.rowHeight

    Rectangle {
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        radius: Theme.radiusMedium
        color: row.current ? Theme.selectedColor : "transparent"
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
        text: row.markup || row.preview
        textFormat: row.markup !== "" ? Text.StyledText : Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 1
        font.pixelSize: 14
        font.family: row.kind === "code" ? Theme.monoFamily : Qt.application.font.family
        color: row.current ? Theme.fgSelected : Theme.fgSurface
    }

    Row {
        id: meta
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        spacing: 8
        NoteLabel {
            text: row.noteText
            color: row.current ? Theme.fgSelected : Theme.fgSurfaceVariant
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            visible: row.tagText !== ""
            width: Math.min(implicitWidth, 150)
            text: row.tagText
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: row.current ? Theme.fgSelected : Theme.primary
            font.pixelSize: 12
            anchors.verticalCenter: parent.verticalCenter
        }
        ThemeIcon {
            visible: row.pinned
            icon: "pinned"
            color: Theme.primary
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            text: row.age
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            anchors.verticalCenter: parent.verticalCenter
        }
    }

    RowMouse {
        id: area
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onPositionChanged: mouse => row.hovered(mapToGlobal(mouse.x, mouse.y))
        onClicked: row.activated()
        onDragStarted: row.dragStarted(area)
    }
}
