import QtQuick

// A Lua script in the Scripts card: what it does, why it is off, and what it
// may do. Controlled: `allowed` is bound by the owner, which changes it in
// `onAllow`.
Item {
    id: row
    property string name
    property string summary
    property string error
    property var allowed: [] // "exec", "net", "fs"
    signal allow(string capability, bool on)

    width: parent ? parent.width : 0
    implicitHeight: texts.implicitHeight + 24

    Rectangle {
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
        anchors.right: chips.left
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        spacing: 3
        Text {
            width: parent.width
            text: row.name
            textFormat: Text.PlainText
            color: Theme.fgSurface
            font.pixelSize: 14
            font.weight: Font.Medium
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            visible: text !== ""
            text: row.summary
            textFormat: Text.PlainText
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            wrapMode: Text.Wrap
        }
        Row {
            width: parent.width
            visible: row.error !== ""
            spacing: 6
            ThemeIcon {
                id: warning
                icon: "warning"
                size: 14
                color: Theme.error
            }
            Text {
                width: parent.width - warning.width - parent.spacing
                text: row.error
                textFormat: Text.PlainText
                color: Theme.error
                font.pixelSize: 12
                wrapMode: Text.Wrap
                maximumLineCount: 6
                elide: Text.ElideRight
            }
        }
    }

    Row {
        id: chips
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        spacing: 6
        Repeater {
            model: [{ label: "Run programs", value: "exec" }, { label: "Network", value: "net" }, { label: "Files", value: "fs" }]
            Chip {
                required property var modelData
                toggle: true
                label: modelData.label
                selected: row.allowed.indexOf(modelData.value) >= 0
                onClicked: row.allow(modelData.value, !selected)
            }
        }
    }
}
