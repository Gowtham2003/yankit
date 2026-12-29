import QtQuick
import QtQuick.Window
import dev.yankit

// The manager window (`yankit-ui --manager`): a normal
// top-level window for browsing and bulk-editing the whole history.
//
// Selection is kept by entry id, so it survives live updates and rows
// moving. The "current" entry (shown in the details pane, outlined in the
// list) is tracked by id too.
Window {
    id: win
    required property ClipModel clips

    title: "yankit — Clipboard history"
    width: 1100
    height: 720
    minimumWidth: 820
    minimumHeight: 480
    color: Theme.windowColor

    readonly property bool glass: Theme.glass
    onGlassChanged: Qt.callLater(updateBlur)
    onVisibleChanged: Qt.callLater(updateBlur)
    function updateBlur() {
        Theme.blurred = clips.setBlur(glass, 0, 0, 0, 0, 0); // the whole window
    }
    // The compositor announces blur a moment after the first window appears.
    Timer {
        property int tries: 0
        interval: 200
        repeat: true
        running: win.visible && Theme.glass && !Theme.blurred && tries < 10
        onTriggered: {
            tries++;
            win.updateBlur();
        }
    }

    visible: false

    onClosing: close => {
        if (page === "settings" && settingsPage.dirty) {
            close.accepted = false;
            askLeave(() => Qt.quit());
            return;
        }
        Qt.quit();
    }

    signal saveRequested(var id)
    EntryDrag {
        id: drag
        clips: win.clips
        onFailed: win.report(false)
    }

    // ------------------------------------------------------------ pages
    // "history" (the table) or "settings" (`--settings` opens on it).
    property string page: "history"
    property var afterLeave: null // what to do once unsaved settings are handled

    function showPage(p) {
        if (p === page)
            return;
        if (page === "settings" && settingsPage.dirty) {
            askLeave(() => showPage(p));
            return;
        }
        page = p;
        if (p === "history") {
            statsTimer.restart();
            list.forceActiveFocus();
        } else if (p === "compare") {
            compareView.forceActiveFocus();
        } else {
            settingsPage.forceActiveFocus();
        }
        if (p !== "compare")
            compareView.clear();
    }
    function askLeave(then) {
        afterLeave = then;
        leaveDialog.open();
    }
    function finishLeave() {
        leaveDialog.close();
        const then = afterLeave;
        afterLeave = null;
        if (then)
            then();
    }

    // Column widths shared by the header and the rows ("Created" is dropped
    // when the list gets narrow, so the content keeps most of the width).
    readonly property bool wideList: listCard.width >= 720
    readonly property var cols: ({ origin: 76, size: 70, uses: 64, created: wideList ? 112 : 0, lastUsed: 76, pin: 36 })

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
    readonly property var times: [
        { name: "Any time", value: "" },
        { name: "Today", value: "today" },
        { name: "Yesterday", value: "yesterday" },
        { name: "Last 7 days", value: "week" },
        { name: "Last 30 days", value: "month" }
    ]
    readonly property var origins: [
        { label: "Any source", value: "" },
        { label: "Clipboard", value: "clipboard" },
        { label: "Mouse selection", value: "primary" }
    ]

    // ------------------------------------------------------------ selection
    property var selection: ({}) // entry id -> true
    property int selectedCount: 0
    property var anchorId: null // where Shift+click ranges start
    property var currentId: null

    function setSelection(map) {
        selection = map;
        selectedCount = Object.keys(map).length;
    }
    function selectedIds() {
        return Object.keys(selection).map(Number);
    }
    function idAt(row) {
        const ids = JSON.parse(clips.idsBetween(row, row));
        return ids.length > 0 ? ids[0] : null;
    }
    function setCurrent(row) {
        list.currentIndex = row;
        currentId = row >= 0 ? idAt(row) : null;
        if (row >= 0)
            list.positionViewAtIndex(row, ListView.Contain);
    }

    // A click (or arrow key) on `row` with keyboard `modifiers`.
    function selectRow(row, modifiers) {
        if (row < 0 || row >= list.count)
            return;
        const id = idAt(row);
        if (id === null)
            return;
        const ctrl = modifiers & Qt.ControlModifier;
        const shift = modifiers & Qt.ShiftModifier;
        if (shift) {
            let from = anchorId !== null ? clips.rowOfId(anchorId) : -1;
            if (from < 0) {
                from = row;
                anchorId = id;
            }
            const map = ctrl ? Object.assign({}, selection) : {};
            for (const i of JSON.parse(clips.idsBetween(from, row)))
                map[i] = true;
            setSelection(map);
        } else if (ctrl) {
            const map = Object.assign({}, selection);
            if (map[id])
                delete map[id];
            else
                map[id] = true;
            setSelection(map);
            anchorId = id;
        } else {
            const map = {};
            map[id] = true;
            setSelection(map);
            anchorId = id;
        }
        setCurrent(row);
    }

    function selectAll() {
        if (list.count === 0)
            return;
        const map = {};
        for (const i of JSON.parse(clips.idsBetween(0, list.count - 1)))
            map[i] = true;
        setSelection(map);
    }

    function clearSelection() {
        setSelection({});
        anchorId = null;
    }

    // After rows were inserted, removed or reset: drop selected ids that are
    // gone and find the current entry's new row.
    function syncAfterChange() {
        if (selectedCount > 0) {
            const map = {};
            for (const i of JSON.parse(clips.presentIds(JSON.stringify(selectedIds()))))
                map[i] = true;
            if (Object.keys(map).length !== selectedCount)
                setSelection(map);
        }
        if (currentId !== null) {
            const row = clips.rowOfId(currentId);
            if (row < 0)
                currentId = null;
            if (list.currentIndex !== row)
                list.currentIndex = row;
        } else if (list.currentIndex !== -1) {
            list.currentIndex = -1;
        }
    }

    Connections {
        target: win.clips
        function onRowsInserted() {
            Qt.callLater(win.syncAfterChange);
        }
        function onRowsRemoved() {
            Qt.callLater(win.syncAfterChange);
        }
        function onRowsMoved() {
            Qt.callLater(win.syncAfterChange);
        }
        function onModelReset() {
            Qt.callLater(win.syncAfterChange);
        }
        function onHistoryTouched() {
            statsTimer.restart();
        }
        function onConnectedChanged() {
            statsTimer.restart();
        }
    }

    // ------------------------------------------------------------ operations
    property string statusText: "" // last successful operation
    property bool undoShown // it was a deletion that can be undone
    Timer {
        running: win.undoShown
        interval: 55000 // yankitd forgets it after a minute
        onTriggered: win.undoShown = false
    }

    function undoDelete() {
        const done = clips.undoDelete();
        const ids = done === "" ? [] : JSON.parse(done);
        report(done !== "", ids.length === 1 ? "Brought back 1 entry" : "Brought back " + ids.length + " entries");
        if (done === "")
            return;
        clearSelection();
        const row = clips.rowOfId(ids[0]); // -1: not in this view, or further down
        currentId = null;
        list.currentIndex = -1;
        if (row >= 0)
            selectRow(row, 0);
        list.forceActiveFocus();
    }
    property string errorText: "" // last failed operation

    function report(ok, success) {
        undoShown = false;
        if (ok) {
            errorText = "";
            statusText = success;
        } else {
            statusText = "";
            errorText = clips.opError || "The operation failed";
        }
    }

    function deleteSelection() {
        const ids = selectedIds();
        if (ids.length === 0)
            return;
        // Move on to the first unselected row after (or else before) the selection.
        const rows = ids.map(i => clips.rowOfId(i)).filter(r => r >= 0);
        let next = null;
        if (rows.length > 0) {
            const lo = Math.min(...rows), hi = Math.max(...rows);
            for (let r = hi + 1; r < list.count && next === null; r++) {
                const id = idAt(r);
                if (!selection[id])
                    next = id;
            }
            for (let r = lo - 1; r >= 0 && next === null; r--) {
                const id = idAt(r);
                if (!selection[id])
                    next = id;
            }
        }
        if (!clips.deleteIds(JSON.stringify(ids))) {
            report(false);
            return;
        }
        report(true, ids.length === 1 ? "Deleted 1 entry" : "Deleted " + ids.length + " entries");
        undoShown = clips.canUndo;
        const map = {};
        if (next !== null)
            map[next] = true;
        setSelection(map);
        anchorId = next;
        currentId = next;
        Qt.callLater(syncAfterChange);
    }

    function pinSelection(pinned) {
        const ids = selectedIds();
        if (ids.length === 0 || isHidden())
            return;
        const n = ids.length === 1 ? "1 entry" : ids.length + " entries";
        report(clips.setPinnedIds(JSON.stringify(ids), pinned), (pinned ? "Pinned " : "Unpinned ") + n);
    }

    // Tags of the selected entries (or else the current one).
    function openTags() {
        const ids = chosenIds();
        if (ids.length === 0 || isHidden())
            return;
        tagEditor.visible = true;
        tagEditor.open(ids);
    }
    function closeTags() {
        tagEditor.visible = false;
        list.forceActiveFocus();
    }

    function copyCurrent() {
        // The bulk bar copies the single selected entry; keys copy the current one.
        const id = selectedCount === 1 ? selectedIds()[0] : currentId;
        const row = id !== null ? clips.rowOfId(id) : -1;
        if (row < 0)
            return;
        copyRow(row);
    }

    // Locked entries: call `go` once the password was given.
    function withPassword(row, go) {
        if (!clips.isLocked(row)) {
            go(row);
            return;
        }
        const id = idAt(row);
        lockDialog.need(() => {
            list.forceActiveFocus();
            const at = clips.rowOfId(id);
            if (at >= 0)
                go(at);
        });
    }
    function lockCurrent() {
        const e = list.currentItem;
        if (e && !preview.editing && !isHidden())
            lockDialog.edit({ id: e.entryId, locked: e.kind === "locked", name: e.preview });
    }

    function copyRow(row) {
        if (row === list.currentIndex && preview.isTemplate) {
            errorText = "";
            preview.useTemplate("copy"); // it shows its own errors
            return;
        }
        const locked = clips.isLocked(row) || inGroup;
        withPassword(row, r => report(clips.activate(r, false), locked ? "Copied to the clipboard, for 45 seconds" : "Copied to the clipboard"));
    }

    function copyPlain() {
        const id = selectedCount === 1 ? selectedIds()[0] : currentId;
        const row = id !== null ? clips.rowOfId(id) : -1;
        if (row >= 0)
            withPassword(row, r => report(clips.activatePlain(r), "Copied as plain text"));
    }

    // Copy (Ctrl+C, Enter, the button): several entries become one.
    function copySelection() {
        if (selectedCount < 2) {
            copyCurrent();
            return;
        }
        const done = clips.join(JSON.stringify(selectedIds()));
        report(done !== "", done);
    }

    function compareSelection() {
        if (selectedCount === 2)
            compareView.open(selectedIds());
    }

    function pasteInOrder() {
        const ids = selectedIds();
        report(clips.startSequence(JSON.stringify(ids)), "Paste " + ids.length + " times: the entries come one after another, oldest first");
    }

    function movePin(step) {
        const row = clips.movePin(list.currentIndex, step);
        if (row >= 0)
            setCurrent(row);
    }

    // The label in the footer shows the state.
    function toggleSkip() {
        if (!clips.skipNext(!clips.skipping))
            report(false);
    }
    function togglePinCurrent() {
        if (list.currentIndex >= 0 && !isHidden())
            clips.togglePin(list.currentIndex);
    }

    function setFilter(value) {
        if (clips.kindFilter === value)
            return;
        clips.kindFilter = value;
        reloadView();
    }
    function setWhen(value) {
        whenMenu.visible = false;
        list.forceActiveFocus();
        if (clips.whenFilter === value)
            return;
        clips.whenFilter = value;
        reloadView();
    }
    function setTagFilter(tag) {
        if (clips.tagFilter === tag)
            return;
        clips.tagFilter = tag;
        clips.groupFilter = -1;
        reloadView();
    }

    // ------------------------------------------------------------ hidden groups
    function setGroup(id) {
        if (clips.groupFilter === id)
            return;
        clips.groupFilter = id;
        clips.tagFilter = "";
        reloadView();
    }
    function toggleGroups() {
        if (tagBar.open) {
            clips.transfer("locks.close", "{}");
            return;
        }
        lockDialog.need(() => {
            list.forceActiveFocus();
            tagBar.refresh();
            if (tagBar.groups.length === 0)
                report(true, "There are no hidden groups yet. Select entries and choose Hide… to make one.");
        }, "Hidden groups");
    }
    // The selected entries, or else the current one
    function chosenIds() {
        return selectedCount > 0 ? selectedIds() : currentId !== null ? [currentId] : [];
    }
    function moveToGroup() {
        const ids = chosenIds();
        if (ids.length > 0)
            lockDialog.need(() => groupDialog.move(ids), "Hidden groups");
    }
    function moveBack() {
        const ids = chosenIds();
        if (ids.length > 0)
            groupDialog.moveBack(ids);
    }
    // Says why, if the entries in view cannot be changed.
    readonly property bool inGroup: clips.groupFilter >= 0
    function isHidden() {
        if (inGroup) {
            statusText = "";
            errorText = "Hidden entries can only be read, copied, moved and deleted. Move them back to the history to change them.";
        }
        return inGroup;
    }
    function setOrigin(value) {
        if (clips.originFilter === value)
            return;
        clips.originFilter = value;
        reloadView();
    }
    function reloadView() {
        clearSelection();
        currentId = null;
        clips.reload();
        list.currentIndex = -1;
        list.positionViewAtBeginning();
    }

    function toggleRegex() {
        clips.regex = !clips.regex;
        searchTimer.stop();
        searchTimer.triggered();
        search.forceActiveFocus();
    }

    Timer {
        id: searchTimer
        interval: 120
        onTriggered: {
            win.clips.query = search.text;
            win.reloadView();
        }
    }

    // ------------------------------------------------------------ actions menu
    property bool menuOpen: false
    property var actionList: []

    function openActions() {
        if (list.currentIndex < 0 || preview.editing)
            return;
        if (menuOpen) {
            closeMenu();
            return;
        }
        try {
            actionList = JSON.parse(clips.actions(list.currentIndex));
        } catch (e) {
            actionList = [];
        }
        const locked = clips.isLocked(list.currentIndex);
        if (list.currentItem && list.currentItem.kind !== "files" && !locked)
            actionList = actionList.concat([{ id: "save", name: "Save as…" }]);
        actionList = actionList.concat([{ id: "lock", name: locked ? "Rename or unlock…" : "Lock…" }]);
        // What can be done with an entry of a hidden group
        if (inGroup)
            actionList = [{ id: "group", name: "Move to another group…" }, { id: "back", name: "Move back to the history" }];
        else
            actionList = actionList.concat([{ id: "group", name: "Hide in a group…" }]);
        menuOpen = true;
        actionMenu.open();
    }
    function closeMenu() {
        menuOpen = false;
        list.forceActiveFocus();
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
            moveBack();
            list.forceActiveFocus();
            return;
        }
        if (a.id === "save") {
            saveRequested(idAt(list.currentIndex));
            return;
        }
        report(clips.runAction(list.currentIndex, a.id), a.name + ": done");
        list.forceActiveFocus();
    }

    // ------------------------------------------------------------ statistics
    property var stats: ({})

    function human(n) {
        n = Number(n) || 0;
        if (n < 1024)
            return n + " B";
        if (n < 1024 * 1024)
            return (n / 1024).toFixed(1) + " KB";
        if (n < 1024 * 1024 * 1024)
            return (n / 1024 / 1024).toFixed(1) + " MB";
        return (n / 1024 / 1024 / 1024).toFixed(2) + " GB";
    }
    function count(n) {
        return Number(n || 0).toLocaleString(Qt.locale(), "f", 0);
    }

    Timer {
        id: statsTimer
        interval: 250
        onTriggered: {
            try {
                win.stats = JSON.parse(win.clips.stats());
            } catch (e) {
                win.stats = {};
            }
        }
    }

    property bool importKlipper // import from Klipper, not from a file
    property string transferError
    property bool canReplace // the export failed because the file exists

    function openExport() {
        const d = new Date();
        const two = n => String(n).padStart(2, "0");
        transferError = "";
        canReplace = false;
        exportPath.text = "~/yankit-" + d.getFullYear() + "-" + two(d.getMonth() + 1) + "-" + two(d.getDate()) + ".yankit";
        exportDialog.open();
        exportPath.input.forceActiveFocus();
    }
    function startExport(overwrite) {
        if (exportDialog.busy || exportPath.text.trim() === "")
            return;
        transferError = "";
        canReplace = false;
        exportDialog.busy = true;
        clips.transfer("export", JSON.stringify({ path: exportPath.text.trim(), overwrite: overwrite }));
    }
    function openImport() {
        transferError = "";
        importKlipper = false;
        importDialog.open();
        importPath.input.forceActiveFocus();
    }
    function startImport() {
        if (importDialog.busy || (!importKlipper && importPath.text.trim() === ""))
            return;
        transferError = "";
        importDialog.busy = true;
        if (importKlipper)
            clips.transfer("import.klipper", "{}");
        else
            clips.transfer("import", JSON.stringify({ path: importPath.text.trim() }));
    }
    Connections {
        target: win.clips
        function onTransferReply(what, reply) {
            if (what !== "export" && !what.startsWith("import"))
                return; // see CompareView and LockDialog
            const r = JSON.parse(reply);
            const dialog = what === "export" ? exportDialog : importDialog;
            dialog.busy = false;
            if (r.error) {
                win.transferError = r.error;
                win.canReplace = r.exists === true;
                return;
            }
            dialog.close();
            if (what === "export") {
                win.report(true, "Exported " + win.count(r.entries) + " entries. The file is not encrypted.");
            } else {
                const parts = [win.count(r.imported) + " imported", win.count(r.merged) + " already here", win.count(r.skipped) + " skipped"];
                if (r.expired > 0)
                    parts.push(win.count(r.expired) + " did not fit in the history limits");
                win.report(true, "Import: " + parts.join(", "));
            }
            list.forceActiveFocus();
        }
    }

    property bool clearKeepPinned: true

    Component.onCompleted: {
        statsTimer.start();
        if (clips.startSettings)
            showPage("settings");
        else
            list.forceActiveFocus();
    }

    // ------------------------------------------------------------ shortcuts
    readonly property bool modal: lockDialog.visible || groupDialog.visible || keyDialog.visible || importDialog.visible || exportDialog.visible || clearDialog.visible || leaveDialog.visible || tagEditor.visible || settingsPage.modal
    readonly property bool onHistory: page === "history"
    readonly property bool listKeys: onHistory && !modal && !preview.editing && !search.activeFocus && !menuOpen && !whenMenu.visible && clips.connected

    Shortcut {
        sequences: [StandardKey.Find]
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: {
            search.forceActiveFocus();
            search.selectAll();
        }
    }
    Shortcut {
        sequences: [StandardKey.SelectAll]
        enabled: win.listKeys
        onActivated: win.selectAll()
    }
    Shortcut {
        sequences: [StandardKey.Delete]
        enabled: win.listKeys
        onActivated: win.deleteSelection()
    }
    Shortcut {
        sequences: [StandardKey.Undo]
        enabled: win.listKeys
        onActivated: win.undoDelete()
    }
    Shortcut {
        sequences: [StandardKey.Copy]
        enabled: win.listKeys
        onActivated: win.copySelection()
    }
    Shortcut {
        sequences: ["Ctrl+Shift+Return", "Ctrl+Shift+Enter"]
        enabled: win.listKeys && win.selectedCount > 1
        onActivated: win.pasteInOrder()
    }
    Shortcut {
        sequence: "Ctrl+D"
        enabled: win.listKeys && win.selectedCount === 2
        onActivated: win.compareSelection()
    }
    Shortcut {
        sequence: "Ctrl+Shift+C"
        enabled: win.listKeys && win.selectedCount < 2
        onActivated: win.copyPlain()
    }
    Shortcut {
        sequence: "Ctrl+P"
        enabled: win.listKeys
        onActivated: win.togglePinCurrent()
    }
    Shortcut {
        sequence: "Ctrl+I"
        enabled: win.onHistory && !win.modal && !preview.editing && !win.clips.paused
        onActivated: win.toggleSkip()
    }
    Shortcut {
        sequence: "Ctrl+L"
        enabled: win.listKeys && win.selectedCount < 2
        onActivated: win.lockCurrent()
    }
    Shortcut {
        sequence: "Ctrl+T"
        enabled: win.listKeys
        onActivated: win.openTags()
    }
    Shortcut {
        sequence: "Ctrl+G"
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: win.toggleGroups()
    }
    Shortcut {
        sequence: "Ctrl+Shift+G"
        enabled: win.listKeys
        onActivated: win.moveToGroup()
    }
    Shortcut {
        sequence: "Ctrl+Tab"
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: tagBar.cycle(1)
    }
    Shortcut {
        sequences: ["Ctrl+Shift+Tab", "Ctrl+Backtab", "Ctrl+Shift+Backtab"]
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: tagBar.cycle(-1)
    }
    Shortcut {
        sequence: "Ctrl+N"
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: preview.startNew()
    }
    Shortcut {
        sequence: "Ctrl+Shift+N"
        enabled: win.onHistory && !win.modal && !preview.editing && list.currentIndex >= 0
        onActivated: preview.startNote()
    }
    Shortcut {
        sequence: "Ctrl+R"
        enabled: win.onHistory && !win.modal && !preview.editing
        onActivated: win.toggleRegex()
    }
    Shortcut {
        sequence: "Ctrl+E"
        enabled: win.onHistory && !win.modal && !preview.editing && list.currentIndex >= 0
        onActivated: preview.startEdit()
    }
    Shortcut {
        sequence: "Ctrl+O"
        enabled: win.onHistory && !win.modal && !preview.editing && list.currentIndex >= 0
        onActivated: win.openActions()
    }
    Shortcut {
        sequence: "Ctrl+Q"
        enabled: win.onHistory && !win.modal && !preview.editing && list.currentIndex >= 0
        onActivated: preview.toggleQr()
    }
    Shortcut {
        sequence: "Ctrl+W"
        enabled: !win.modal
        onActivated: win.close()
    }
    Shortcut {
        sequence: "Ctrl+,"
        enabled: !win.modal && !preview.editing
        onActivated: win.showPage(win.page === "settings" ? "history" : "settings")
    }
    Shortcut {
        // Esc on the other pages goes back to the history.
        sequences: ["Esc", "Alt+Left", StandardKey.Back]
        enabled: !win.onHistory && !win.modal
        onActivated: win.showPage("history")
    }
    Shortcut {
        sequence: "Esc"
        enabled: win.listKeys
        onActivated: {
            if (preview.qrVisible)
                preview.qrVisible = false;
            else if (win.errorText !== "" || win.statusText !== "") {
                win.errorText = "";
                win.statusText = "";
                win.undoShown = false;
                if (win.selectedCount > 0)
                    win.clearSelection();
            } else
                win.clearSelection();
        }
    }

    // ------------------------------------------------------------ layout
    Item {
        id: content
        anchors.fill: parent

        // ---------------------------------------------------------- toolbar
        Rectangle {
            id: searchBar
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: groupsButton.left
            anchors.margins: Theme.margin
            anchors.rightMargin: 8
            height: Theme.toolbarHeight
            visible: win.onHistory
            radius: Theme.pill(height)
            color: Theme.toolColor
            border.width: Theme.frameWidth
            border.color: search.activeFocus ? Theme.primary : Theme.frameColor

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
                anchors.right: totalText.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: Theme.plasma ? 14 : 15
                clip: true
                selectByMouse: true
                onTextEdited: searchTimer.restart()

                Text {
                    anchors.fill: parent
                    verticalAlignment: Text.AlignVCenter
                    visible: search.text === ""
                    text: win.clips.regex ? "Search with a regular expression" : "Search clipboard history  (Ctrl+F)"
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: search.font.pixelSize
                }

                Keys.onPressed: event => {
                    if (event.key === Qt.Key_Escape) {
                        if (search.text !== "") {
                            search.text = "";
                            searchTimer.stop();
                            searchTimer.triggered();
                        } else {
                            list.forceActiveFocus();
                        }
                    } else if (event.key === Qt.Key_Down || event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        if (searchTimer.running) {
                            searchTimer.stop();
                            searchTimer.triggered();
                        }
                        list.forceActiveFocus();
                        if (list.currentIndex < 0 && list.count > 0)
                            win.selectRow(0, 0);
                    } else {
                        return;
                    }
                    event.accepted = true;
                }
            }

            Rectangle {
                id: regexToggle
                anchors.right: parent.right
                anchors.rightMargin: Theme.plasma ? 4 : 8
                anchors.verticalCenter: parent.verticalCenter
                width: parent.height - 8
                height: width
                radius: Theme.pill(height)
                color: win.clips.regex ? Theme.selectedColor : (regexArea.containsMouse ? Qt.alpha(Theme.fgSurface, 0.08) : "transparent")
                Text {
                    anchors.centerIn: parent
                    text: ".*"
                    font.family: Theme.monoFamily
                    font.pixelSize: 14
                    font.weight: Font.Bold
                    color: win.clips.regex ? Theme.fgSelected : Theme.fgSurfaceVariant
                }
                MouseArea {
                    id: regexArea
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: win.toggleRegex()
                }
            }

            Text {
                id: totalText
                anchors.right: regexToggle.left
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                text: win.clips.searchHint !== "" ? win.clips.searchHint : win.clips.connected ? win.count(win.clips.total) + (win.clips.total === 1 ? " entry" : " entries") + (search.text !== "" || win.clips.kindFilter !== "" || win.clips.tagFilter !== "" || win.clips.originFilter !== "" || win.clips.whenFilter !== "" ? " match" : "") : ""
                color: Theme.fgSurfaceVariant
                font.pixelSize: 13
            }
        }

        // Shows the hidden groups after the password, or closes them again.
        Rectangle {
            id: groupsButton
            anchors.top: parent.top
            anchors.right: newButton.left
            anchors.margins: Theme.margin
            anchors.rightMargin: 8
            width: Theme.toolbarHeight
            height: width
            radius: Theme.pill(height)
            visible: win.onHistory
            color: tagBar.open ? Theme.selectedColor : Theme.glass ? Theme.toolColor : Theme.surfaceContainerHigh
            border.width: Theme.frameWidth
            border.color: groupsArea.containsMouse ? Theme.primary : Theme.frameColor
            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: Theme.fgSurface
                opacity: groupsArea.pressed ? 0.12 : (groupsArea.containsMouse ? 0.08 : 0)
            }
            ThemeIcon {
                anchors.centerIn: parent
                icon: "locked"
                color: tagBar.open ? Theme.fgSelected : Theme.fgSurfaceVariant
                size: Theme.plasma ? 16 : 20
            }
            MouseArea {
                id: groupsArea
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: win.toggleGroups()
            }
        }

        // New entry button.
        Rectangle {
            id: newButton
            anchors.top: parent.top
            anchors.right: settingsButton.left
            anchors.margins: Theme.margin
            anchors.rightMargin: 8
            width: Theme.toolbarHeight
            height: width
            radius: Theme.pill(height)
            visible: win.onHistory
            color: Theme.glass ? Theme.toolColor : Theme.surfaceContainerHigh
            border.width: Theme.frameWidth
            border.color: newArea.containsMouse ? Theme.primary : Theme.frameColor
            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: Theme.fgSurface
                opacity: newArea.pressed ? 0.12 : (newArea.containsMouse ? 0.08 : 0)
            }
            ThemeIcon {
                anchors.centerIn: parent
                icon: "add"
                size: Theme.plasma ? 16 : 20
            }
            MouseArea {
                id: newArea
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: preview.startNew()
            }
        }

        // Settings / back button (top right).
        Rectangle {
            id: settingsButton
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.margins: Theme.margin
            width: Theme.toolbarHeight
            height: width
            radius: Theme.pill(height)
            visible: win.onHistory
            color: Theme.glass ? Theme.toolColor : Theme.surfaceContainerHigh
            border.width: Theme.frameWidth
            border.color: settingsArea.containsMouse ? Theme.primary : Theme.frameColor
            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: Theme.fgSurface
                opacity: settingsArea.pressed ? 0.12 : (settingsArea.containsMouse ? 0.08 : 0)
            }
            ThemeIcon {
                anchors.centerIn: parent
                icon: "settings"
                size: Theme.plasma ? 16 : 20
            }
            MouseArea {
                id: settingsArea
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: win.showPage("settings")
            }
        }

        // Header of the other pages: back to the history.
        Item {
            id: settingsHeader
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: Theme.margin
            height: Theme.toolbarHeight
            visible: !win.onHistory
            Rectangle {
                id: backButton
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                width: Theme.toolbarHeight
                height: width
                radius: Theme.pill(height)
                color: backArea.pressed ? Theme.surfaceContainerHighest : (backArea.containsMouse ? Theme.surfaceContainerHigh : "transparent")
                ThemeIcon {
                    anchors.centerIn: parent
                    icon: "back"
                    color: Theme.fgSurface
                    size: Theme.plasma ? 16 : 22
                }
                MouseArea {
                    id: backArea
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: win.showPage("history")
                }
            }
            Text {
                anchors.left: backButton.right
                anchors.leftMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                text: win.page === "compare" ? "Compare" : "Settings"
                color: Theme.fgSurface
                font.pixelSize: Theme.titleSize
            }
            Text {
                anchors.right: parent.right
                anchors.rightMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                text: "Esc: back to history  ·  " + (win.page === "compare" ? "Alt+↓ / Alt+↑: next / previous difference" : "Ctrl+S: apply")
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
        }

        SettingsPage {
            id: settingsPage
            clips: win.clips
            dialogHost: content
            active: win.page === "settings"
            visible: active
            anchors.top: settingsHeader.bottom
            anchors.topMargin: 8
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
        }

        CompareView {
            id: compareView
            clips: win.clips
            visible: win.page === "compare"
            anchors.fill: settingsPage
            onReady: {
                if (win.onHistory)
                    win.showPage("compare");
            }
            onFailed: message => {
                win.statusText = "";
                win.errorText = message;
            }
        }

        Row {
            id: chips
            visible: win.onHistory
            anchors.top: searchBar.bottom
            anchors.topMargin: Theme.gap
            anchors.left: parent.left
            anchors.leftMargin: Theme.margin
            spacing: Theme.plasma ? 4 : 8
            Repeater {
                model: win.filters
                Chip {
                    required property var modelData
                    label: modelData.label
                    selected: win.clips.kindFilter === modelData.value
                    onClicked: win.setFilter(modelData.value)
                }
            }
            Chip {
                id: whenChip
                label: win.times.find(t => t.value === win.clips.whenFilter)?.name ?? win.clips.whenFilter
                selected: win.clips.whenFilter !== ""
                onClicked: {
                    whenMenu.visible = !whenMenu.visible;
                    if (whenMenu.visible)
                        whenMenu.open();
                }
            }
        }

        Row {
            id: originChips
            anchors.verticalCenter: chips.verticalCenter
            anchors.right: parent.right
            anchors.rightMargin: Theme.margin
            spacing: Theme.plasma ? 4 : 8
            visible: win.onHistory && chips.width + width + 56 < content.width
            Repeater {
                model: win.origins
                Chip {
                    required property var modelData
                    label: modelData.label
                    selected: win.clips.originFilter === modelData.value
                    onClicked: win.setOrigin(modelData.value)
                }
            }
        }

        TagBar {
            id: tagBar
            clips: win.clips
            show: win.onHistory
            anchors.top: chips.bottom
            anchors.left: chips.left
            anchors.right: parent.right
            anchors.rightMargin: Theme.margin
            manage: true
            onPicked: tag => win.setTagFilter(tag)
            onPickedGroup: id => win.setGroup(id)
            onRenameRequested: id => groupDialog.rename(id)
            onRemoveRequested: id => groupDialog.remove(id)
        }

        // ---------------------------------------------------------- main area
        Rectangle {
            id: listCard
            visible: win.onHistory
            anchors.top: tagBar.bottom
            anchors.topMargin: Theme.gap
            anchors.left: parent.left
            anchors.leftMargin: Theme.margin
            anchors.right: preview.left
            anchors.rightMargin: Theme.gap
            anchors.bottom: messageBar.visible ? messageBar.top : footer.top
            anchors.bottomMargin: 12
            radius: Theme.radiusCard
            color: Theme.cardColor
            border.width: Theme.frameWidth
            border.color: Theme.frameColor
            clip: true

            // Bulk bar (replaces the column header while entries are selected).
            Rectangle {
                id: bulkBar
                anchors.top: parent.top
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.margins: 8
                height: Theme.plasma ? 40 : 44
                radius: Theme.pill(height)
                color: win.selectedCount > 0 && win.clips.connected ? Theme.selectedColor : "transparent"
                Behavior on color { ColorAnimation { duration: Theme.animFast } }

                // Column header.
                Item {
                    anchors.fill: parent
                    visible: win.selectedCount === 0 && win.clips.connected
                    Text {
                        anchors.left: parent.left
                        anchors.leftMargin: 22 + Theme.tableIconSize
                        anchors.verticalCenter: parent.verticalCenter
                        text: "Content"
                        color: Theme.fgSurfaceVariant
                        font.pixelSize: 12
                        font.weight: Font.Medium
                    }
                    Row {
                        anchors.right: parent.right
                        anchors.rightMargin: 8
                        anchors.verticalCenter: parent.verticalCenter
                        Repeater {
                            model: [
                                { t: "Source", w: win.cols.origin, r: false },
                                { t: "Size", w: win.cols.size, r: true },
                                { t: "Copies", w: win.cols.uses, r: true },
                                { t: win.wideList ? "Created" : "", w: win.cols.created, r: false },
                                { t: "Last used", w: win.cols.lastUsed, r: false },
                                { t: "Pin", w: win.cols.pin, r: false }
                            ]
                            Text {
                                required property var modelData
                                width: modelData.w
                                text: modelData.t
                                horizontalAlignment: modelData.t === "Pin" ? Text.AlignHCenter : (modelData.r ? Text.AlignRight : Text.AlignLeft)
                                rightPadding: modelData.r ? 16 : 0
                                color: Theme.fgSurfaceVariant
                                font.pixelSize: 12
                                font.weight: Font.Medium
                            }
                        }
                    }
                }

                // Selection actions.
                Item {
                    anchors.fill: parent
                    visible: win.selectedCount > 0 && win.clips.connected
                    ThemeIcon {
                        id: clearSel
                        anchors.left: parent.left
                        anchors.leftMargin: 14
                        anchors.verticalCenter: parent.verticalCenter
                        icon: "close"
                        color: Theme.fgSelected
                        MouseArea {
                            anchors.fill: parent
                            anchors.margins: -8
                            cursorShape: Qt.PointingHandCursor
                            onClicked: win.clearSelection()
                        }
                    }
                    Text {
                        anchors.left: clearSel.right
                        anchors.leftMargin: 16
                        anchors.verticalCenter: parent.verticalCenter
                        text: win.count(win.selectedCount) + " selected"
                        color: Theme.fgSelected
                        font.pixelSize: 14
                        font.weight: Font.Medium
                    }
                    Row {
                        anchors.right: parent.right
                        anchors.rightMargin: 4
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        TonalButton {
                            text: win.selectedCount > 1 ? "Copy as one" : "Copy"
                            visible: win.selectedCount === 1 || !win.inGroup
                            color: Theme.surfaceContainerHighest
                            onClicked: win.copySelection()
                        }
                        TonalButton {
                            text: "Compare"
                            visible: win.selectedCount === 2 && !win.inGroup && listCard.width > 580
                            color: Theme.surfaceContainerHighest
                            onClicked: win.compareSelection()
                        }
                        TonalButton {
                            text: "Paste in order"
                            visible: win.selectedCount > 1 && !win.inGroup && listCard.width > 760
                            color: Theme.surfaceContainerHighest
                            onClicked: win.pasteInOrder()
                        }
                        TonalButton {
                            text: "Pin"
                            visible: !win.inGroup
                            color: Theme.surfaceContainerHighest
                            onClicked: win.pinSelection(true)
                        }
                        TonalButton {
                            text: "Unpin"
                            visible: !win.inGroup
                            color: Theme.surfaceContainerHighest
                            onClicked: win.pinSelection(false)
                        }
                        TonalButton {
                            text: "Move back"
                            visible: win.inGroup
                            color: Theme.surfaceContainerHighest
                            onClicked: win.moveBack()
                        }
                        TonalButton {
                            text: win.inGroup ? "Other group…" : "Hide…"
                            color: Theme.surfaceContainerHighest
                            onClicked: win.moveToGroup()
                        }
                        TonalButton {
                            text: "Tag…"
                            visible: !win.inGroup
                            color: Theme.surfaceContainerHighest
                            onClicked: win.openTags()
                        }
                        TonalButton {
                            text: "Delete"
                            danger: true
                            onClicked: win.deleteSelection()
                        }
                    }
                }
            }

            ListView {
                id: list
                anchors.top: bulkBar.bottom
                anchors.topMargin: 4
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 8
                clip: true
                model: win.clips
                currentIndex: -1
                highlightMoveDuration: 0
                boundsBehavior: Flickable.StopAtBounds
                cacheBuffer: 480
                reuseItems: true
                keyNavigationEnabled: false
                focus: true
                // While yankitd is unreachable, hide the stale rows behind the empty state.
                interactive: win.clips.connected
                Binding {
                    target: list.contentItem
                    property: "visible"
                    value: win.clips.connected
                }

                section.property: "section"
                section.delegate: SectionHeader {
                    width: ListView.view.width
                    shown: win.clips.pinRows
                    total: shown
                }

                delegate: ManagerRow {
                    width: ListView.view.width
                    cols: win.cols
                    selected: win.selection[entryId] === true
                    onClicked: mods => {
                        list.forceActiveFocus();
                        win.selectRow(index, mods);
                    }
                    onDoubleClicked: {
                        win.selectRow(index, 0);
                        win.copyCurrent();
                    }
                    onPinClicked: win.clips.togglePin(index)
                    onDragStarted: area => {
                        const ids = selected ? win.selectedIds() : [entryId];
                        drag.start(area, ids, preview, thumb ?? "");
                    }
                }

                Keys.onPressed: event => {
                    const mods = event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier);
                    const shift = event.modifiers & Qt.ShiftModifier;
                    const page = Math.max(1, Math.floor(list.height / 48) - 1);
                    let target = -1;
                    const cur = list.currentIndex;
                    if (event.modifiers & Qt.AltModifier) {
                        if (event.key === Qt.Key_Up || event.key === Qt.Key_Down)
                            win.movePin(event.key === Qt.Key_Up ? -1 : 1);
                        else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                            win.copyPlain();
                        else
                            return;
                        event.accepted = true;
                        return;
                    }
                    if (event.key === Qt.Key_Down)
                        target = cur < 0 ? 0 : Math.min(list.count - 1, cur + 1);
                    else if (event.key === Qt.Key_Up)
                        target = Math.max(0, cur - 1);
                    else if (event.key === Qt.Key_PageDown)
                        target = Math.min(list.count - 1, Math.max(cur, 0) + page);
                    else if (event.key === Qt.Key_PageUp)
                        target = Math.max(0, cur - page);
                    else if (event.key === Qt.Key_Home)
                        target = 0;
                    else if (event.key === Qt.Key_End)
                        target = list.count - 1;
                    else if (event.key === Qt.Key_Space && cur >= 0) {
                        win.selectRow(cur, Qt.ControlModifier);
                        event.accepted = true;
                        return;
                    } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && cur >= 0) {
                        win.copySelection();
                        event.accepted = true;
                        return;
                    } else
                        return;
                    if (target >= 0) {
                        // Ctrl+arrow moves without selecting; Shift extends.
                        if (mods & Qt.ControlModifier && !shift)
                            win.setCurrent(target);
                        else
                            win.selectRow(target, shift ? Qt.ShiftModifier : 0);
                    }
                    event.accepted = true;
                }

                // Scroll indicator (draggable).
                Rectangle {
                    visible: win.clips.connected && list.contentHeight > list.height
                    anchors.right: parent.right
                    anchors.rightMargin: 2
                    width: 6
                    radius: 3
                    color: Theme.outlineVariant
                    opacity: scrollDrag.pressed || scrollDrag.containsMouse ? 1 : 0.7
                    y: list.visibleArea.yPosition * list.height
                    height: Math.max(24, list.visibleArea.heightRatio * list.height)
                    MouseArea {
                        id: scrollDrag
                        anchors.fill: parent
                        anchors.margins: -4
                        hoverEnabled: true
                        property real startY
                        property real startContentY
                        onPressed: mouse => {
                            startY = mapToItem(list, mouse.x, mouse.y).y;
                            startContentY = list.contentY;
                        }
                        onPositionChanged: mouse => {
                            if (!pressed)
                                return;
                            const dy = mapToItem(list, mouse.x, mouse.y).y - startY;
                            const maxY = list.contentHeight - list.height + list.originY;
                            list.contentY = Math.max(list.originY, Math.min(maxY, startContentY + dy / list.visibleArea.heightRatio));
                        }
                    }
                }

                // Empty states.
                Column {
                    anchors.centerIn: parent
                    spacing: 10
                    visible: list.count === 0 || !win.clips.connected
                    width: Math.min(parent.width - 48, 420)
                    ThemeIcon {
                        anchors.horizontalCenter: parent.horizontalCenter
                        icon: !win.clips.connected || win.clips.locked ? "warning" : (search.text !== "" || win.clips.kindFilter !== "" || win.clips.tagFilter !== "" || win.clips.originFilter !== "" || win.clips.whenFilter !== "" ? "search" : "empty")
                        size: 48
                    }
                    Text {
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        text: !win.clips.connected ? "yankitd is not running" : win.clips.locked ? "The history is locked" : win.inGroup && search.text === "" && win.clips.kindFilter === "" ? "Nothing in this group" : (search.text !== "" || win.clips.kindFilter !== "" || win.clips.tagFilter !== "" || win.clips.originFilter !== "" || win.clips.whenFilter !== "" ? "No matches" : "Nothing copied yet")
                        color: Theme.fgSurface
                        font.pixelSize: 18
                        font.weight: Font.Medium
                    }
                    Text {
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        text: !win.clips.connected ? "Start it with “yankitd &” (or enable its systemd user service). This window reconnects automatically." : win.clips.locked ? win.clips.errorText + " You can also unlock it in Settings, under Privacy." : (search.text !== "" ? "Try fewer or shorter words." : win.inGroup ? "Select entries of the history and choose Hide… to put them here." : "Copied text, links, images and files show up here.")
                        color: Theme.fgSurfaceVariant
                        font.pixelSize: 13
                        lineHeight: 1.15
                    }
                }
            }
        }

        PreviewPane {
            id: preview
            visible: win.onHistory
            clips: win.clips
            anchors.top: tagBar.bottom
            anchors.topMargin: Theme.gap
            anchors.right: parent.right
            anchors.rightMargin: Theme.margin
            anchors.bottom: listCard.bottom
            width: Math.round(Math.min(420, Math.max(300, content.width * 0.28)))
            color: Theme.glass ? Theme.cardColor : Theme.surfaceContainer
            clip: true
            row: list.currentIndex
            item: win.clips.connected ? list.currentItem : null
            onCopyRequested: {
                win.copyRow(list.currentIndex);
            }
            onPinRequested: win.togglePinCurrent()
            offersKey: true
            onKeyRequested: keyDialog.ask(preview.item)
            onDeleteRequested: {
                if (win.currentId === null)
                    return;
                const map = {};
                map[win.currentId] = true;
                win.setSelection(map);
                win.deleteSelection();
            }
            onActionsRequested: win.openActions()
            onLockRequested: win.lockCurrent()
            onShowRequested: lockDialog.need(() => {
                preview.reveal();
                list.forceActiveFocus();
            })
            onFocusRequested: list.forceActiveFocus()
            onCreated: (newRow, copied) => {
                if (newRow >= 0)
                    win.selectRow(newRow, 0);
                win.report(true, copied ? "Added and copied the entry" : "Added the entry");
            }
            onFilled: {
                list.forceActiveFocus();
                win.report(true, "Copied the filled-in template");
            }
            onEdited: newRow => {
                if (newRow >= 0)
                    win.selectRow(newRow, 0);
                else {
                    win.clearSelection();
                    win.currentId = null;
                }
                win.report(true, "Saved the edited entry");
            }
        }

        ActionMenu {
            id: whenMenu
            visible: false
            width: 180
            actions: win.times
            x: chips.x + whenChip.x
            y: chips.y + chips.height + 4
            onRun: index => win.setWhen(win.times[index].value)
            onDismissed: win.setWhen(win.clips.whenFilter)
            onFocusLost: visible = false
        }

        ActionMenu {
            id: actionMenu
            visible: win.menuOpen
            actions: win.actionList
            x: preview.x + preview.width - width - 12
            y: preview.y + preview.height - height - 104
            onRun: index => win.runAction(index)
            onDismissed: win.closeMenu()
            onFocusLost: win.menuOpen = false
        }

        MouseArea {
            anchors.fill: parent
            visible: tagEditor.visible
            z: 2
            hoverEnabled: true
            onClicked: win.closeTags()
        }
        TagEditor {
            id: tagEditor
            clips: win.clips
            visible: false
            x: listCard.x + listCard.width - width - 12
            y: listCard.y + bulkBar.height + 16
            onDismissed: win.closeTags()
        }

        // ---------------------------------------------------------- messages
        Rectangle {
            id: messageBar
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: footer.top
            anchors.leftMargin: 16
            anchors.rightMargin: 16
            anchors.bottomMargin: 4
            readonly property bool isError: win.errorText !== ""
            visible: win.onHistory && (isError || win.statusText !== "")
            height: Math.max(msgText.implicitHeight, undoButton.visible ? undoButton.height - 6 : 0) + 16
            radius: Theme.radiusRow
            color: isError ? Theme.errorContainer : Theme.secondaryContainer
            Text {
                id: msgText
                anchors.left: parent.left
                anchors.right: undoButton.visible ? undoButton.left : msgClose.left
                anchors.leftMargin: 16
                anchors.rightMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                textFormat: Text.PlainText
                text: messageBar.isError ? win.errorText : win.statusText
                color: messageBar.isError ? Theme.fgErrorContainer : Theme.fgSecondaryContainer
                font.pixelSize: 13
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
            }
            TonalButton {
                id: undoButton
                visible: win.undoShown
                anchors.right: msgClose.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                height: 26
                text: "Undo"
                onClicked: win.undoDelete()
            }
            ThemeIcon {
                id: msgClose
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
                icon: "close"
                size: 14
                color: msgText.color
                MouseArea {
                    anchors.fill: parent
                    anchors.margins: -8
                    cursorShape: Qt.PointingHandCursor
                    onClicked: {
                        win.errorText = "";
                        win.statusText = "";
                        win.undoShown = false;
                    }
                }
            }
        }

        // ---------------------------------------------------------- footer
        Item {
            id: footer
            visible: win.onHistory
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.leftMargin: 20
            anchors.rightMargin: 16
            height: 56

            Row {
                id: statsRow
                anchors.left: parent.left
                anchors.right: footerButtons.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 10
                clip: true

                Rectangle {
                    // Recording indicator.
                    anchors.verticalCenter: parent.verticalCenter
                    visible: win.clips.connected
                    width: recLabel.implicitWidth + 36
                    height: 26
                    radius: Theme.pill(height)
                    color: win.clips.paused ? Theme.errorContainer : Theme.tertiaryContainer
                    Rectangle {
                        anchors.left: parent.left
                        anchors.leftMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        width: 8
                        height: 8
                        radius: 4
                        color: win.clips.paused ? Theme.fgErrorContainer : Theme.fgTertiaryContainer
                    }
                    Text {
                        id: recLabel
                        anchors.right: parent.right
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        text: win.clips.paused ? "Paused" : win.clips.skipping ? "Next copy not saved" : "Recording"
                        color: win.clips.paused ? Theme.fgErrorContainer : Theme.fgTertiaryContainer
                        font.pixelSize: 12
                        font.weight: Font.Medium
                    }
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    width: statsRow.width - x
                    elide: Text.ElideRight
                    text: {
                        if (!win.clips.connected)
                            return "Not connected to yankitd";
                        const s = win.stats;
                        if (s.entries === undefined)
                            return "";
                        return [
                            win.count(s.entries) + " entries",
                            win.count(s.pinned) + " pinned",
                            win.human(s.total_bytes) + " content",
                            win.human(s.db_bytes + s.blob_bytes) + " on disk",
                            s.protocol === "none" ? "no clipboard protocol" : s.protocol
                        ].join("  ·  ");
                    }
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                }
            }

            Row {
                id: footerButtons
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                TonalButton {
                    text: win.clips.skipping ? "Save next copy" : "Skip next copy"
                    visible: !win.clips.paused
                    enabled: win.clips.connected
                    onClicked: win.toggleSkip()
                }
                TonalButton {
                    text: win.clips.paused ? "Resume recording" : "Pause recording"
                    enabled: win.clips.connected
                    onClicked: win.report(win.clips.pauseRecording(!win.clips.paused), win.clips.paused ? "Recording paused" : "Recording resumed")
                }
                TonalButton {
                    text: "Import…"
                    enabled: win.clips.connected
                    onClicked: win.openImport()
                }
                TonalButton {
                    text: "Export…"
                    enabled: win.clips.connected
                    onClicked: win.openExport()
                }
                TonalButton {
                    text: "Clear history…"
                    danger: true
                    enabled: win.clips.connected
                    onClicked: {
                        win.clearKeepPinned = true;
                        clearDialog.open();
                    }
                }
            }
        }

        // ---------------------------------------------------------- dialogs
        ConfirmDialog {
            id: leaveDialog
            title: "Apply your changes?"
            text: "The Settings page has changes that are not applied yet."
            confirmText: "Apply"
            altText: "Discard"
            cancelText: "Keep editing"
            onAccepted: {
                if (settingsPage.apply())
                    win.finishLeave();
                else
                    close(); // the page shows why yankitd refused them
            }
            onAlternate: {
                settingsPage.revert();
                win.finishLeave();
            }
            onRejected: {
                close();
                win.afterLeave = null;
            }
        }

        ConfirmDialog {
            id: exportDialog
            title: "Export the history"
            text: "Saves all entries with their pins, tags and notes, but not locked or hidden ones. The file is not encrypted: anyone who has it can read it."
            confirmText: win.canReplace ? "Replace the file" : "Export"
            danger: win.canReplace
            onAccepted: win.startExport(win.canReplace)
            onRejected: {
                close();
                list.forceActiveFocus();
            }

            PathField {
                id: exportPath
                save: true
                enabled: !exportDialog.busy
                onTextChanged: win.canReplace = false
                onAccepted: exportDialog.accepted()
                onRejected: exportDialog.rejected()
            }
            Text {
                width: parent.width
                visible: win.transferError !== ""
                text: win.transferError
                textFormat: Text.PlainText
                color: Theme.error
                font.pixelSize: 13
                wrapMode: Text.Wrap
                topPadding: 4
            }
        }

        ConfirmDialog {
            id: importDialog
            title: "Import into the history"
            text: "Nothing you have is removed: entries that are here already are merged, and what does not fit in the history limits is left out."
            confirmText: "Import"
            onAccepted: win.startImport()
            onRejected: {
                close();
                list.forceActiveFocus();
            }

            ChoiceRow {
                label: "A file exported by yankit"
                sub: "With its pins, tags and notes"
                chosen: !win.importKlipper
                onPicked: win.importKlipper = false
            }
            ChoiceRow {
                label: "Klipper, KDE's clipboard"
                sub: "From ~/.local/share/klipper, which is not changed"
                chosen: win.importKlipper
                onPicked: win.importKlipper = true
            }
            PathField {
                id: importPath
                visible: !win.importKlipper
                enabled: !importDialog.busy
                onAccepted: importDialog.accepted()
                onRejected: importDialog.rejected()
            }
            Text {
                width: parent.width
                visible: win.transferError !== ""
                text: win.transferError
                textFormat: Text.PlainText
                color: Theme.error
                font.pixelSize: 13
                wrapMode: Text.Wrap
                topPadding: 4
            }
        }

        LockDialog {
            id: lockDialog
            clips: win.clips
            onFailed: message => {
                win.statusText = "";
                win.errorText = message;
            }
            onFinished: what => {
                if (what !== "")
                    win.report(true, what);
                list.forceActiveFocus();
            }
        }

        GroupDialog {
            id: groupDialog
            clips: win.clips
            onFailed: message => {
                win.statusText = "";
                win.errorText = message;
            }
            onFinished: what => {
                if (what !== "")
                    win.report(true, what);
                if (what !== "" && deletes && step === "remove")
                    win.undoShown = true;
                list.forceActiveFocus();
            }
        }

        ConfirmDialog {
            id: keyDialog
            property bool pastes
            title: "A shortcut for this entry"
            text: (pastes ? "The keys paste it in any program" : "The keys copy it; to paste it as well, turn on pasting in the settings")
                + ". An entry with a shortcut is kept like a pinned one."
            confirmText: "Done"
            cancelText: ""
            onAccepted: rejected()
            onRejected: {
                keyField.stop();
                close();
                list.forceActiveFocus();
            }
            function ask(item) {
                if (!item)
                    return;
                const s = JSON.parse(win.clips.pasteStatus());
                pastes = s.enabled === true && !s.unsupported;
                keyPreview.text = item.preview;
                keyField.entryId = item.entryId;
                keyField.load();
                open();
            }

            Text {
                id: keyPreview
                width: parent.width
                textFormat: Text.PlainText
                color: Theme.fgSurface
                font.pixelSize: 14
                elide: Text.ElideRight
                maximumLineCount: 1
                bottomPadding: 8
            }
            ShortcutField {
                id: keyField
                clips: win.clips
                onDone: keyDialog.takeKeys()
            }
            Text {
                width: parent.width
                visible: text !== ""
                textFormat: Text.PlainText
                text: !keyField.supported ? "This needs KDE's shortcut service." : keyField.message
                color: Theme.error
                font.pixelSize: 13
                wrapMode: Text.Wrap
                topPadding: 4
            }
        }

        ConfirmDialog {
            id: clearDialog
            title: "Clear clipboard history?"
            text: "This deletes entries from yankit's history. You can undo it for a minute."
            confirmText: win.clearKeepPinned ? "Clear the rest" : "Clear everything"
            danger: true
            onAccepted: {
                const keep = win.clearKeepPinned;
                const ok = win.clips.clear(keep);
                close();
                win.clearSelection();
                win.currentId = null;
                win.report(ok, keep ? "Cleared the history (pinned, tagged and noted entries kept)" : "Cleared the whole history");
                win.undoShown = ok && win.clips.canUndo;
                list.forceActiveFocus();
            }
            onRejected: {
                close();
                list.forceActiveFocus();
            }

            Repeater {
                model: [
                    { keep: true, label: "Keep pinned, tagged and noted entries", sub: "And those with a shortcut. Entries that only a script tagged are deleted" },
                    { keep: false, label: "Delete everything", sub: "Entries with a pin, tag, note or shortcut are deleted too. Locked entries are kept" }
                ]
                ChoiceRow {
                    required property var modelData
                    label: modelData.label
                    sub: modelData.sub
                    chosen: win.clearKeepPinned === modelData.keep
                    onPicked: win.clearKeepPinned = modelData.keep
                }
            }
        }
    }
}
