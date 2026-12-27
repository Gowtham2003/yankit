import QtQuick
import QtQuick.Window
import dev.yankit

// Fallback when LayerShellQt (Qt 6) is unavailable, e.g. on Plasma 5:
// a frameless window that the compositor places, hidden when it loses focus.
Window {
    id: win
    required property ClipModel clips
    signal saveRequested(var id)

    title: "yankit"
    width: Math.round(panel.cardWidth)
    height: 600
    flags: Qt.FramelessWindowHint | Qt.Dialog | (panel.dragging ? Qt.WindowTransparentForInput : 0)
    color: "transparent"
    visible: false

    onActiveChanged: if (!active && visible && !panel.dragging) hidePanel()
    onClosing: close => {
        close.accepted = false;
        hidePanel();
    }

    function showPanel() {
        if (!visible) {
            panel.prepare();
            visible = true;
        }
        raise();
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
        overlay: false
        onCloseRequested: win.hidePanel()
        onSaveRequested: id => win.saveRequested(id)
    }
}
