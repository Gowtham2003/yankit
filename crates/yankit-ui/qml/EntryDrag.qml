import QtQuick
import dev.yankit

// Drags entries into other windows: text as text, images and files as files.
Item {
    id: drag
    required property ClipModel clips
    property bool active: false
    property bool preparing: false
    property var grab: null // once the picture is there
    property string label: ""
    property string picture: ""
    signal failed
    signal finished(bool dropped)

    // `area` is the MouseArea that was pressed; `ids` a list of entries.
    function start(area, ids, text, image) {
        if (active || preparing)
            return;
        const data = clips.dragData(JSON.stringify(ids));
        if (data === "") {
            failed();
            return;
        }
        label = ids.length > 1 ? ids.length + " entries" : text;
        picture = ids.length > 1 ? "" : image;
        source.Drag.mimeData = JSON.parse(data);
        preparing = true;
        const begin = shot => {
            preparing = false;
            if (!area || !area.pressed) // let go meanwhile
                return;
            source.Drag.imageSource = shot ? shot.url : "";
            active = true; // this may hide the row that was pressed
            source.Drag.active = true;
        };
        grab = () => {
            grab = null;
            if (!badge.grabToImage(begin))
                begin(null);
        };
        if (thumb.status === Image.Loading)
            patience.start();
        else
            grab();
    }

    Timer {
        id: patience
        interval: 200
        onTriggered: if (drag.grab) drag.grab()
    }

    Item {
        id: source
        Drag.dragType: Drag.Automatic
        Drag.supportedActions: Qt.CopyAction
        Drag.hotSpot.x: -12
        Drag.hotSpot.y: -12
        Drag.onDragFinished: action => {
            Drag.active = false;
            drag.active = false;
            drag.finished(action !== Qt.IgnoreAction);
        }
    }

    // What follows the pointer. Clipped away here.
    Item {
        clip: true
        Rectangle {
            id: badge
            width: drag.picture !== "" ? 96 : Math.min(260, caption.implicitWidth + 24)
            height: drag.picture !== "" ? 72 : 36
            radius: Theme.radiusMedium
            color: Theme.surfaceContainerHigh
            border.width: 1
            border.color: Theme.primary
            Text {
                id: caption
                visible: drag.picture === ""
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                verticalAlignment: Text.AlignVCenter
                text: drag.label
                textFormat: Text.PlainText
                elide: Text.ElideRight
                maximumLineCount: 1
                color: Theme.fgSurface
                font.pixelSize: 13
            }
            Image {
                id: thumb
                visible: drag.picture !== ""
                anchors.fill: parent
                anchors.margins: 6
                source: drag.picture
                sourceSize.width: 168
                onStatusChanged: if (status !== Image.Loading && drag.grab) drag.grab()
                fillMode: Image.PreserveAspectFit
            }
        }
    }
}
