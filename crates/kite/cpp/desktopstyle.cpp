// The desktop's application style and the one Kite draws with: see desktopstyle.h.
#include "desktopstyle.h"

#include <QApplication>
#include <QEvent>
#include <QFile>
#include <QImage>
#include <QPainter>
#include <QStandardPaths>
#include <QStyle>
#include <QStyleFactory>
#include <QStyleOption>

namespace {

// [KDE] widgetStyle of one kdeglobals file, "" if it has none. (KConfig's format:
// groups in brackets, keys perhaps with flags such as widgetStyle[$i].)
QString widgetStyleIn(const QString &path)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text))
        return {};
    bool inKde = false;
    while (!file.atEnd()) {
        const QString line = QString::fromUtf8(file.readLine()).trimmed();
        if (line.startsWith(u'[')) {
            inKde = line == QLatin1String("[KDE]");
            continue;
        }
        if (!inKde)
            continue;
        const qsizetype eq = line.indexOf(u'=');
        if (eq < 0)
            continue;
        QString key = line.left(eq).trimmed();
        if (const qsizetype flags = key.indexOf(u'['); flags >= 0)
            key.truncate(flags);
        if (key == QLatin1String("widgetStyle"))
            return line.mid(eq + 1).trimmed();
    }
    return {};
}

} // namespace

DesktopStyle::DesktopStyle(QObject *parent)
    : QObject(parent)
{
    if (qApp)
        qApp->installEventFilter(this);
}

bool DesktopStyle::eventFilter(QObject *watched, QEvent *event)
{
    // A new colour scheme or style: paint the button again when asked.
    if (watched == qApp && (event->type() == QEvent::ApplicationPaletteChange || event->type() == QEvent::StyleChange)) {
        m_pressedToolButton = QColor();
        Q_EMIT lookChanged();
    }
    return QObject::eventFilter(watched, event);
}

QColor DesktopStyle::pressedToolButton() const
{
    if (m_pressedToolButton.isValid())
        return m_pressedToolButton;
    const QPalette palette = QApplication::palette();
    QStyle *style = QApplication::style();
    if (!style)
        return palette.color(QPalette::Window);
    // A pressed flat tool button with nothing on it, as Qt Quick's desktop style
    // asks for one: no widget, the mouse over it while pressed.
    QImage image(48, 48, QImage::Format_ARGB32_Premultiplied);
    image.fill(palette.color(QPalette::Window));
    {
        QPainter painter(&image);
        QStyleOptionToolButton option;
        option.rect = image.rect();
        option.palette = palette;
        option.state = QStyle::State_Enabled | QStyle::State_Active | QStyle::State_AutoRaise | QStyle::State_Sunken | QStyle::State_MouseOver;
        option.subControls = QStyle::SC_ToolButton;
        option.activeSubControls = QStyle::SC_ToolButton;
        option.toolButtonStyle = Qt::ToolButtonIconOnly;
        option.iconSize = QSize(16, 16);
        style->drawComplexControl(QStyle::CC_ToolButton, &option, &painter, nullptr);
    }
    m_pressedToolButton = image.pixelColor(image.width() / 2, image.height() / 2);
    m_pressedToolButton.setAlpha(255);
    return m_pressedToolButton;
}

QVariantMap DesktopStyle::missing() const
{
    // The user's kdeglobals first, then those of the configuration folders
    // (Plasma's global theme's kdedefaults among them), as KConfig reads them.
    QString wanted;
    for (const QString &path : QStandardPaths::locateAll(QStandardPaths::GenericConfigLocation, QStringLiteral("kdeglobals"))) {
        wanted = widgetStyleIn(path);
        if (!wanted.isEmpty())
            break;
    }
    if (wanted.isEmpty())
        return {};
    const QStringList available = QStyleFactory::keys();
    // A style Qt can load isn't missing, even if something (QT_STYLE_OVERRIDE,
    // -style) picked another one.
    if (available.contains(wanted, Qt::CaseInsensitive))
        return {};
    const QString usedName = QApplication::style() ? QApplication::style()->name() : QString();
    QString used = usedName;
    for (const QString &key : available) {
        if (key.compare(usedName, Qt::CaseInsensitive) == 0)
            used = key; // as the style calls itself ("Breeze", not "breeze")
    }
    return {
        {QStringLiteral("wanted"), wanted},
        {QStringLiteral("used"), used},
        {QStringLiteral("flatpak"), QFile::exists(QStringLiteral("/.flatpak-info"))},
    };
}
