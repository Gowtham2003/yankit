import QtQuick
import dev.yankit

// Moves entries into a hidden group, and names or removes groups. The owner
// has asked for the password before (LockDialog.need).
ConfirmDialog {
    id: dlg
    required property ClipModel clips

    property string step // "move", "rename" or "remove"
    property var ids: [] // of the entries to move
    property var groups: [] // [{id, name, count}]
    property var group: null // the one chosen, renamed or removed
    property bool deletes // removing: its entries, too
    property string pending: ""
    property string message // why the last try failed

    signal shown // it takes the keyboard
    signal finished(string what) // closed; what was done, or ""

    readonly property bool regroups: clips.groupFilter >= 0 // they are in a group already
    readonly property string these: ids.length === 1 ? "this entry" : "these " + ids.length + " entries"
    title: step === "rename" ? "Rename the group" : step === "remove" ? "Remove “" + (group ? group.name : "") + "”?" : (regroups ? "Move " + these + " to another group" : "Hide " + these)
    text: step === "move" && !regroups ? "Hidden entries leave the history, its search and its tags. Your password for locked entries brings the group back into view. Older backups may still have them." : ""
    confirmText: step === "rename" ? "Rename" : step === "remove" ? (deletes && hasEntries ? "Delete them" : "Remove") : regroups ? "Move" : "Hide"
    danger: step === "remove" && deletes && hasEntries
    readonly property bool hasEntries: group !== null && group.count > 0

    function move(entryIds) {
        load();
        ids = entryIds;
        // Those of one group go to another one.
        groups = groups.filter(g => g.id !== clips.groupFilter);
        group = groups[0] ?? null;
        show("move");
    }
    function rename(id) {
        load();
        group = groups.find(g => g.id === id) ?? null;
        if (group)
            show("rename");
    }
    function remove(id) {
        load();
        group = groups.find(g => g.id === id) ?? null;
        deletes = false;
        if (group)
            show("remove");
    }
    // Back into the history, without a question.
    function moveBack(entryIds) {
        ids = entryIds;
        step = "back";
        send("groups.move", { ids: entryIds });
    }

    function load() {
        groups = JSON.parse(clips.groups()) ?? [];
    }
    function show(s) {
        step = s;
        message = "";
        name.text = s === "rename" ? group.name : "";
        open();
        shown();
        if (s === "remove") {
            takeKeys();
        } else {
            name.input.forceActiveFocus();
            name.input.selectAll();
        }
    }
    function cancel() {
        pending = "";
        close();
    }
    function send(what, params) {
        pending = what;
        message = "";
        clips.transfer(what, JSON.stringify(params));
    }

    onAccepted: {
        const typed = name.text.trim();
        if (step === "remove") {
            busy = true;
            send("groups.remove", { id: group.id, delete: deletes });
        } else if (step === "rename") {
            busy = true;
            send("groups.rename", { id: group.id, name: typed });
        } else if (typed !== "") {
            // The name of a group that exists chooses it.
            const same = groups.find(g => g.name.toLowerCase() === typed.toLowerCase());
            busy = true;
            if (same)
                moveTo(same);
            else
                send("groups.add", { name: typed });
        } else if (group) {
            busy = true;
            moveTo(group);
        } else {
            message = "Give the group a name";
        }
    }
    function moveTo(g) {
        group = g;
        send("groups.move", { ids: ids, group: g.id });
    }
    onRejected: {
        cancel();
        finished("");
    }

    Connections {
        target: dlg.clips
        function onTransferReply(what, reply) {
            if (what !== dlg.pending)
                return;
            dlg.pending = "";
            const r = JSON.parse(reply);
            const n = c => c === 1 ? "1 entry" : c + " entries";
            if (r.error) {
                dlg.busy = false;
                dlg.message = r.error.charAt(0).toUpperCase() + r.error.slice(1);
                if (!dlg.visible)
                    dlg.failed(dlg.message);
                else if (dlg.step !== "remove")
                    name.input.forceActiveFocus();
            } else if (what === "groups.add") {
                dlg.groups = dlg.groups.concat([r]);
                name.text = ""; // if moving fails, the group is there
                dlg.moveTo(r);
            } else {
                dlg.close();
                dlg.finished(what === "groups.rename" ? "Renamed the group"
                    : what === "groups.remove" ? (r.count === 0 ? "Removed the group" : dlg.deletes ? "Removed the group and deleted " + n(r.count) : "Removed the group; " + n(r.count) + " moved back to the history")
                    : dlg.step === "back" ? "Moved " + n(r.count) + " back to the history"
                    : "Hidden in “" + dlg.group.name + "”: " + n(r.count));
            }
        }
        function onLocksClosed() {
            if (dlg.visible)
                dlg.rejected(); // it shows names of groups
        }
    }
    signal failed(string message)

    Column {
        width: parent ? parent.width : 0
        spacing: 10
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Escape) {
                if (!dlg.busy)
                    dlg.rejected();
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (!event.isAutoRepeat && !dlg.busy)
                    dlg.accepted();
            } else if ((event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) && dlg.step === "move" && dlg.groups.length > 0) {
                const i = dlg.groups.findIndex(g => dlg.group !== null && g.id === dlg.group.id);
                const step = event.key === Qt.Key_Tab ? 1 : -1;
                dlg.group = dlg.groups[(i + step + dlg.groups.length) % dlg.groups.length];
                name.text = "";
            } else {
                return;
            }
            event.accepted = true;
        }

        Flow {
            width: parent.width
            spacing: 6
            visible: dlg.step === "move" && dlg.groups.length > 0
            Repeater {
                model: dlg.groups
                Chip {
                    required property var modelData
                    toggle: true
                    label: modelData.name
                    selected: name.text.trim() === "" && dlg.group !== null && dlg.group.id === modelData.id
                    onClicked: {
                        dlg.group = modelData;
                        name.text = "";
                        name.input.forceActiveFocus();
                    }
                }
            }
        }
        InputField {
            id: name
            width: parent.width
            visible: dlg.step !== "remove"
            enabled: !dlg.busy
            error: dlg.message !== ""
            input.maximumLength: 40
            onTextEdited: dlg.message = ""
        }
        Text {
            width: parent.width
            visible: dlg.step === "move"
            text: dlg.groups.length > 0 ? "Or type a name for a new group. Tab chooses the next one above." : "A name for the group. It is hidden, too."
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
        }
        ChoiceRow {
            visible: dlg.step === "remove" && dlg.hasEntries
            label: "Move its entries back to the history"
            sub: "Everyone who uses this account can see them then"
            chosen: !dlg.deletes
            onPicked: dlg.deletes = false
        }
        ChoiceRow {
            visible: dlg.step === "remove" && dlg.hasEntries
            label: "Delete its entries"
            sub: "You can undo it for a minute"
            chosen: dlg.deletes
            onPicked: dlg.deletes = true
        }
        Text {
            width: parent.width
            visible: dlg.message !== ""
            textFormat: Text.PlainText
            text: dlg.message
            color: Theme.error
            font.pixelSize: 13
            wrapMode: Text.Wrap
        }
    }
}
