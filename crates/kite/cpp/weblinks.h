// Web links that a part of Kite not written for it opens "with the system"
// (Qt.openUrlExternally: the links of KDE's About page) open in Kite, whichever
// browser is the system's.
//
// Qt hands the addresses of a scheme with a handler to the handler in place of
// the system (QDesktopServices::setUrlHandler). Main.qml opens them as tabs.
#pragma once

#include <QDesktopServices>
#include <QObject>
#include <QString>
#include <QUrl>
#include <QtQml/qqmlregistration.h>

class WebLinks : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

public:
    using QObject::QObject;
    // (Qt wants a handler taken back before it goes.)
    ~WebLinks() override
    {
        if (m_taken) {
            QDesktopServices::unsetUrlHandler(QStringLiteral("http"));
            QDesktopServices::unsetUrlHandler(QStringLiteral("https"));
        }
    }

    // From now on, http and https addresses come to opened().
    Q_INVOKABLE void take()
    {
        if (m_taken) {
            return;
        }
        m_taken = true;
        QDesktopServices::setUrlHandler(QStringLiteral("http"), this, "open");
        QDesktopServices::setUrlHandler(QStringLiteral("https"), this, "open");
    }

public Q_SLOTS:
    void open(const QUrl &url) { Q_EMIT opened(url.toString()); }

Q_SIGNALS:
    void opened(const QString &url);

private:
    bool m_taken = false;
};
