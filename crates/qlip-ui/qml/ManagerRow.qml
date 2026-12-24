import QtQuick

// One row of the manager's history table. The owner handles clicks
// (selection) and lays out the columns through `cols`.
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
    required property string origin
    required property var createdMs
    required property var lastUsedMs

    // Column widths: {origin, size, uses, created, lastUsed, pin}.
    required property var cols
    property bool selected
    readonly property bool current: ListView.isCurrentItem

    signal clicked(int modifiers)
    signal doubleClicked
    signal pinClicked

    implicitHeight: Theme.tableRowHeight

    function formatDate(ms) {
        const d = new Date(ms);
        const now = new Date();
        if (d.toDateString() === now.toDateString())
            return "Today " + Qt.formatTime(d, "hh:mm");
        if (d.getFullYear() === now.getFullYear())
            return Qt.formatDateTime(d, "d MMM, hh:mm");
        return Qt.formatDateTime(d, "d MMM yyyy");
    }

    Rectangle {
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 1
        anchors.bottomMargin: 1
        radius: Theme.radiusRow
        color: row.selected ? Theme.secondaryContainer : "transparent"
        border.width: row.current ? Theme.focusWidth : 0
        border.color: Theme.primary

        // Hover / press state layer.
        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            color: Theme.fgSurface
            opacity: area.pressed ? 0.12 : (area.containsMouse ? 0.06 : 0)
        }
    }

    readonly property color fg: selected ? Theme.fgSecondaryContainer : Theme.fgSurface
    readonly property color fgDim: selected ? Theme.fgSecondaryContainer : Theme.fgSurfaceVariant

    KindIcon {
        id: icon
        anchors.left: parent.left
        anchors.leftMargin: 18
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.tableIconSize
        radius: Theme.plasma ? 4 : 10
        kind: row.kind
        preview: row.preview
        thumb: row.thumb ?? ""
    }

    Text {
        anchors.left: icon.right
        anchors.leftMargin: 12
        anchors.right: meta.left
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        text: row.preview
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 1
        font.pixelSize: 13
        font.family: row.kind === "code" ? Theme.monoFamily : Qt.application.font.family
        color: row.fg
    }

    Row {
        id: meta
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter

        Text {
            width: row.cols.origin
            text: row.origin === "primary" ? "Selection" : "Clipboard"
            color: row.fgDim
            font.pixelSize: 12
            elide: Text.ElideRight
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            width: row.cols.size
            text: row.sizeText
            color: row.fgDim
            font.pixelSize: 12
            horizontalAlignment: Text.AlignRight
            rightPadding: 16
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            width: row.cols.uses
            text: (Number(row.uses) || 0) + 1 // copies, as the popup's "copied N×"
            color: row.fgDim
            font.pixelSize: 12
            horizontalAlignment: Text.AlignRight
            rightPadding: 16
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            width: row.cols.created
            visible: width > 0
            text: row.formatDate(row.createdMs)
            color: row.fgDim
            font.pixelSize: 12
            elide: Text.ElideRight
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            width: row.cols.lastUsed
            text: row.age === "now" ? "just now" : row.age + " ago"
            color: row.fgDim
            font.pixelSize: 12
            elide: Text.ElideRight
            anchors.verticalCenter: parent.verticalCenter
        }
        Item {
            width: row.cols.pin
            height: 32
            anchors.verticalCenter: parent.verticalCenter
            ThemeIcon {
                anchors.centerIn: parent
                glyph: row.pinned ? "★" : "☆"
                icon: "window-pin"
                color: row.pinned ? Theme.primary : row.fgDim
                opacity: row.pinned || pinArea.containsMouse ? 1 : 0.35
                glyphSize: 16
            }
        }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        onClicked: mouse => row.clicked(mouse.modifiers)
        onDoubleClicked: row.doubleClicked()
    }
    // Above the row's MouseArea, so the star toggles the pin without selecting.
    MouseArea {
        id: pinArea
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        width: row.cols.pin
        height: 32
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: row.pinClicked()
    }
}
