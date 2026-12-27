pragma Singleton
import QtQuick

// The look of every window, in independent parts:
//
// - style: shapes, density and frames ("material", "plasma" or "glass");
// - palette: Material 3 color roles (M3's on<Role> colors are named
//   fg<Role>). The defaults are a dark tonal palette; apply() replaces them
//   from Plasma's color scheme or a scheme file (Caelestia's scheme.json,
//   matugen JSON, or a flat {"primary": "#aac7ff", ...} map; snake_case and
//   hex without '#' are accepted);
// - icons: see ThemeIcon.
//
// Components take shapes and sizes from here instead of hard-coding them.
QtObject {
    id: theme

    // ------------------------------------------------------------ style
    property string style: "material"
    readonly property bool plasma: style === "plasma"
    readonly property bool glass: style === "glass"
    property bool systemIcons: false // else the bundled Phosphor icons
    property bool blurred: false // the compositor blurs behind our window

    function pick(material, plasmaValue, glassValue) {
        return glass ? glassValue : (plasma ? plasmaValue : material);
    }
    // A faint layer of the text color: glass panes let the background through.
    function veil(alpha) {
        return Qt.alpha(fgSurface, alpha);
    }

    readonly property int radiusLarge: pick(28, 8, 20) // popup, dialogs
    readonly property int radiusCard: pick(20, 5, 14) // panes inside a window
    readonly property int radiusMedium: pick(16, 5, 12)
    readonly property int radiusRow: pick(12, 5, 10)
    readonly property int radiusSmall: pick(8, 5, 9)
    // Buttons, search fields and badges: fully rounded in Material.
    function pill(height) {
        return Math.min(pick(height, 5, 12), height / 2);
    }

    readonly property int frameWidth: pick(0, 1, 1) // outline of cards and buttons
    readonly property int focusWidth: pick(2, 1, 1) // outline of the focused / current item
    readonly property color frameColor: glass ? veil(0.14) : outlineVariant
    // Window backgrounds. Without blur, glass is nearly opaque to stay readable.
    readonly property real glassOpacity: blurred ? 0.8 : 0.97
    readonly property color windowColor: glass ? Qt.alpha(surface, glassOpacity) : surface
    readonly property color popupColor: glass ? Qt.alpha(surfaceContainer, glassOpacity) : surfaceContainer
    readonly property color selectedColor: glass ? Qt.alpha(primary, 0.28) : secondaryContainer
    readonly property color fgSelected: glass ? fgSurface : fgSecondaryContainer
    readonly property color buttonColor: pick(secondaryContainer, surfaceContainerHigh, veil(0.1))
    readonly property color fgButton: pick(fgSecondaryContainer, fgSurface, fgSurface)
    readonly property color cardColor: pick(surfaceContainer, surfaceContainerLowest, veil(0.05)) // lists, text views
    readonly property color fieldColor: pick(surfaceContainerHighest, surfaceContainerLowest, veil(0.08)) // text input
    readonly property color toolColor: pick(surfaceContainerHigh, surfaceContainerLowest, veil(0.08)) // manager search bar
    readonly property color headingColor: pick(primary, fgSurface, fgSurface)

    readonly property int controlHeight: pick(36, 32, 34)
    readonly property int fieldHeight: pick(40, 32, 36)
    readonly property int chipHeight: pick(32, 28, 30)
    readonly property int rowHeight: pick(56, 40, 48)
    readonly property int tableRowHeight: pick(48, 34, 40)
    readonly property int menuRowHeight: pick(40, 32, 36)
    readonly property int popupSearchHeight: pick(52, 38, 46)
    readonly property int toolbarHeight: pick(48, 36, 42)
    readonly property int kindIconSize: pick(36, 28, 32)
    readonly property int tableIconSize: pick(32, 24, 28)
    readonly property int margin: pick(16, 10, 14) // window edge to content
    readonly property int gap: pick(12, 8, 10) // between stacked parts
    readonly property int titleSize: pick(22, 18, 20)

    readonly property real scrimOpacity: pick(0.32, 0, 0) // behind the popup
    readonly property bool shadow: !glass // it would show through the glass
    readonly property real shadowBlur: plasma ? 0.6 : 1.0
    readonly property int shadowOffset: plasma ? 4 : 10
    readonly property real popupScale: pick(0.96, 1, 1) // the open animation starts here

    readonly property string monoFamily: "monospace"
    readonly property int animFast: pick(150, 100, 120)
    readonly property int animMedium: pick(250, 150, 160)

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

    // `text`: {style, palette, icons, colors} from ClipModel.loadTheme().
    property bool plainPreview // show entries with HTML as plain text at first

    function apply(text) {
        if (!text || text === applied)
            return;
        let doc;
        try {
            doc = JSON.parse(text);
        } catch (e) {
            console.warn("yankit: unexpected theme reply:", e);
            return;
        }
        applied = text;
        style = doc.style;
        systemIcons = doc.icons === "system";
        plainPreview = doc.plainPreview === true;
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
            console.warn("yankit: theme file has no Material 3 color roles; using defaults");
    }
}
