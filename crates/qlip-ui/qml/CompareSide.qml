import QtQuick

// One side of a row in CompareView: the line number and the text.
Rectangle {
    id: side
    property var line: null // a `CompareLine`, or null if this side has none
    property string kind // of the row
    property color tint
    property string text // rich text if `kind` is "changed"
    property real rowHeight // the higher side decides

    implicitHeight: label.implicitHeight + 4
    height: rowHeight
    color: !line ? Qt.alpha(Theme.outline, 0.08) : (kind === "same" ? "transparent" : Qt.alpha(tint, 0.14))

    Text {
        width: 44
        y: 2
        horizontalAlignment: Text.AlignRight
        text: side.line ? side.line.line : ""
        color: Theme.fgSurfaceVariant
        opacity: 0.7
        font.family: Theme.monoFamily
        font.pixelSize: 12
    }
    Text {
        id: label
        x: 54
        y: 2
        width: parent.width - 62
        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        textFormat: side.kind === "changed" ? Text.RichText : Text.PlainText
        text: side.text
        color: Theme.fgSurface
        font.family: Theme.monoFamily
        font.pixelSize: 13
    }
}
