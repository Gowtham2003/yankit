pragma Singleton
import QtQuick

// The look of every window, in two independent halves:
//
// - style: shapes, density, frames and icons ("material" or "plasma");
// - palette: Material 3 color roles (M3's on<Role> colors are named
//   fg<Role>). The defaults are a dark tonal palette; apply() replaces them
//   from Plasma's color scheme or a scheme file (Caelestia's scheme.json,
//   matugen JSON, or a flat {"primary": "#aac7ff", ...} map; snake_case and
//   hex without '#' are accepted).
//
// Components take shapes and sizes from here instead of hard-coding them.
QtObject {
    id: theme

    // ------------------------------------------------------------ style
    property string style: "material"
    readonly property bool plasma: style === "plasma"

    readonly property int radiusLarge: plasma ? 8 : 28 // popup, dialogs
    readonly property int radiusCard: plasma ? 5 : 20 // panes inside a window
    readonly property int radiusMedium: plasma ? 5 : 16
    readonly property int radiusRow: plasma ? 5 : 12
    readonly property int radiusSmall: plasma ? 5 : 8
    // Buttons, search fields and badges: fully rounded in Material.
    function pill(height) {
        return plasma ? Math.min(5, height / 2) : height / 2;
    }

    readonly property int frameWidth: plasma ? 1 : 0 // outline of cards and buttons
    readonly property int focusWidth: plasma ? 1 : 2 // outline of the focused / current item
    readonly property color frameColor: outlineVariant
    readonly property color cardColor: plasma ? surfaceContainerLowest : surfaceContainer // lists, text views
    readonly property color fieldColor: plasma ? surfaceContainerLowest : surfaceContainerHighest // text input
    readonly property color toolColor: plasma ? surfaceContainerLowest : surfaceContainerHigh // manager search bar
    readonly property color headingColor: plasma ? fgSurface : primary

    readonly property int controlHeight: plasma ? 32 : 36
    readonly property int fieldHeight: plasma ? 32 : 40
    readonly property int chipHeight: plasma ? 28 : 32
    readonly property int rowHeight: plasma ? 40 : 56
    readonly property int tableRowHeight: plasma ? 34 : 48
    readonly property int menuRowHeight: plasma ? 32 : 40
    readonly property int popupSearchHeight: plasma ? 38 : 52
    readonly property int toolbarHeight: plasma ? 36 : 48
    readonly property int kindIconSize: plasma ? 28 : 36
    readonly property int tableIconSize: plasma ? 24 : 32
    readonly property int margin: plasma ? 10 : 16 // window edge to content
    readonly property int gap: plasma ? 8 : 12 // between stacked parts
    readonly property int titleSize: plasma ? 18 : 22

    readonly property real scrimOpacity: plasma ? 0 : 0.32 // behind the popup
    readonly property real shadowBlur: plasma ? 0.6 : 1.0
    readonly property int shadowOffset: plasma ? 4 : 10
    readonly property real popupScale: plasma ? 1 : 0.96 // the open animation starts here

    readonly property string monoFamily: "monospace"
    readonly property int animFast: plasma ? 100 : 150
    readonly property int animMedium: plasma ? 150 : 250

    // ------------------------------------------------------------ palette

    property color primary: "#aac7ff"
    property color fgPrimary: "#0a305f"
    property color primaryContainer: "#284777"
    property color fgPrimaryContainer: "#d6e3ff"
    property color secondary: "#bec6dc"
    property color fgSecondary: "#283141"
    property color secondaryContainer: "#3e4759"
    property color fgSecondaryContainer: "#dae2f9"
    property color tertiary: "#ddbce0"
    property color fgTertiary: "#3f2844"
    property color tertiaryContainer: "#573e5c"
    property color fgTertiaryContainer: "#fad8fd"
    property color error: "#ffb4ab"
    property color errorContainer: "#93000a"
    property color fgErrorContainer: "#ffdad6"
    property color surface: "#111318"
    property color surfaceContainerLowest: "#0c0e13"
    property color surfaceContainerLow: "#191c20"
    property color surfaceContainer: "#1d2024"
    property color surfaceContainerHigh: "#282a2f"
    property color surfaceContainerHighest: "#33353a"
    property color fgSurface: "#e2e2e9"
    property color fgSurfaceVariant: "#c4c6d0"
    property color outline: "#8e9099"
    property color outlineVariant: "#44474e"
    property color scrim: "#000000"

    readonly property var roles: [
        "primary", "fgPrimary", "primaryContainer", "fgPrimaryContainer",
        "secondary", "fgSecondary", "secondaryContainer", "fgSecondaryContainer",
        "tertiary", "fgTertiary", "tertiaryContainer", "fgTertiaryContainer",
        "error", "errorContainer", "fgErrorContainer",
        "surface", "surfaceContainerLowest", "surfaceContainerLow", "surfaceContainer",
        "surfaceContainerHigh", "surfaceContainerHighest", "fgSurface", "fgSurfaceVariant",
        "outline", "outlineVariant", "scrim"
    ]
    property var defaults: null // the built-in palette, saved by the first apply()
    property string applied: "" // the last applied text

    // A color written as #rgb[a], #rrggbb[aa], rgb[a](…) or hsl[a](…), or null.
    function parseColor(text) {
        const t = (text || "").trim();
        if (/^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(t))
            return t;
        const m = t.match(/^(rgba?|hsla?)\(\s*([\d.]+)(%?)[\s,]+([\d.]+)(%?)[\s,]+([\d.]+)(%?)(?:[\s,/]+([\d.]+)(%?))?\s*\)$/i);
        if (!m)
            return null;
        const alpha = m[8] === undefined ? 1 : (m[9] ? m[8] / 100 : Number(m[8]));
        if (m[1].toLowerCase().startsWith("rgb")) {
            const ch = (v, pct) => pct ? v / 100 : v / 255;
            return Qt.rgba(ch(m[2], m[3]), ch(m[4], m[5]), ch(m[6], m[7]), alpha);
        }
        return Qt.hsla((Number(m[2]) % 360) / 360, m[4] / 100, m[6] / 100, alpha);
    }

    // `text`: {style, palette, colors} from ClipModel.loadTheme().
    function apply(text) {
        if (!text || text === applied)
            return;
        let doc;
        try {
            doc = JSON.parse(text);
        } catch (e) {
            console.warn("qlip: unexpected theme reply:", e);
            return;
        }
        applied = text;
        style = doc.style;
        applyColors(doc.colors || {}, doc.palette === "builtin");
    }

    function applyColors(doc, builtin) {
        if (defaults === null) {
            const d = {};
            for (const name of roles)
                d[name] = String(theme[name]);
            defaults = d;
        }
        let colors = doc.colours || doc.colors || doc;
        if (colors.dark && typeof colors.dark === "object")
            colors = colors.dark; // matugen: colors.dark.primary
        let found = 0;
        for (const name of roles) {
            // QML reserves on<Name> for signal handlers, so "on" roles are named fg<Name> here.
            const m3 = name.startsWith("fg") ? "on" + name.slice(2) : name;
            const snake = m3.replace(/[A-Z]/g, c => "_" + c.toLowerCase());
            let v = colors[m3] ?? colors[snake];
            if (v && typeof v === "object")
                v = v.dark ?? v.default ?? v.color; // matugen: colors.primary.dark
            if (typeof v !== "string" || v.length === 0) {
                theme[name] = defaults[name]; // not left over from another palette
                continue;
            }
            theme[name] = v.startsWith("#") ? v : "#" + v;
            found++;
        }
        if (found === 0 && !builtin)
            console.warn("qlip: theme file has no Material 3 color roles; using defaults");
    }
}
