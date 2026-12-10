import QtQuick

// Leading icon of a row: a thumbnail for images, a swatch for colors, a glyph otherwise.
Rectangle {
    id: icon
    property string kind
    property string preview
    property string thumb

    readonly property var parsedColor: kind === "color" ? Theme.parseColor(preview) : null
    readonly property bool isColor: parsedColor !== null

    width: 36
    height: 36
    radius: 12
    clip: true
    color: isColor ? parsedColor : (kind === "image" ? Theme.surfaceContainerHighest : Theme.tertiaryContainer)
    border.width: isColor ? 1 : 0
    border.color: Theme.outlineVariant

    Image {
        anchors.fill: parent
        visible: icon.kind === "image" && icon.thumb !== ""
        source: icon.kind === "image" ? icon.thumb : ""
        sourceSize: Qt.size(72, 72)
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: true
    }

    Text {
        anchors.centerIn: parent
        visible: !icon.isColor && !(icon.kind === "image" && icon.thumb !== "")
        color: Theme.fgTertiaryContainer
        font.pixelSize: icon.kind === "code" ? 12 : 16
        font.weight: Font.DemiBold
        font.family: icon.kind === "code" ? Theme.monoFamily : ""
        text: ({
                "text": "Aa",
                "url": "↗",
                "code": "</>",
                "image": "▣",
                "files": "▤",
                "color": "●",
                "other": "•"
            })[icon.kind] ?? "•"
    }
}
