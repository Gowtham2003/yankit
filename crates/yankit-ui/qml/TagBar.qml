import QtQuick
import dev.yankit

// Filter chips for the hidden groups, while they are shown, and for the tags
// in use; takes no space when there are none.
Item {
    id: bar
    required property ClipModel clips
    property var tags: [] // [{name, count}], most used first
    property var groups: [] // [{id, name, count}]
    property bool open // the password was given
    property bool manage // offer to rename and remove the group in view
    property bool show: true
    signal picked(string tag) // "" removes the filter
    signal pickedGroup(real id) // -1 removes the filter
    signal renameRequested(real id)
    signal removeRequested(real id)

    function refresh() {
        try {
            tags = JSON.parse(clips.tags());
        } catch (e) {
            tags = [];
        }
        const g = JSON.parse(clips.groups());
        open = g !== null;
        groups = g ?? [];
        // The last entry with the filtered tag is gone.
        if (clips.tagFilter !== "" && !tags.some(t => t.name === clips.tagFilter))
            picked("");
    }

    // The next group or tag, or the one before; after the last comes no filter.
    function cycle(step) {
        const n = groups.length, all = n + tags.length + 1;
        const group = groups.findIndex(g => g.id === clips.groupFilter), tag = tags.findIndex(t => t.name === clips.tagFilter);
        const i = group >= 0 ? group + 1 : tag >= 0 ? n + tag + 1 : 0;
        const next = (i + step + all) % all;
        if (next === i)
            return;
        if (next === 0)
            group >= 0 ? pickedGroup(-1) : picked("");
        else if (next <= n)
            pickedGroup(groups[next - 1].id);
        else
            picked(tags[next - n - 1].name);
        const chip = next === 0 ? null : next <= n ? groupChips.itemAt(next - 1) : tagChips.itemAt(next - n - 1);
        const end = Math.max(0, flick.contentWidth - flick.width);
        flick.contentX = chip ? Math.max(0, Math.min(end, chip.x + chip.width / 2 - flick.width / 2)) : 0;
    }

    visible: show && (tags.length > 0 || groups.length > 0)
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
        function onGroupsTouched() {
            bar.refresh(); // at once: they may have to disappear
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
                id: groupChips
                model: bar.groups
                Chip {
                    required property var modelData
                    icon: "locked"
                    label: modelData.name
                    selected: bar.clips.groupFilter === modelData.id
                    onClicked: bar.pickedGroup(selected ? -1 : modelData.id)
                }
            }
            Chip {
                visible: bar.manage && bar.clips.groupFilter >= 0
                label: "Rename…"
                onClicked: bar.renameRequested(bar.clips.groupFilter)
            }
            Chip {
                visible: bar.manage && bar.clips.groupFilter >= 0
                label: "Remove…"
                onClicked: bar.removeRequested(bar.clips.groupFilter)
            }
            Repeater {
                id: tagChips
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
