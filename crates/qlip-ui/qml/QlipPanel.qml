import QtQuick
import QtQuick.Effects
import dev.qlip

// The popup content: search, filter chips, history list and preview.
// With `overlay`, it fills a fullscreen surface: a scrim plus a centered card,
// and clicking the scrim closes the popup.
Item {
    id: panel
    required property ClipModel clips
    property bool overlay: true
    signal closeRequested

    readonly property var filters: [
        { label: "All", value: "" },
        { label: "Text", value: "text" },
        { label: "Links", value: "url" },
        { label: "Code", value: "code" },
        { label: "Images", value: "image" },
        { label: "Files", value: "files" },
        { label: "Colors", value: "color" },
        { label: "Pinned", value: "pinned" }
    ]

    // Hover selects a row only after the pointer really moves: a popup that
    // opens under a resting pointer must keep the first row selected. While
    // the open animation runs, rows slide under the pointer and produce hover
    // events, so those are ignored too.
    property bool hoverArmed: false
    property point hoverOrigin: Qt.point(-1, -1)

    function hoverRow(index, pos) {
        if (!hoverArmed)
            return;
        if (hoverOrigin.x < 0) {
            hoverOrigin = pos;
            return;
        }
        if (Math.abs(pos.x - hoverOrigin.x) + Math.abs(pos.y - hoverOrigin.y) > 3) {
            hoverOrigin = Qt.point(1e9, 1e9); // moved: follow the pointer from now on
            list.currentIndex = index;
        }
    }

    Timer {
        id: armHover
        interval: Theme.animMedium + 100
        onTriggered: panel.hoverArmed = true
    }

    // Called right before the popup becomes visible.
    function prepare() {
        hoverArmed = false;
        hoverOrigin = Qt.point(-1, -1);
        armHover.restart();
        search.text = "";
        clips.query = "";
        clips.reload();
        list.currentIndex = clips.total > 0 ? 0 : -1;
        list.positionViewAtBeginning();
        appear.restart();
    }

    function focusSearch() {
        search.forceActiveFocus();
    }

    function copyCurrent(primary) {
        if (list.currentIndex < 0)
            return;
        if (clips.activate(list.currentIndex, primary))
            closeRequested();
    }

    function setFilter(value) {
        if (clips.kindFilter === value)
            return;
        clips.kindFilter = value;
        clips.reload();
        list.currentIndex = clips.total > 0 ? 0 : -1;
    }

    function cycleFilter(step) {
        const i = filters.findIndex(f => f.value === clips.kindFilter);
        setFilter(filters[(i + step + filters.length) % filters.length].value);
    }

    // Debounced search: reload 120 ms after the last keystroke.
    Timer {
        id: searchTimer
        interval: 120
        onTriggered: {
            panel.clips.query = search.text;
            panel.clips.reload();
            list.currentIndex = panel.clips.total > 0 ? 0 : -1;
        }
    }

    Rectangle {
        anchors.fill: parent
        visible: panel.overlay
        color: Theme.scrim
        opacity: 0.32 * card.opacity
        MouseArea {
            anchors.fill: parent
            onClicked: panel.closeRequested()
        }
    }

    Rectangle {
        id: card
        width: panel.overlay ? Math.min(940, panel.width - 48) : panel.width
        height: panel.overlay ? Math.min(600, panel.height - 48) : panel.height
        anchors.centerIn: parent
        radius: Theme.radiusLarge
        color: Theme.surfaceContainer
        border.width: 1
        border.color: Qt.alpha(Theme.outlineVariant, 0.6)

        layer.enabled: panel.overlay
        layer.effect: MultiEffect {
            shadowEnabled: true
            shadowColor: "#99000000"
            shadowBlur: 1.0
            shadowVerticalOffset: 10
        }

        ParallelAnimation {
            id: appear
            NumberAnimation { target: card; property: "opacity"; from: 0; to: 1; duration: Theme.animMedium; easing.type: Easing.OutCubic }
            NumberAnimation { target: card; property: "scale"; from: 0.96; to: 1; duration: Theme.animMedium; easing.type: Easing.OutBack; easing.overshoot: 0.8 }
        }

        // Swallow clicks so they don't reach the scrim.
        MouseArea {
            anchors.fill: parent
        }

        // ---------------------------------------------------------- search bar
        Rectangle {
            id: searchBar
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: 16
            height: 52
            radius: height / 2
            color: Theme.surfaceContainerHighest

            Text {
                id: searchIcon
                anchors.left: parent.left
                anchors.leftMargin: 20
                anchors.verticalCenter: parent.verticalCenter
                text: "⌕"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 22
            }

            TextInput {
                id: search
                anchors.left: searchIcon.right
                anchors.leftMargin: 12
                anchors.right: count.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: 16
                clip: true
                focus: true
                onTextEdited: searchTimer.restart()

                Text {
                    anchors.fill: parent
                    verticalAlignment: Text.AlignVCenter
                    visible: search.text === ""
                    text: "Search clipboard history"
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 16
                }

                Keys.onPressed: event => {
                    const ctrl = event.modifiers & Qt.ControlModifier;
                    const alt = event.modifiers & Qt.AltModifier;
                    const shift = event.modifiers & Qt.ShiftModifier;
                    if (event.key === Qt.Key_Escape) {
                        if (search.text !== "") {
                            search.text = "";
                            searchTimer.stop();
                            searchTimer.triggered();
                        } else {
                            panel.closeRequested();
                        }
                    } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_J)) {
                        list.incrementCurrentIndex();
                    } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_K)) {
                        list.decrementCurrentIndex();
                    } else if (event.key === Qt.Key_PageDown) {
                        list.currentIndex = Math.min(list.count - 1, list.currentIndex + 8);
                    } else if (event.key === Qt.Key_PageUp) {
                        list.currentIndex = Math.max(0, list.currentIndex - 8);
                    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        if (searchTimer.running) {
                            searchTimer.stop();
                            searchTimer.triggered();
                        }
                        panel.copyCurrent(shift);
                    } else if (ctrl && event.key >= Qt.Key_1 && event.key <= Qt.Key_9) {
                        list.currentIndex = event.key - Qt.Key_1;
                        panel.copyCurrent(false);
                    } else if (alt && event.key >= Qt.Key_1 && event.key <= Qt.Key_8) {
                        panel.setFilter(panel.filters[event.key - Qt.Key_1].value);
                    } else if (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) {
                        panel.cycleFilter(event.key === Qt.Key_Backtab ? -1 : 1);
                    } else if (ctrl && event.key === Qt.Key_P) {
                        panel.clips.togglePin(list.currentIndex);
                    } else if (event.key === Qt.Key_Delete && search.cursorPosition === search.text.length) {
                        panel.clips.remove(list.currentIndex);
                    } else {
                        return;
                    }
                    event.accepted = true;
                }
            }

            Text {
                id: count
                anchors.right: parent.right
                anchors.rightMargin: 22
                anchors.verticalCenter: parent.verticalCenter
                text: panel.clips.connected ? panel.clips.total.toLocaleString(Qt.locale(), "f", 0) + (panel.clips.total === 1 ? " item" : " items") : ""
                color: Theme.fgSurfaceVariant
                font.pixelSize: 13
            }
        }

        // ---------------------------------------------------------- filter chips
        Row {
            id: chips
            anchors.top: searchBar.bottom
            anchors.topMargin: 12
            anchors.left: parent.left
            anchors.leftMargin: 20
            spacing: 8
            Repeater {
                model: panel.filters
                Chip {
                    required property var modelData
                    label: modelData.label
                    selected: panel.clips.kindFilter === modelData.value
                    onClicked: {
                        panel.setFilter(modelData.value);
                        panel.focusSearch();
                    }
                }
            }
        }

        // ---------------------------------------------------------- list
        ListView {
            id: list
            anchors.top: chips.bottom
            anchors.topMargin: 12
            anchors.bottom: hints.top
            anchors.bottomMargin: 8
            anchors.left: parent.left
            anchors.right: preview.left
            anchors.rightMargin: 4
            clip: true
            model: panel.clips
            currentIndex: -1
            highlightMoveDuration: 0
            boundsBehavior: Flickable.StopAtBounds
            cacheBuffer: 600
            reuseItems: true
            keyNavigationEnabled: false

            delegate: EntryRow {
                width: ListView.view.width
                onHovered: pos => panel.hoverRow(index, pos)
                onActivated: {
                    list.currentIndex = index;
                    panel.copyCurrent(false);
                }
            }

            // Thin scroll indicator.
            Rectangle {
                visible: list.contentHeight > list.height
                anchors.right: parent.right
                width: 4
                radius: 2
                color: Theme.outlineVariant
                y: list.visibleArea.yPosition * list.height
                height: Math.max(24, list.visibleArea.heightRatio * list.height)
            }

            Column {
                anchors.centerIn: parent
                spacing: 8
                visible: list.count === 0
                width: parent.width - 48
                Text {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: !panel.clips.connected ? "Can't reach qlipd" : (search.text !== "" || panel.clips.kindFilter !== "" ? "No matches" : "Nothing copied yet")
                    color: Theme.fgSurface
                    font.pixelSize: 16
                    font.weight: Font.Medium
                }
                Text {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: panel.clips.errorText !== "" ? panel.clips.errorText : (search.text !== "" ? "Try fewer or shorter words." : "Copy something and it shows up here.")
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 13
                }
            }
        }

        // ---------------------------------------------------------- preview
        PreviewPane {
            id: preview
            clips: panel.clips
            anchors.top: chips.bottom
            anchors.topMargin: 12
            anchors.bottom: hints.top
            anchors.bottomMargin: 8
            anchors.right: parent.right
            anchors.rightMargin: 16
            width: Math.round(card.width * 0.42)
            row: list.currentIndex
            item: list.currentItem
            onCopyRequested: panel.copyCurrent(false)
            onPinRequested: {
                panel.clips.togglePin(list.currentIndex);
                panel.focusSearch();
            }
            onDeleteRequested: {
                panel.clips.remove(list.currentIndex);
                panel.focusSearch();
            }
        }

        // ---------------------------------------------------------- key hints
        Text {
            id: hints
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 14
            anchors.horizontalCenter: parent.horizontalCenter
            text: "↵ copy   ⇧↵ primary   ⌃1–9 quick copy   ⇥ filter   ⌃P pin   Del delete   Esc close"
            color: Theme.fgSurfaceVariant
            opacity: 0.8
            font.pixelSize: 12
        }
    }
}
