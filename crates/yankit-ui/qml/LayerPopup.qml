import QtQuick
import QtQuick.Window
import org.kde.layershell 1.0 as LayerShell
import dev.yankit

// Fullscreen transparent overlay surface (wlr-layer-shell via LayerShellQt).
Window {
    id: win
    required property ClipModel clips
    signal saveRequested(var id)

    title: "yankit"
    color: "transparent"
    visible: false
    // While dragging, the drop goes to the window below.
    flags: Qt.Window | (panel.dragging ? Qt.WindowTransparentForInput : 0)

    LayerShell.Window.scope: "yankit"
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

    YankitPanel {
        id: panel
        anchors.fill: parent
        clips: win.clips
        overlay: true
        onCloseRequested: win.hidePanel()
        onSaveRequested: id => win.saveRequested(id)
    }
}
