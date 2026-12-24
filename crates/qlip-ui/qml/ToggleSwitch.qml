import QtQuick

// Switch. Controlled: `checked` is bound by the owner, which
// changes it in `onToggled`.
Item {
    id: sw
    property bool checked
    signal toggled(bool checked)

    implicitWidth: Theme.plasma ? 40 : 52
    implicitHeight: Theme.plasma ? 22 : 32
    opacity: enabled ? 1 : 0.38
    activeFocusOnTab: true

    Rectangle {
        id: track
        anchors.fill: parent
        radius: height / 2
        color: sw.checked ? Theme.primary : Theme.surfaceContainerHighest
        border.width: sw.checked ? 0 : Theme.focusWidth
        border.color: Theme.outline
        Behavior on color { ColorAnimation { duration: Theme.animFast } }
    }

    // Hover / focus state layer around the handle.
    Rectangle {
        anchors.centerIn: handle
        width: Theme.plasma ? 28 : 40
        height: width
        radius: width / 2
        color: sw.checked ? Theme.primary : Theme.fgSurface
        opacity: area.pressed ? 0.16 : (area.containsMouse || sw.activeFocus ? 0.08 : 0)
    }

    Rectangle {
        id: handle
        readonly property int size: Theme.plasma ? 16 : area.pressed ? 28 : (sw.checked ? 24 : 16)
        width: size
        height: size
        radius: size / 2
        anchors.verticalCenter: parent.verticalCenter
        x: sw.checked ? sw.width - (Theme.plasma ? 3 : 4) - size : (Theme.plasma ? 3 : (area.pressed ? 2 : 8))
        color: sw.checked ? Theme.fgPrimary : Theme.outline
        Behavior on x { NumberAnimation { duration: Theme.animFast; easing.type: Easing.OutCubic } }
        Behavior on width { NumberAnimation { duration: Theme.animFast } }
        Behavior on height { NumberAnimation { duration: Theme.animFast } }

        Text {
            anchors.centerIn: parent
            visible: sw.checked && !Theme.plasma
            text: "✓"
            color: Theme.primary
            font.pixelSize: 13
            font.weight: Font.Bold
        }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        anchors.margins: -4
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: sw.toggled(!sw.checked)
    }

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            sw.toggled(!sw.checked);
            event.accepted = true;
        }
    }
}
