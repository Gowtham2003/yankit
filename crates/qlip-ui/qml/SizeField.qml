import QtQuick

// A byte size: a number field plus a KiB / MiB / GiB unit picker. Shown in
// the largest unit that divides the size exactly. Controlled like NumberField.
Row {
    id: sf
    property real bytes
    property int generation
    property real emittedBytes: NaN
    readonly property bool valid: num.valid
    property real unit: 1 << 20
    signal edited(real bytes)

    readonly property var units: [
        { label: "KiB", value: 1024 },
        { label: "MiB", value: 1024 * 1024 },
        { label: "GiB", value: 1024 * 1024 * 1024 }
    ]

    spacing: 8

    function pickUnit() {
        emittedBytes = NaN;
        let u = 1024 * 1024;
        if (bytes > 0) {
            for (const o of units)
                if (bytes % o.value === 0)
                    u = o.value;
            if (bytes % 1024 !== 0)
                u = 1024; // odd byte counts show as fractional KiB
        }
        unit = u;
        num.resync();
    }

    Component.onCompleted: pickUnit()
    onGenerationChanged: pickUnit()
    onBytesChanged: if (bytes !== emittedBytes) pickUnit()

    NumberField {
        id: num
        width: 110
        value: sf.bytes
        unitScale: sf.unit
        decimals: true
        onEdited: v => {
            sf.emittedBytes = v;
            sf.edited(v);
        }
    }
    SegmentedControl {
        anchors.verticalCenter: parent.verticalCenter
        compact: true
        options: sf.units
        value: sf.unit
        onPicked: u => {
            if (num.valid) {
                // Keep the number, change what it means: "2" MiB → "2" GiB.
                const b = Math.round(Number(num.text) * u);
                num.emitted = b;
                sf.emittedBytes = b;
                sf.edited(b);
            }
            sf.unit = u;
            if (!num.valid)
                num.resync();
        }
    }
}
