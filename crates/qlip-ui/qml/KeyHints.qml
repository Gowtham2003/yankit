import QtQuick

// A centered line of keyboard hints: keycaps with a label. Hints that don't
// fit are left out from the end, so put the important ones first.
Item {
    id: root
    // [[keys, label], ...]; `keys` are space-separated: an icon name from
    // `keyIcons`, or text such as "Ctrl+P".
    property var hints: []
    property real maxWidth: 400
    readonly property var keyIcons: ["enter", "shift", "tab", "updown"]

    // Right edge of the last hint that fits.
    readonly property real fitted: {
        let w = 0;
        for (let i = 0; i < repeater.count; i++) {
            const c = repeater.itemAt(i);
            if (c && c.x + c.width <= maxWidth)
                w = Math.max(w, c.x + c.width);
        }
        return w;
    }

    width: fitted
    height: 20

    Row {
        spacing: 12
        Repeater {
            id: repeater
            model: root.hints
            Row {
                id: hint
                required property var modelData
                spacing: 5
                opacity: x + width <= root.maxWidth ? 1 : 0

                Rectangle {
                    width: Math.max(height, keys.width + 10)
                    height: 20
                    radius: Theme.pick(6, 3, 5)
                    color: Theme.veil(0.07)
                    border.width: 1
                    border.color: Theme.veil(0.14)
                    Row {
                        id: keys
                        anchors.centerIn: parent
                        spacing: 3
                        Repeater {
                            model: hint.modelData[0].split(" ")
                            Item {
                                id: key
                                required property string modelData
                                readonly property bool isIcon: root.keyIcons.indexOf(modelData) >= 0
                                width: isIcon ? 12 : keyText.implicitWidth
                                height: 20
                                ThemeIcon {
                                    anchors.centerIn: parent
                                    visible: key.isIcon
                                    icon: key.isIcon ? "key-" + key.modelData : ""
                                    size: 12
                                }
                                Text {
                                    id: keyText
                                    anchors.centerIn: parent
                                    visible: !key.isIcon
                                    text: key.modelData
                                    color: Theme.fgSurfaceVariant
                                    font.pixelSize: 11
                                    font.weight: Font.Medium
                                }
                            }
                        }
                    }
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: hint.modelData[1]
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                }
            }
        }
    }
}
