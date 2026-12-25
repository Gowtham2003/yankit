import QtQuick
import QtQuick.Effects

// The overlay's shadow. In a file of its own, loaded only for the overlay:
// Qt before 6.5 has no QtQuick.Effects.
MultiEffect {
    shadowEnabled: true
    shadowColor: "#99000000"
    shadowBlur: Theme.shadowBlur
    shadowVerticalOffset: Theme.shadowOffset
}
