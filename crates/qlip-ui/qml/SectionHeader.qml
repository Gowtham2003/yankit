import QtQuick

// "Pinned" / "Recent" above the two groups of a history list, and "Similar"
// above what a search found only nearly.
Item {
    id: header
    required property string section
    property int shown: 0
    property int total: 0
    signal showAll

    height: Theme.plasma ? 24 : 28

    Text {
        anchors.left: parent.left
        anchors.leftMargin: 18
        anchors.verticalCenter: parent.verticalCenter
        text: ({ pinned: "Pinned", similar: "Similar" })[header.section] || "Recent"
        color: Theme.fgSurfaceVariant
        font.pixelSize: 12
        font.weight: Font.Medium
    }
    Text {
        visible: header.section === "pinned" && header.total > header.shown
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        text: "Show all " + header.total
        color: Theme.primary
        font.pixelSize: 12
        font.underline: more.containsMouse
        MouseArea {
            id: more
            anchors.fill: parent
            anchors.margins: -4
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: header.showAll()
        }
    }
}
