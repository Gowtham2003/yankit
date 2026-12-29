import QtQuick
import dev.yankit

// Details of the selected entry: full content plus actions. The text can be
// edited in place (startEdit) and shown as a QR code (toggleQr). The action
// menu lives in YankitPanel, since it also works while the pane is hidden.
Rectangle {
    id: pane
    required property ClipModel clips
    property int row: -1
    property var item: null // the current EntryRow

    signal copyRequested
    signal pinRequested
    signal deleteRequested
    signal actionsRequested
    signal keyRequested
    signal lockRequested // lock it, or rename or unlock it
    signal showRequested // `reveal` it once the password was given
    property bool offersKey // show a button for the entry's shortcut
    signal focusRequested // give keyboard focus back to the search field
    signal created(int newRow, bool copied) // a new entry was added
    signal filled(var id, string target, int scanCode) // a template became entry `id`
    signal edited(int newRow) // the entry was replaced; newRow is -1 if hidden

    readonly property string kind: item ? item.kind : ""
    readonly property var parsedColor: kind === "color" && item ? Theme.parseColor(item.preview) : null
    readonly property bool isColor: parsedColor !== null
    readonly property bool locked: kind === "locked"
    readonly property bool hiddenEntry: item !== null && item.hiddenEntry // in a hidden group: only read, copied, moved and deleted
    readonly property bool hasText: item !== null && kind !== "image" && !locked
    // Of a locked entry, while it is shown.
    property string revealed: ""
    function reveal() {
        clips.transfer("locks.read", JSON.stringify({ id: shownId }));
    }
    onLockedChanged: revealed = ""
    onVisibleChanged: revealed = ""
    Connections {
        target: pane.clips
        function onLocksClosed() {
            pane.revealed = "";
        }
        function onTransferReply(what, reply) {
            if (what !== "locks.read" || !pane.locked || !pane.visible)
                return;
            const r = JSON.parse(reply);
            pane.errorText = r.error ?? (r.text === undefined ? "It has no text to show; copy it to use it" : "");
            pane.revealed = r.text ?? "";
        }
    }
    // Fetched on selection change; long texts are cut for rendering speed.
    readonly property string fullText: {
        if (locked)
            return revealed;
        if (!hasText)
            return "";
        const t = clips.fullText(row);
        return t.length > 20000 ? t.slice(0, 20000) + "\n…" : t;
    }

    // What was read in an image; only looked for while the pane is open.
    readonly property string imageText: kind === "image" && visible && changes >= 0 ? clips.imageText(row) : ""
    readonly property var imageCodes: kind === "image" && visible && changes >= 0 ? JSON.parse(clips.imageCodes(row)) : []
    readonly property bool showCodes: imageCodes.length > 0 && !composing && !showQr
    property int changes: 0 // an image may be read while it is shown
    Connections {
        target: pane.clips
        function onDataChanged(first, last) {
            if (pane.kind === "image" && first.row <= pane.row && pane.row <= last.row)
                pane.changes++;
        }
    }
    readonly property bool showImageText: imageText !== "" && !composing && !showQr

    // The entry's HTML, cleaned; only looked for while the pane is open.
    readonly property string richText: hasText && visible ? clips.richText(row, String(Qt.rgba(richCard.r, richCard.g, richCard.b, 1))) : ""
    readonly property color richCard: Theme.glass ? Theme.surface : Theme.cardColor
    property bool plain: Theme.plainPreview
    readonly property bool hasPlain: fullText !== "" // a few programs copy only HTML
    readonly property bool showRich: richText !== "" && (!plain || !hasPlain) && !editing

    // A template: shown filled in, and using it may ask questions first.
    readonly property bool isTemplate: item !== null && hasText && !hiddenEntry && (" " + item.tagText + " ").indexOf(" #template ") >= 0
    readonly property bool showTemplate: isTemplate && (filling || !editing) && !showQr
    readonly property string templateKey: isTemplate && visible ? shownId + " " + fullText : ""
    onTemplateKeyChanged: if (templateKey !== "" && !filling) templateView.load()
    property bool filling: false // answering its questions; `editing` is set, too
    property string fillMode: "copy" // or "paste", "primary"

    property bool editing: false
    property bool creating: false // editing a new entry, not the selected one
    property bool noting: false // editing the entry's note, not its text
    readonly property bool composing: creating || noting
    readonly property bool active: item !== null || creating
    property bool qrVisible: false
    property string errorText: ""
    readonly property bool showQr: qrVisible && hasText && !editing
    readonly property string qrSource: showQr ? clips.qrSource(row) : ""

    // Selection changed to another entry: leave transient modes (the QR view
    // stays on). Rows shifting under live updates keep the same entry.
    property var shownId: null
    onRowChanged: selectionChanged()
    onItemChanged: selectionChanged()
    function selectionChanged() {
        const id = item ? item.entryId : null;
        if (id === shownId)
            return;
        shownId = id;
        if (!creating) // keep what is being written when the list changes
            reset(false);
    }

    function reset(all) {
        if (editing)
            stopEdit();
        errorText = "";
        revealed = "";
        if (all) {
            qrVisible = false;
            plain = Qt.binding(() => Theme.plainPreview);
            if (isTemplate)
                templateView.load(); // the time has changed
        }
    }

    function startEdit() {
        if (!hasText || hiddenEntry || editing)
            return;
        errorText = "";
        editing = true;
        textView.text = clips.fullText(row); // untruncated: it is saved back
        textView.cursorPosition = 0;
        flick.contentY = 0;
        textView.forceActiveFocus();
    }

    // Write a new entry; also works with an empty history.
    function startNew() {
        if (editing)
            return;
        errorText = "";
        creating = true;
        editing = true;
        templateChip.selected = false;
        textView.text = "";
        flick.contentY = 0;
        textView.forceActiveFocus();
    }

    function startNote() {
        if (editing || !item || hiddenEntry)
            return;
        errorText = "";
        noting = true;
        editing = true;
        textView.text = item.noteText;
        textView.cursorPosition = textView.length;
        flick.contentY = 0;
        textView.forceActiveFocus();
    }

    function saveNew(copy) {
        if (textView.text.trim() === "") {
            cancelEdit();
            return;
        }
        const newRow = clips.addText(textView.text, copy, templateChip.visible && templateChip.selected);
        if (newRow === -2) {
            errorText = clips.opError || "Could not add the entry";
            return;
        }
        stopEdit();
        created(newRow, copy);
        focusRequested();
    }

    // As a new entry, like the results of actions.
    function copyImageText(text) {
        const newRow = clips.addText(text, true, false);
        if (newRow === -2) {
            errorText = clips.opError || "Could not copy the text";
            return;
        }
        created(newRow, true);
        focusRequested();
    }

    // Enter on a template. False if that was not possible; see `errorText`.
    function useTemplate(mode) {
        if (editing)
            return false;
        templateView.load();
        errorText = templateView.problem;
        if (errorText !== "")
            return false;
        fillMode = mode;
        if (templateView.asks.length === 0)
            return submitTemplate(false, -1);
        filling = true;
        editing = true;
        templateView.focusField(0);
        return true;
    }

    function submitTemplate(copyOnly, scanCode) {
        const target = fillMode === "primary" ? "primary" : fillMode === "paste" && !copyOnly ? "" : "clipboard";
        const id = clips.templateFill(shownId, JSON.stringify(templateView.values), target);
        if (id < 0) {
            errorText = clips.opError || "Could not fill in the template";
            return false;
        }
        if (editing)
            stopEdit();
        filled(id, target, scanCode);
        return true;
    }

    function stopEdit() {
        if (filling) {
            filling = false;
            templateView.load(); // without the answers
        }
        editing = false;
        creating = false;
        noting = false;
        textView.text = Qt.binding(() => pane.fullText);
    }

    function cancelEdit() {
        stopEdit();
        errorText = "";
        focusRequested();
    }

    function saveEdit() {
        if (!editing)
            return;
        if (creating) {
            saveNew(false);
            return;
        }
        if (noting) {
            if (textView.text !== item.noteText && !clips.setNote(row, textView.text)) {
                errorText = clips.opError || "Could not save the note";
                return;
            }
            cancelEdit(); // back to the entry
            return;
        }
        const text = textView.text;
        if (text === clips.fullText(row)) {
            cancelEdit(); // unchanged
            return;
        }
        const newRow = clips.edit(row, text);
        if (newRow === -2) {
            errorText = clips.opError || "Could not save the edit";
            return;
        }
        stopEdit();
        edited(newRow);
        focusRequested();
    }

    function toggleQr() {
        if (!editing && item)
            qrVisible = !qrVisible;
    }

    color: Theme.glass ? Theme.cardColor : Theme.surfaceContainerLow
    radius: Theme.radiusCard
    border.width: Theme.frameWidth
    border.color: Theme.frameColor

    Column {
        id: header
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 16
        spacing: 4
        visible: pane.active

        Text {
            text: pane.creating ? "New entry" : pane.noting ? "Note" : pane.isTemplate ? "Template" : pane.item ? ({
                    "text": "Text",
                    "url": "Link",
                    "code": "Code",
                    "image": "Image",
                    "files": "Files",
                    "color": "Color",
                    "locked": "Locked",
                    "other": "Other"
                })[pane.kind] ?? "Entry" : ""
            color: Theme.fgSurface
            font.pixelSize: 16
            font.weight: Font.DemiBold
        }
        Text {
            width: parent.width
            visible: !pane.creating
            text: pane.item ? [pane.item.sizeText, (pane.item.age === "now" ? "just now" : pane.item.age + " ago"), pane.item.uses > 0 ? "copied " + (pane.item.uses + 1) + "×" : "", pane.item.keyText].filter(s => s).join("  ·  ") : ""
            color: Theme.fgSurfaceVariant
            font.pixelSize: 12
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            visible: !pane.creating && pane.item !== null && pane.item.sourceUrl !== ""
            textFormat: Text.PlainText
            text: pane.item ? "from " + pane.item.sourceUrl : ""
            color: Theme.primary
            font.pixelSize: 12
            elide: Text.ElideMiddle
        }
        Text {
            width: parent.width
            visible: !pane.composing && pane.item !== null && pane.item.noteText !== ""
            textFormat: Text.PlainText
            text: pane.item ? pane.item.noteText : ""
            color: Theme.fgSurface
            font.pixelSize: 13
            font.italic: true
            wrapMode: Text.Wrap
            maximumLineCount: 4
            elide: Text.ElideRight
        }
    }

    SegmentedControl {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: 12
        compact: true
        visible: pane.richText !== "" && pane.hasPlain && !pane.editing && !pane.showQr && !pane.showTemplate
        options: [{ label: "Formatted", value: false }, { label: "Plain", value: true }]
        value: pane.plain
        onPicked: v => {
            pane.plain = v;
            flick.contentY = 0;
            pane.focusRequested();
        }
    }

    Rectangle {
        id: body
        anchors.top: header.bottom
        anchors.bottom: errorBanner.visible ? errorBanner.top : buttons.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 12
        radius: Theme.radiusMedium
        color: Theme.cardColor
        border.width: pane.editing ? Theme.focusWidth : Theme.frameWidth
        border.color: pane.editing ? Theme.primary : Theme.frameColor
        clip: true
        visible: pane.active

        Image {
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: pane.showCodes ? codesBox.top : pane.showImageText ? imageTextBox.top : parent.bottom
            anchors.margins: 8
            visible: pane.kind === "image" && !pane.showQr && !pane.composing
            source: pane.kind === "image" ? pane.clips.imageSource(pane.row) : ""
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            smooth: true
            mipmap: true
        }

        // What the QR codes in an image say.
        Column {
            id: codesBox
            visible: pane.showCodes
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: pane.showImageText ? imageTextBox.top : parent.bottom
            anchors.margins: 12
            spacing: 6
            Rectangle {
                width: parent.width
                height: 1
                color: Theme.outlineVariant
            }
            Repeater {
                model: pane.imageCodes.slice(0, 3)
                Column {
                    id: code
                    required property string modelData
                    width: codesBox.width
                    spacing: 2
                    Item {
                        width: parent.width
                        height: 28
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: "QR code"
                            color: Theme.fgSurfaceVariant
                            font.pixelSize: 12
                        }
                        Row {
                            anchors.right: parent.right
                            spacing: 8
                            TonalButton {
                                height: 28
                                visible: /^https?:\/\/\S+$/i.test(code.modelData)
                                text: "Open"
                                onClicked: Qt.openUrlExternally(code.modelData)
                            }
                            TonalButton {
                                height: 28
                                text: "Copy"
                                visible: !pane.hiddenEntry // it would make a visible entry
                                onClicked: pane.copyImageText(code.modelData)
                            }
                        }
                    }
                    Text {
                        width: parent.width
                        textFormat: Text.PlainText
                        text: code.modelData
                        color: Theme.fgSurface
                        font.pixelSize: 13
                        wrapMode: Text.Wrap
                        maximumLineCount: 4
                        elide: Text.ElideRight
                    }
                }
            }
        }

        Item {
            id: imageTextBox
            visible: pane.showImageText
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: 12
            height: Math.min(parent.height * 0.45, imageTextView.implicitHeight + 40)
            Rectangle {
                width: parent.width
                height: 1
                color: Theme.outlineVariant
            }
            Text {
                anchors.left: parent.left
                anchors.verticalCenter: copyImageText.verticalCenter
                text: "Text in the image"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
            TonalButton {
                id: copyImageText
                anchors.top: parent.top
                anchors.topMargin: 6
                anchors.right: parent.right
                height: 28
                text: "Copy text"
                visible: !pane.hiddenEntry
                onClicked: pane.copyImageText(pane.imageText)
            }
            Flickable {
                anchors.top: copyImageText.bottom
                anchors.topMargin: 4
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                contentHeight: imageTextView.implicitHeight
                boundsBehavior: Flickable.StopAtBounds
                clip: true
                TextEdit {
                    id: imageTextView
                    width: parent.width
                    text: pane.imageText
                    textFormat: TextEdit.PlainText
                    readOnly: true
                    selectByMouse: true
                    wrapMode: TextEdit.Wrap
                    color: Theme.fgSurface
                    selectionColor: Theme.primaryContainer
                    selectedTextColor: Theme.fgPrimaryContainer
                    font.pixelSize: 13
                }
            }
        }

        Column {
            anchors.centerIn: parent
            spacing: 12
            visible: pane.isColor && !pane.editing && !pane.showQr && !pane.showTemplate
            Rectangle {
                width: 120
                height: 120
                radius: Theme.plasma ? 5 : 24
                color: pane.isColor ? pane.parsedColor : "transparent"
                border.width: 1
                border.color: Theme.outlineVariant
                anchors.horizontalCenter: parent.horizontalCenter
            }
            Text {
                textFormat: Text.PlainText
                text: pane.isColor ? pane.item.preview : ""
                color: Theme.fgSurface
                font.family: Theme.monoFamily
                font.pixelSize: 15
                anchors.horizontalCenter: parent.horizontalCenter
            }
        }

        TemplateView {
            id: templateView
            anchors.fill: parent
            anchors.margins: 12
            visible: pane.showTemplate
            clips: pane.clips
            row: pane.row
            filling: pane.filling
            onSubmitted: (copyOnly, scanCode) => pane.submitTemplate(copyOnly, scanCode)
            onCancelled: pane.cancelEdit()
        }

        Flickable {
            id: flick
            anchors.fill: parent
            anchors.margins: 12
            visible: pane.composing || pane.revealed !== "" && pane.locked || pane.hasText && (!pane.isColor || pane.editing) && !pane.showQr && !pane.showTemplate
            contentWidth: width
            contentHeight: pane.showRich ? richView.implicitHeight : textView.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            clip: true

            // Keep the cursor in view while editing.
            function ensureVisible(r) {
                if (contentY >= r.y)
                    contentY = r.y;
                else if (contentY + height <= r.y + r.height)
                    contentY = r.y + r.height - height;
            }

            TextEdit {
                id: richView
                width: flick.width
                visible: pane.showRich
                text: pane.showRich ? pane.richText : ""
                textFormat: TextEdit.RichText
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: 13
            }

            TextEdit {
                id: textView
                visible: !pane.showRich
                width: flick.width
                text: pane.fullText
                textFormat: TextEdit.PlainText
                readOnly: !pane.editing
                persistentSelection: pane.editing
                onCursorRectangleChanged: if (pane.editing) flick.ensureVisible(cursorRectangle)
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                color: Theme.fgSurface
                selectionColor: Theme.primaryContainer
                selectedTextColor: Theme.fgPrimaryContainer
                font.pixelSize: 13
                font.family: !pane.composing && (pane.kind === "code" || pane.kind === "files") ? Theme.monoFamily : Qt.application.font.family

                Keys.onPressed: event => {
                    if (!pane.editing)
                        return;
                    const ctrl = event.modifiers & Qt.ControlModifier;
                    if (event.key === Qt.Key_Escape) {
                        pane.cancelEdit();
                    } else if (ctrl && pane.creating && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
                        pane.saveNew(true);
                    } else if (ctrl && (event.key === Qt.Key_S || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
                        pane.saveEdit();
                    } else {
                        return;
                    }
                    event.accepted = true;
                }
            }
            onVisibleChanged: contentY = 0
            onContentHeightChanged: if (!pane.editing) returnToBounds()
        }

        Column {
            anchors.centerIn: parent
            width: parent.width - 32
            spacing: 10
            visible: pane.locked && pane.revealed === "" && !pane.composing
            ThemeIcon {
                anchors.horizontalCenter: parent.horizontalCenter
                icon: "locked"
                size: 32
                color: Theme.fgSurfaceVariant
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                text: "The content is encrypted. Copying or showing it needs your password for locked entries."
                color: Theme.fgSurfaceVariant
                font.pixelSize: 13
            }
        }

        // QR code on a white card: the SVG carries its own quiet zone.
        Rectangle {
            id: qrCard
            visible: pane.showQr && pane.qrSource !== ""
            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height) - 24
            height: width
            radius: Theme.radiusSmall
            color: "white"
            Image {
                anchors.fill: parent
                anchors.margins: 4
                source: qrCard.visible ? pane.qrSource : ""
                sourceSize.width: Math.round(width)
                sourceSize.height: Math.round(height)
                fillMode: Image.PreserveAspectFit
                smooth: false
            }
        }
        Text {
            anchors.centerIn: parent
            width: parent.width - 32
            visible: pane.showQr && pane.qrSource === ""
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: "Too long for a QR code"
            color: Theme.fgSurfaceVariant
            font.pixelSize: 13
        }
    }

    // Inline error of the last edit / action.
    Rectangle {
        id: errorBanner
        anchors.bottom: buttons.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 12
        visible: pane.errorText !== "" && pane.active
        height: errorLabel.implicitHeight + 16
        radius: Theme.radiusSmall
        color: Theme.errorContainer
        Text {
            id: errorLabel
            anchors.fill: parent
            anchors.margins: 8
            anchors.leftMargin: 12
            anchors.rightMargin: 12
            verticalAlignment: Text.AlignVCenter
            textFormat: Text.PlainText
            text: pane.errorText
            color: Theme.fgErrorContainer
            font.pixelSize: 12
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
        }
    }

    Column {
        id: buttons
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        anchors.margins: 12
        spacing: 8
        visible: pane.active

        Row {
            anchors.right: parent.right
            spacing: 8
            visible: !pane.editing
            TonalButton {
                text: "Edit"
                visible: pane.hasText && !pane.hiddenEntry
                onClicked: pane.startEdit()
            }
            TonalButton {
                text: pane.revealed !== "" ? "Hide" : "Show"
                visible: pane.locked
                onClicked: {
                    if (pane.revealed !== "")
                        pane.revealed = "";
                    else
                        pane.showRequested();
                }
            }
            TonalButton {
                text: "Unlock…"
                visible: pane.locked && !pane.hiddenEntry
                onClicked: pane.lockRequested()
            }
            TonalButton {
                text: "Note"
                visible: !pane.hiddenEntry
                onClicked: pane.startNote()
            }
            TonalButton {
                text: "Actions"
                onClicked: pane.actionsRequested()
            }
            TonalButton {
                text: pane.qrVisible ? "Hide QR" : "QR"
                visible: pane.hasText
                onClicked: {
                    pane.toggleQr();
                    pane.focusRequested();
                }
            }
        }
        Row {
            anchors.right: parent.right
            spacing: 8
            visible: !pane.editing
            TonalButton {
                text: "Shortcut"
                visible: pane.offersKey && !pane.hiddenEntry
                onClicked: pane.keyRequested()
            }
            TonalButton {
                text: "Delete"
                danger: true
                onClicked: pane.deleteRequested()
            }
            TonalButton {
                text: pane.item && pane.item.pinned ? "Unpin" : "Pin"
                visible: !pane.hiddenEntry
                onClicked: pane.pinRequested()
            }
            TonalButton {
                text: "Copy"
                filled: true
                onClicked: pane.copyRequested()
            }
        }
        Chip {
            id: templateChip
            anchors.right: parent.right
            visible: pane.creating && /\{\{\s*(date|time|clipboard|ask)\b[^{}\n]*\}\}/.test(textView.text)
            toggle: true
            label: "Use as a template"
            onClicked: {
                selected = !selected;
                textView.forceActiveFocus();
            }
        }
        Row {
            anchors.right: parent.right
            spacing: 8
            visible: pane.editing
            TonalButton {
                text: "Cancel"
                onClicked: pane.cancelEdit()
            }
            TonalButton {
                text: "Save and copy"
                visible: pane.creating
                onClicked: pane.saveNew(true)
            }
            TonalButton {
                text: "Copy"
                visible: pane.filling && pane.fillMode === "paste"
                onClicked: pane.submitTemplate(true, -1)
            }
            TonalButton {
                text: pane.fillMode === "paste" ? "Paste" : "Copy"
                visible: pane.filling
                filled: true
                onClicked: pane.submitTemplate(false, -1)
            }
            TonalButton {
                text: "Save"
                visible: !pane.filling
                filled: true
                onClicked: pane.saveEdit()
            }
        }
    }

    Text {
        anchors.centerIn: parent
        visible: !pane.active
        text: "Nothing selected"
        color: Theme.fgSurfaceVariant
        font.pixelSize: 13
    }
}
