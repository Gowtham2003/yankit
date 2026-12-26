import QtQuick

// The mouse on a row. Moving it with the button down drags the row out; a
// finger scrolls the list instead.
MouseArea {
    id: area
    property point pressedAt
    property bool canDrag
    signal dragStarted

    hoverEnabled: true
    onPressed: mouse => {
        pressedAt = Qt.point(mouse.x, mouse.y);
        canDrag = mouse.source === Qt.MouseEventNotSynthesized;
        preventStealing = canDrag;
    }
    onPositionChanged: mouse => {
        if (pressed && canDrag && Math.hypot(mouse.x - pressedAt.x, mouse.y - pressedAt.y) >= Qt.styleHints.startDragDistance) {
            canDrag = false;
            dragStarted();
        }
    }
}
