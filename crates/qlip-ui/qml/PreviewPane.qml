import QtQuick
import dev.qlip

// Details of the selected entry: full content plus actions.
Rectangle {
    id: pane
    required property ClipModel clips
    property int row: -1
    property var item: null // the current EntryRow

    signal copyRequested
    signal pinRequested
    signal deleteRequested

    readonly property string kind: item ? item.kind : ""
    readonly property var parsedColor: kind === "color" && item ? Theme.parseColor(item.preview) : null
    readonly property bool isColor: parsedColor !== null
    // Fetched on selection change; long texts are cut for rendering speed.
    readonly property string fullText: {
        if (!item || kind === "image")
            return "";
        const t = clips.fullText(row);
        return t.length > 20000 ? t.slice(0, 20000) + "\n…" : t;
    }

    color: Theme.surfaceContainerLow
    radius: Theme.radiusLarge - 8

    Column {
        id: header
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 16
        spacing: 4
        visible: pane.item !== null

        Text {
            text: pane.item ? ({
                    "text": "Text",
                    "url": "Link",
                    "code": "Code",
                    "image": "Image",
                    "files": "Files",
                    "color": "Color",
                    "other": "Other"
                })[pane.kind] ?? "Entry" : ""
            color: Theme.fgSurface
            font.pixelSize: 16
            font.weight: Font.DemiBold
        }
        Text {
            width: parent.width
            text: pane.item ? [pane.item.sizeText, pane.item.age + " ago", pane.item.uses > 0 ? "copied " + (pane.item.uses + 1) + "×" : ""].filter(s => s).join("  ·  ") : ""
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            visible: pane.item !== null && pane.item.sourceUrl !== ""
            text: pane.item ? "from " + pane.item.sourceUrl : ""
            color: Theme.primary
            font.pixelSize: 12
            elide: Text.ElideMiddle
        }
    }

    Rectangle {
        id: body
        anchors.top: header.bottom
        anchors.bottom: actions.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 12
        radius: Theme.radiusMedium
        color: Theme.surfaceContainer
        clip: true
        visible: pane.item !== null

        Image {
            anchors.fill: parent
            anchors.margins: 8
            visible: pane.kind === "image"
            source: pane.kind === "image" ? pane.clips.imageSource(pane.row) : ""
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            smooth: true
            mipmap: true
        }

        Column {
            anchors.centerIn: parent
            spacing: 12
            visible: pane.isColor
            Rectangle {
                width: 120
                height: 120
                radius: 24
                color: pane.isColor ? pane.parsedColor : "transparent"
                border.width: 1
                border.color: Theme.outlineVariant
                anchors.horizontalCenter: parent.horizontalCenter
            }
            Text {
                text: pane.isColor ? pane.item.preview : ""
                color: Theme.fgSurface
                font.family: Theme.monoFamily
                font.pixelSize: 15
                anchors.horizontalCenter: parent.horizontalCenter
            }
        }

        Flickable {
            id: flick
            anchors.fill: parent
            anchors.margins: 12
            visible: pane.kind !== "image" && !pane.isColor
            contentWidth: width
            contentHeight: textView.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            TextEdit {
                id: textView
                width: flick.width
                text: pane.fullText
                textFormat: TextEdit.PlainText
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: 13
                font.family: pane.kind === "code" || pane.kind === "files" ? Theme.monoFamily : ""
            }
            onVisibleChanged: contentY = 0
        }
    }

    Row {
        id: actions
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        anchors.margins: 12
        spacing: 8
        visible: pane.item !== null
        TonalButton {
            text: "Delete"
            danger: true
            onClicked: pane.deleteRequested()
        }
        TonalButton {
            text: pane.item && pane.item.pinned ? "Unpin" : "Pin"
            onClicked: pane.pinRequested()
        }
        TonalButton {
            text: "Copy"
            filled: true
            onClicked: pane.copyRequested()
        }
    }

    Text {
        anchors.centerIn: parent
        visible: pane.item === null
        text: "Nothing selected"
        color: Theme.fgSurfaceVariant
        font.pixelSize: 13
    }
}
