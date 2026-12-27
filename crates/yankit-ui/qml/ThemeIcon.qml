import QtQuick
import QtQuick.Controls.impl

// A one-color icon, by yankit's own name for it. Drawn from the bundled
// Phosphor icons, or from the system icon theme (`[ui] icons`); an icon the
// system theme lacks falls back to Phosphor.
Item {
    id: root
    property string icon // a key of `names`
    property int size: 16
    property color color: Theme.fgSurfaceVariant

    // yankit name: [Phosphor file, freedesktop icon name ("": always Phosphor)]
    readonly property var names: ({
            "search": ["magnifying-glass", "search"],
            "settings": ["gear-six", "configure"],
            "add": ["plus", "list-add"],
            "note": ["note", "note"],
            "back": ["arrow-left", "go-previous"],
            "up": ["arrow-up", "go-up"],
            "down": ["arrow-down", "go-down"],
            "collapsed": ["caret-right", "arrow-right"],
            "expanded": ["caret-down", "arrow-down"],
            "check": ["check-bold", ""], // the system one tints to a solid square
            "close": ["x-bold", "dialog-close"],
            "warning": ["warning", ""], // system ones are multicolored: tinting makes a blob
            "empty": ["clipboard-text", "edit-paste"],
            "preview": ["sidebar-simple", "sidebar-expand-right"],
            "hidden": ["eye-slash", "view-hidden"],
            "pin": ["push-pin", "window-pin"],
            "pinned": ["push-pin-fill", "window-pin"],
            // Keys (KeyHints).
            "key-enter": ["arrow-elbow-down-left-bold", ""],
            "key-shift": ["arrow-fat-up-bold", ""],
            "key-tab": ["arrow-line-right-bold", ""],
            "key-updown": ["arrows-down-up-bold", ""],
            // Entry kinds.
            "text": ["text-aa", "edit-select-text"],
            "url": ["link", "link"],
            "code": ["code", "format-text-code"],
            "image": ["image", "view-preview"],
            "files": ["files", "document-multiple"],
            "color": ["palette", "color-picker"],
            "locked": ["lock-simple", "object-locked"],
            "other": ["clipboard", "edit-paste"]
        })
    readonly property var entry: names[icon] ?? names.other
    // System icons are drawn for fixed sizes and blur in between.
    readonly property int drawnSize: Theme.systemIcons && entry[1] !== "" && size < 32 ? (size >= 20 ? 22 : 16) : size

    implicitWidth: drawnSize
    implicitHeight: drawnSize

    IconImage {
        anchors.centerIn: parent
        width: root.drawnSize
        height: root.drawnSize
        sourceSize: Qt.size(root.drawnSize, root.drawnSize)
        name: Theme.systemIcons ? root.entry[1] : ""
        source: Qt.resolvedUrl("../icons/phosphor/" + root.entry[0] + ".svg") // used if `name` is not found
        color: root.color
        // Phosphor's pane is on the left; ours opens on the right.
        mirror: root.icon === "preview" && !Theme.systemIcons
    }
}
