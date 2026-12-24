import QtQuick

// A number field. `value` is in base units (bytes, seconds, …) and is shown
// divided by `unitScale`. Controlled: the owner binds `value` and changes it in
// `onEdited`; text the user is typing is kept as typed. Bumping
// `generation` (after a reload or revert) re-shows `value`.
InputField {
    id: nf
    property real value
    property real unitScale: 1
    property bool decimals
    property int generation
    property real emitted: NaN // last value sent by onEdited
    readonly property bool valid: acceptable
    signal edited(real value)

    implicitWidth: 140
    validator: RegularExpressionValidator {
        regularExpression: nf.decimals ? /^\d{1,12}(\.\d{0,3})?$/ : /^\d{1,12}$/
    }
    error: !valid

    function format(v) {
        const n = v / unitScale;
        return decimals ? String(Math.round(n * 1000) / 1000) : String(Math.round(n));
    }
    function resync() {
        emitted = NaN;
        text = format(value);
    }

    Component.onCompleted: text = format(value)
    onGenerationChanged: resync()
    onValueChanged: if (value !== emitted) resync()
    onUnitScaleChanged: if (value !== emitted) resync()
    onTextEdited: {
        if (!acceptable)
            return;
        emitted = Math.round(Number(text) * unitScale);
        edited(emitted);
    }
    // Leaving the field tidies the text ("05" → "5"), unless it is invalid.
    Connections {
        target: nf.input
        function onActiveFocusChanged() {
            if (!nf.input.activeFocus && nf.acceptable)
                nf.text = nf.format(nf.value);
        }
    }
}
