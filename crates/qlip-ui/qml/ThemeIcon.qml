import QtQuick
import QtQuick.Controls.impl

// A small icon: a text glyph in the Material style, the system icon theme's
// symbolic icon in the other styles (or the glyph if the theme lacks it).
Item {
    id: root
    property string glyph
    property string icon // freedesktop icon name
    property int size: 16 // of the themed icon
    property int glyphSize: size
    property color color: Theme.fgSurfaceVariant
    property alias font: text.font
    readonly property bool themed: Theme.style !== "material" && image.status === Image.Ready

    implicitWidth: themed ? size : text.implicitWidth
    implicitHeight: themed ? size : text.implicitHeight

    IconImage {
        id: image
        anchors.centerIn: parent
        width: root.size
        height: root.size
        sourceSize: Qt.size(root.size, root.size)
        visible: root.themed
        name: Theme.style !== "material" ? root.icon : ""
        color: root.color
    }
    Text {
        id: text
        anchors.centerIn: parent
        visible: !root.themed
        text: root.glyph
        color: root.color
        font.pixelSize: root.glyphSize
    }
}
