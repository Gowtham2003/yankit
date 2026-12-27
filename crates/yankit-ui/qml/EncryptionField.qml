import QtQuick
import dev.yankit

// Encryption of the history: its state and the buttons to change it. Takes
// effect at once, unlike the settings around it.
Row {
    id: field
    required property ClipModel clips
    required property Item dialogHost
    property string status: "" // "off", "on", "locked"
    property string message // the last error
    property string reason
    property int held
    property var readable: []
    property bool busy
    property string recoveryKey // while it is shown
    readonly property bool modal: keyDialog.visible || offDialog.visible || unlockDialog.visible
    readonly property string description: message !== "" ? message
        : busy ? "Working… Your password store may ask you to unlock it."
        : status === "locked" ? "Locked: " + (reason || "waiting for the password store") + ". New copies are kept in memory until it is unlocked."
        : status === "on" ? "On. The key is in your password store." + (readable.length > 0 ? " Older, unencrypted files are still there; delete them once you no longer need them:\n" + readable.join("\n") : "")
        : "Protects the stored history if someone gets the disk or a copy of your files. Programs running as you can still read it. Data saved by scripts is not covered."

    spacing: 8

    function load() {
        clips.encryption("status", "");
    }
    function run(what, key) {
        message = "";
        busy = true;
        clips.encryption(what, key);
    }

    Component.onCompleted: load()
    Connections {
        target: field.clips
        function onEncryptionChanged() {
            if (!field.busy)
                field.load();
        }
        function onEncryptionReply(what, text) {
            const r = JSON.parse(text);
            field.busy = false;
            if (r.error !== undefined) {
                field.message = r.error;
            } else if (what === "prepare") {
                field.recoveryKey = r.recovery_key;
                lastPart.text = "";
                keyDialog.open();
                lastPart.input.forceActiveFocus();
            } else {
                field.status = r.state;
                field.reason = r.reason ?? "";
                field.held = r.held;
                field.readable = r.readable;
            }
        }
    }

    TonalButton {
        visible: field.status === "off"
        enabled: !field.busy
        text: "Encrypt…"
        onClicked: field.run("prepare", "")
    }
    TonalButton {
        visible: field.status === "on"
        enabled: !field.busy
        text: "Switch off…"
        onClicked: offDialog.open()
    }
    TonalButton {
        visible: field.status === "locked"
        enabled: !field.busy
        text: "Recovery key…"
        onClicked: {
            typedKey.text = "";
            unlockDialog.open();
            typedKey.input.forceActiveFocus();
        }
    }
    TonalButton {
        visible: field.status === "locked"
        enabled: !field.busy
        text: "Unlock"
        filled: true
        onClicked: field.run("unlock", "")
    }

    ConfirmDialog {
        id: keyDialog
        parent: field.dialogHost
        readonly property bool confirmed: lastPart.text.trim().toUpperCase() === field.recoveryKey.slice(-4) && field.recoveryKey !== ""
        title: "Save your recovery key"
        text: "Write it down or keep it outside this computer. If your password store loses the key, this is the only way to open your history. Nobody can recover it without."
        confirmText: "Encrypt"
        function finish() {
            close();
            field.recoveryKey = "";
        }
        onAccepted: {
            if (!confirmed) {
                lastPart.error = true;
                return;
            }
            const key = field.recoveryKey;
            finish();
            field.run("enable", key);
        }
        onRejected: finish()

        Column {
            width: parent ? parent.width : 0
            spacing: 8
            Keys.onEscapePressed: event => {
                keyDialog.rejected();
                event.accepted = true;
            }
            Rectangle {
                width: parent.width
                height: keyText.implicitHeight + 24
                radius: Theme.radiusSmall
                color: Theme.fieldColor
                TextEdit {
                    id: keyText
                    anchors.fill: parent
                    anchors.margins: 12
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    // Two lines of seven groups.
                    text: field.recoveryKey.slice(0, 35) + "\n" + field.recoveryKey.slice(35)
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
                topPadding: 6
                text: "Its last 4 characters, once you have saved it"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
                wrapMode: Text.Wrap
            }
            InputField {
                id: lastPart
                width: parent.width
                mono: true
                onTextEdited: error = false
                onAccepted: keyDialog.accepted()
            }
        }
    }

    ConfirmDialog {
        id: offDialog
        parent: field.dialogHost
        title: "Store the history unencrypted?"
        text: "Anyone who gets the disk or a copy of your files can read it then. The encrypted history is kept as it is now."
        confirmText: "Switch off"
        danger: true
        onAccepted: {
            close();
            field.run("disable", "");
        }
        onRejected: close()
    }

    ConfirmDialog {
        id: unlockDialog
        parent: field.dialogHost
        title: "Unlock with the recovery key"
        text: "Spaces, dashes and upper or lower case do not matter."
        confirmText: "Unlock"
        onAccepted: {
            const key = typedKey.text;
            typedKey.text = "";
            close();
            field.run("unlock", key);
        }
        onRejected: {
            typedKey.text = "";
            close();
        }
        Column {
            width: parent ? parent.width : 0
            Keys.onEscapePressed: event => {
                unlockDialog.rejected();
                event.accepted = true;
            }
            InputField {
                id: typedKey
                width: parent.width
                mono: true
                onAccepted: unlockDialog.accepted()
            }
        }
    }
}
