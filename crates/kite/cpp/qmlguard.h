// What a page's text could do in Kite's own interface, which is QML: an item that takes
// text for markup draws an <img> in it, and QML then fetches the picture itself, past the
// content blocker, the proxy, containers and private windows. Each such place is to show
// the text as it is (qml/plaintext.js); this is for those that were missed, and for the
// two of QtWebEngine's own items that show a page's text.
#pragma once

#include <QCoreApplication>
#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QQmlAbstractUrlInterceptor>
#include <QQmlNetworkAccessManagerFactory>
#include <QThread>

// Pictures for Kite's own interface: only the add-on site's (the icons in the add-on
// search, which Kite asks for). Everything else it shows is in Kite, on the disk or given
// as data.
class KitePictureNetwork : public QNetworkAccessManager
{
public:
    using QNetworkAccessManager::QNetworkAccessManager;

    static bool mayFetch(const QUrl &url)
    {
        const QString host = url.host();
        return url.scheme() == QLatin1String("https") && (host == QLatin1String("addons.mozilla.org") || host == QLatin1String("addons.cdn.mozilla.net"));
    }

protected:
    QNetworkReply *createRequest(Operation op, const QNetworkRequest &request, QIODevice *data) override
    {
        const QUrl url = request.url();
        if (url.host().isEmpty() || mayFetch(url)) return QNetworkAccessManager::createRequest(op, request, data);
        qWarning("A picture for Kite's own interface was not fetched: %s isn't a place it takes any from", qPrintable(url.host()));
        // (Answered as an address of a kind Qt doesn't know: with an error.)
        QNetworkRequest nowhere(request);
        nowhere.setUrl(QUrl(QStringLiteral("kite-refused:/")));
        return QNetworkAccessManager::createRequest(op, nowhere, data);
    }
};

// (QML fetches pictures on a thread of its own, with a manager made there. The main thread's
// is for what QML asks for by itself, a plugin's XMLHttpRequest say, and is left alone.)
class KiteQmlNetwork : public QQmlNetworkAccessManagerFactory
{
public:
    QNetworkAccessManager *create(QObject *parent) override
    {
        if (QThread::currentThread() == QCoreApplication::instance()->thread()) return new QNetworkAccessManager(parent);
        return new KitePictureNetwork(parent);
    }
};

// QtWebEngine shows a page's tooltips and a field's suggestions (<datalist>) with two items
// of its own, which take their text for markup: Kite's in place of them, in every view.
class KiteOwnDelegates : public QQmlAbstractUrlInterceptor
{
public:
    QUrl intercept(const QUrl &url, DataType type) override
    {
        if (type != QmlFile) return url;
        const QString path = url.path();
        if (path.endsWith(QLatin1String("/QtWebEngine/ControlsDelegates/ToolTip.qml"))) return own("PageToolTip.qml");
        if (path.endsWith(QLatin1String("/QtWebEngine/ControlsDelegates/AutofillPopup.qml"))) return own("PageSuggestions.qml");
        return url;
    }

private:
    static QUrl own(const char *file) { return QUrl(QStringLiteral("qrc:/qt/qml/org/kde/kite/qml/") + QLatin1String(file)); }
};
