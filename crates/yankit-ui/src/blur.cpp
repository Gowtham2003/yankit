// Background blur (KWin and other compositors KWindowSystem supports).
//
// libKF6WindowSystem is loaded at runtime, so yankit-ui neither links to it nor
// needs it installed: without it there is simply no blur.
#include <QtCore/QLibrary>
#include <QtGui/QGuiApplication>
#include <QtGui/QPainterPath>
#include <QtGui/QRegion>
#include <QtGui/QWindow>
#include <QtQuick/QQuickWindow>

namespace {
using EnableBlurBehind = void (*)(QWindow *, bool, const QRegion &);
using IsEffectAvailable = bool (*)(int);
constexpr int BlurBehind = 7; // KWindowEffects::BlurBehind

struct Effects {
    EnableBlurBehind enable = nullptr;
    IsEffectAvailable available = nullptr;
    Effects()
    {
        QLibrary lib(QStringLiteral("KF6WindowSystem"), 6);
        enable = reinterpret_cast<EnableBlurBehind>(lib.resolve("_ZN14KWindowEffects16enableBlurBehindEP7QWindowbRK7QRegion"));
        available = reinterpret_cast<IsEffectAvailable>(lib.resolve("_ZN14KWindowEffects17isEffectAvailableENS_6EffectE"));
    }
};
}

// Windows can become translucent later (the style changes live), which needs
// an alpha channel from the start. Call before the first window is created.
extern "C" void yankit_allow_translucent_windows()
{
    QQuickWindow::setDefaultAlphaBuffer(true);
}

// Blur what is behind a rounded rectangle of this process's window (the popup
// or the manager), or the whole window if it is empty. Returns whether the
// compositor blurs.
extern "C" bool yankit_set_blur(bool on, int x, int y, int w, int h, int radius)
{
    static const Effects fx;
    if (!fx.enable || !fx.available)
        return false;
    on = on && fx.available(BlurBehind);
    QRegion region;
    if (on && w > 0 && h > 0) {
        QPainterPath path;
        path.addRoundedRect(QRectF(x, y, w, h), radius, radius);
        region = QRegion(path.toFillPolygon().toPolygon());
    }
    for (QWindow *window : QGuiApplication::topLevelWindows())
        fx.enable(window, on, region);
    return on;
}
