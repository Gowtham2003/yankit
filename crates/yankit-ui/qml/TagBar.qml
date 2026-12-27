import QtQuick
import dev.yankit

// Filter chips for the tags in use; takes no space when there are none.
Item {
    id: bar
    required property ClipModel clips
    property var tags: [] // [{name, count}], most used first
    property bool show: true
    signal picked(string tag) // "" removes the filter

    function refresh() {
        try {
            tags = JSON.parse(clips.tags());
        } catch (e) {
            tags = [];
        }
        // The last entry with the filtered tag is gone.
        if (clips.tagFilter !== "" && !tags.some(t => t.name === clips.tagFilter))
            picked("");
    }

    visible: show && tags.length > 0
    height: visible ? Theme.chipHeight + 8 : 0

    // Entries change in bursts.
    Timer {
        id: refreshTimer
        interval: 250
        onTriggered: bar.refresh()
    }
    Connections {
        target: bar.clips
        function onHistoryTouched() {
            refreshTimer.restart();
        }
        function onConnectedChanged() {
            refreshTimer.restart();
        }
    }
    Component.onCompleted: refreshTimer.start()

    Flickable {
        anchors.fill: parent
        anchors.topMargin: 8
        contentWidth: chips.width
        flickableDirection: Flickable.HorizontalFlick
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        Row {
            id: chips
            spacing: Theme.plasma ? 4 : 8
            Repeater {
                model: bar.tags
                Chip {
                    required property var modelData
                    label: "#" + modelData.name
                    selected: bar.clips.tagFilter === modelData.name
                    onClicked: bar.picked(selected ? "" : modelData.name)
                }
            }
        }
        WheelHandler {
            acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
            onWheel: event => {
                const f = parent;
                const d = event.angleDelta.x || event.angleDelta.y;
                f.contentX = Math.max(0, Math.min(f.contentWidth - f.width, f.contentX - d / 2));
            }
        }
    }
}
