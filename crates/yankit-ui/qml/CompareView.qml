import QtQuick
import dev.yankit

// The manager's Compare page: the texts of two entries side by side, the one
// used less recently on the left. Lines that belong together share a row, so
// both sides scroll as one.
Item {
    id: view
    required property ClipModel clips

    property var ids: []
    property var result: null // a `CompareResult`
    property bool busy
    property bool ignoreSpaces
    property var items: [] // rows, and folds `{fold, from}` of unchanged ones
    property var opened: ({}) // folds that were opened, by their first row
    property int changes: 0 // blocks of rows that differ
    property int change: -1 // the one jumped to

    signal ready
    signal failed(string message)

    readonly property int around: 3 // unchanged rows shown next to a change
    readonly property int maxCell: 5000 // characters of a line that are shown
    readonly property color removedColor: "#f85149"
    readonly property color addedColor: "#3fb950"

    function open(pair) {
        ids = pair;
        ask(ignoreSpaces);
    }
    function ask(spaces) {
        if (busy)
            return;
        busy = true;
        clips.transfer("compare", JSON.stringify({ a: ids[0], b: ids[1], oldest_first: true, ignore_spaces: spaces }));
        ignoreSpaces = spaces;
    }
    function clear() {
        result = null;
        items = [];
    }

    Connections {
        target: view.clips
        function onTransferReply(what, reply) {
            if (what !== "compare")
                return;
            const r = JSON.parse(reply);
            view.busy = false;
            if (r.error) {
                view.failed(r.error);
                return;
            }
            view.result = r;
            view.opened = {};
            view.change = -1;
            view.fold();
            list.positionViewAtBeginning();
            view.ready();
        }
    }

    // Long unchanged stretches become one line.
    function fold() {
        const rows = result.rows, out = [];
        let blocks = 0;
        for (let i = 0; i < rows.length;) {
            let end = i;
            const same = rows[i].kind === "same";
            while (end < rows.length && (rows[end].kind === "same") === same)
                end++;
            const from = i + (i > 0 ? around : 0), to = end - (end < rows.length ? around : 0);
            const hide = same && to - from > 1 && !opened[from];
            for (let k = i; k < end; k++) {
                if (hide && k === from) {
                    out.push({ fold: to - from, from: from });
                    k = to - 1;
                } else {
                    out.push({ row: rows[k], block: same ? -1 : blocks, first: !same && k === i });
                }
            }
            if (!same)
                blocks++;
            i = end;
        }
        changes = blocks;
        items = out;
    }
    function unfold(from) {
        const y = list.contentY;
        opened[from] = true;
        fold();
        list.contentY = y;
    }
    function jump(step) {
        if (changes === 0)
            return;
        change = change < 0 && step < 0 ? changes - 1 : (change + step + changes) % changes;
        const at = items.findIndex(i => i.first && i.block === change);
        list.positionViewAtIndex(Math.max(0, at - 2), ListView.Beginning);
    }

    function safe(t) {
        return t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    }
    function cut(t, max) {
        const half = Math.floor(max / 2);
        return t.length <= max ? t : t.slice(0, half) + " … " + t.slice(-half);
    }
    function plain(side) {
        return side ? cut(side.parts.map(p => p.text).join(""), maxCell) : "";
    }
    // The words that differ get a background.
    function marked(side, color) {
        const tooLong = side.parts.reduce((n, p) => n + p.text.length, 0) > maxCell;
        let left = maxCell, html = "";
        for (const p of side.parts) {
            if (left <= 0) {
                html += " …";
                break;
            }
            const text = cut(p.text, tooLong && !p.changed ? 200 : maxCell);
            left -= text.length;
            html += p.changed ? '<span style="background-color:' + color + '">' + safe(text) + "</span>" : safe(text);
        }
        return '<span style="white-space:pre-wrap">' + html + "</span>";
    }
    function describe(e) {
        return e ? "#" + e.id + "  ·  used " + Qt.formatDateTime(new Date(e.last_used_at), "d MMM yyyy, hh:mm") : "";
    }

    Keys.onPressed: event => {
        const page = list.height - 40, line = 40;
        const by = { [Qt.Key_Down]: line, [Qt.Key_Up]: -line, [Qt.Key_PageDown]: page, [Qt.Key_PageUp]: -page, [Qt.Key_Space]: page }[event.key];
        if (event.key === Qt.Key_Home)
            list.positionViewAtBeginning();
        else if (event.key === Qt.Key_End)
            list.positionViewAtEnd();
        else if (by !== undefined && event.modifiers === Qt.NoModifier) {
            list.contentY += by;
            list.returnToBounds();
        } else
            return;
        event.accepted = true;
    }
    Shortcut {
        sequences: ["Alt+Down", "F8"]
        enabled: view.visible
        onActivated: view.jump(1)
    }
    Shortcut {
        sequences: ["Alt+Up", "Shift+F8"]
        enabled: view.visible
        onActivated: view.jump(-1)
    }

    Item {
        id: bar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.margin
        anchors.rightMargin: Theme.margin
        height: Theme.controlHeight
        Text {
            anchors.left: parent.left
            anchors.right: tools.left
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            elide: Text.ElideRight
            color: Theme.fgSurface
            font.pixelSize: 13
            text: {
                if (!view.result)
                    return "";
                if (view.result.identical)
                    return "The texts are the same";
                if (view.changes === 0)
                    return "Only spaces or line ends differ";
                const n = view.changes === 1 ? "1 difference" : view.changes + " differences";
                return view.change < 0 ? n : (view.change + 1) + " of " + n;
            }
        }
        Row {
            id: tools
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8
            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: "Ignore spaces"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 13
            }
            ToggleSwitch {
                anchors.verticalCenter: parent.verticalCenter
                checked: view.ignoreSpaces
                enabled: view.clips.connected
                onToggled: checked => view.ask(checked)
            }
            TonalButton {
                icon: "up"
                width: height
                enabled: view.changes > 0
                onClicked: view.jump(-1)
            }
            TonalButton {
                icon: "down"
                width: height
                enabled: view.changes > 0
                onClicked: view.jump(1)
            }
        }
    }

    Rectangle {
        anchors.top: bar.bottom
        anchors.topMargin: 8
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: Theme.margin
        anchors.rightMargin: Theme.margin
        anchors.bottomMargin: Theme.margin
        radius: Theme.radiusCard
        color: Theme.cardColor
        border.width: Theme.frameWidth
        border.color: Theme.frameColor

        Row {
            id: titles
            x: 1
            width: parent.width - 2
            height: 32
            Repeater {
                model: view.result ? [view.result.left, view.result.right] : []
                Text {
                    required property var modelData
                    width: titles.width / 2
                    height: titles.height
                    leftPadding: 12
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                    text: view.describe(modelData)
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                }
            }
        }

        ListView {
            id: list
            anchors.top: titles.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: 1
            anchors.bottomMargin: 6
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            model: view.items
            delegate: Item {
                id: item
                required property var modelData
                readonly property var row: modelData.row || null
                width: list.width
                height: row ? Math.max(left.implicitHeight, right.implicitHeight) : 28

                CompareSide {
                    width: item.width / 2
                    rowHeight: item.height
                    id: left
                    visible: item.row !== null
                    line: item.row && item.row.left || null
                    kind: item.row ? item.row.kind : ""
                    tint: view.removedColor
                    text: kind === "changed" ? view.marked(line, Qt.alpha(tint, 0.45)) : view.plain(line)
                }
                CompareSide {
                    width: item.width / 2
                    rowHeight: item.height
                    id: right
                    x: item.width / 2
                    visible: item.row !== null
                    line: item.row && item.row.right || null
                    kind: item.row ? item.row.kind : ""
                    tint: view.addedColor
                    text: kind === "changed" ? view.marked(line, Qt.alpha(tint, 0.45)) : view.plain(line)
                }
                Rectangle { // between the sides
                    x: Math.round(item.width / 2)
                    width: 1
                    height: parent.height
                    visible: item.row !== null
                    color: Theme.outlineVariant
                }
                Rectangle {
                    anchors.fill: parent
                    visible: item.row === null
                    color: Qt.alpha(Theme.outline, foldArea.containsMouse ? 0.2 : 0.1)
                    Text {
                        anchors.centerIn: parent
                        text: item.row ? "" : "Show " + item.modelData.fold + " unchanged lines"
                        color: Theme.fgSurfaceVariant
                        font.pixelSize: 12
                    }
                    MouseArea {
                        id: foldArea
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: view.unfold(item.modelData.from)
                    }
                }
            }
        }
    }
}
