import QtQuick

// Leading icon of a row: a thumbnail for images, a swatch for colors, a glyph otherwise.
Rectangle {
    id: tile
    property string kind
    property string preview
    property string thumb

    readonly property var parsedColor: kind === "color" ? Theme.parseColor(preview) : null
    readonly property bool isColor: parsedColor !== null

    width: Theme.kindIconSize
    height: width
    radius: Theme.plasma ? 4 : 12
    clip: true
    color: isColor ? parsedColor : (kind === "image" ? Theme.surfaceContainerHighest : (Theme.plasma ? "transparent" : Theme.tertiaryContainer))
    border.width: isColor ? 1 : 0
    border.color: Theme.outlineVariant

    Image {
        anchors.fill: parent
        visible: tile.kind === "image" && tile.thumb !== ""
        source: tile.kind === "image" ? tile.thumb : ""
        sourceSize: Qt.size(72, 72)
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: true
    }

    ThemeIcon {
        anchors.centerIn: parent
        visible: !tile.isColor && !(tile.kind === "image" && tile.thumb !== "")
        color: Theme.plasma ? Theme.fgSurface : Theme.fgTertiaryContainer
        size: tile.width >= 28 ? 22 : 16
        glyphSize: tile.kind === "code" ? 12 : 16
        font.weight: Font.DemiBold
        font.family: tile.kind === "code" ? Theme.monoFamily : Qt.application.font.family
        icon: ({
                "text": "edit-select-text",
                "url": "link",
                "code": "format-text-code",
                "image": "view-preview",
                "files": "document-multiple",
                "color": "color-picker"
            })[tile.kind] ?? "edit-copy"
        glyph: ({
                "text": "Aa",
                "url": "↗",
                "code": "</>",
                "image": "▣",
                "files": "▤",
                "color": "●",
                "other": "•"
            })[tile.kind] ?? "•"
    }
}
