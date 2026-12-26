import QtQuick
import QtQuick.Window
import org.kde.layershell 1.0 as LayerShell
import dev.qlip

// Fullscreen transparent overlay surface (wlr-layer-shell via LayerShellQt).
Window {
    id: win
    required property ClipModel clips

    title: "qlip"
    color: "transparent"
    visible: false

    LayerShell.Window.scope: "qlip"
    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    LayerShell.Window.anchors: LayerShell.Window.AnchorTop | LayerShell.Window.AnchorBottom | LayerShell.Window.AnchorLeft | LayerShell.Window.AnchorRight
    LayerShell.Window.exclusionZone: -1
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityExclusive

    function showPanel() {
        if (!visible) {
            panel.prepare();
            visible = true;
        }
        requestActivate();
        panel.focusSearch();
    }
    function showEntry(id) {
        showPanel();
        panel.fillEntry(id);
    }
    function hidePanel() {
        visible = false;
    }
    function togglePanel() {
        if (visible)
            hidePanel();
        else
            showPanel();
    }

    QlipPanel {
        id: panel
        anchors.fill: parent
        clips: win.clips
        overlay: true
        onCloseRequested: win.hidePanel()
    }
}
