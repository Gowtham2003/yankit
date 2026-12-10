pragma Singleton
import QtQuick

// Material 3 color roles (M3's on<Role> colors are named fg<Role>). Defaults are a dark tonal palette; apply() replaces
// them from a scheme file (Caelestia's scheme.json, matugen JSON, or a flat
// {"primary": "#aac7ff", ...} map; snake_case and hex without '#' are accepted).
QtObject {
    id: theme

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

    readonly property int radiusLarge: 28
    readonly property int radiusMedium: 16
    readonly property int radiusSmall: 8
    readonly property string monoFamily: "monospace"
    readonly property int animFast: 150
    readonly property int animMedium: 250

    readonly property var roles: [
        "primary", "fgPrimary", "primaryContainer", "fgPrimaryContainer",
        "secondary", "fgSecondary", "secondaryContainer", "fgSecondaryContainer",
        "tertiary", "fgTertiary", "tertiaryContainer", "fgTertiaryContainer",
        "error", "errorContainer", "fgErrorContainer",
        "surface", "surfaceContainerLowest", "surfaceContainerLow", "surfaceContainer",
        "surfaceContainerHigh", "surfaceContainerHighest", "fgSurface", "fgSurfaceVariant",
        "outline", "outlineVariant", "scrim"
    ]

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

    function apply(text) {
        if (!text)
            return;
        let doc;
        try {
            doc = JSON.parse(text);
        } catch (e) {
            console.warn("qlip: theme file is not valid JSON:", e);
            return;
        }
        let colors = doc.colours || doc.colors || doc;
        if (colors.dark && typeof colors.dark === "object")
            colors = colors.dark; // matugen: colors.dark.primary
        let applied = 0;
        for (const name of roles) {
            // QML reserves on<Name> for signal handlers, so "on" roles are named fg<Name> here.
            const m3 = name.startsWith("fg") ? "on" + name.slice(2) : name;
            const snake = m3.replace(/[A-Z]/g, c => "_" + c.toLowerCase());
            let v = colors[m3] ?? colors[snake];
            if (v && typeof v === "object")
                v = v.dark ?? v.default ?? v.color; // matugen: colors.primary.dark
            if (typeof v !== "string" || v.length === 0)
                continue;
            theme[name] = v.startsWith("#") ? v : "#" + v;
            applied++;
        }
        if (applied === 0)
            console.warn("qlip: theme file has no Material 3 color roles; using defaults");
    }
}
