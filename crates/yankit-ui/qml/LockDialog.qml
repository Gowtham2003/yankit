import QtQuick
import dev.yankit

// Everything about the password for locked entries: choosing, giving,
// changing and recovering it, and locking an entry under a name.
ConfirmDialog {
    id: dlg
    required property ClipModel clips

    property string step
    property string passwordTitle
    property var next: null // called once locked entries can be used
    property var entry: null // {id, locked, name} to lock, rename or unlock
    property string pending: "" // the request that is running
    property string message // why the last try failed
    property string recoveryKey
    property var down: ({}) // keys held in the dialog, by scan code

    signal shown // it takes the keyboard
    signal finished(string what) // closed; what was done, or ""
    signal failed(string message)

    readonly property var steps: ({
            setup: { title: "Choose a password", text: "It is for all locked entries and hidden groups, which are encrypted with it.", ok: "Choose", fields: [["Password", true], ["The same again", true]] },
            recovery: { title: "Your recovery key", text: "It opens your locked entries and hidden groups if you forget the password. Keep it outside this computer: it is not shown again.", ok: "I have saved it", fields: [] },
            password: { title: passwordTitle, text: "", ok: "Open", alt: "Forgot it…", fields: [["Your password for locked entries", true]] },
            forgot: { title: "Choose a new password", text: "This needs your recovery key. Without it and the password, locked entries cannot be opened.", ok: "Change", fields: [["Recovery key", false], ["New password", true], ["The same again", true]] },
            change: { title: "Change the password", text: "", ok: "Change", alt: "Forgot it…", fields: [["Present password", true], ["New password", true], ["The same again", true]] },
            name: { title: "Lock this entry", text: "Its content is encrypted, and only this name is shown and searched. Do not put the secret in the name. Older backups may still have the content.", ok: "Lock", fields: [["Name", false]] },
            rename: { title: "Locked entry", text: "", ok: "Rename", alt: "Unlock for good", fields: [["Name", false]] }
        })
    readonly property var now: steps[step] ?? { title: "", text: "", ok: "", fields: [] }
    title: now.title
    text: now.text
    confirmText: now.ok
    altText: now.alt ?? ""
    altDanger: false
    cancelText: step === "recovery" ? "" : "Cancel"

    // Call `then` once the password was given, asking only if needed.
    function need(then, title) {
        passwordTitle = title ?? "Locked entry";
        next = then;
        entry = null;
        step = "";
        send("locks.status", {});
    }
    // Lock an entry, or rename or unlock a locked one.
    function edit(e) {
        need(null);
        entry = e;
    }
    function change() {
        next = null;
        entry = null;
        send("locks.status", {});
        step = "change"; // or `setup`, see below
    }
    function cancel() {
        next = null;
        entry = null;
        pending = "";
        hide();
    }

    function send(what, params) {
        pending = what;
        message = "";
        clips.transfer(what, JSON.stringify(params));
    }
    function show(s) {
        step = s;
        message = "";
        down = {};
        for (let i = 0; i < 3; i++)
            fields.itemAt(i).text = "";
        if (s === "rename")
            fields.itemAt(0).text = entry.name;
        const first = !visible;
        open();
        if (first)
            shown();
        focusField(0);
    }
    function hide() {
        step = "";
        recoveryKey = "";
        for (let i = 0; i < 3; i++)
            fields.itemAt(i).text = "";
        close();
    }
    function focusField(i) {
        if (i < now.fields.length) {
            fields.itemAt(i).input.forceActiveFocus();
            fields.itemAt(i).input.selectAll();
        } else {
            takeKeys();
        }
    }
    function opened() {
        if (entry) {
            show(entry.locked ? "rename" : "name");
            return;
        }
        const then = next, held = Object.keys(down), wasShown = visible;
        next = null;
        hide();
        if (then)
            then(held);
        else if (wasShown)
            finished("The password is set");
    }

    onAccepted: {
        const v = i => fields.itemAt(i).text;
        const last = now.fields.length - 1;
        if (step === "recovery") {
            opened();
            return;
        }
        if (step === "setup" || step === "change" || step === "forgot") {
            if (v(last) === "" || v(last) !== v(last - 1)) {
                message = v(last - 1) === "" ? "The password is empty" : "These passwords are not the same";
                focusField(last - 1);
                return;
            }
        }
        busy = true;
        if (step === "setup")
            send("locks.setup", { password: v(0), recovery: true });
        else if (step === "password")
            send("locks.open", { password: v(0) });
        else if (step === "change")
            send("locks.password", { password: v(0), new: v(1) });
        else if (step === "forgot")
            send("locks.password", { recovery_key: v(0), new: v(1) });
        else
            send("lock", { id: entry.id, name: v(0) });
    }
    onAlternate: {
        if (step === "rename") {
            busy = true;
            send("unlock", { id: entry.id });
        } else {
            show("forgot");
        }
    }
    onRejected: {
        if (step === "recovery")
            return; // it is not shown again
        cancel();
        finished("");
    }

    Connections {
        target: dlg.clips
        function onTransferReply(what, reply) {
            if (what !== dlg.pending)
                return;
            dlg.pending = "";
            dlg.busy = false;
            const r = JSON.parse(reply);
            if (r.error) {
                if (dlg.visible) {
                    dlg.message = r.error;
                    dlg.focusField(0);
                } else {
                    dlg.step = "";
                    dlg.failed(r.error);
                }
            } else if (what === "locks.status") {
                if (!r.password)
                    dlg.show("setup");
                else if (dlg.step === "change")
                    dlg.show("change");
                else if (!r.open)
                    dlg.show("password");
                else
                    dlg.opened();
            } else if (what === "locks.setup" && r.recovery_key) {
                dlg.show("recovery");
                dlg.recoveryKey = r.recovery_key;
            } else if (what === "lock" || what === "unlock") {
                const was = dlg.entry;
                dlg.entry = null;
                dlg.hide();
                dlg.finished(what === "unlock" ? "The entry is no longer locked" : was.locked ? "Renamed the entry" : "Locked the entry");
            } else {
                dlg.opened();
            }
        }
    }

    Column {
        width: parent ? parent.width : 0
        spacing: 8
        Keys.onPressed: event => {
            dlg.down[event.nativeScanCode] = true;
            let i = 0;
            while (i < 3 && !fields.itemAt(i).input.activeFocus)
                i++;
            const n = dlg.now.fields.length;
            if (event.key === Qt.Key_Escape) {
                if (!dlg.busy)
                    dlg.rejected();
            } else if (event.key === Qt.Key_Tab && n > 0) {
                dlg.focusField((i + 1) % n);
            } else if (event.key === Qt.Key_Backtab && n > 0) {
                dlg.focusField((i + n - 1) % n);
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (!event.isAutoRepeat && !dlg.busy) { // still held from choosing the entry
                    if (i < n - 1)
                        dlg.focusField(i + 1);
                    else
                        dlg.accepted();
                }
            } else {
                return;
            }
            event.accepted = true;
        }
        Keys.onReleased: event => {
            if (!event.isAutoRepeat)
                delete dlg.down[event.nativeScanCode];
        }

        Repeater {
            id: fields
            model: 3
            Column {
                id: item
                required property int index
                readonly property var about: dlg.now.fields[index] ?? null
                property alias text: field.text
                property alias input: field.input
                width: parent.width
                spacing: 4
                visible: about !== null
                Text {
                    text: item.about ? item.about[0] : ""
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                }
                InputField {
                    id: field
                    width: parent.width
                    input.echoMode: item.about && item.about[1] ? TextInput.Password : TextInput.Normal
                    input.inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                }
            }
        }

        Rectangle {
            width: parent.width
            height: keyText.implicitHeight + 24
            visible: dlg.step === "recovery"
            radius: Theme.radiusSmall
            color: Theme.fieldColor
            TextEdit {
                id: keyText
                anchors.fill: parent
                anchors.margins: 12
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                text: dlg.recoveryKey.slice(0, 35) + "\n" + dlg.recoveryKey.slice(35)
                horizontalAlignment: TextEdit.AlignHCenter
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.family: Theme.monoFamily
                font.pixelSize: 15
            }
        }

        Text {
            width: parent.width
            visible: dlg.message !== ""
            textFormat: Text.PlainText
            text: dlg.message.charAt(0).toUpperCase() + dlg.message.slice(1)
            color: Theme.error
            font.pixelSize: 13
            wrapMode: Text.Wrap
        }
    }
}
