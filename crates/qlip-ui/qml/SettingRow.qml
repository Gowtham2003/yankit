import QtQuick

// One setting in a SettingsCard: a label and a one-line explanation on the
// left, its control (the children) on the right.
Item {
    id: row
    property string label
    property string description
    property bool divider: true // a line above (off for a card's first row)
    property bool dim // the setting has no effect right now
    default property alias control: ctl.data

    width: parent ? parent.width : 0
    implicitHeight: Math.max(texts.implicitHeight, ctl.height) + (Theme.plasma ? 20 : 28)

    Rectangle {
        visible: row.divider
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: 20
        anchors.rightMargin: 20
        height: 1
        color: Theme.outlineVariant
        opacity: 0.6
    }

    Column {
        id: texts
        anchors.left: parent.left
        anchors.leftMargin: 20
        anchors.right: ctl.left
        anchors.rightMargin: 24
        anchors.verticalCenter: parent.verticalCenter
        spacing: 3
        opacity: row.dim ? 0.6 : 1
        Text {
            width: parent.width
            text: row.label
            color: Theme.fgSurface
            font.pixelSize: 14
            font.weight: Font.Medium
            wrapMode: Text.Wrap
        }
        Text {
            width: parent.width
            visible: row.description !== ""
            text: row.description
            textFormat: Text.PlainText
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            wrapMode: Text.Wrap
            lineHeight: 1.1
        }
    }

    Item {
        id: ctl
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        width: childrenRect.width
        height: childrenRect.height
    }
}
