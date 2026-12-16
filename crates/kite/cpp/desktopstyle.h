// Whether Kite draws with the application style the desktop asks for.
//
// KDE's platform theme hands Qt the style named in kdeglobals ([KDE] widgetStyle);
// Qt takes the first style it can load, and quietly falls back to Breeze (or
// Fusion) when that one isn't there: not installed, or, in the Flatpak, only on
// the system, where the sandbox can't load it. Settings says so (Tabs page),
// since tabs drawn by the application style then look like Breeze's.
#pragma once

#include <QObject>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class DesktopStyle : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

public:
    using QObject::QObject;

    // {wanted, used, flatpak} when the desktop names a style Kite can't load:
    // the desktop's style as kdeglobals names it, the style Kite draws with, and
    // whether Kite runs in the Flatpak. {} when it draws with the desktop's style,
    // or when no style is named (outside Plasma, say).
    Q_INVOKABLE QVariantMap missing() const;
};
