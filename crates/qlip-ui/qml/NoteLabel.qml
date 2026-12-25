import QtQuick

// An entry's note on one line, cut off when it is long.
Row {
    id: label
    property string text
    property color color: Theme.fgSurfaceVariant

    visible: text !== ""
    width: visible ? implicitWidth : 0
    spacing: 4

    ThemeIcon {
        icon: "note"
        color: label.color
        size: 16
        anchors.verticalCenter: parent.verticalCenter
    }
    Text {
        width: Math.min(implicitWidth, 180)
        text: label.text.replace(/\s+/g, " ")
        textFormat: Text.PlainText
        elide: Text.ElideRight
        color: label.color
        font.pixelSize: 12
        font.italic: true
        anchors.verticalCenter: parent.verticalCenter
    }
}
