import QtQuick
import dev.yankit

// The key that opens yankit, or pastes one entry: click it, then press the keys. Takes effect at once.
Row {
    id: field
    required property ClipModel clips
    property var entryId: -1 // -1: the key that opens yankit
    signal done // the keyboard is free again
    property bool supported: true
    property string keys // the current shortcut
    property bool recording
    property string message
    property string wanted // a key someone else has, waiting for "Replace"

    // KDE's recorder, if it is installed. A key that already does something,
    // such as Klipper's Meta+V, never reaches a normal window; it can ask for it.
    property var kde: null

    spacing: 8

    function load() {
        const r = JSON.parse(clips.shortcutGet(entryId));
        supported = r.supported ?? true;
        keys = (r.keys ?? []).join(", ");
        message = r.error ?? "";
        wanted = "";
    }
    function set(key, replace) {
        const r = JSON.parse(clips.shortcutSet(entryId, key, replace));
        wanted = r.taken ? key : "";
        message = r.error ?? "";
        if (!r.error)
            keys = r.keys.join(", ");
        done();
    }
    function start() {
        wanted = "";
        message = "";
        catcher.forceActiveFocus();
        recording = true;
        if (kde === null) {
            try {
                kde = Qt.createQmlObject("import org.kde.private.kquickcontrols\nKeySequenceHelper { modifierlessAllowed: true; multiKeyShortcutsAllowed: false }", field, "recorder");
                kde.gotKeySequence.connect(seq => field.got(kde.keySequenceNativeText(seq)));
                kde.recordingChanged.connect(() => {
                    if (!kde.isRecording)
                        field.recording = false;
                });
            } catch (e) {
                kde = false; // not on KDE: only keys that are free can be pressed
            }
        }
        if (kde) {
            kde.window = kde.renderWindow(catcher.Window.window);
            kde.startRecording();
        }
    }
    function stop() {
        recording = false;
        if (kde && kde.isRecording)
            kde.cancelRecording();
    }
    function got(key) {
        stop();
        if (key !== "" && key !== "Esc")
            set(key, false);
    }

    Component.onCompleted: load()

    TonalButton {
        visible: field.wanted !== ""
        text: "Replace"
        filled: true
        onClicked: field.set(field.wanted, true)
    }
    TonalButton {
        visible: field.wanted !== ""
        text: "Cancel"
        onClicked: {
            field.wanted = "";
            field.message = "";
            field.done();
        }
    }
    TonalButton {
        visible: field.supported && field.keys !== "" && !field.recording && field.wanted === ""
        text: "Remove"
        color: "transparent"
        onClicked: field.set("", false)
    }
    TonalButton {
        id: catcher
        visible: field.supported && field.wanted === ""
        text: field.recording ? "Press the keys…" : field.keys || "Set…"
        filled: field.recording
        onClicked: field.recording ? field.stop() : field.start()
        onActiveFocusChanged: if (!activeFocus) field.stop()

        Keys.onShortcutOverride: event => event.accepted = field.recording
        Keys.onPressed: event => {
            if (!field.recording || field.kde)
                return;
            event.accepted = true;
            const key = field.clips.keyText(event.key, event.modifiers);
            if (key !== "") // empty: only a modifier so far
                field.got(key);
        }
    }
}
