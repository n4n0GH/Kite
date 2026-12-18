// Whether Kite draws with the application style the desktop asks for.
//
// KDE's platform theme hands Qt the style named in kdeglobals ([KDE] widgetStyle);
// Qt takes the first style it can load, and quietly falls back to Breeze (or
// Fusion) when that one isn't there: not installed, or, in the Flatpak, only on
// the system, where the sandbox can't load it. Settings says so (Tabs page),
// since tabs drawn by the application style then look like Breeze's.
//
// It also says how the style fills a pressed flat tool button, so that Kite's
// buttons can keep their icons readable on it (KiteToolButton.qml).
#pragma once

#include <QColor>
#include <QObject>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class DesktopStyle : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
    // The colour the application style fills a pressed flat tool button with,
    // over the window colour: the style paints one with the application's
    // palette, as Qt Quick's desktop style has it paint Kite's, and this is the
    // colour in its middle. Hello fills it with the selection colour, Breeze
    // with a tint of it. It changes with the colour scheme and the style.
    Q_PROPERTY(QColor pressedToolButton READ pressedToolButton NOTIFY lookChanged)

public:
    explicit DesktopStyle(QObject *parent = nullptr);

    // {wanted, used, flatpak} when the desktop names a style Kite can't load:
    // the desktop's style as kdeglobals names it, the style Kite draws with, and
    // whether Kite runs in the Flatpak. {} when it draws with the desktop's style,
    // or when no style is named (outside Plasma, say).
    Q_INVOKABLE QVariantMap missing() const;

    QColor pressedToolButton() const;

Q_SIGNALS:
    void lookChanged();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    mutable QColor m_pressedToolButton;
};
