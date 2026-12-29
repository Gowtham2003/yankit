import QtQuick

// Actions menu for one entry (Up/Down choose, Enter runs, Esc / Ctrl+O close).
// Shared by the popup and the manager window; the owner positions it.
Rectangle {
    id: menu
    property var actions: []
    signal run(int index)
    signal dismissed // Esc or Ctrl+O
    signal focusLost // focus moved elsewhere while open

    readonly property real wantedHeight: Math.min(Math.max(actions.length, 1), 8) * Theme.menuRowHeight + 16

    // Select the first action and take keyboard focus.
    function open() {
        menuList.currentIndex = 0;
        menuList.forceActiveFocus();
    }

    width: 240
    height: wantedHeight
    radius: Theme.radiusMedium
    color: Theme.surfaceContainerHigh
    border.width: 1
    border.color: Theme.outlineVariant
    z: 2

    ListView {
        id: menuList
        anchors.fill: parent
        anchors.margins: 8
        clip: true
        model: menu.actions
        currentIndex: 0
        highlightMoveDuration: 0
        boundsBehavior: Flickable.StopAtBounds
        onActiveFocusChanged: if (!activeFocus && menu.visible) menu.focusLost()

        delegate: Rectangle {
            id: menuItem
            required property var modelData
            required property int index
            readonly property bool current: ListView.isCurrentItem
            width: ListView.view.width
            height: Theme.menuRowHeight
            radius: Theme.radiusSmall
            color: current ? Theme.secondaryContainer : (menuHover.containsMouse ? Theme.surfaceContainerHighest : "transparent")
            Text {
                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                textFormat: Text.PlainText
                text: menuItem.modelData.name
                elide: Text.ElideRight
                color: menuItem.current ? Theme.fgSecondaryContainer : Theme.fgSurface
                font.pixelSize: 13
            }
            MouseArea {
                id: menuHover
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onEntered: menuList.currentIndex = menuItem.index
                onClicked: menu.run(menuItem.index)
            }
        }

        footer: Text {
            width: ListView.view.width
            height: visible ? Theme.menuRowHeight : 0
            visible: menu.actions.length === 0
            leftPadding: 12
            verticalAlignment: Text.AlignVCenter
            text: "No actions for this entry"
            color: Theme.fgSurfaceVariant
            font.pixelSize: 13
        }

        Keys.onPressed: event => {
            const ctrl = event.modifiers & Qt.ControlModifier;
            if (event.key === Qt.Key_Escape || (ctrl && event.key === Qt.Key_O)) {
                menu.dismissed();
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                menu.run(currentIndex);
            } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_J)) {
                incrementCurrentIndex();
            } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_K)) {
                decrementCurrentIndex();
            } else {
                return;
            }
            event.accepted = true;
        }
    }
}
