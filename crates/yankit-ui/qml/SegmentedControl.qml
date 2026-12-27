import QtQuick

// Segmented button (single choice). Controlled: `value` is
// bound by the owner, which changes it in `onPicked`.
Rectangle {
    id: seg
    property var options: [] // [{label, value}]
    property var value
    property bool compact // smaller, for units next to a field
    signal picked(var value)

    implicitWidth: segRow.implicitWidth
    implicitHeight: compact ? Theme.chipHeight : Theme.fieldHeight
    radius: Theme.pill(height)
    color: "transparent"
    border.width: 1
    border.color: Theme.plasma ? Theme.outlineVariant : Theme.outline
    opacity: enabled ? 1 : 0.38

    Row {
        id: segRow
        anchors.fill: parent
        Repeater {
            model: seg.options
            Rectangle {
                id: segment
                required property var modelData
                required property int index
                readonly property bool chosen: seg.value === modelData.value
                readonly property bool first: index === 0
                readonly property bool last: index === seg.options.length - 1
                readonly property color fill: {
                    const base = chosen ? Theme.secondaryContainer : Qt.rgba(0, 0, 0, 0);
                    const a = segArea.pressed ? 0.12 : (segArea.containsMouse ? 0.08 : 0);
                    return a > 0 ? Qt.tint(base, Qt.rgba(Theme.fgSurface.r, Theme.fgSurface.g, Theme.fgSurface.b, a)) : base;
                }
                width: segLabel.implicitWidth + (seg.compact ? 20 : 32) + (checkMark.visible ? checkMark.implicitWidth + 6 : 0)
                height: seg.height
                // Only the outer ends are rounded: a square filler covers the inner side.
                radius: first || last ? Theme.pill(height) : 0
                color: fill
                Rectangle {
                    visible: segment.radius > 0 && !(segment.first && segment.last)
                    width: parent.width / 2
                    height: parent.height
                    x: segment.first ? parent.width / 2 : 0
                    color: segment.fill
                }
                Rectangle {
                    // Divider to the left of every segment but the first.
                    visible: !segment.first
                    width: 1
                    height: parent.height
                    color: Theme.plasma ? Theme.outlineVariant : Theme.outline
                }
                Row {
                    anchors.centerIn: parent
                    spacing: 6
                    ThemeIcon {
                        id: checkMark
                        visible: segment.chosen && !seg.compact
                        icon: "check"
                        size: 14
                        color: Theme.fgSecondaryContainer
                        anchors.verticalCenter: parent.verticalCenter
                    }
                    Text {
                        id: segLabel
                        textFormat: Text.PlainText
                        text: segment.modelData.label
                        color: segment.chosen ? Theme.fgSecondaryContainer : Theme.fgSurface
                        font.pixelSize: seg.compact ? 12 : 13
                        font.weight: Font.Medium
                        anchors.verticalCenter: parent.verticalCenter
                    }
                }
                MouseArea {
                    id: segArea
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: if (!segment.chosen) seg.picked(segment.modelData.value)
                }
            }
        }
    }

    // Drawn over the segments so the clipped corners keep a clean outline.
    Rectangle {
        anchors.fill: parent
        radius: parent.radius
        color: "transparent"
        border.width: 1
        border.color: Theme.plasma ? Theme.outlineVariant : Theme.outline
    }
}
