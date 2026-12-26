import QtQuick
import dev.qlip

// Root object: owns the model, picks the window type (popup, or the manager
// window with --manager), routes show/toggle.
QtObject {
    id: root

    readonly property ClipModel clips: ClipModel {}
    property var window: null

    readonly property Connections requests: Connections {
        target: root.clips
        function onToggleRequested() {
            root.refreshTheme();
            if (root.window)
                root.window.togglePanel();
        }
        function onShowRequested() {
            root.refreshTheme();
            if (root.window)
                root.window.showPanel();
        }
        function onFillRequested(id) {
            root.refreshTheme();
            if (root.window)
                root.window.showEntry(id);
        }
        function onConfigChanged() {
            root.refreshTheme();
        }
        function onConnectedChanged() {
            if (root.clips.connected)
                root.refreshTheme();
        }
    }

    // Follows the desktop's light/dark switch, color scheme and accent live.
    readonly property SystemPalette systemPalette: SystemPalette {
        onPaletteChanged: Qt.callLater(root.refreshTheme)
    }

    function refreshTheme() {
        Theme.apply(clips.loadTheme(systemPalette.window.hslLightness < 0.5));
    }

    Component.onCompleted: {
        refreshTheme();
        if (clips.manager) {
            // `--manager`: a normal window instead of the popup.
            const manager = Qt.createComponent(Qt.resolvedUrl("ManagerWindow.qml"));
            window = manager.createObject(null, { clips: clips });
            if (!window) {
                console.error("qlip: cannot create the manager window:", manager.errorString());
                Qt.exit(1);
                return;
            }
            clips.start();
            window.visible = true;
            return;
        }
        let component = Qt.createComponent(Qt.resolvedUrl("LayerPopup.qml"));
        if (component.status !== Component.Ready) {
            console.warn("qlip: layer-shell is unavailable; using a normal window.", component.errorString().trim());
            component = Qt.createComponent(Qt.resolvedUrl("PlainPopup.qml"));
        }
        window = component.createObject(null, { clips: clips });
        if (!window) {
            console.error("qlip: cannot create the popup:", component.errorString());
            Qt.exit(1);
            return;
        }
        clips.start();
        if (clips.startVisible)
            window.showPanel();
        else if (clips.startFill >= 0)
            window.showEntry(clips.startFill);
    }
}
