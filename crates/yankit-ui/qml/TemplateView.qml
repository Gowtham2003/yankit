import QtQuick
import dev.yankit

// A template as it will be filled in, below the questions it asks (only
// while `filling`).
Flickable {
    id: view
    required property ClipModel clips
    property int row: -1
    property bool filling
    property var asks: []
    property var parts: []
    property string problem: "" // why it cannot be filled now
    property var values: ({})
    signal submitted(bool copyOnly, int scanCode)
    signal cancelled

    contentWidth: width
    contentHeight: content.implicitHeight
    boundsBehavior: Flickable.StopAtBounds
    clip: true

    function load() {
        const f = JSON.parse(clips.templateFields(row));
        const v = {};
        for (const a of f.asks ?? [])
            v[a.name] = a.default;
        values = v;
        parts = f.parts ?? [];
        problem = f.error ?? f.problem ?? "";
        asks = f.asks ?? [];
        contentY = 0;
    }

    function focusField(i) {
        const f = fields.itemAt(i);
        if (!f)
            return;
        f.input.forceActiveFocus();
        f.input.selectAll();
    }

    readonly property string html: {
        const opaque = c => String(Qt.rgba(c.r, c.g, c.b, 1));
        const escape = s => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
        const mark = (s, back, front) => `<span style="background-color:${opaque(back)}; color:${opaque(front)}">${escape(s)}</span>`;
        const text = parts.map(p => {
            if (p.ask !== undefined && !values[p.ask])
                return mark("[" + p.ask + "]", Theme.surfaceContainerHighest, Theme.fgSurfaceVariant);
            const t = p.ask !== undefined ? values[p.ask] : p.text;
            return p.filled ? mark(t, Theme.primaryContainer, Theme.fgPrimaryContainer) : escape(t);
        }).join("");
        return `<p style="margin:0; white-space:pre-wrap">${text}</p>`;
    }

    Column {
        id: content
        width: view.width
        spacing: 10

        Keys.onPressed: event => {
            let i = 0;
            while (i < fields.count && !fields.itemAt(i).input.activeFocus)
                i++;
            if (event.key === Qt.Key_Escape) {
                view.cancelled();
            } else if (event.key === Qt.Key_Tab) {
                view.focusField((i + 1) % fields.count);
            } else if (event.key === Qt.Key_Backtab) {
                view.focusField((i + fields.count - 1) % fields.count);
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (!event.isAutoRepeat) { // still held from opening the template
                    if (event.modifiers & Qt.ControlModifier || i >= fields.count - 1)
                        view.submitted(!!(event.modifiers & Qt.ControlModifier), event.nativeScanCode);
                    else
                        view.focusField(i + 1);
                }
            } else {
                return;
            }
            event.accepted = true;
        }

        Repeater {
            id: fields
            model: view.filling ? view.asks : []
            Column {
                id: ask
                required property var modelData
                property alias input: field.input
                width: parent.width
                spacing: 4
                Text {
                    width: parent.width
                    textFormat: Text.PlainText
                    text: ask.modelData.name
                    color: Theme.fgSurfaceVariant
                    font.pixelSize: 12
                    elide: Text.ElideRight
                }
                InputField {
                    id: field
                    width: parent.width
                    text: ask.modelData.default
                    onTextChanged: {
                        const v = Object.assign({}, view.values);
                        v[ask.modelData.name] = text;
                        view.values = v;
                    }
                    input.onActiveFocusChanged: {
                        if (!input.activeFocus)
                            return;
                        if (view.contentY > ask.y)
                            view.contentY = ask.y;
                        else if (view.contentY + view.height < ask.y + ask.height)
                            view.contentY = ask.y + ask.height - view.height;
                    }
                }
            }
        }

        Rectangle {
            width: parent.width
            height: 1
            visible: view.filling
            color: Theme.outlineVariant
        }

        TextEdit {
            width: parent.width
            text: view.html
            textFormat: TextEdit.RichText
            readOnly: true
            activeFocusOnTab: false
            selectByMouse: true
            wrapMode: TextEdit.Wrap
            color: Theme.fgSurface
            selectionColor: Theme.primaryContainer
            selectedTextColor: Theme.fgPrimaryContainer
            font.pixelSize: 13
        }
    }
}
