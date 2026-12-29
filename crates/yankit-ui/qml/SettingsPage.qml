import QtQuick
import dev.yankit

// The manager's Settings page: yankitd's config.toml as a form.
//
// Edits change a local draft only; Apply sends one `config.set` with just the
// keys that differ from what yankitd reported (and `actions` only if that list
// changed). yankitd validates, writes config.toml (keeping comments) and
// applies it live; its error message is shown here if it refuses.
Item {
    id: page
    required property ClipModel clips
    property Item dialogHost: page // dialogs cover this item
    property bool active // the page is shown

    // ------------------------------------------------------------ state
    property var original: null // effective config from yankitd (normalized)
    property var draft: null // the same with local edits
    property string path: ""
    property string loadError: ""
    property string applyError: ""
    property string statusText: ""
    property bool externalChange: false // changed elsewhere while we have edits
    property int generation: 0 // bumped to re-show values in the fields
    property var invalid: ({}) // "section.key" -> true while its text is invalid
    property int invalidCount: 0

    readonly property bool dirty: draft !== null && JSON.stringify(draft) !== JSON.stringify(original)
    readonly property bool canApply: dirty && invalidCount === 0 && clips.connected
    readonly property bool modal: actionDialog.visible || reloadDialog.visible || encryptionModal || lockDialog.visible
    property bool encryptionModal // set from the form, which is loaded separately
    readonly property var h: draft ? draft.history : ({})
    readonly property var priv: draft ? draft.privacy : ({})

    property string lockMessage // what became of the password for locked entries
    LockDialog {
        id: lockDialog
        parent: page.dialogHost
        clips: page.clips
        onFailed: message => page.lockMessage = message
        onFinished: what => {
            page.lockMessage = what;
            page.forceActiveFocus();
        }
    }

    readonly property var sizeKeys: ["max_total_size", "max_text_size", "max_image_size"]
    readonly property var kindOptions: [
        { label: "Text", value: "text" },
        { label: "Links", value: "url" },
        { label: "Code", value: "code" },
        { label: "Colors", value: "color" },
        { label: "Images", value: "image" },
        { label: "Files", value: "files" },
        { label: "Other", value: "other" }
    ]
    readonly property var builtins: [
        { name: "Open", what: "Links and files: open them in the default app" },
        { name: "Trim whitespace", what: "Text: remove spaces and line breaks at both ends" },
        { name: "Join lines", what: "Text: put all lines on one line" },
        { name: "UPPER CASE", what: "Text: convert to upper case" },
        { name: "lower case", what: "Text: convert to lower case" }
    ]

    function clone(v) {
        return JSON.parse(JSON.stringify(v));
    }
    function normalizeAction(a) {
        return {
            name: a.name || "",
            regex: a.regex || "",
            kinds: a.kinds || [],
            command: a.command || "",
            output: a.output || "ignore"
        };
    }
    function normalize(cfg) {
        return {
            history: cfg.history || {},
            privacy: cfg.privacy || {},
            ui: cfg.ui || {},
            paste: cfg.paste || {},
            ocr: cfg.ocr || {},
            qr: cfg.qr || {},
            scripts: cfg.scripts || {},
            actions: (cfg.actions || []).map(normalizeAction)
        };
    }

    // A value as written to config.toml: readable units where exact.
    function wire(key, v) {
        if (sizeKeys.indexOf(key) >= 0) {
            if (v <= 0)
                return 0;
            for (const [unit, n] of [["GiB", 1 << 30], ["MiB", 1 << 20], ["KiB", 1 << 10]])
                if (v % n === 0)
                    return (v / n) + unit;
            return v;
        }
        if (key === "max_age" || key === "clear_after" || key === "relock_after") {
            if (v <= 0)
                return 0;
            if (v % 86400 === 0)
                return (v / 86400) + "d";
            if (v % 3600 === 0)
                return (v / 3600) + "h";
            return v;
        }
        return v;
    }

    function setLoaded(r) {
        if (active)
            page.forceActiveFocus(); // fields being edited take the new values too
        path = r.path || "";
        original = normalize(r.config || {});
        draft = clone(original);
        invalid = {};
        invalidCount = 0;
        externalChange = false;
        applyError = "";
        loadError = "";
        generation++;
        loadScripts();
    }

    function parse(text) {
        try {
            return JSON.parse(text);
        } catch (e) {
            return { error: "unexpected reply: " + e };
        }
    }

    function load() {
        const r = parse(clips.configGet());
        if (r.error) {
            loadError = r.error;
            return false;
        }
        setLoaded(r);
        return true;
    }

    function revert() {
        if (original === null)
            return;
        page.forceActiveFocus();
        draft = clone(original);
        invalid = {};
        invalidCount = 0;
        applyError = "";
        statusText = "";
        generation++;
    }

    // Send the changes. Returns true on success.
    function apply() {
        if (!dirty)
            return true;
        if (invalidCount > 0) {
            applyError = "Fix the highlighted fields first.";
            return false;
        }
        const values = {};
        for (const section of ["history", "privacy", "ui", "paste", "ocr", "qr", "scripts"]) {
            for (const key of Object.keys(draft[section])) {
                if (JSON.stringify(draft[section][key]) === JSON.stringify(original[section][key]))
                    continue;
                if (!values[section])
                    values[section] = {};
                values[section][key] = wire(key, draft[section][key]);
            }
        }
        const params = { values: values };
        if (JSON.stringify(draft.actions) !== JSON.stringify(original.actions))
            params.actions = draft.actions;
        const r = parse(clips.configSet(JSON.stringify(params)));
        if (r.error) {
            applyError = r.error;
            statusText = "";
            return false;
        }
        setLoaded(r);
        statusText = "Settings saved";
        return true;
    }

    function reloadFromFile() {
        const r = parse(clips.configReload());
        if (r.error) {
            applyError = r.error;
            statusText = "";
            return;
        }
        setLoaded(r);
        statusText = "Reloaded from " + (path || "the config file");
    }

    function set(section, key, value) {
        const d = clone(draft);
        d[section][key] = value;
        draft = d;
        statusText = "";
    }
    function addRule(field) {
        const rules = priv.ignore_text ?? [];
        if (field.text === "")
            return;
        if (rules.indexOf(field.text) < 0)
            set("privacy", "ignore_text", rules.concat([field.text]));
        field.text = "";
    }
    function setInvalid(key, bad) {
        const m = Object.assign({}, invalid);
        if (bad)
            m[key] = true;
        else
            delete m[key];
        invalid = m;
        invalidCount = Object.keys(m).length;
    }
    function setActions(list) {
        const d = clone(draft);
        d.actions = list;
        draft = d;
        statusText = "";
    }

    onActiveChanged: {
        if (!active)
            return;
        if (dirty)
            loadScripts();
        else
            load();
    }

    // ------------------------------------------------------------ Lua scripts
    // What yankitd loaded: [{name, error?, capture_hooks, actions, timers, missing?}].
    // Permissions are settings: they come from the draft.
    property var scripts: []
    property string scriptsError: ""
    readonly property string scriptsDir: path.lastIndexOf("/") > 0 ? path.slice(0, path.lastIndexOf("/")) + "/scripts" : ""

    function loadScripts() {
        const r = parse(clips.scripts());
        scriptsError = r.error || "";
        const list = r.scripts || [];
        // Permissions of files that are gone would apply to a new file of that name.
        if (r.dir && original)
            for (const name of Object.keys(original.scripts))
                if (allowed(original, name).length > 0 && !list.some(s => s.name === name))
                    list.push({ name: name, missing: true });
        scripts = list;
    }
    function allowed(cfg, name) {
        return cfg?.scripts[name]?.capabilities ?? [];
    }
    function setAllowed(name, capability, on) {
        const now = allowed(draft, name);
        const list = ["exec", "net", "fs"].filter(c => c === capability ? on : now.indexOf(c) >= 0);
        const before = allowed(original, name);
        const d = clone(draft);
        if (list.length !== before.length || list.some(c => before.indexOf(c) < 0))
            d.scripts[name] = { capabilities: list };
        else if (original.scripts[name])
            d.scripts[name] = clone(original.scripts[name]); // back to how it was: not a change
        else
            delete d.scripts[name];
        draft = d;
        statusText = "";
    }
    function scriptSummary(s) {
        if (s.missing)
            return "Not in the scripts folder, but still has permissions";
        const parts = [];
        if (s.capture_hooks > 0)
            parts.push("sees every new copy");
        if (s.actions.length > 0)
            parts.push((s.actions.length === 1 ? "action: " : "actions: ") + s.actions.join(", "));
        if (s.timers > 0)
            parts.push(s.timers === 1 ? "1 timer" : s.timers + " timers");
        const t = parts.join("  ·  ");
        return t.charAt(0).toUpperCase() + t.slice(1);
    }
    function openScriptsFolder() {
        const err = clips.makeFolder(scriptsDir);
        if (err !== "")
            scriptsError = err;
        else
            Qt.openUrlExternally("file://" + scriptsDir.split("/").map(encodeURIComponent).join("/"));
    }

    Connections {
        target: page.clips
        function onScriptsChanged() {
            if (page.active)
                page.loadScripts();
        }
        function onConfigChanged() {
            if (page.original === null && !page.active)
                return;
            if (!page.dirty) {
                page.load();
                return;
            }
            // Only warn if the settings really differ from what the edits started from.
            const r = page.parse(page.clips.configGet());
            if (!r.error && JSON.stringify(page.normalize(r.config || {})) !== JSON.stringify(page.original))
                page.externalChange = true;
        }
        function onConnectedChanged() {
            if (page.clips.connected && page.active && !page.dirty)
                page.load();
        }
    }

    Shortcut {
        sequences: [StandardKey.Save]
        enabled: page.active && !page.modal && page.canApply
        onActivated: page.apply()
    }

    // ------------------------------------------------------------ action editor
    property int editIndex: -1 // -1: a new action
    property var editKinds: []
    property string editOutput: "ignore"
    property string editError: ""

    function editAction(index) {
        const a = index >= 0 ? draft.actions[index] : normalizeAction({});
        editIndex = index;
        editKinds = a.kinds.slice();
        editOutput = a.output;
        editError = "";
        actionDialog.open();
        editName.text = a.name;
        editRegex.text = a.regex;
        editCommand.text = a.command;
        editName.input.forceActiveFocus();
    }
    function saveAction() {
        const a = {
            name: editName.text.trim(),
            regex: editRegex.text,
            kinds: kindOptions.map(o => o.value).filter(k => editKinds.indexOf(k) >= 0),
            command: editCommand.text.trim(),
            output: editOutput
        };
        if (a.name === "") {
            editError = "Give the action a name.";
            editName.input.forceActiveFocus();
            return;
        }
        if (a.command === "") {
            editError = "Enter the command to run.";
            editCommand.input.forceActiveFocus();
            return;
        }
        const list = clone(draft.actions);
        if (editIndex >= 0)
            list[editIndex] = a;
        else
            list.push(a);
        setActions(list);
        actionDialog.close();
        page.forceActiveFocus();
    }
    function deleteAction(index) {
        const list = clone(draft.actions);
        list.splice(index, 1);
        setActions(list);
    }
    function moveAction(index, delta) {
        const to = index + delta;
        if (to < 0 || to >= draft.actions.length)
            return;
        const list = clone(draft.actions);
        const [a] = list.splice(index, 1);
        list.splice(to, 0, a);
        setActions(list);
    }
    function kindLabel(k) {
        const o = kindOptions.find(o => o.value === k);
        return o ? o.label : k;
    }
    function actionSummary(a) {
        const parts = [];
        if (a.regex !== "")
            parts.push("text matching " + a.regex);
        if (a.kinds.length > 0)
            parts.push(a.kinds.map(kindLabel).join(", "));
        if (parts.length === 0)
            parts.push("any text");
        parts.push(a.output === "copy" ? "copies the output" : "runs in the background");
        return parts.join("  ·  ");
    }

    // ------------------------------------------------------------ layout
    // Not connected / not loaded.
    Column {
        anchors.centerIn: parent
        width: Math.min(parent.width - 48, 420)
        spacing: 10
        visible: page.draft === null
        ThemeIcon {
            anchors.horizontalCenter: parent.horizontalCenter
            icon: "warning"
            size: 48
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: !page.clips.connected ? "yankitd is not running" : "Cannot load the settings"
            color: Theme.fgSurface
            font.pixelSize: 18
            font.weight: Font.Medium
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: !page.clips.connected ? "Start it with “yankitd &” (or enable its systemd user service). This page loads when it is reachable." : page.loadError
            color: Theme.fgSurfaceVariant
            font.pixelSize: 13
        }
        TonalButton {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Try again"
            onClicked: page.load()
        }
    }

    Flickable {
        id: flick
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: messages.visible ? messages.top : bottomBar.top
        anchors.bottomMargin: 8
        visible: page.draft !== null
        clip: true
        contentWidth: width
        contentHeight: form.height + 24
        boundsBehavior: Flickable.StopAtBounds

        // Clicking empty space ends editing in a field.
        MouseArea {
            width: flick.contentWidth
            height: Math.max(flick.contentHeight, flick.height)
            onPressed: mouse => {
                page.forceActiveFocus();
                mouse.accepted = false;
            }
        }

        Loader {
            id: form
            x: Math.round((flick.width - width) / 2)
            width: Math.min(760, flick.width - 32)
            active: page.draft !== null
            sourceComponent: formComponent
        }
    }

    // Scroll indicator.
    Rectangle {
        visible: flick.visible && flick.contentHeight > flick.height
        anchors.right: flick.right
        anchors.rightMargin: 4
        y: flick.y + flick.visibleArea.yPosition * flick.height
        width: 6
        height: Math.max(24, flick.visibleArea.heightRatio * flick.height)
        radius: 3
        color: Theme.outlineVariant
        opacity: 0.7
    }

    Component {
        id: formComponent

        Column {
            width: parent ? parent.width : 0
            spacing: 4

            // ------------------------------------------------ changed elsewhere
            Rectangle {
                width: parent.width
                visible: page.externalChange
                height: visible ? extRow.height + 20 : 0
                radius: Theme.radiusMedium
                color: Theme.tertiaryContainer
                Text {
                    anchors.left: parent.left
                    anchors.leftMargin: 16
                    anchors.right: extRow.left
                    anchors.rightMargin: 12
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Settings changed elsewhere (for example with “yankit config”). Reload to see them; your unsaved edits here are then discarded."
                    color: Theme.fgTertiaryContainer
                    font.pixelSize: 13
                    wrapMode: Text.Wrap
                }
                Row {
                    id: extRow
                    anchors.right: parent.right
                    anchors.rightMargin: 10
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 6
                    TonalButton {
                        text: "Keep my edits"
                        color: "transparent"
                        onClicked: page.externalChange = false
                    }
                    TonalButton {
                        text: "Reload"
                        filled: true
                        onClicked: page.load()
                    }
                }
            }

            // ------------------------------------------------ shortcut
            SettingsCard {
                title: "Shortcut"

                SettingRow {
                    divider: false
                    label: "Open the history with"
                    description: shortcut.message !== "" ? shortcut.message
                        : !shortcut.supported ? "Set a key that runs “yankit toggle” in your desktop's keyboard settings."
                        : "Click, then press the keys. This takes effect at once."
                    ShortcutField {
                        id: shortcut
                        clips: page.clips
                    }
                }
            }

            // ------------------------------------------------ pasting
            SettingsCard {
                title: "Pasting"

                SettingRow {
                    id: pasteRow
                    readonly property var status: JSON.parse(page.clips.pasteStatus())
                    divider: false
                    label: "Paste the chosen entry"
                    description: status.unsupported ? "Not available: " + status.unsupported + "."
                        : "Enter pastes into the window you came from, and Ctrl+Enter only copies. Other programs can then ask yankit to paste, too."
                    ToggleSwitch {
                        checked: page.draft?.paste.enabled ?? false
                        onToggled: v => page.set("paste", "enabled", v)
                    }
                }
                SettingRow {
                    dim: !page.draft?.paste.enabled
                    label: "Keys to send"
                    description: page.draft?.paste.keys === "shift+insert" ? "Works in most programs and terminals. It also replaces the mouse selection." : "Sent by position: the V key of a US keyboard."
                    SegmentedControl {
                        options: [
                            { label: "Shift+Insert", value: "shift+insert" },
                            { label: "Ctrl+V", value: "ctrl+v" },
                            { label: "Ctrl+Shift+V", value: "ctrl+shift+v" }
                        ]
                        value: page.draft?.paste.keys ?? "shift+insert"
                        onPicked: v => page.set("paste", "keys", v)
                    }
                }
                SettingRow {
                    dim: !page.draft?.paste.enabled
                    label: "Paste several lines"
                    description: "Some terminals run each line as a command. When off, such entries are only copied."
                    ToggleSwitch {
                        checked: page.draft?.paste.multiline ?? true
                        onToggled: v => page.set("paste", "multiline", v)
                    }
                }
            }

            // ------------------------------------------------ appearance
            SettingsCard {
                title: "Appearance"

                SettingRow {
                    divider: false
                    label: "Style"
                    description: page.draft?.ui.style === "glass" ? "Translucent, with the background blurred if the desktop supports it." : "Shapes and spacing. Automatic uses the Plasma style in a KDE session."
                    SegmentedControl {
                        options: [
                            { label: "Automatic", value: "auto" },
                            { label: "Material", value: "material" },
                            { label: "Plasma", value: "plasma" },
                            { label: "Glass", value: "glass" }
                        ]
                        value: page.draft?.ui.style ?? "auto"
                        onPicked: v => page.set("ui", "style", v)
                    }
                }
                SettingRow {
                    label: "Colors"
                    description: ({
                            system: "Plasma's color scheme and accent color, followed live.",
                            scheme: "~/.config/yankit/theme.json, or Caelestia's current scheme.",
                            builtin: "yankit's own dark colors."
                        })[page.draft?.ui.palette] ?? "Your theme.json if you have one, otherwise colors that suit the style."
                    SegmentedControl {
                        options: [
                            { label: "Automatic", value: "auto" },
                            { label: "System", value: "system" },
                            { label: "Theme file", value: "scheme" },
                            { label: "Built-in", value: "builtin" }
                        ]
                        value: page.draft?.ui.palette ?? "auto"
                        onPicked: v => page.set("ui", "palette", v)
                    }
                }
                SettingRow {
                    label: "Icons"
                    description: "Automatic uses your system icons with the Plasma style, and Phosphor icons otherwise."
                    SegmentedControl {
                        options: [
                            { label: "Automatic", value: "auto" },
                            { label: "System", value: "system" },
                            { label: "Phosphor", value: "phosphor" }
                        ]
                        value: page.draft?.ui.icons ?? "auto"
                        onPicked: v => page.set("ui", "icons", v)
                    }
                }
                SettingRow {
                    label: "Pinned entries on top"
                    description: "The latest copy is still what the popup selects when it opens."
                    ToggleSwitch {
                        checked: page.draft?.ui.pins_on_top ?? true
                        onToggled: v => page.set("ui", "pins_on_top", v)
                    }
                }
                SettingRow {
                    label: "Preview of formatted text"
                    description: "For text copied from web pages and documents. Pictures are never loaded."
                    SegmentedControl {
                        options: [
                            { label: "Formatted", value: "formatted" },
                            { label: "Plain", value: "plain" }
                        ]
                        value: page.draft?.ui.preview_format ?? "formatted"
                        onPicked: v => page.set("ui", "preview_format", v)
                    }
                }
                SettingRow {
                    label: "Tray icon"
                    description: "Click it to open the history; middle-click pauses or resumes recording."
                    SegmentedControl {
                        options: [
                            { label: "While paused", value: "paused" },
                            { label: "Always", value: "always" },
                            { label: "Never", value: "never" }
                        ]
                        value: page.draft?.ui.tray ?? "paused"
                        onPicked: v => page.set("ui", "tray", v)
                    }
                }
            }

            // ------------------------------------------------ history
            SettingsCard {
                title: "History"

                SettingRow {
                    divider: false
                    label: "Keep at most"
                    description: "The oldest unpinned entries are removed beyond this many. 0 keeps any number."
                    NumberField {
                        width: 150
                        suffix: "entries"
                        value: page.h.max_entries
                        generation: page.generation
                        onEdited: v => page.set("history", "max_entries", v)
                        onValidChanged: page.setInvalid("history.max_entries", !valid)
                    }
                }
                SettingRow {
                    label: "Total size limit"
                    description: "The oldest unpinned entries are removed when the history grows past this. 0 means no limit."
                    SizeField {
                        bytes: page.h.max_total_size
                        generation: page.generation
                        onEdited: b => page.set("history", "max_total_size", b)
                        onValidChanged: page.setInvalid("history.max_total_size", !valid)
                    }
                }
                SettingRow {
                    label: "Delete entries older than"
                    description: page.h.max_age > 0 ? "Entries not copied for this long are removed." : "Off: entries are kept until one of the limits above removes them."
                    Row {
                        spacing: 12
                        NumberField {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 120
                            visible: page.h.max_age > 0
                            suffix: "days"
                            decimals: true
                            unitScale: 86400
                            value: page.h.max_age
                            generation: page.generation
                            onEdited: v => page.set("history", "max_age", v)
                            onValidChanged: page.setInvalid("history.max_age", !valid && visible)
                            onVisibleChanged: page.setInvalid("history.max_age", !valid && visible)
                        }
                        ToggleSwitch {
                            anchors.verticalCenter: parent.verticalCenter
                            checked: page.h.max_age > 0
                            onToggled: on => page.set("history", "max_age", on ? 30 * 86400 : 0)
                        }
                    }
                }
                SettingRow {
                    label: "Largest text to keep"
                    description: "Copied text longer than this is not recorded."
                    SizeField {
                        bytes: page.h.max_text_size
                        generation: page.generation
                        onEdited: b => page.set("history", "max_text_size", b)
                        onValidChanged: page.setInvalid("history.max_text_size", !valid)
                    }
                }
                SettingRow {
                    label: "Largest image to keep"
                    description: "Copied images bigger than this are not recorded."
                    dim: page.h.ignore_images === true
                    SizeField {
                        bytes: page.h.max_image_size
                        generation: page.generation
                        onEdited: b => page.set("history", "max_image_size", b)
                        onValidChanged: page.setInvalid("history.max_image_size", !valid)
                    }
                }
                SettingRow {
                    label: "Ignore images"
                    description: "Don't record copied images at all."
                    ToggleSwitch {
                        checked: page.h.ignore_images === true
                        onToggled: on => page.set("history", "ignore_images", on)
                    }
                }
                SettingRow {
                    label: "Skip whitespace-only copies"
                    description: "Copies that are only spaces, tabs or line breaks are not recorded."
                    ToggleSwitch {
                        checked: page.h.skip_whitespace === true
                        onToggled: on => page.set("history", "skip_whitespace", on)
                    }
                }
                SettingRow {
                    label: "Keep the clipboard from being empty"
                    description: "When the app you copied from closes, yankit puts what you copied back on the clipboard."
                    ToggleSwitch {
                        checked: page.h.prevent_empty === true
                        onToggled: on => page.set("history", "prevent_empty", on)
                    }
                }
            }

            // ------------------------------------------------ mouse selections
            SettingsCard {
                id: selCard
                title: "Mouse selections"
                subtitle: "Text you highlight with the mouse (the primary selection, pasted with middle-click)."
                property bool advanced: false

                SettingRow {
                    divider: false
                    label: "Record text you highlight"
                    description: page.h.ignore_primary === false ? "On: highlighted text is saved to the history, like copied text." : "Off (default): only text you copy is saved; highlighting text never adds it to the history."
                    ToggleSwitch {
                        checked: page.h.ignore_primary === false
                        onToggled: on => page.set("history", "ignore_primary", !on)
                    }
                }
                SettingRow {
                    label: "Sync clipboard and selection"
                    description: {
                        switch (page.h.sync) {
                        case "to_selection":
                            return "Copying also sets the selection, so middle-click pastes your last copy (including entries copied from yankit).";
                        case "both":
                            return "Copying sets the selection, and highlighting text replaces the clipboard. Highlights are still not recorded unless “Record text you highlight” is on.";
                        default:
                            return "The clipboard and the selection are independent.";
                        }
                    }
                    SegmentedControl {
                        options: [
                            { label: "Off", value: "off" },
                            { label: "Copy → selection", value: "to_selection" },
                            { label: "Both ways", value: "both" }
                        ]
                        value: page.h.sync
                        onPicked: v => page.set("history", "sync", v)
                    }
                }

                // Advanced (collapsed).
                Item {
                    width: parent.width
                    height: 44
                    Rectangle {
                        anchors.top: parent.top
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.leftMargin: 20
                        anchors.rightMargin: 20
                        height: 1
                        color: Theme.outlineVariant
                        opacity: 0.6
                    }
                    Rectangle {
                        anchors.fill: parent
                        anchors.topMargin: 1
                        radius: Theme.radiusCard
                        color: Theme.fgSurface
                        opacity: advArea.containsMouse ? 0.05 : 0
                    }
                    ThemeIcon {
                        id: advCaret
                        anchors.left: parent.left
                        anchors.leftMargin: 20
                        anchors.verticalCenter: parent.verticalCenter
                        icon: selCard.advanced ? "expanded" : "collapsed"
                    }
                    Text {
                        anchors.left: advCaret.right
                        anchors.leftMargin: 6
                        anchors.verticalCenter: parent.verticalCenter
                        text: "Advanced"
                        color: Theme.fgSurfaceVariant
                        font.pixelSize: 13
                        font.weight: Font.Medium
                    }
                    MouseArea {
                        id: advArea
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: selCard.advanced = !selCard.advanced
                    }
                }
                SettingRow {
                    visible: selCard.advanced
                    label: "Settle time"
                    description: "A highlight must stay unchanged this long before it is recorded. Used only while recording highlights."
                    dim: page.h.ignore_primary !== false
                    NumberField {
                        width: 120
                        suffix: "ms"
                        value: page.h.primary_settle_ms
                        generation: page.generation
                        onEdited: v => page.set("history", "primary_settle_ms", v)
                        onValidChanged: page.setInvalid("history.primary_settle_ms", !valid)
                    }
                }
                SettingRow {
                    visible: selCard.advanced
                    label: "Merge adjusted highlights within"
                    description: "Extending or shrinking a highlight within this time replaces the previous one instead of adding another. Used only while recording highlights."
                    dim: page.h.ignore_primary !== false
                    NumberField {
                        width: 120
                        suffix: "s"
                        value: page.h.primary_merge_secs
                        generation: page.generation
                        onEdited: v => page.set("history", "primary_merge_secs", v)
                        onValidChanged: page.setInvalid("history.primary_merge_secs", !valid)
                    }
                }
            }

            // ------------------------------------------------ images
            SettingsCard {
                id: imagesCard
                title: "Images"
                property var status: ({})
                readonly property var languages: page.draft?.ocr.languages ?? []
                readonly property var missing: languages.filter(l => (status.installed ?? []).indexOf(l) < 0)
                readonly property bool on: page.draft?.ocr.enabled ?? false

                function refresh() {
                    status = page.parse(page.clips.ocrStatus());
                }
                // Looked up again each time the page opens: it may be installed now.
                Component.onCompleted: refresh()
                Connections {
                    target: page
                    function onActiveChanged() {
                        if (page.active)
                            imagesCard.refresh();
                    }
                    function onOriginalChanged() {
                        imagesCard.refresh();
                    }
                }
                Timer {
                    interval: 1500
                    repeat: true
                    running: page.active && imagesCard.status.enabled === true && imagesCard.status.waiting > 0
                    onTriggered: imagesCard.refresh()
                }

                SettingRow {
                    divider: false
                    label: "Find the text in images"
                    description: {
                        const s = imagesCard.status;
                        if (s.error)
                            return s.error;
                        if (s.state === "no_program")
                            return "Needs Tesseract, which is not installed. Arch: tesseract and tesseract-data-eng. Debian and Ubuntu: tesseract-ocr. Then open this page again.";
                        const what = "Search finds screenshots by the words in them. Images are read in the background and never leave this computer.";
                        if (!s.enabled)
                            return what;
                        const n = [s.read + " read"];
                        if (s.waiting > 0)
                            n.push(s.waiting + " waiting");
                        if (s.failed > 0)
                            n.push(s.failed + " could not be read");
                        return what + "\n" + n.join("  ·  ");
                    }
                    ToggleSwitch {
                        // It can always be switched off.
                        enabled: imagesCard.on || imagesCard.status.state !== "no_program"
                        checked: imagesCard.on
                        onToggled: v => page.set("ocr", "enabled", v)
                    }
                }
                SettingRow {
                    label: "Read QR codes"
                    description: "The link or text in a QR code is shown below the image and found by the search."
                    ToggleSwitch {
                        checked: page.draft?.qr.enabled ?? false
                        onToggled: v => page.set("qr", "enabled", v)
                    }
                }
                SettingRow {
                    visible: imagesCard.status.state !== "no_program" && (imagesCard.status.installed ?? []).length > 0
                    dim: !imagesCard.on
                    label: "Languages in images"
                    description: imagesCard.missing.length > 0
                        ? "Not installed: " + imagesCard.missing.join(", ") + ". Images wait until it is, or until you remove it here."
                        : "More languages are separate packages, such as tesseract-data-deu (Arch) or tesseract-ocr-deu (Debian). Each one makes reading slower."
                    Flow {
                        width: Math.min(300, implicitWidth)
                        spacing: 6
                        Repeater {
                            model: (imagesCard.status.installed ?? []).concat(imagesCard.missing)
                            Chip {
                                required property string modelData
                                toggle: true
                                label: modelData
                                selected: imagesCard.languages.indexOf(modelData) >= 0
                                onClicked: {
                                    const l = selected ? imagesCard.languages.filter(x => x !== modelData) : imagesCard.languages.concat([modelData]);
                                    if (l.length > 0)
                                        page.set("ocr", "languages", l);
                                }
                            }
                        }
                    }
                }
            }

            // ------------------------------------------------ privacy
            SettingsCard {
                title: "Privacy"

                SettingRow {
                    divider: false
                    label: "Respect password managers"
                    description: page.priv.respect_secret_hint === false ? "Off: passwords copied from a password manager are stored like anything else." : "Never store content that a password manager marks as secret."
                    ToggleSwitch {
                        checked: page.priv.respect_secret_hint !== false
                        onToggled: on => page.set("privacy", "respect_secret_hint", on)
                    }
                }
                SettingRow {
                    label: "Empty the clipboard after a copy"
                    description: page.priv.clear_after > 0 ? "This long after each copy. Entries stay in the history." : "Off: a copy stays on the clipboard until the next one."
                    Row {
                        spacing: 12
                        NumberField {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 130
                            visible: page.priv.clear_after > 0
                            suffix: "minutes"
                            decimals: true
                            unitScale: 60
                            value: page.priv.clear_after
                            generation: page.generation
                            onEdited: v => page.set("privacy", "clear_after", v)
                            onValidChanged: page.setInvalid("privacy.clear_after", !valid && visible)
                            onVisibleChanged: page.setInvalid("privacy.clear_after", !valid && visible)
                        }
                        ToggleSwitch {
                            anchors.verticalCenter: parent.verticalCenter
                            checked: page.priv.clear_after > 0
                            onToggled: on => page.set("privacy", "clear_after", on ? 300 : 0)
                        }
                    }
                }
                SettingRow {
                    label: "Password for locked entries"
                    description: page.lockMessage !== "" ? page.lockMessage : "For locked entries (Ctrl+L), of which only the name is shown, and hidden groups (Ctrl+G)."
                    TonalButton {
                        text: "Change…"
                        onClicked: {
                            page.lockMessage = "";
                            lockDialog.change();
                        }
                    }
                }
                SettingRow {
                    label: "Ask for this password again"
                    description: page.priv.relock_after > 0 ? "This long after a locked entry was last used, and when the screen locks." : "Only when the screen locks or the computer sleeps."
                    Row {
                        spacing: 12
                        NumberField {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 130
                            visible: page.priv.relock_after > 0
                            suffix: "minutes"
                            decimals: true
                            unitScale: 60
                            value: page.priv.relock_after
                            generation: page.generation
                            onEdited: v => page.set("privacy", "relock_after", v)
                            onValidChanged: page.setInvalid("privacy.relock_after", !valid && visible)
                            onVisibleChanged: page.setInvalid("privacy.relock_after", !valid && visible)
                        }
                        ToggleSwitch {
                            anchors.verticalCenter: parent.verticalCenter
                            checked: page.priv.relock_after > 0
                            onToggled: on => page.set("privacy", "relock_after", on ? 300 : 0)
                        }
                    }
                }
                SettingRow {
                    label: "Never save text that matches"
                    description: "Regular expressions, such as ^gh[pousr]_\\w+$ for GitHub tokens. Matching copies stay on the clipboard but are not saved. Entries saved earlier are kept."
                    Row {
                        spacing: 8
                        InputField {
                            id: newRule
                            width: 220
                            mono: true
                            placeholder: "regular expression"
                            onAccepted: page.addRule(newRule)
                        }
                        TonalButton {
                            anchors.verticalCenter: parent.verticalCenter
                            text: "Add"
                            enabled: newRule.text !== ""
                            onClicked: page.addRule(newRule)
                        }
                    }
                }
                Repeater {
                    model: page.priv.ignore_text ?? []
                    Item {
                        id: ruleRow
                        required property string modelData
                        required property int index
                        width: parent ? parent.width : 0
                        height: 40
                        Text {
                            anchors.left: parent.left
                            anchors.leftMargin: 36
                            anchors.right: removeRule.left
                            anchors.rightMargin: 16
                            anchors.verticalCenter: parent.verticalCenter
                            text: ruleRow.modelData
                            textFormat: Text.PlainText
                            color: Theme.fgSurface
                            font.pixelSize: 13
                            font.family: Theme.monoFamily
                            elide: Text.ElideRight
                        }
                        TonalButton {
                            id: removeRule
                            anchors.right: parent.right
                            anchors.rightMargin: 20
                            anchors.verticalCenter: parent.verticalCenter
                            text: "Remove"
                            onClicked: page.set("privacy", "ignore_text", page.priv.ignore_text.filter((r, i) => i !== ruleRow.index))
                        }
                    }
                }
                SettingRow {
                    label: "Encrypt the history"
                    description: encryption.description
                    EncryptionField {
                        id: encryption
                        onModalChanged: page.encryptionModal = modal
                        Component.onDestruction: page.encryptionModal = false
                        clips: page.clips
                        dialogHost: page.dialogHost
                    }
                }
            }

            // ------------------------------------------------ actions
            SettingsCard {
                title: "Actions"
                subtitle: "Commands offered for matching entries in the popup and the manager (Ctrl+O), and by “yankit run”."

                Repeater {
                    model: page.draft ? page.draft.actions : []
                    Item {
                        id: actRow
                        required property var modelData
                        required property int index
                        width: parent ? parent.width : 0
                        height: actTexts.implicitHeight + 24

                        Rectangle {
                            visible: actRow.index > 0
                            anchors.top: parent.top
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.leftMargin: 20
                            anchors.rightMargin: 20
                            height: 1
                            color: Theme.outlineVariant
                            opacity: 0.6
                        }
                        Column {
                            id: actTexts
                            anchors.left: parent.left
                            anchors.leftMargin: 20
                            anchors.right: actButtons.left
                            anchors.rightMargin: 16
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 3
                            Text {
                                width: parent.width
                                text: actRow.modelData.name
                                textFormat: Text.PlainText
                                color: Theme.fgSurface
                                font.pixelSize: 14
                                font.weight: Font.Medium
                                elide: Text.ElideRight
                            }
                            Text {
                                width: parent.width
                                text: page.actionSummary(actRow.modelData)
                                textFormat: Text.PlainText
                                color: Theme.fgSurfaceVariant
                                font.pixelSize: 12
                                elide: Text.ElideRight
                            }
                            Text {
                                width: parent.width
                                text: actRow.modelData.command
                                textFormat: Text.PlainText
                                color: Theme.fgSurfaceVariant
                                font.pixelSize: 12
                                font.family: Theme.monoFamily
                                elide: Text.ElideRight
                            }
                        }
                        Row {
                            id: actButtons
                            anchors.right: parent.right
                            anchors.rightMargin: 16
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 4
                            TonalButton {
                                icon: "up"
                                width: 36
                                color: "transparent"
                                visible: page.draft.actions.length > 1
                                enabled: actRow.index > 0
                                onClicked: page.moveAction(actRow.index, -1)
                            }
                            TonalButton {
                                icon: "down"
                                width: 36
                                color: "transparent"
                                visible: page.draft.actions.length > 1
                                enabled: actRow.index < page.draft.actions.length - 1
                                onClicked: page.moveAction(actRow.index, 1)
                            }
                            TonalButton {
                                text: "Edit"
                                onClicked: page.editAction(actRow.index)
                            }
                            TonalButton {
                                text: "Delete"
                                danger: true
                                onClicked: page.deleteAction(actRow.index)
                            }
                        }
                    }
                }
                Item {
                    width: parent.width
                    height: 64
                    Rectangle {
                        visible: page.draft.actions.length > 0
                        anchors.top: parent.top
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.leftMargin: 20
                        anchors.rightMargin: 20
                        height: 1
                        color: Theme.outlineVariant
                        opacity: 0.6
                    }
                    Text {
                        anchors.left: parent.left
                        anchors.leftMargin: 20
                        anchors.right: addButton.left
                        anchors.rightMargin: 16
                        anchors.verticalCenter: parent.verticalCenter
                        text: page.draft.actions.length === 0 ? "No actions of your own yet." : ""
                        color: Theme.fgSurfaceVariant
                        font.pixelSize: 13
                    }
                    TonalButton {
                        id: addButton
                        anchors.right: parent.right
                        anchors.rightMargin: 16
                        anchors.verticalCenter: parent.verticalCenter
                        text: "+  Add action"
                        onClicked: page.editAction(-1)
                    }
                }
            }

            // ------------------------------------------------ scripts
            SettingsCard {
                title: "Scripts"
                subtitle: "Lua scripts that change new copies or add actions. They can only run programs, use the network or keep files (in a folder of their own) if you allow it here. A script that may run programs can do anything you can, so read it first."

                SettingRow {
                    divider: false
                    label: "Run scripts"
                    description: page.scriptsDir
                    Row {
                        spacing: 12
                        TonalButton {
                            anchors.verticalCenter: parent.verticalCenter
                            visible: page.scriptsDir !== ""
                            text: "Open folder"
                            onClicked: page.openScriptsFolder()
                        }
                        ToggleSwitch {
                            anchors.verticalCenter: parent.verticalCenter
                            checked: page.draft?.scripts.enabled !== false
                            onToggled: on => page.set("scripts", "enabled", on)
                        }
                    }
                }

                Repeater {
                    model: page.scripts
                    ScriptRow {
                        required property var modelData
                        name: modelData.name
                        summary: page.scriptSummary(modelData)
                        error: modelData.error ?? ""
                        allowed: page.allowed(page.draft, modelData.name)
                        onAllow: (capability, on) => page.setAllowed(modelData.name, capability, on)
                    }
                }

                SettingRow {
                    visible: page.scripts.length === 0 && page.original?.scripts.enabled !== false
                    label: page.scriptsError !== "" ? "Cannot show the scripts" : "No scripts yet"
                    description: page.scriptsError !== "" ? page.scriptsError : "Put *.lua files in the folder; they show up here by themselves."
                }
            }

            SettingsCard {
                title: "Built-in actions"
                subtitle: "Always available where they apply; they can't be changed."

                Repeater {
                    model: page.builtins
                    SettingRow {
                        required property var modelData
                        required property int index
                        divider: index > 0
                        label: modelData.name
                        description: modelData.what
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ messages
    Rectangle {
        id: messages
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: bottomBar.top
        anchors.leftMargin: 16
        anchors.rightMargin: 16
        anchors.bottomMargin: 4
        readonly property bool isError: page.applyError !== ""
        visible: page.draft !== null && (isError || page.statusText !== "")
        height: msgText.implicitHeight + 16
        radius: Theme.radiusRow
        color: isError ? Theme.errorContainer : Theme.secondaryContainer
        Text {
            id: msgText
            anchors.left: parent.left
            anchors.right: msgClose.left
            anchors.leftMargin: 16
            anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            text: messages.isError ? "Not saved: " + page.applyError : page.statusText
            textFormat: Text.PlainText
            color: messages.isError ? Theme.fgErrorContainer : Theme.fgSecondaryContainer
            font.pixelSize: 13
            // Multi-line messages (regex errors) point at columns with a caret.
            font.family: text.indexOf("\n") >= 0 ? Theme.monoFamily : Qt.application.font.family
            maximumLineCount: 8
            wrapMode: Text.Wrap
            elide: Text.ElideRight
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
                    page.applyError = "";
                    page.statusText = "";
                }
            }
        }
    }

    // ------------------------------------------------------------ bottom bar
    Item {
        id: bottomBar
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: 20
        anchors.rightMargin: 16
        height: 56

        Column {
            anchors.left: parent.left
            anchors.right: reloadButton.left
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            spacing: 1
            Text {
                text: "Config file"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 11
            }
            Text {
                width: parent.width
                text: page.path || (page.draft ? "none (built-in defaults)" : "")
                textFormat: Text.PlainText
                color: Theme.fgSurface
                font.pixelSize: 12
                font.family: Theme.monoFamily
                elide: Text.ElideMiddle
            }
        }
        TonalButton {
            id: reloadButton
            anchors.right: applyRow.left
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: "Reload from file"
            color: "transparent"
            enabled: page.clips.connected
            onClicked: page.dirty ? reloadDialog.open() : page.reloadFromFile()
        }
        Row {
            id: applyRow
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8
            Text {
                anchors.verticalCenter: parent.verticalCenter
                visible: page.dirty
                text: page.invalidCount > 0 ? "Fix the highlighted fields" : "Unsaved changes"
                color: page.invalidCount > 0 ? Theme.error : Theme.fgSurfaceVariant
                font.pixelSize: 12
                rightPadding: 4
            }
            TonalButton {
                text: "Revert"
                enabled: page.dirty
                onClicked: page.revert()
            }
            TonalButton {
                text: "Apply"
                filled: true
                enabled: page.canApply
                onClicked: page.apply()
            }
        }
    }

    // ------------------------------------------------------------ dialogs
    ConfirmDialog {
        id: reloadDialog
        parent: page.dialogHost
        title: "Discard your changes?"
        text: "Reloading from the file replaces the unsaved edits on this page."
        confirmText: "Discard and reload"
        danger: true
        onAccepted: {
            close();
            page.reloadFromFile();
        }
        onRejected: close()
    }

    ConfirmDialog {
        id: actionDialog
        parent: page.dialogHost
        title: page.editIndex >= 0 ? "Edit action" : "New action"
        confirmText: page.editIndex >= 0 ? "Done" : "Add"
        onAccepted: page.saveAction()
        onRejected: {
            close();
            page.forceActiveFocus();
        }

        Column {
            width: parent ? parent.width : 0
            spacing: 6
            Keys.onEscapePressed: event => {
                actionDialog.rejected();
                event.accepted = true;
            }

            Text {
                text: "Name"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
            InputField {
                id: editName
                width: parent.width
                placeholder: "Shown in the actions menu"
                onAccepted: page.saveAction()
            }
            Text {
                topPadding: 6
                text: "Only for text matching (optional)"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
            InputField {
                id: editRegex
                width: parent.width
                mono: true
                placeholder: "regular expression, e.g. ^#?\\d+$"
                onAccepted: page.saveAction()
            }
            Text {
                topPadding: 6
                text: "Only for these kinds (optional; none selected: any)"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
            Flow {
                width: parent.width
                spacing: 6
                Repeater {
                    model: page.kindOptions
                    Chip {
                        required property var modelData
                        label: modelData.label
                        selected: page.editKinds.indexOf(modelData.value) >= 0
                        onClicked: {
                            const k = page.editKinds.slice();
                            const i = k.indexOf(modelData.value);
                            if (i >= 0)
                                k.splice(i, 1);
                            else
                                k.push(modelData.value);
                            page.editKinds = k;
                        }
                    }
                }
            }
            Text {
                topPadding: 6
                text: "Command"
                color: Theme.fgSurfaceVariant
                font.pixelSize: 12
            }
            InputField {
                id: editCommand
                width: parent.width
                mono: true
                placeholder: "e.g. kate --stdin"
                onAccepted: page.saveAction()
            }
            Text {
                width: parent.width
                text: "Runs with sh -c. The text is on stdin and in $YANKIT_TEXT, the entry's ID in $YANKIT_ID. %s stands for the text as one word (bare or inside \"…\" or '…'); copied text never runs as shell code. %% is a literal %, so write %%s for a literal %s. Text over 100 KiB is only on stdin."
                textFormat: Text.PlainText
                color: Theme.fgSurfaceVariant
                font.pixelSize: 11
                wrapMode: Text.Wrap
                lineHeight: 1.1
            }
            Item {
                width: parent.width
                height: 44
                Text {
                    anchors.left: parent.left
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Output"
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                }
                SegmentedControl {
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    compact: true
                    options: [
                        { label: "Ignore (keep running)", value: "ignore" },
                        { label: "Copy the output", value: "copy" }
                    ]
                    value: page.editOutput
                    onPicked: v => page.editOutput = v
                }
            }
            Text {
                width: parent.width
                visible: page.editError !== ""
                textFormat: Text.PlainText
                text: page.editError
                color: Theme.error
                font.pixelSize: 12
                wrapMode: Text.Wrap
            }
        }
    }
}
