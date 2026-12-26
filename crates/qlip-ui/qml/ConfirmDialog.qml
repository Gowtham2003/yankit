import QtQuick

// Modal Material 3 dialog drawn over its parent (scrim + card). Extra
// content (e.g. options) goes between the text and the buttons.
Item {
    id: dlg
    property string title
    property string text
    property string confirmText: "OK"
    property string cancelText: "Cancel"
    property string altText // a third choice (e.g. "Discard"), shown if set
    property bool altDanger: true
    property bool danger
    property bool busy // the confirmed operation is running
    default property alias content: extra.data

    signal accepted
    signal rejected
    signal alternate

    anchors.fill: parent
    visible: false
    z: 10

    function open() {
        busy = false;
        visible = true;
        keyCatcher.forceActiveFocus();
    }
    function takeKeys() {
        keyCatcher.forceActiveFocus();
    }
    function close() {
        visible = false;
        busy = false;
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.scrim
        opacity: 0.45
    }
    // Modal: swallow pointer input outside the card.
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.AllButtons
        onWheel: wheel => wheel.accepted = true
        onClicked: if (!dlg.busy) dlg.rejected()
    }

    Rectangle {
        id: card
        anchors.centerIn: parent
        width: Math.min(480, parent.width - 48)
        height: col.implicitHeight + 48
        radius: Theme.radiusLarge
        color: Theme.plasma ? Theme.surfaceContainer : Theme.surfaceContainerHigh
        border.width: Theme.frameWidth
        border.color: Theme.frameColor

        MouseArea {
            anchors.fill: parent
        }

        Column {
            id: col
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 24
            spacing: 16

            Text {
                width: parent.width
                textFormat: Text.PlainText
                text: dlg.title
                color: Theme.fgSurface
                font.pixelSize: Theme.titleSize
                wrapMode: Text.Wrap
            }
            Text {
                width: parent.width
                visible: dlg.text !== ""
                textFormat: Text.PlainText
                text: dlg.text
                color: Theme.fgSurfaceVariant
                font.pixelSize: 14
                wrapMode: Text.Wrap
                lineHeight: 1.15
            }
            Column {
                id: extra
                width: parent.width
                spacing: 4
                visible: children.length > 0
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                TonalButton {
                    text: dlg.altText
                    visible: dlg.altText !== "" && !dlg.busy
                    danger: dlg.altDanger
                    onClicked: dlg.alternate()
                }
                TonalButton {
                    text: dlg.cancelText
                    visible: !dlg.busy && dlg.cancelText !== ""
                    onClicked: dlg.rejected()
                }
                TonalButton {
                    text: dlg.busy ? "Working…" : dlg.confirmText
                    filled: !dlg.danger
                    danger: dlg.danger
                    enabled: !dlg.busy
                    onClicked: dlg.accepted()
                }
            }
        }
    }

    Item {
        id: keyCatcher
        Keys.onPressed: event => {
            if (dlg.busy) {
                event.accepted = true;
                return;
            }
            if (event.key === Qt.Key_Escape)
                dlg.rejected();
            else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                dlg.accepted();
            else
                return;
            event.accepted = true;
        }
    }
}
