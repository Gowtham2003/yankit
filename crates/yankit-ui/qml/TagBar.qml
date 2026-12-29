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

    // The next tag, or the one before; after the last comes no filter.
    function cycle(step) {
        const all = tags.length + 1;
        const i = tags.findIndex(t => t.name === clips.tagFilter) + 1;
        const next = (i + step + all) % all;
        if (next === i)
            return;
        picked(next === 0 ? "" : tags[next - 1].name);
        const chip = next === 0 ? null : repeater.itemAt(next - 1);
        const end = Math.max(0, flick.contentWidth - flick.width);
        flick.contentX = chip ? Math.max(0, Math.min(end, chip.x + chip.width / 2 - flick.width / 2)) : 0;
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
        id: flick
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
                id: repeater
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
