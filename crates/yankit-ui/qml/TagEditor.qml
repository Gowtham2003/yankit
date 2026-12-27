import QtQuick
import dev.yankit

// Adds and removes tags of one or more entries. Type a name and press Enter
// to add it; click a tag to switch it on or off. The owner positions it and
// closes it on `dismissed` (Esc, Ctrl+T or Enter without text).
Rectangle {
    id: editor
    required property ClipModel clips
    property var ids: []
    property var known: [] // names of all tags
    property var counts: ({}) // tag name -> how many of `ids` have it
    property string error
    signal dismissed

    readonly property string typed: input.text.trim().replace(/^#+/, "").toLowerCase()
    readonly property var shown: known.filter(t => t.indexOf(typed) >= 0).slice(0, 12)

    function open(entryIds) {
        ids = entryIds;
        input.text = "";
        error = "";
        load();
        input.input.forceActiveFocus();
    }
    function load() {
        try {
            counts = JSON.parse(clips.tagsOf(JSON.stringify(ids)));
            const all = JSON.parse(clips.tags()).map(t => t.name);
            known = Object.keys(counts).concat(all.filter(t => !counts[t]));
        } catch (e) {
            counts = {};
            known = [];
        }
    }
    function change(name, on) {
        const tag = clips.setTag(JSON.stringify(ids), name, on);
        if (tag === "") {
            error = clips.opError;
            return;
        }
        error = "";
        // Entries update through events a moment later; show it right away.
        const c = Object.assign({}, counts);
        if (on)
            c[tag] = ids.length;
        else
            delete c[tag];
        counts = c;
        if (known.indexOf(tag) < 0)
            known = [tag].concat(known);
        input.text = "";
    }

    width: 300
    height: body.height + 24
    radius: Theme.radiusMedium
    color: Theme.surfaceContainerHigh
    border.width: 1
    border.color: Theme.outlineVariant
    z: 3

    MouseArea {
        anchors.fill: parent // clicks stay in the editor
    }

    Column {
        id: body
        x: 12
        y: 12
        width: parent.width - 24
        spacing: 10

        Text {
            text: editor.ids.length > 1 ? "Tags of " + editor.ids.length + " entries" : "Add or remove tags"
            color: Theme.fgSurface
            font.pixelSize: 13
            font.weight: Font.Medium
        }
        InputField {
            id: input
            width: parent.width
            placeholder: "Add a tag"
            error: editor.error !== ""
            onTextEdited: editor.error = ""
            onAccepted: {
                if (editor.typed === "")
                    editor.dismissed();
                else
                    editor.change(input.text, true);
            }
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Escape || (event.key === Qt.Key_T && event.modifiers & Qt.ControlModifier)) {
                    editor.dismissed();
                    event.accepted = true;
                }
            }
        }
        Text {
            width: parent.width
            visible: text !== ""
            text: editor.error
            textFormat: Text.PlainText
            color: Theme.error
            font.pixelSize: 12
            wrapMode: Text.Wrap
        }
        Flow {
            width: parent.width
            spacing: 6
            visible: editor.shown.length > 0
            Repeater {
                model: editor.shown
                Chip {
                    required property string modelData
                    readonly property int have: editor.counts[modelData] ?? 0
                    toggle: true
                    // Some of several entries: "#work 2/5".
                    label: "#" + modelData + (have > 0 && have < editor.ids.length ? " " + have + "/" + editor.ids.length : "")
                    selected: have > 0 && have === editor.ids.length
                    onClicked: {
                        editor.change(modelData, !selected);
                        input.input.forceActiveFocus();
                    }
                }
            }
        }
        Text {
            width: parent.width
            text: editor.typed !== "" ? "Enter adds “#" + editor.typed.replace(/\s+/g, "-") + "”" : "Tagged entries are kept, like pinned ones."
            textFormat: Text.PlainText
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            elide: Text.ElideRight
        }
    }
}
