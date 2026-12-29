import QtQuick
import dev.yankit

// The popup content: search, filter chips, history list and (toggled with
// Ctrl+Space) the preview pane. With `overlay`, it fills a fullscreen surface:
// a scrim plus a centered card, and clicking the scrim closes the popup.
Item {
    id: panel
    required property ClipModel clips
    property bool overlay: true
    signal closeRequested
    signal saveRequested(var id)
    readonly property bool dragging: drag.active

    // The preview pane is hidden by default; the choice lasts for the process.
    property bool previewShown: false
    // 0 = preview hidden, 1 = shown; animated so the card widens smoothly.
    property real previewFrac: previewShown ? 1 : 0
    Behavior on previewFrac { NumberAnimation { duration: Theme.animMedium; easing.type: Easing.OutCubic } }
    readonly property int compactWidth: 620
    readonly property int wideWidth: 940
    // The card width this panel wants (PlainPopup sizes its window to it).
    readonly property real cardWidth: compactWidth + (wideWidth - compactWidth) * previewFrac

    // The next copy (from any program, within a minute) is not saved.
    function toggleSkip() {
        errorText = "";
        if (!clips.skipNext(!clips.skipping))
            errorText = clips.opError;
    }

    function togglePreview() {
        if (previewShown && preview.editing)
            preview.cancelEdit();
        previewShown = !previewShown;
    }

    // ---------------------------------------------------------- new entry
    property bool previewWasHidden: false
    function newEntry() {
        if (preview.editing)
            return;
        previewWasHidden = !previewShown;
        previewShown = true;
        preview.startNew();
    }
    function editNote() {
        if (preview.editing || !list.currentItem)
            return;
        previewWasHidden = !previewShown;
        previewShown = true;
        preview.startNote();
    }

    // ---------------------------------------------------------- actions menu
    property bool menuOpen: false
    property var actionList: []
    property string errorText: "" // last failed action, shown above the hints

    function openActions() {
        if (list.currentIndex < 0 || !list.currentItem || preview.editing)
            return;
        if (menuOpen) {
            closeMenu();
            return;
        }
        errorText = "";
        try {
            actionList = JSON.parse(clips.actions(list.currentIndex));
        } catch (e) {
            actionList = [];
        }
        if (list.currentItem.kind !== "files" && list.currentItem.kind !== "locked")
            actionList = actionList.concat([{ id: "save", name: "Save as…" }]);
        actionList = actionList.concat([{ id: "lock", name: list.currentItem.kind === "locked" ? "Rename or unlock…" : "Lock…" }]);
        // What can be done with an entry of a hidden group
        if (list.currentItem.hiddenEntry)
            actionList = [{ id: "group", name: "Move to another group…" }, { id: "back", name: "Move back to the history" }];
        else
            actionList = actionList.concat([{ id: "group", name: "Hide in a group…" }]);
        actionList = actionList.concat([{ id: "groups", name: tagBar.open ? "Close hidden groups" : "Show hidden groups" }]);
        place(menu, menu.wantedHeight);
        menuOpen = true;
        menu.open();
    }

    // Put `item` below the selected row, or above it when there is no room.
    function place(item, h) {
        const r = list.currentItem.mapToItem(card, 0, 0);
        const below = r.y + list.currentItem.height + 4;
        const bottom = list.y + list.height;
        item.y = below + h <= bottom ? below : Math.max(list.y, r.y - h - 4);
        item.x = list.x + list.width - item.width - 16;
    }

    // ---------------------------------------------------------- tags
    property bool tagsOpen: false

    function openTags() {
        if (list.currentIndex < 0 || !list.currentItem || preview.editing || isHidden())
            return;
        errorText = "";
        tagsOpen = true;
        tagEditor.open(JSON.parse(clips.idsBetween(list.currentIndex, list.currentIndex)));
        place(tagEditor, 260); // it grows with its tags: leave room
    }
    function closeTags() {
        tagsOpen = false;
        focusSearch();
    }
    function setTagFilter(tag) {
        if (clips.tagFilter === tag)
            return;
        clips.tagFilter = tag;
        clips.groupFilter = -1;
        clips.reload();
        list.currentIndex = clips.firstRow();
    }

    // ---------------------------------------------------------- hidden groups
    function setGroup(id) {
        if (clips.groupFilter === id)
            return;
        clips.groupFilter = id;
        clips.tagFilter = "";
        clips.reload();
        list.currentIndex = clips.firstRow();
    }
    // Ctrl+G: show them after the password, or close them again.
    function toggleGroups() {
        if (preview.editing)
            return;
        errorText = "";
        if (tagBar.open) {
            clips.transfer("locks.close", "{}");
            return;
        }
        lockDialog.need(() => {
            focusSearch();
            tagBar.refresh();
            if (tagBar.groups.length === 0)
                errorText = "There are no hidden groups yet: Ctrl+Shift+G hides an entry in one";
        }, "Hidden groups");
    }
    function moveToGroup() {
        const e = list.currentItem;
        if (!e || preview.editing)
            return;
        const id = e.entryId;
        errorText = "";
        lockDialog.need(() => groupDialog.move([id]), "Hidden groups");
    }
    // Says why, if the current entry cannot be changed because it is in one.
    function isHidden() {
        if (!list.currentItem || !list.currentItem.hiddenEntry)
            return false;
        errorText = "This entry is hidden; to change it, move it back to the history first (Ctrl+O)";
        return true;
    }

    function closeMenu() {
        menuOpen = false;
        focusSearch();
    }

    function runAction(index) {
        const a = actionList[index];
        if (!a)
            return;
        menuOpen = false;
        if (a.id === "lock") {
            lockCurrent();
            return;
        }
        if (a.id === "group") {
            moveToGroup();
            return;
        }
        if (a.id === "back") {
            groupDialog.moveBack([list.currentItem.entryId]);
            focusSearch();
            return;
        }
        if (a.id === "groups") {
            focusSearch();
            toggleGroups();
            return;
        }
        if (a.id === "save") {
            const id = JSON.parse(clips.idsBetween(list.currentIndex, list.currentIndex))[0];
            closeRequested();
            saveRequested(id);
            return;
        }
        if (clips.runAction(list.currentIndex, a.id)) {
            closeRequested();
        } else {
            errorText = clips.opError || "The action failed";
            focusSearch();
        }
    }

    readonly property var filters: [
        { label: "All", value: "" },
        { label: "Text", value: "text" },
        { label: "Links", value: "url" },
        { label: "Code", value: "code" },
        { label: "Images", value: "image" },
        { label: "Files", value: "files" },
        { label: "Colors", value: "color" },
        { label: "Pinned", value: "pinned" }
    ]

    // Hover selects a row only after the pointer really moves: a popup that
    // opens under a resting pointer must keep the first row selected. While
    // the open animation runs, rows slide under the pointer and produce hover
    // events, so those are ignored too.
    property bool hoverArmed: false
    property point hoverOrigin: Qt.point(-1, -1)

    function hoverRow(index, pos) {
        if (!hoverArmed)
            return;
        if (hoverOrigin.x < 0) {
            hoverOrigin = pos;
            return;
        }
        if (Math.abs(pos.x - hoverOrigin.x) + Math.abs(pos.y - hoverOrigin.y) > 3) {
            hoverOrigin = Qt.point(1e9, 1e9); // moved: follow the pointer from now on
            list.currentIndex = index;
        }
    }

    Timer {
        id: armHover
        interval: Theme.animMedium + 100
        onTriggered: panel.hoverArmed = true
    }

    // Called right before the popup becomes visible.
    function prepare() {
        const paste = JSON.parse(clips.pasteStatus());
        pastes = paste.enabled === true && !paste.unsupported;
        held = {};
        pasteId = null;
        undoShown = false;
        hoverArmed = false;
        hoverOrigin = Qt.point(-1, -1);
        armHover.restart();
        preview.reset(true);
        menuOpen = false;
        tagsOpen = false;
        lockDialog.cancel();
        groupDialog.cancel();
        errorText = "";
        search.text = "";
        clips.query = "";
        clips.onlyId = -1;
        clips.regex = false;
        clips.tagFilter = "";
        clips.groupFilter = -1;
        clips.pinsExpanded = false;
        tagBar.refresh();
        clips.reload();
        list.currentIndex = clips.firstRow();
        list.positionViewAtBeginning();
        list.positionViewAtIndex(Math.max(list.currentIndex, 0), ListView.Contain);
        appear.restart();
        Qt.callLater(updateBlur);
    }

    // Glass: ask the compositor to blur behind the card, wherever it is now.
    readonly property var blurArea: ({ on: Theme.glass, x: card.x, y: card.y, w: card.width, h: card.height, r: card.radius })
    onBlurAreaChanged: Qt.callLater(updateBlur)
    Component.onCompleted: updateBlur()
    function updateBlur() {
        const b = blurArea;
        Theme.blurred = clips.setBlur(b.on, Math.round(b.x), Math.round(b.y), Math.round(b.w), Math.round(b.h), b.r);
    }
    // The compositor announces blur a moment after the first window appears.
    Timer {
        property int tries: 0
        interval: 200
        repeat: true
        running: panel.visible && card.opacity > 0 && Theme.glass && !Theme.blurred && tries < 10
        onTriggered: {
            tries++;
            panel.updateBlur();
        }
    }

    function openSettings() {
        if (preview.editing)
            return; // closing the popup would lose the edit
        if (clips.openSettings())
            closeRequested();
        else
            errorText = clips.opError;
    }

    // Round icon button at the end of the search bar.
    component BarButton: Rectangle {
        id: barButton
        property string icon
        property string label // instead of an icon
        property bool on
        signal clicked

        anchors.verticalCenter: parent.verticalCenter
        width: Theme.plasma ? 28 : 36
        height: width
        radius: Theme.pill(height)
        color: on ? Theme.selectedColor : "transparent"
        Behavior on color { ColorAnimation { duration: Theme.animFast } }

        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            color: Theme.fgSurface
            opacity: buttonArea.pressed ? 0.16 : (buttonArea.containsMouse ? 0.08 : 0)
        }
        Text {
            anchors.centerIn: parent
            text: barButton.label
            font.family: Theme.monoFamily
            font.pixelSize: 14
            font.weight: Font.Bold
            color: barButton.on ? Theme.fgSelected : Theme.fgSurfaceVariant
        }
        ThemeIcon {
            anchors.centerIn: parent
            visible: barButton.icon !== ""
            icon: barButton.icon
            size: Theme.plasma ? 16 : 20
            color: barButton.on ? Theme.fgSelected : Theme.fgSurfaceVariant
        }
        MouseArea {
            id: buttonArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: barButton.clicked()
        }
    }

    function toggleRegex() {
        clips.regex = !clips.regex;
        searchTimer.stop();
        searchTimer.triggered();
        focusSearch();
    }

    function focusSearch() {
        search.forceActiveFocus();
    }

    // Fills in the current entry if it is a template; false if it is not one.
    function useTemplate(mode) {
        if (!preview.isTemplate)
            return false;
        const hidden = !previewShown;
        if (!preview.useTemplate(mode)) {
            errorText = preview.errorText;
            if (hidden)
                preview.errorText = "";
        } else if (preview.filling) {
            previewWasHidden = hidden;
            previewShown = true;
            held = {}; // the release goes to the form
        }
        return true;
    }

    // The shortcut of a template that asks something, or of a locked entry, was
    // pressed.
    function fillEntry(id) {
        clips.kindFilter = "";
        clips.groupFilter = -1;
        clips.onlyId = id;
        clips.reload();
        list.currentIndex = 0;
        list.forceLayout(); // the preview needs the row
        if (clips.isLocked(0)) {
            choose();
            return;
        }
        if (!useTemplate(pastes ? "paste" : "copy"))
            focusSearch();
    }

    // Locked entries: call `go` once the password was given. False if the
    // current entry needs none.
    property bool unlocked // while `go` runs
    function needsPassword(go) {
        if (unlocked || !clips.isLocked(list.currentIndex))
            return false;
        const id = list.currentItem.entryId;
        lockDialog.need(down => {
            const row = clips.rowOfId(id);
            if (row < 0)
                return;
            list.currentIndex = row;
            focusSearch(); // to see the keys go up
            for (const key of down)
                held[key] = true;
            unlocked = true;
            go();
            unlocked = false;
        });
        return true;
    }
    function lockCurrent() {
        const e = list.currentItem;
        if (!e || preview.editing || isHidden())
            return;
        errorText = "";
        lockDialog.edit({ id: e.entryId, locked: e.kind === "locked", name: e.preview });
    }

    function copyCurrent(primary) {
        if (needsPassword(() => copyCurrent(primary)))
            return;
        if (list.currentIndex < 0 || useTemplate(primary ? "primary" : "copy"))
            return;
        if (clips.activate(list.currentIndex, primary))
            closeRequested();
    }

    // Pasting: the entry goes to the window that gets the keyboard back when
    // the popup closes. Keys still held would mix with the ones yankitd sends,
    // so the popup closes once they are up.
    property bool pastes // turned on, and the desktop allows it
    property var held: ({}) // keys down, by scan code
    property var pasteId: null
    readonly property var copyHints: pastes ? [["enter", "paste"], ["Ctrl enter", "copy"]] : [["enter", "copy"]]

    // Alt+Enter: like Enter, but only the text, without its formatting.
    function choosePlain() {
        if (pasteId !== null || list.currentIndex < 0 || needsPassword(() => choosePlain()))
            return;
        if (preview.isTemplate) { // always plain
            choose();
        } else if (list.currentItem.kind === "image") {
            errorText = "An image has no text to copy";
        } else if (pastes) {
            choose();
            pastePlain = true;
        } else if (clips.activatePlain(list.currentIndex)) {
            closeRequested();
        } else {
            errorText = clips.opError;
        }
    }

    // Ctrl+Shift+Enter: paste everything copied from this entry on, in order.
    function startSequence() {
        const first = clips.firstRow();
        if (pasteId !== null || list.currentIndex < 0)
            return;
        if (list.currentItem.pinned && list.currentIndex < first)
            errorText = "Choose a recent entry: it and all newer ones are pasted in order";
        else if (clips.startSequence(clips.idsBetween(first, list.currentIndex)))
            closeRequested();
        else
            errorText = clips.opError;
    }

    // Del. For a while the hints then offer to undo it.
    property bool undoShown
    Timer {
        id: undoTimer
        interval: 10000
        onTriggered: panel.undoShown = false
    }
    function deleteCurrent() {
        clips.canUndo = false;
        clips.remove(list.currentIndex);
        undoShown = clips.canUndo;
        undoTimer.restart();
    }
    function undoDelete() {
        const done = clips.undoDelete();
        undoShown = clips.canUndo = false;
        if (done === "")
            errorText = clips.opError;
        else
            list.currentIndex = Math.max(0, clips.rowOfId(JSON.parse(done)[0]));
    }

    // Alt+Up, Alt+Down
    function movePin(step) {
        const row = clips.movePin(list.currentIndex, step);
        if (row >= 0)
            list.currentIndex = row;
        else if (list.currentItem && !list.currentItem.pinned)
            errorText = "Only pinned entries can be moved";
        else if (search.text !== "")
            errorText = "Clear the search to move pins";
    }

    property bool pastePlain
    function choose() { // Enter, click, Ctrl+1–9
        if (pasteId !== null || list.currentIndex < 0 || needsPassword(() => choose()))
            return;
        pastePlain = false;
        if (!pastes) {
            copyCurrent(false);
            return;
        }
        if (useTemplate("paste"))
            return;
        pasteId = JSON.parse(clips.idsBetween(list.currentIndex, list.currentIndex))[0] ?? null;
        pasteIfReleased();
    }
    function pasteIfReleased() {
        if (pasteId === null || Object.keys(held).length > 0)
            return;
        closeRequested();
        pasteTimer.start();
    }
    Timer {
        id: pasteTimer // lets the window disappear first
        interval: 10
        onTriggered: {
            const why = panel.clips.paste(panel.pasteId, panel.pastePlain);
            panel.pasteId = null;
            if (why !== "")
                console.warn("yankit: not pasted:", why);
        }
    }

    function setFilter(value) {
        if (clips.kindFilter === value)
            return;
        clips.kindFilter = value;
        clips.reload();
        list.currentIndex = clips.firstRow();
    }

    function cycleFilter(step) {
        const i = filters.findIndex(f => f.value === clips.kindFilter);
        setFilter(filters[(i + step + filters.length) % filters.length].value);
    }

    // Debounced search: reload 120 ms after the last keystroke.
    Timer {
        id: searchTimer
        interval: 120
        onTriggered: {
            panel.clips.query = search.text;
            panel.clips.onlyId = -1;
            panel.clips.reload();
            list.currentIndex = panel.clips.firstRow();
        }
    }

    EntryDrag {
        id: drag
        clips: panel.clips
        onFailed: panel.errorText = panel.clips.opError
        onFinished: dropped => {
            if (dropped)
                panel.closeRequested();
            else
                panel.focusSearch();
        }
    }

    Rectangle {
        anchors.fill: parent
        visible: panel.overlay && !panel.dragging
        color: Theme.scrim
        opacity: Theme.scrimOpacity * card.opacity
        MouseArea {
            anchors.fill: parent
            onClicked: {
                if (!preview.editing) // a stray click must not lose the text
                    panel.closeRequested();
            }
        }
    }

    Rectangle {
        id: card
        visible: !panel.dragging // or it would cover the window to drop on
        width: panel.overlay ? Math.min(panel.cardWidth, panel.width - 48) : panel.width
        height: panel.overlay ? Math.min(600, panel.height - 48) : panel.height
        anchors.centerIn: parent
        radius: Theme.radiusLarge
        color: Theme.popupColor
        border.width: 1
        border.color: Theme.glass ? Theme.veil(0.2) : Qt.alpha(Theme.outlineVariant, 0.6)

        readonly property Component shadow: panel.overlay ? Qt.createComponent(Qt.resolvedUrl("CardShadow.qml")) : null
        layer.enabled: shadow !== null && shadow.status === Component.Ready && Theme.shadow
        layer.effect: shadow

        ParallelAnimation {
            id: appear
            NumberAnimation { target: card; property: "opacity"; from: 0; to: 1; duration: Theme.animMedium; easing.type: Easing.OutCubic }
            NumberAnimation { target: card; property: "scale"; from: Theme.popupScale; to: 1; duration: Theme.animMedium; easing.type: Easing.OutBack; easing.overshoot: 0.8 }
        }

        // Swallow clicks so they don't reach the scrim.
        MouseArea {
            anchors.fill: parent
        }

        // ---------------------------------------------------------- search bar
        Rectangle {
            id: searchBar
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: Theme.margin
            height: Theme.popupSearchHeight
            radius: Theme.pill(height)
            color: Theme.fieldColor
            border.width: Theme.frameWidth
            border.color: Theme.primary // always has the keyboard focus

            ThemeIcon {
                id: searchIcon
                anchors.left: parent.left
                anchors.leftMargin: Theme.plasma ? 10 : 20
                anchors.verticalCenter: parent.verticalCenter
                icon: "search"
                size: Theme.plasma ? 16 : 20
            }

            TextInput {
                id: search
                anchors.left: searchIcon.right
                anchors.leftMargin: 12
                anchors.right: count.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: Theme.plasma ? 14 : 16
                clip: true
                focus: true
                onTextEdited: searchTimer.restart()

                Text {
                    anchors.fill: parent
                    verticalAlignment: Text.AlignVCenter
                    visible: search.text === ""
                    text: panel.clips.regex ? "Search with a regular expression" : "Search clipboard history"
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: search.font.pixelSize
                }

                Keys.onReleased: event => {
                    if (event.isAutoRepeat)
                        return;
                    delete panel.held[event.nativeScanCode];
                    panel.pasteIfReleased();
                }
                Keys.onPressed: event => {
                    panel.held[event.nativeScanCode] = true;
                    if (panel.pasteId !== null) {
                        if (event.key === Qt.Key_Escape) { // changed their mind
                            panel.pasteId = null;
                            panel.held = {};
                        }
                        event.accepted = true;
                        return;
                    }
                    const ctrl = event.modifiers & Qt.ControlModifier;
                    const alt = event.modifiers & Qt.AltModifier;
                    const shift = event.modifiers & Qt.ShiftModifier;
                    if (event.key !== Qt.Key_Shift && event.key !== Qt.Key_Control && event.key !== Qt.Key_Alt)
                        panel.errorText = "";
                    if (event.key === Qt.Key_Escape) {
                        if (preview.editing) {
                            preview.cancelEdit();
                        } else if (preview.qrVisible) {
                            preview.qrVisible = false;
                        } else if (search.text !== "") {
                            search.text = "";
                            searchTimer.stop();
                            searchTimer.triggered();
                        } else {
                            panel.closeRequested();
                        }
                    } else if (alt && (event.key === Qt.Key_Up || event.key === Qt.Key_Down)) {
                        panel.movePin(event.key === Qt.Key_Up ? -1 : 1);
                    } else if (event.key === Qt.Key_Down || (ctrl && event.key === Qt.Key_J)) {
                        list.incrementCurrentIndex();
                    } else if (event.key === Qt.Key_Up || (ctrl && event.key === Qt.Key_K)) {
                        list.decrementCurrentIndex();
                    } else if (event.key === Qt.Key_PageDown) {
                        list.currentIndex = Math.min(list.count - 1, list.currentIndex + 8);
                    } else if (event.key === Qt.Key_PageUp) {
                        list.currentIndex = Math.max(0, list.currentIndex - 8);
                    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        if (searchTimer.running) {
                            searchTimer.stop();
                            searchTimer.triggered();
                        }
                        if (alt)
                            panel.choosePlain();
                        else if (shift && ctrl)
                            panel.startSequence();
                        else if (shift || ctrl)
                            panel.copyCurrent(shift);
                        else
                            panel.choose();
                    } else if (ctrl && event.key >= Qt.Key_1 && event.key <= Qt.Key_9) {
                        // Counted from the most recent entry, not from the pins.
                        const row = panel.clips.firstRow() + event.key - Qt.Key_1;
                        if (row < list.count) {
                            list.currentIndex = row;
                            panel.choose();
                        }
                    } else if (alt && event.key >= Qt.Key_1 && event.key <= Qt.Key_8) {
                        panel.setFilter(panel.filters[event.key - Qt.Key_1].value);
                    } else if (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab) {
                        const step = event.key === Qt.Key_Backtab || shift ? -1 : 1;
                        if (ctrl)
                            tagBar.cycle(step);
                        else
                            panel.cycleFilter(step);
                    } else if (ctrl && event.key === Qt.Key_N) {
                        if (shift && panel.isHidden())
                            return void (event.accepted = true);
                        if (shift)
                            panel.editNote();
                        else
                            panel.newEntry();
                    } else if (panel.undoShown && ctrl && !shift && event.key === Qt.Key_Z) {
                        panel.undoDelete(); // else it undoes typing
                    } else if (ctrl && event.key === Qt.Key_R) {
                        panel.toggleRegex();
                    } else if (ctrl && event.key === Qt.Key_G) {
                        if (shift)
                            panel.moveToGroup();
                        else
                            panel.toggleGroups();
                    } else if (ctrl && event.key === Qt.Key_L) {
                        panel.lockCurrent();
                    } else if (ctrl && event.key === Qt.Key_I) {
                        panel.toggleSkip();
                    } else if (ctrl && event.key === Qt.Key_Comma) {
                        panel.openSettings();
                    } else if (ctrl && event.key === Qt.Key_Space) {
                        panel.togglePreview();
                    } else if (ctrl && (event.key === Qt.Key_E || event.key === Qt.Key_P) && panel.isHidden()) {
                        // it says why
                    } else if (ctrl && event.key === Qt.Key_E) {
                        panel.previewShown = true;
                        preview.startEdit();
                    } else if (ctrl && event.key === Qt.Key_O) {
                        panel.openActions();
                    } else if (ctrl && event.key === Qt.Key_Q) {
                        if (!panel.previewShown) {
                            panel.previewShown = true;
                            preview.qrVisible = true;
                        } else {
                            preview.toggleQr();
                        }
                    } else if (ctrl && event.key === Qt.Key_T) {
                        panel.openTags();
                    } else if (ctrl && event.key === Qt.Key_P) {
                        panel.clips.togglePin(list.currentIndex);
                    } else if (event.key === Qt.Key_Delete && search.cursorPosition === search.text.length) {
                        panel.deleteCurrent();
                    } else {
                        return;
                    }
                    event.accepted = true;
                }
            }

            Text {
                id: count
                anchors.right: skipToggle.left
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                text: panel.clips.searchHint !== "" ? panel.clips.searchHint : panel.clips.connected ? panel.clips.total.toLocaleString(Qt.locale(), "f", 0) + (panel.clips.total === 1 ? " item" : " items") : ""
                color: Theme.fgSurfaceVariant
                font.pixelSize: 13
            }

            BarButton {
                id: skipToggle
                anchors.right: regexToggle.left
                anchors.rightMargin: 2
                icon: "hidden"
                on: panel.clips.skipping
                onClicked: {
                    panel.toggleSkip();
                    panel.focusSearch();
                }
            }
            BarButton {
                id: regexToggle
                anchors.right: previewToggle.left
                anchors.rightMargin: 2
                label: ".*"
                on: panel.clips.regex
                onClicked: panel.toggleRegex()
            }
            BarButton {
                id: previewToggle
                anchors.right: settingsButton.left
                anchors.rightMargin: 2
                icon: "preview"
                on: panel.previewShown
                onClicked: {
                    panel.togglePreview();
                    panel.focusSearch();
                }
            }
            BarButton {
                id: settingsButton
                anchors.right: parent.right
                anchors.rightMargin: Theme.plasma ? 5 : 8
                icon: "settings"
                onClicked: panel.openSettings()
            }
        }

        // ---------------------------------------------------------- filter chips
        Row {
            id: chips
            anchors.top: searchBar.bottom
            anchors.topMargin: Theme.gap
            anchors.left: parent.left
            anchors.leftMargin: Theme.plasma ? Theme.margin : 20
            spacing: Theme.plasma ? 4 : 8
            Repeater {
                model: panel.filters
                Chip {
                    required property var modelData
                    label: modelData.label
                    selected: panel.clips.kindFilter === modelData.value
                    onClicked: {
                        panel.setFilter(modelData.value);
                        panel.focusSearch();
                    }
                }
            }
        }

        TagBar {
            id: tagBar
            clips: panel.clips
            anchors.top: chips.bottom
            anchors.left: chips.left
            anchors.right: parent.right
            anchors.rightMargin: Theme.margin
            onPicked: tag => {
                panel.setTagFilter(tag);
                panel.focusSearch();
            }
            onPickedGroup: id => {
                panel.setGroup(id);
                panel.focusSearch();
            }
        }

        // ---------------------------------------------------------- "not saved"
        Rectangle {
            id: skipBanner
            anchors.top: tagBar.bottom
            anchors.topMargin: visible ? Theme.gap : 0
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: Theme.margin
            anchors.rightMargin: Theme.margin
            visible: panel.clips.skipping
            height: visible ? 40 : 0
            radius: Theme.radiusMedium
            color: Theme.tertiaryContainer
            ThemeIcon {
                id: skipIcon
                anchors.left: parent.left
                anchors.leftMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                icon: "hidden"
                color: Theme.fgTertiaryContainer
            }
            Text {
                anchors.left: skipIcon.right
                anchors.leftMargin: 10
                anchors.right: skipCancel.left
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                text: panel.clips.paused ? "Recording is paused: nothing is saved" : "The next copy is not saved, if you copy within a minute"
                color: Theme.fgTertiaryContainer
                font.pixelSize: 13
                elide: Text.ElideRight
            }
            TonalButton {
                id: skipCancel
                anchors.right: parent.right
                anchors.rightMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                height: 28
                text: "Save it"
                onClicked: {
                    panel.toggleSkip();
                    panel.focusSearch();
                }
            }
        }

        // ---------------------------------------------------------- list
        ListView {
            id: list
            anchors.top: skipBanner.bottom
            anchors.topMargin: Theme.gap
            anchors.bottom: hints.top
            anchors.bottomMargin: 8
            anchors.left: parent.left
            anchors.right: preview.visible ? preview.left : parent.right
            anchors.rightMargin: preview.visible ? 4 : 8
            clip: true
            model: panel.clips
            currentIndex: -1
            highlightMoveDuration: 0
            boundsBehavior: Flickable.StopAtBounds
            cacheBuffer: 600
            reuseItems: true
            keyNavigationEnabled: false
            onCurrentIndexChanged: {
                if (currentIndex === 0)
                    positionViewAtBeginning(); // with the heading
            }

            section.property: "section"
            section.delegate: SectionHeader {
                width: ListView.view.width
                shown: panel.clips.pinRows
                total: panel.clips.pinsTotal
                onShowAll: {
                    panel.clips.pinsExpanded = true;
                    panel.clips.reload();
                    list.currentIndex = 0;
                    panel.focusSearch();
                }
            }

            delegate: EntryRow {
                width: ListView.view.width
                onHovered: pos => panel.hoverRow(index, pos)
                onDragStarted: area => {
                    list.currentIndex = index;
                    panel.menuOpen = panel.tagsOpen = false;
                    drag.start(area, [entryId], preview, thumb ?? "");
                }
                onActivated: {
                    list.currentIndex = index;
                    panel.choose();
                }
            }

            // Thin scroll indicator.
            Rectangle {
                visible: list.contentHeight > list.height
                anchors.right: parent.right
                width: 4
                radius: 2
                color: Theme.outlineVariant
                y: list.visibleArea.yPosition * list.height
                height: Math.max(24, list.visibleArea.heightRatio * list.height)
            }

            Column {
                anchors.centerIn: parent
                spacing: 8
                visible: list.count === 0
                width: parent.width - 48
                Text {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: !panel.clips.connected ? "Can't reach yankitd" : panel.clips.locked ? "The history is locked" : panel.clips.groupFilter >= 0 && search.text === "" && panel.clips.kindFilter === "" ? "Nothing in this group" : (search.text !== "" || panel.clips.kindFilter !== "" || panel.clips.tagFilter !== "" ? "No matches" : "Nothing copied yet")
                    color: Theme.fgSurface
                    font.pixelSize: 16
                    font.weight: Font.Medium
                }
                Text {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: panel.clips.errorText !== "" ? panel.clips.errorText : (search.text !== "" ? (panel.clips.regex ? "No entry matches this expression." : "Try fewer or shorter words.") : panel.clips.groupFilter >= 0 ? "Ctrl+Shift+G hides an entry in it." : "Copy something and it shows up here.")
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 13
                }
                TonalButton {
                    anchors.horizontalCenter: parent.horizontalCenter
                    visible: panel.clips.locked
                    text: "Unlock"
                    filled: true
                    onClicked: panel.clips.encryption("unlock", "")
                }
            }
        }

        // ---------------------------------------------------------- preview
        PreviewPane {
            id: preview
            clips: panel.clips
            anchors.top: skipBanner.bottom
            anchors.topMargin: Theme.gap
            anchors.bottom: hints.top
            anchors.bottomMargin: 8
            anchors.right: parent.right
            anchors.rightMargin: Theme.margin * panel.previewFrac
            // Grows with the card, so the list keeps its width while animating.
            width: Math.round(panel.wideWidth * 0.42 * panel.previewFrac)
            visible: panel.previewFrac > 0
            opacity: panel.previewFrac
            clip: true
            row: list.currentIndex
            item: list.currentItem
            onCopyRequested: panel.copyCurrent(false)
            onPinRequested: {
                panel.clips.togglePin(list.currentIndex);
                panel.focusSearch();
            }
            onDeleteRequested: {
                panel.deleteCurrent();
                panel.focusSearch();
            }
            onActionsRequested: panel.openActions()
            onLockRequested: panel.lockCurrent()
            onShowRequested: lockDialog.need(() => {
                preview.reveal();
                panel.focusSearch();
            })
            onFocusRequested: panel.focusSearch()
            onEditingChanged: {
                if (!editing && panel.clips.onlyId >= 0)
                    panel.closeRequested();
                if (!editing && panel.previewWasHidden) {
                    panel.previewShown = false;
                    panel.previewWasHidden = false;
                }
            }
            onCreated: (newRow, copied) => {
                if (copied) {
                    panel.closeRequested();
                    return;
                }
                list.currentIndex = newRow >= 0 ? newRow : panel.clips.firstRow();
                list.positionViewAtIndex(Math.max(list.currentIndex, 0), ListView.Contain);
            }
            onFilled: (id, target, scanCode) => {
                if (target !== "") {
                    panel.closeRequested();
                    return;
                }
                panel.focusSearch(); // to see the keys go up
                if (scanCode >= 0)
                    panel.held[scanCode] = true;
                panel.pastePlain = false;
                panel.pasteId = id;
                panel.pasteIfReleased();
            }
            onEdited: newRow => {
                list.currentIndex = newRow >= 0 ? newRow : panel.clips.firstRow();
                list.positionViewAtIndex(Math.max(list.currentIndex, 0), ListView.Contain);
            }
        }

        // ---------------------------------------------------------- actions menu
        // Opened next to the selected row (Up/Down, Enter runs, Esc closes).
        ActionMenu {
            id: menu
            visible: panel.menuOpen
            actions: panel.actionList
            onRun: index => panel.runAction(index)
            onDismissed: panel.closeMenu()
            onFocusLost: panel.menuOpen = false
        }

        // ---------------------------------------------------------- locked entries
        LockDialog {
            id: lockDialog
            clips: panel.clips
            onShown: panel.held = {} // the keys go up in the dialog
            onFailed: message => panel.errorText = message
            onFinished: what => {
                if (what === "" && panel.clips.onlyId >= 0)
                    panel.closeRequested();
                else
                    panel.focusSearch();
            }
        }

        GroupDialog {
            id: groupDialog
            clips: panel.clips
            onShown: panel.held = {}
            onFailed: message => panel.errorText = message
            onFinished: panel.focusSearch()
        }

        // ---------------------------------------------------------- tag editor
        MouseArea {
            anchors.fill: parent
            visible: panel.tagsOpen
            z: 2
            hoverEnabled: true
            onClicked: panel.closeTags()
        }
        TagEditor {
            id: tagEditor
            clips: panel.clips
            visible: panel.tagsOpen
            onDismissed: panel.closeTags()
        }

        // ---------------------------------------------------------- key hints
        // A failed action shows here until the next key press.
        Rectangle {
            anchors.centerIn: hints
            visible: panel.errorText !== ""
            width: Math.min(errorLabel.implicitWidth + 24, card.width - 32)
            height: errorLabel.implicitHeight + 10
            radius: Theme.pill(height)
            color: Theme.errorContainer
            Text {
                id: errorLabel
                anchors.centerIn: parent
                width: Math.min(implicitWidth, card.width - 56)
                textFormat: Text.PlainText
                text: panel.errorText
                color: Theme.fgErrorContainer
                font.pixelSize: 12
                elide: Text.ElideRight
            }
        }

        KeyHints {
            id: hints
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.margin - 2
            anchors.horizontalCenter: parent.horizontalCenter
            maxWidth: card.width - 32
            visible: panel.errorText === ""
            hints: preview.creating ? [["Ctrl+S", "save"], ["Ctrl enter", "save and copy"], ["Esc", "cancel"]]
                : preview.filling ? [["enter", preview.fillMode === "paste" ? "next, then paste" : "next, then copy"], ...(preview.fillMode === "paste" ? [["Ctrl enter", "copy"]] : []), ["Esc", "cancel"]]
                : preview.editing ? [["Ctrl+S", "save"], ["Esc", "cancel"]]
                : panel.menuOpen ? [["updown", "choose"], ["enter", "run"], ["Esc", "back"]]
                : panel.tagsOpen ? [["enter", "add"], ["Esc", "done"]]
                : panel.undoShown ? [["Ctrl+Z", "undo delete"], ...panel.copyHints, ["Del", "delete"], ["Esc", "close"]]
                : panel.previewShown ? [...panel.copyHints, ["tab", "filter"], ["Ctrl+P", "pin"], ["Ctrl+T", "tag"], ["Ctrl+E", "edit"], ["Ctrl+O", "actions"], ["Ctrl+Q", "QR"], ["Del", "delete"], ["Ctrl+Space", "hide preview"], ["Ctrl+N", "new"], ["Ctrl+L", "lock"], ["Ctrl+G", tagBar.open ? "close hidden groups" : "hidden groups"], ["Alt enter", "as plain text"], ["Alt updown", "move pin"], ["Ctrl shift enter", "paste in order from here"], ["Ctrl+R", "regex"], ["shift enter", "to selection"], ["Esc", "close"]]
                : [...panel.copyHints, ["tab", "filter"], ["Ctrl+P", "pin"], ["Ctrl+T", "tag"], ["Ctrl+O", "actions"], ["Ctrl+Space", "preview"], ["Ctrl+N", "new"], ["Ctrl+L", "lock"], ["Ctrl+I", "don't save next copy"], ["Alt enter", "as plain text"], ["Ctrl+1–9", panel.pastes ? "quick paste" : "quick copy"], ["shift enter", "to selection"]]
        }
    }
}
