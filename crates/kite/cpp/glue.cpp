// C++ glue between QtWebEngine and Kite's Rust core:
//  * URL scheme handlers for moz-extension:// (WebExtension resources) and kite:
//  * the profile-wide request interceptor (content blocking, DNR, webRequest)
//  * cookie store mirroring (cookies API)
// Everything here forwards to Rust via a small C ABI (src/ffi.rs).
#include "kitebuf.h"
#include <algorithm>
#include <QSet>
#include <QMimeDatabase>
#include <QBuffer>
#include <QCryptographicHash>
#include <QAbstractSocket>
#include <QCryptographicHash>
#include <QDateTime>
#include <QNetworkProxyFactory>
#include <QRegularExpression>
#include <QSslCertificate>
#include <QSslKey>
#include <QSslSocket>
#include <QStandardPaths>
#include <QUrlQuery>
#include <QVariant>
#include <QWebEngineCertificateError>
#include <QApplication>
#include <QClipboard>
#include <QImage>
#include <QImageReader>
#include <QPalette>
#include <QGuiApplication>
#include <QFile>
#include <QHash>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QNetworkCookie>
#include <QPointer>
#include <QQmlApplicationEngine>
#include <QThread>
#include <QTimer>
#include <QUrl>
#include <QWebEngineCookieStore>
#include <QWebEngineGlobalSettings>
#include <QWebEngineUrlRequestInfo>
#include <QWebEngineUrlRequestInterceptor>
#include <QWebEngineUrlRequestJob>
#include <QWebEngineUrlScheme>
#include <QWebEngineUrlSchemeHandler>
#include <QtWebEngineCore/qtwebenginecoreglobal.h>

#if __has_include(<QtWebEngineQuick/qquickwebengineprofile.h>)
#include <QtWebEngineQuick/qquickwebengineprofile.h>
#else
// Some distributions ship QtWebEngineQuick without its development headers.
// These are the (exported, stable) members of QQuickWebEngineProfile we use.
class QQuickWebEngineProfile : public QObject {
public:
    void installUrlSchemeHandler(const QByteArray &scheme, QWebEngineUrlSchemeHandler *);
    void setUrlRequestInterceptor(QWebEngineUrlRequestInterceptor *interceptor);
    QWebEngineCookieStore *cookieStore() const;
    void clearHttpCache();
};
#endif

extern "C" {
KiteBuf kite_serve(const char *url, const char *initiator, int inPrivate, int *status, KiteBuf *mime, int *cors, int *alone);
KiteBuf kite_certificate_page(const char *host, const char *chainJson, const char *error);
KiteBuf kite_intercept(const char *url, const char *firstParty, const char *initiator, const char *type, const char *method, int inPrivate);
void kite_cookie_event(const char *json, int removed, int initial);
int kite_rpc(const char *url, const char *initiator, int inPrivate, const unsigned char *body, size_t bodyLen, quint64 job, int *status, KiteBuf *out);
void kite_rpc_job_gone(quint64 job);
KiteBuf kite_user_agent_for(const char *url);
bool kite_do_not_track();
bool kite_gpc();
KiteBuf kite_accept_language();
bool kite_send_referer();
int kite_cookie_policy();
int kite_cookie_rule(const char *host);
KiteBuf kite_session_cookie_hosts();
KiteBuf kite_own_proxy();
}

static QPointer<QQuickWebEngineProfile> g_profile;
static bool g_initialCookiesDone = false;

// Held long-poll requests of sub-frame extension pages (see src/rpc.rs).
static QHash<quint64, QPointer<QWebEngineUrlRequestJob>> g_rpcJobs;
static quint64 g_nextJob = 1;

static void replyJson(QWebEngineUrlRequestJob *job, int status, const QByteArray &body)
{
    if (status == 403) { job->fail(QWebEngineUrlRequestJob::RequestDenied); return; }
    if (status >= 400) { job->fail(QWebEngineUrlRequestJob::RequestFailed); return; }
    auto *buffer = new QBuffer(job);
    buffer->setData(body);
    buffer->open(QIODevice::ReadOnly);
    QMultiMap<QByteArray, QByteArray> headers;
    headers.insert("Cache-Control", "no-store");
    // Content scripts in sub-frames call from the web page's origin; they
    // are authenticated by token (src/rpc.rs).
    headers.insert("Access-Control-Allow-Origin", "*");
    job->setAdditionalResponseHeaders(headers);
    job->reply("application/json", buffer);
}

extern "C" void kite_cpp_rpc_complete(quint64 id, const unsigned char *data, size_t len)
{
    const auto job = g_rpcJobs.take(id);
    if (job) replyJson(job, 200, QByteArray(reinterpret_cast<const char *>(data), qsizetype(len)));
}

// ---------------------------------------------------------------------------
// ---- kite:certificate ----
// Qt doesn't say which certificate a loaded page came with (only ones it has
// an error about), so the page asks the site for its chain over a connection of
// its own. That carries no cookies and nothing is requested over it.

static void replyCertificatePage(QWebEngineUrlRequestJob *job, const QString &host, const QByteArray &chain, const QString &error)
{
    auto *buffer = new QBuffer(job);
    buffer->setData(takeBuf(kite_certificate_page(host.toUtf8().constData(), chain.constData(), error.toUtf8().constData())));
    buffer->open(QIODevice::ReadOnly);
    QMultiMap<QByteArray, QByteArray> headers;
    headers.insert("Cache-Control", "no-store");
    job->setAdditionalResponseHeaders(headers);
    job->reply("text/html", buffer);
}

static QJsonArray certNames(const QSslCertificate &c, bool subject)
{
    QJsonArray out;
    const auto attrs = subject ? c.subjectInfoAttributes() : c.issuerInfoAttributes();
    for (const QByteArray &attr : attrs) {
        const auto values = subject ? c.subjectInfo(attr) : c.issuerInfo(attr);
        for (const QString &v : values) out.append(QJsonArray{QString::fromUtf8(attr), v});
    }
    return out;
}

static QJsonObject describeCertificate(const QSslCertificate &c)
{
    QJsonObject o;
    o["subject"] = certNames(c, true);
    o["issuer"] = certNames(c, false);
    const QDateTime now = QDateTime::currentDateTimeUtc();
    o["notBefore"] = c.effectiveDate().toUTC().toString(Qt::ISODate);
    o["notAfter"] = c.expiryDate().toUTC().toString(Qt::ISODate);
    o["expired"] = c.expiryDate() < now;
    o["notYetValid"] = c.effectiveDate() > now;
    o["selfSigned"] = c.isSelfSigned();
    const auto alt = c.subjectAlternativeNames();
    QJsonArray dns, ips, emails;
    for (const QString &v : alt.values(QSsl::DnsEntry)) dns.append(v);
    for (const QString &v : alt.values(QSsl::IpAddressEntry)) ips.append(v);
    for (const QString &v : alt.values(QSsl::EmailEntry)) emails.append(v);
    o["dns"] = dns;
    o["ips"] = ips;
    o["emails"] = emails;
    const QSslKey key = c.publicKey();
    const auto algorithm = key.algorithm();
    o["keyAlgorithm"] = algorithm == QSsl::Rsa ? QStringLiteral("RSA") : algorithm == QSsl::Ec ? QStringLiteral("Elliptic curve")
        : algorithm == QSsl::Dsa ? QStringLiteral("DSA") : algorithm == QSsl::Dh ? QStringLiteral("Diffie-Hellman") : QStringLiteral("Unknown");
    o["keyBits"] = key.isNull() ? 0 : key.length();
    // (Only its text form says this one.)
    static const QRegularExpression sigAlgorithm(QStringLiteral("Signature Algorithm:\\s*(\\S+)"));
    o["signatureAlgorithm"] = sigAlgorithm.match(c.toText()).captured(1);
    o["version"] = QString::fromUtf8(c.version());
    o["serial"] = QString::fromUtf8(c.serialNumber());
    o["sha256"] = QString::fromLatin1(c.digest(QCryptographicHash::Sha256).toHex(':').toUpper());
    o["sha1"] = QString::fromLatin1(c.digest(QCryptographicHash::Sha1).toHex(':').toUpper());
    o["pem"] = QString::fromLatin1(c.toPem());
    return o;
}

// Answers later, without holding up the UI. The socket belongs to the job, so
// closing the tab first ends the lookup too.
static void serveCertificatePage(QWebEngineUrlRequestJob *job)
{
    const QUrlQuery query(job->requestUrl());
    const QString host = query.queryItemValue(QStringLiteral("host"), QUrl::FullyDecoded);
    bool portOk = true;
    const QString portText = query.queryItemValue(QStringLiteral("port"));
    const uint port = portText.isEmpty() ? 443 : portText.toUInt(&portOk);
    // Only Kite itself may make this connection: a web page linking here could
    // otherwise have it reach any address and port.
    const QUrl initiator = job->initiator();
    if (!initiator.isEmpty() && initiator.scheme() != QLatin1String("kite")) {
        replyCertificatePage(job, host, "[]", QStringLiteral("Open this page from the shield menu in the address bar."));
        return;
    }
    if (host.isEmpty() || !portOk || port == 0 || port > 65535) {
        replyCertificatePage(job, host, "[]", QStringLiteral("Open this page from the shield menu in the address bar."));
        return;
    }
    auto *socket = new QSslSocket(job);
    socket->setPeerVerifyMode(QSslSocket::VerifyNone);   // to see it even when it's a bad one
    const auto finish = [job, socket, host](const QString &error) {
        socket->disconnect();
        QJsonArray chain;
        if (error.isEmpty())
            for (const QSslCertificate &c : socket->peerCertificateChain()) chain.append(describeCertificate(c));
        socket->abort();
        socket->deleteLater();
        replyCertificatePage(job, host, QJsonDocument(chain).toJson(QJsonDocument::Compact), error);
    };
    QObject::connect(socket, &QSslSocket::encrypted, socket, [finish] { finish(QString()); });
    QObject::connect(socket, &QAbstractSocket::errorOccurred, socket, [finish, socket] {
        finish(QStringLiteral("Couldn't get the certificate: %1").arg(socket->errorString()));
    });
    auto *timeout = new QTimer(socket);
    timeout->setSingleShot(true);
    QObject::connect(timeout, &QTimer::timeout, socket, [finish] { finish(QStringLiteral("Couldn't get the certificate: the site didn't answer in time.")); });
    timeout->start(10000);
    const auto connectBy = [socket, host, port](const QNetworkProxy &proxy) {
        socket->setProxy(proxy);
        socket->connectToHostEncrypted(host, quint16(port));
    };
    // As the page's own connection goes: through the proxy set in Kite, directly if it
    // says none, else as the system has it. (Looked up past a proxy that is set, this
    // connection told the site the address the proxy is there to keep.)
    const QList<QByteArray> route = takeBuf(kite_own_proxy()).split(' ');
    if (route.size() == 3) {
        connectBy(QNetworkProxy(route.at(0) == "http" ? QNetworkProxy::HttpProxy : QNetworkProxy::Socks5Proxy, QString::fromUtf8(route.at(1)), route.at(2).toUShort()));
    } else if (route.value(0) == "none") {
        connectBy(QNetworkProxy(QNetworkProxy::NoProxy));
    } else {
        // (Asked on a thread of its own: the desktop's proxy may be a script, which takes its time.)
        auto *asks = QThread::create([there = QPointer<QSslSocket>(socket), host, port, connectBy] {
            const auto proxies = QNetworkProxyFactory::systemProxyForQuery(QNetworkProxyQuery(host, int(port), QStringLiteral("https")));
            const QNetworkProxy proxy = proxies.isEmpty() ? QNetworkProxy(QNetworkProxy::NoProxy) : proxies.first();
            QMetaObject::invokeMethod(qApp, [there, connectBy, proxy] { if (there) connectBy(proxy); }, Qt::QueuedConnection);
        });
        QObject::connect(asks, &QThread::finished, asks, &QObject::deleteLater);
        asks->start();
    }
}

class KiteSchemeHandler : public QWebEngineUrlSchemeHandler {
public:
    KiteSchemeHandler(bool inPrivate, QObject *parent) : QWebEngineUrlSchemeHandler(parent), m_private(inPrivate) {}
    void requestStarted(QWebEngineUrlRequestJob *job) override
    {
        const QByteArray url = job->requestUrl().toString(QUrl::FullyEncoded).toUtf8();
        const QByteArray initiator = job->initiator().isEmpty() ? QByteArray() : job->initiator().toString().toUtf8();
        if (job->requestUrl().scheme() == QLatin1String("moz-extension") && job->requestUrl().path().startsWith(QLatin1String("/__kite__/")) &&
            (job->requestUrl().path().endsWith(QLatin1String("/rpc")) || job->requestUrl().path().endsWith(QLatin1String("/poll")))) {
            QByteArray body;
            if (QIODevice *dev = job->requestBody()) {
                if (dev->isOpen() || dev->open(QIODevice::ReadOnly)) body = dev->readAll();
            }
            const quint64 id = g_nextJob++;
            int status = 0;
            KiteBuf out{nullptr, 0, 0};
            if (kite_rpc(url.constData(), initiator.constData(), m_private ? 1 : 0, reinterpret_cast<const unsigned char *>(body.constData()), size_t(body.size()), id, &status, &out) == 1) {
                g_rpcJobs.insert(id, job);
                QObject::connect(job, &QObject::destroyed, [id] { g_rpcJobs.remove(id); kite_rpc_job_gone(id); });
                return;
            }
            replyJson(job, status, takeBuf(out));
            return;
        }
        if (job->requestUrl().scheme() == QLatin1String("kite") && job->requestUrl().path() == QLatin1String("certificate")) {
            serveCertificatePage(job);
            return;
        }
        int status = 0;
        KiteBuf mimeBuf{nullptr, 0, 0};
        int cors = 0;
        int alone = 0;
        QByteArray body = takeBuf(kite_serve(url.constData(), initiator.constData(), m_private ? 1 : 0, &status, &mimeBuf, &cors, &alone));
        QByteArray mime = takeBuf(mimeBuf);
        if (status == 404) { job->fail(QWebEngineUrlRequestJob::UrlNotFound); return; }
        if (status == 403) { job->fail(QWebEngineUrlRequestJob::RequestDenied); return; }
        if (status >= 400) { job->fail(QWebEngineUrlRequestJob::RequestFailed); return; }
        auto *buffer = new QBuffer(job);
        buffer->setData(body);
        buffer->open(QIODevice::ReadOnly);
        QMultiMap<QByteArray, QByteArray> headers;
        // Only web-accessible extension files are readable by other origins;
        // everything else (api.js with its token, kite: pages) stays opaque.
        if (cors) headers.insert("Access-Control-Allow-Origin", "*");
        // A page of Kite's that stands alone (ffi.rs, stands_alone): its scripts run,
        // but as an origin of its own, not as one of Kite's pages.
        if (alone) headers.insert("Content-Security-Policy", "sandbox allow-scripts");
        headers.insert("Cache-Control", "no-cache");
        job->setAdditionalResponseHeaders(headers);
        job->reply(mime, buffer);
    }
private:
    const bool m_private;
};

// ---------------------------------------------------------------------------
static const char *resourceTypeName(QWebEngineUrlRequestInfo::ResourceType t)
{
    switch (t) {
    case QWebEngineUrlRequestInfo::ResourceTypeMainFrame: return "mainFrame";
    case QWebEngineUrlRequestInfo::ResourceTypeSubFrame: return "subFrame";
    case QWebEngineUrlRequestInfo::ResourceTypeStylesheet: return "stylesheet";
    case QWebEngineUrlRequestInfo::ResourceTypeScript: return "script";
    case QWebEngineUrlRequestInfo::ResourceTypeImage: return "image";
    case QWebEngineUrlRequestInfo::ResourceTypeFontResource: return "fontResource";
    case QWebEngineUrlRequestInfo::ResourceTypeSubResource: return "other";
    case QWebEngineUrlRequestInfo::ResourceTypeObject: return "object";
    case QWebEngineUrlRequestInfo::ResourceTypeMedia: return "media";
    case QWebEngineUrlRequestInfo::ResourceTypeWorker: return "worker";
    case QWebEngineUrlRequestInfo::ResourceTypeSharedWorker: return "sharedWorker";
    case QWebEngineUrlRequestInfo::ResourceTypePrefetch: return "prefetch";
    case QWebEngineUrlRequestInfo::ResourceTypeFavicon: return "favicon";
    case QWebEngineUrlRequestInfo::ResourceTypeXhr: return "xhr";
    case QWebEngineUrlRequestInfo::ResourceTypePing: return "ping";
    case QWebEngineUrlRequestInfo::ResourceTypeServiceWorker: return "serviceWorker";
    case QWebEngineUrlRequestInfo::ResourceTypeCspReport: return "cspReport";
    case QWebEngineUrlRequestInfo::ResourceTypePluginResource: return "pluginResource";
    case QWebEngineUrlRequestInfo::ResourceTypeNavigationPreloadMainFrame: return "mainFrame";
    case QWebEngineUrlRequestInfo::ResourceTypeNavigationPreloadSubFrame: return "subFrame";
    case QWebEngineUrlRequestInfo::ResourceTypeWebSocket: return "websocket";
    default: return "other";
    }
}

class KiteInterceptor : public QWebEngineUrlRequestInterceptor {
public:
    KiteInterceptor(bool inPrivate, QObject *parent) : QWebEngineUrlRequestInterceptor(parent), m_private(inPrivate) {}
    void interceptRequest(QWebEngineUrlRequestInfo &info) override
    {
        const QByteArray url = info.requestUrl().toString(QUrl::FullyEncoded).toUtf8();
        const QByteArray fp = info.firstPartyUrl().toString(QUrl::FullyEncoded).toUtf8();
        const QByteArray ini = info.initiator().toString().toUtf8();
        if (kite_do_not_track()) info.setHttpHeader("DNT", "1");
        if (kite_gpc()) info.setHttpHeader("Sec-GPC", "1");
        // The languages pages are asked for. The profile has them too (Main.qml), but
        // when they change while Kite runs, Qt gives the network the bare list, without
        // the weights every browser sends ("fr-CH,fr" for "fr-CH,fr;q=0.9"), until Kite
        // is started again. A page's own, as a script may set for its requests, stays.
        {
            const QByteArray languages = takeBuf(kite_accept_language());
            if (!languages.isEmpty()) {
                bool own = false;
                const auto headers = info.httpHeaders();
                for (auto it = headers.cbegin(); it != headers.cend() && !own; ++it)
                    own = it.key().compare("accept-language", Qt::CaseInsensitive) == 0;
                if (!own) info.setHttpHeader("Accept-Language", languages);
            }
        }
        // An empty Referer set here removes the request's referrer.
        if (!kite_send_referer()) info.setHttpHeader("Referer", QByteArray());
        // Make addons.mozilla.org treat Kite as Firefox.
        {
            QByteArray ua = takeBuf(kite_user_agent_for(url.constData()));
            if (!ua.isEmpty()) {
                info.setHttpHeader("User-Agent", ua);
                // The browser it says it is has none of Chromium's client hints. Qt can't
                // take a header out, only empty it, so only those Chromium added are
                // emptied (by default three; more for a site that asked for them), not
                // every possible one, which no browser sends. (The flag that turned them
                // off, --disable-features=UserAgentClientHint, is gone from Chromium.)
                const auto headers = info.httpHeaders();
                for (auto it = headers.cbegin(); it != headers.cend(); ++it)
                    if (it.key().toLower().startsWith("sec-ch-ua")) info.setHttpHeader(it.key(), QByteArray());
            }
        }
        const QByteArray verdict = takeBuf(kite_intercept(url.constData(), fp.constData(), ini.constData(),
                                                          resourceTypeName(info.resourceType()), info.requestMethod().constData(), m_private ? 1 : 0));
        if (verdict.isEmpty()) return;
        if (verdict == "block") { info.block(true); return; }
        if (verdict.startsWith("redirect:")) { info.redirect(QUrl(QString::fromUtf8(verdict.mid(9)))); return; }
        if (verdict.startsWith("headers:")) {
            const auto arr = QJsonDocument::fromJson(verdict.mid(8)).array();
            for (const auto &h : arr) {
                const auto p = h.toArray();
                info.setHttpHeader(p.at(0).toString().toUtf8(), p.at(1).toString().toUtf8());
            }
        }
    }
private:
    const bool m_private;
};

// ---------------------------------------------------------------------------
static QByteArray cookieJson(const QNetworkCookie &c)
{
    QJsonObject o;
    o["name"] = QString::fromUtf8(c.name());
    o["value"] = QString::fromUtf8(c.value());
    o["domain"] = c.domain();
    o["path"] = c.path().isEmpty() ? QStringLiteral("/") : c.path();
    o["secure"] = c.isSecure();
    o["httpOnly"] = c.isHttpOnly();
    o["session"] = c.isSessionCookie();
    o["expirationDate"] = c.isSessionCookie() ? 0.0 : double(c.expirationDate().toSecsSinceEpoch());
    switch (c.sameSitePolicy()) {
    case QNetworkCookie::SameSite::Strict: o["sameSite"] = "strict"; break;
    case QNetworkCookie::SameSite::Lax: o["sameSite"] = "lax"; break;
    case QNetworkCookie::SameSite::None: o["sameSite"] = "no_restriction"; break;
    default: o["sameSite"] = "unspecified"; break;   // (it said nothing: kweb, as Firefox, sends it everywhere)
    }
    return QJsonDocument(o).toJson(QJsonDocument::Compact);
}

static QNetworkCookie cookieFromJson(const QJsonObject &o, QUrl *originOut)
{
    QNetworkCookie c(o["name"].toString().toUtf8(), o["value"].toString().toUtf8());
    const QUrl url(o["url"].toString());
    if (o.contains("domain") && !o["domain"].toString().isEmpty()) c.setDomain(o["domain"].toString());
    c.setPath(o.contains("path") ? o["path"].toString() : QStringLiteral("/"));
    c.setSecure(o["secure"].toBool());
    c.setHttpOnly(o["httpOnly"].toBool());
    if (o.contains("expirationDate")) c.setExpirationDate(QDateTime::fromSecsSinceEpoch(qint64(o["expirationDate"].toDouble())));
    const QString ss = o["sameSite"].toString();
    if (ss == "strict") c.setSameSitePolicy(QNetworkCookie::SameSite::Strict);
    else if (ss == "lax") c.setSameSitePolicy(QNetworkCookie::SameSite::Lax);
    else if (ss == "no_restriction") c.setSameSitePolicy(QNetworkCookie::SameSite::None);
    if (originOut) *originOut = url.isValid() ? QUrl(url.scheme() + "://" + url.host()) : QUrl();
    return c;
}

// Qt's own file dialog for pages does this too, but can't be told where to open.
extern "C" const char *kite_cpp_file_name_filters(const char *accepted_json)
{
    QMimeDatabase db;
    QStringList filters, globs;
    const auto add = [&](const QMimeType &type) {
        if (!type.isValid() || type.globPatterns().isEmpty()) return;
        globs += type.globPatterns();
        filters += type.filterString();
    };
    const QJsonArray accepted = QJsonDocument::fromJson(accepted_json).array();
    for (const QJsonValue &value : accepted) {
        const QString item = value.toString().trimmed().toLower();
        if (item.startsWith(QLatin1Char('.'))) {
            const QString glob = QLatin1Char('*') + item;
            globs += glob;
            filters += QStringLiteral("%1 (%1)").arg(glob);
        } else if (item.endsWith(QLatin1String("/*"))) {
            const QString prefix = item.chopped(1);
            for (const QMimeType &type : db.allMimeTypes())
                if (type.name().startsWith(prefix)) add(type);
        } else {
            add(db.mimeTypeForName(item));
        }
    }
    globs.removeDuplicates();
    filters.removeDuplicates();
    if (filters.size() > 1) filters.prepend(QStringLiteral("Accepted types (%1)").arg(globs.join(QLatin1Char(' '))));
    if (!filters.isEmpty()) filters.append(QStringLiteral("All files (*)"));
    static QByteArray out;
    out = QJsonDocument(QJsonArray::fromStringList(filters)).toJson(QJsonDocument::Compact);
    return out.constData();
}

extern "C" KiteBuf kite_sealed_cookies(const char *store);
extern "C" KiteBuf kite_known_cookies(const char *store);
extern "C" int kite_cookies_sealed();
extern "C" void kite_sealed_cookie_event(const char *store, const char *json, int removed);

// Cookies sealed on disk (sealed.rs): a profile keeping them in memory only is given
// its stored ones back as it is made, and every change is told to Kite, which writes
// them sealed. With sealing off but sealed ones left, they are given back too:
// QtWebEngine keeps them itself from then on.
static void restoreSealedCookies(QQuickWebEngineProfile *profile, const QByteArray &store)
{
    const QJsonArray list = QJsonDocument::fromJson(takeBuf(kite_sealed_cookies(store.constData()))).array();
    for (const QJsonValue &v : list) {
        QUrl origin;
        const QNetworkCookie c = cookieFromJson(v.toObject(), &origin);
        profile->cookieStore()->setCookie(c, origin);
    }
    if (!kite_cookies_sealed()) return;
    auto *cookies = profile->cookieStore();
    QObject::connect(cookies, &QWebEngineCookieStore::cookieAdded, profile, [store](const QNetworkCookie &c) {
        kite_sealed_cookie_event(store.constData(), cookieJson(c).constData(), 0);
    });
    QObject::connect(cookies, &QWebEngineCookieStore::cookieRemoved, profile, [store](const QNetworkCookie &c) {
        kite_sealed_cookie_event(store.constData(), cookieJson(c).constData(), 1);
    });
}

QObject *kiteContainerProfile(const QString &id); // bootstrap.cpp
void kiteWakeContainer(const QString &id); // bootstrap.cpp

// The cookies of the containers opened this session, by id.
static QHash<QString, QList<QNetworkCookie>> g_containerCookies;

// A container's profile, to change its cookies. A profile does nothing about cookies before
// its first page (one with only tabs that aren't loaded yet), so it is given one, once.
static QQuickWebEngineProfile *awakeContainer(const QString &id)
{
    static QSet<QString> awake;
    if (!awake.contains(id)) {
        awake.insert(id);
        kiteWakeContainer(id);
    }
    return static_cast<QQuickWebEngineProfile *>(kiteContainerProfile(id));
}

// The profile a cookie is for: that of its "container" (an id), or the primary one.
static QQuickWebEngineProfile *profileOfCookie(const QJsonObject &o)
{
    const QString container = o["container"].toString();
    return container.isEmpty() ? g_profile.data() : awakeContainer(container);
}

extern "C" void kite_cpp_set_cookie(const char *json)
{
    const QJsonObject o = QJsonDocument::fromJson(json).object();
    auto *profile = profileOfCookie(o);
    if (!profile) return;
    QUrl origin;
    const auto c = cookieFromJson(o, &origin);
    profile->cookieStore()->setCookie(c, origin);
}

extern "C" void kite_cpp_delete_cookie(const char *json)
{
    const QJsonObject o = QJsonDocument::fromJson(json).object();
    auto *profile = profileOfCookie(o);
    if (!profile) return;
    QUrl origin;
    const auto c = cookieFromJson(o, &origin);
    profile->cookieStore()->deleteCookie(c, origin);
}

// 1 when done through the profile; 0 when QtWebEngine hasn't been started this run
// (Main.qml ensureQt): Rust deletes its files then.
// All cookies of the primary profile (for deleting a site's cookies).
static QList<QNetworkCookie> g_cookies;

static void keepCookie(QList<QNetworkCookie> &list, const QNetworkCookie &c, bool there)
{
    list.removeIf([&c](const QNetworkCookie &o) { return o.hasSameIdentifier(c); });
    if (there) list.append(c);
}

// The cookies a new profile has from earlier: QtWebEngine tells of those it keeps itself
// only when they change (loadAllCookies() included).
static QList<QNetworkCookie> knownCookies(const QByteArray &store)
{
    QList<QNetworkCookie> list;
    for (const QJsonValue &v : QJsonDocument::fromJson(takeBuf(kite_known_cookies(store.constData()))).array())
        list.append(cookieFromJson(v.toObject(), nullptr));
    return list;
}

static QByteArray cookiesJson(const QList<QNetworkCookie> &cookies)
{
    QJsonArray list;
    for (const QNetworkCookie &c : cookies)
        list.append(QJsonDocument::fromJson(cookieJson(c)).object());
    return QJsonDocument(list).toJson(QJsonDocument::Compact);
}

// All cookies of the primary profile, as a JSON array of cookieJson (for handing them to
// kweb: kwebview.rs copy_cookies).
extern "C" const char *kite_cpp_all_cookies()
{
    static thread_local QByteArray out;
    out = cookiesJson(g_cookies);
    return out.constData();
}

// Those of a container, or "" if none of its tabs was opened this session (Rust has them then).
extern "C" const char *kite_cpp_container_cookies(const char *id)
{
    static thread_local QByteArray out;
    const QString container = QString::fromUtf8(id);
    out = g_containerCookies.contains(container) ? cookiesJson(g_containerCookies.value(container)) : QByteArray();
    return out.constData();
}

// Deletes those of `cookies` that are of these domains (a JSON array), or, `under`, of a
// name under one of them.
static void deleteCookiesOf(QQuickWebEngineProfile *profile, const QList<QNetworkCookie> &cookies, const QByteArray &domainsJson, bool under)
{
    const QJsonArray domains = QJsonDocument::fromJson(domainsJson).array();
    if (domains.isEmpty()) return;
    for (const QNetworkCookie &c : cookies) {
        const QString domain = c.domain().startsWith(QLatin1Char('.')) ? c.domain().mid(1) : c.domain();
        const bool ofThem = std::any_of(domains.begin(), domains.end(), [&](const QJsonValue &d) {
            const QString host = d.toString();
            return domain == host || (under && domain.endsWith(QLatin1Char('.') + host));
        });
        if (ofThem) profile->cookieStore()->deleteCookie(c);
    }
}

// Deletes the cookies of these very domains (a JSON array; under: and of the names under
// them), in a container or (id "") the primary profile: 1, or 0 when that profile isn't
// there (Rust changes its files then).
extern "C" int kite_cpp_delete_cookies_on(const char *id, const char *domainsJson, int under)
{
    const QString container = QString::fromUtf8(id);
    if (!(container.isEmpty() ? g_profile.data() : kiteContainerProfile(container))) return 0;
    auto *profile = container.isEmpty() ? g_profile.data() : awakeContainer(container);
    deleteCookiesOf(profile, container.isEmpty() ? g_cookies : g_containerCookies.value(container), domainsJson, under);
    return 1;
}

// DNS over HTTPS ("privacy.dnsOverHttps"): 0 = system DNS, 1 = secure DNS
// with fallback to the system's, 2 = secure DNS only. Applies at once.
extern "C" void kite_cpp_apply_dns(int mode, const char *server)
{
    QWebEngineGlobalSettings::DnsMode dns;
    const QString templ = QString::fromUtf8(server).trimmed();
    if (mode > 0 && templ.startsWith(QLatin1String("https://"))) {
        dns.secureMode = mode == 2 ? QWebEngineGlobalSettings::SecureDnsMode::SecureOnly : QWebEngineGlobalSettings::SecureDnsMode::SecureWithFallback;
        dns.serverTemplates = {templ};
    }
    if (!QWebEngineGlobalSettings::setDnsMode(dns))
        qWarning("Kite: DNS over HTTPS server not accepted: %s", server);
}

// The cookies and/or cache of a container, or with "" of the profile outside them, through
// QtWebEngine's profile for it if one of its tabs was opened this session: 1 then, 0 when
// there is none (its files are not in use, and Rust deletes them instead).
extern "C" int kite_cpp_clear(const char *id, int cookies, int cache)
{
    auto *profile = *id ? static_cast<QQuickWebEngineProfile *>(kiteContainerProfile(QString::fromUtf8(id))) : g_profile.data();
    if (!profile) return 0;
    if (cookies) profile->cookieStore()->deleteAllCookies();
    if (cache) profile->clearHttpCache();
    return 1;
}

// The site a host belongs to: example.co.uk for www.example.co.uk. "" for what has
// none, like an IP address.
extern "C" const char *kite_cpp_site_of(const char *host)
{
    static thread_local QByteArray out;
    out = qWebEngineGetDomainAndRegistry(QUrl(QStringLiteral("https://") + QString::fromUtf8(host))).toUtf8();
    return out.constData();
}

// The system's proxy for an address, as Qt knows it and QtWebEngine's pages take it:
// "http://[user:password@]host:port" or "socks5h://…"; "" for none. From any thread (it may
// take its time over a script the network has for it).
extern "C" const char *kite_cpp_system_proxy(const char *url)
{
    static thread_local QByteArray out;
    out.clear();
    const auto proxies = QNetworkProxyFactory::systemProxyForQuery(QNetworkProxyQuery(QUrl(QString::fromUtf8(url))));
    if (proxies.isEmpty()) return out.constData();
    const QNetworkProxy &proxy = proxies.first();
    if (proxy.type() == QNetworkProxy::NoProxy || proxy.type() == QNetworkProxy::DefaultProxy) return out.constData();
    QUrl address;
    address.setScheme(proxy.type() == QNetworkProxy::Socks5Proxy ? QStringLiteral("socks5h") : QStringLiteral("http"));
    address.setHost(proxy.hostName());
    address.setPort(proxy.port());
    address.setUserName(proxy.user());
    address.setPassword(proxy.password());
    out = address.toEncoded();
    return out.constData();
}

// SHA-256 of the certificate a certificate error is about (from QML: Qt gives its
// chain to C++ only), in hex; "" if it can't tell.
extern "C" const char *kite_cpp_cert_fingerprint(const QVariant *error)
{
    static thread_local QByteArray out;
    out.clear();
    if (error && error->canConvert<QWebEngineCertificateError>()) {
        const auto chain = error->value<QWebEngineCertificateError>().certificateChain();
        if (!chain.isEmpty()) out = chain.first().digest(QCryptographicHash::Sha256).toHex();
    }
    return out.constData();
}

// The desktop's colors as they are now, inside a Flatpak: a scheme file made
// when they changed (kite_core::desktopcolors), as the sandbox's kdeglobals has
// the ones Kite started with. "" before any change, and outside a Flatpak.
static QString s_desktopScheme;

// The color scheme Plasma gives the windows created from now on, which KWin
// colors their titlebars by (kite_core::privatecolors): it's read as a window
// is created, so Kite sets it around a private window's showing. "" for the
// desktop's own.
extern "C" void kite_cpp_set_color_scheme_for_new_windows(const char *path)
{
    const QString p = path && *path ? QString::fromUtf8(path) : s_desktopScheme;
    qApp->setProperty("KDE_COLOR_SCHEME_PATH", p.isEmpty() ? QVariant() : QVariant(p));
}

// The colors changed: KColorScheme, which Kirigami's style colors the chrome by,
// reads the scheme the application names in place of kdeglobals. Plasma's Qt
// integration has the new palette by then (from the settings portal), but leaves
// the application's alone once a scheme is named: it's taken from there, and the
// style is told to read its colors again.
extern "C" void kite_cpp_set_desktop_color_scheme(const char *path)
{
    if (!qApp)
        return;
    QMetaObject::invokeMethod(qApp, [p = QString::fromUtf8(path)] {
        s_desktopScheme = p;
        qApp->setProperty("KDE_COLOR_SCHEME_PATH", p);
        const QPalette before = QApplication::palette();
        QApplication::setPalette(QPalette());
        if (QApplication::palette() == before) {
            QEvent change(QEvent::ApplicationPaletteChange);
            QCoreApplication::sendEvent(qApp, &change);
        }
    }, Qt::QueuedConnection);
}

extern "C" void kite_cpp_copy_text(const char *text)
{
    QGuiApplication::clipboard()->setText(QString::fromUtf8(text));
}

// Copy Image for a page kweb shows: decoded pixels (premultiplied RGBA), or failing
// those the file's bytes for Qt to read. 1 when a picture went onto the clipboard.
extern "C" int kite_cpp_copy_image(const uchar *rgba, quint32 width, quint32 height, const uchar *bytes, size_t len)
{
    QImage image;
    if (rgba && width && height)
        image = QImage(rgba, int(width), int(height), int(width) * 4, QImage::Format_RGBA8888_Premultiplied).copy();
    else if (bytes && len)
        image = QImage::fromData(QByteArray::fromRawData(reinterpret_cast<const char *>(bytes), qsizetype(len)));
    if (image.isNull()) return 0;
    QGuiApplication::clipboard()->setImage(image);
    return 1;
}

// A preview of a picture for kweb's developer tools (Browser::preview_image): read from
// its file's bytes as Qt reads them, else from decoded pixels (premultiplied RGBA); at
// most maxSide pixels a side, as PNG. The picture's own size goes in *width and
// *height. The PNG stays until the next call on this thread; null when there is none.
extern "C" const uchar *kite_cpp_preview_image(const uchar *rgba, quint32 rgbaWidth, quint32 rgbaHeight, const uchar *bytes, size_t len,
                                               int maxSide, int *width, int *height, size_t *pngLen)
{
    thread_local QByteArray png;
    png.clear();
    *pngLen = 0;
    QImage image;
    if (bytes && len) {
        QByteArray data = QByteArray::fromRawData(reinterpret_cast<const char *>(bytes), qsizetype(len));
        QBuffer buffer(&data);
        buffer.open(QIODevice::ReadOnly);
        QImageReader reader(&buffer);
        // (Its size from its header: a large picture is decoded small, not whole.)
        const QSize size = reader.size();
        if (size.isValid()) {
            *width = size.width();
            *height = size.height();
            if (size.width() > maxSide || size.height() > maxSide)
                reader.setScaledSize(size.scaled(maxSide, maxSide, Qt::KeepAspectRatio));
        }
        image = reader.read();
        if (!size.isValid() && !image.isNull()) {
            *width = image.width();
            *height = image.height();
        }
    }
    if (image.isNull() && rgba && rgbaWidth && rgbaHeight) {
        image = QImage(rgba, int(rgbaWidth), int(rgbaHeight), int(rgbaWidth) * 4, QImage::Format_RGBA8888_Premultiplied).copy();
        *width = int(rgbaWidth);
        *height = int(rgbaHeight);
    }
    if (image.isNull()) return nullptr;
    if (image.width() > maxSide || image.height() > maxSide)
        image = image.scaled(maxSide, maxSide, Qt::KeepAspectRatio, Qt::SmoothTransformation);
    QBuffer out(&png);
    out.open(QIODevice::WriteOnly);
    if (!image.save(&out, "PNG")) return nullptr;
    *pngLen = size_t(png.size());
    return reinterpret_cast<const uchar *>(png.constData());
}

// The engine actually loaded, which can be newer than the one Kite was built
// against. Features come with the Chromium version; the security fixes go up
// to the patch version, usually a later one.
extern "C" const char *kite_cpp_webengine_version() { return qWebEngineVersion(); }
extern "C" const char *kite_cpp_chromium_version() { return qWebEngineChromiumVersion(); }
extern "C" const char *kite_cpp_chromium_security_patch() { return qWebEngineChromiumSecurityPatchVersion(); }

extern "C" const char *kite_cpp_qwebchannel_js()
{
    static QByteArray js;
    if (js.isEmpty()) {
        QFile f(QStringLiteral(":/qtwebchannel/qwebchannel.js"));
        if (f.open(QIODevice::ReadOnly)) js = f.readAll();
        if (js.isEmpty()) qWarning("Kite: qwebchannel.js resource not found; extensions will not work");
    }
    return js.constData();
}

// Called from bootstrap before QApplication exists.
void kite_register_schemes()
{
    QWebEngineUrlScheme ext("moz-extension");
    ext.setSyntax(QWebEngineUrlScheme::Syntax::Host);
    ext.setFlags(QWebEngineUrlScheme::SecureScheme | QWebEngineUrlScheme::CorsEnabled |
                 QWebEngineUrlScheme::FetchApiAllowed | QWebEngineUrlScheme::ContentSecurityPolicyIgnored);
    QWebEngineUrlScheme::registerScheme(ext);

    // Stand-in responses for blocked requests (see kite-core standin.rs):
    // a redirect target web pages may load, like moz-extension.
    QWebEngineUrlScheme res("kite-res");
    res.setSyntax(QWebEngineUrlScheme::Syntax::Path);
    res.setFlags(QWebEngineUrlScheme::SecureScheme | QWebEngineUrlScheme::CorsEnabled |
                 QWebEngineUrlScheme::FetchApiAllowed | QWebEngineUrlScheme::ContentSecurityPolicyIgnored);
    QWebEngineUrlScheme::registerScheme(res);

    QWebEngineUrlScheme kite("kite");
    kite.setSyntax(QWebEngineUrlScheme::Syntax::Path);
    kite.setFlags(QWebEngineUrlScheme::SecureScheme | QWebEngineUrlScheme::LocalAccessAllowed);
    QWebEngineUrlScheme::registerScheme(kite);
}

// Called from bootstrap once the QML profile object exists.
// kind: 0 = the main profile, 1 = private browsing, 2 = a container. (Private browsing's
// cookies aren't tracked: the extension cookies API has the others.)
void kite_install_profile_hooks(QObject *profileObject, int kind)
{
    auto *profile = static_cast<QQuickWebEngineProfile *>(profileObject);
    auto *schemes = new KiteSchemeHandler(kind == 1, profileObject);
    profile->installUrlSchemeHandler("moz-extension", schemes);
    profile->installUrlSchemeHandler("kite", schemes);
    profile->installUrlSchemeHandler("kite-res", schemes);
    profile->setUrlRequestInterceptor(new KiteInterceptor(kind == 1, profileObject));
    // A site's own cookie rule (Site Settings, "privacy.siteCookieRules"),
    // else "privacy.cookies": 0 = all, 1 = no third-party, 2 = none.
    profile->cookieStore()->setCookieFilter([](const QWebEngineCookieStore::FilterRequest &request) {
        const int rule = kite_cookie_rule(request.origin.host().toUtf8().constData());
        if (rule == 1 || rule == 3) return true;
        if (rule == 2) return false;
        const int policy = kite_cookie_policy();
        return policy == 0 || (policy == 1 && !request.thirdParty);
    });
    if (kind == 1) return;
    // (A container's storage is named "container-<id>", Main.qml.)
    if (kind == 0) {
        restoreSealedCookies(profile, QByteArray());
    } else {
        const QString storage = profileObject->property("storageName").toString();
        if (storage.startsWith(QLatin1String("container-")) && storage.size() > 10) {
            const QString id = storage.mid(10);
            auto *store = profile->cookieStore();
            g_containerCookies[id] = knownCookies(id.toUtf8());
            QObject::connect(store, &QWebEngineCookieStore::cookieAdded, profileObject, [id](const QNetworkCookie &c) { keepCookie(g_containerCookies[id], c, true); });
            QObject::connect(store, &QWebEngineCookieStore::cookieRemoved, profileObject, [id](const QNetworkCookie &c) { keepCookie(g_containerCookies[id], c, false); });
            restoreSealedCookies(profile, id.toUtf8());
            // Cookies of sites set to "until Kite closes" left over from a session that
            // didn't end normally: the first time only, those since are this session's.
            static QSet<QString> looked;
            if (!looked.contains(id)) {
                looked.insert(id);
                deleteCookiesOf(profile, g_containerCookies.value(id), takeBuf(kite_session_cookie_hosts()), true);
            }
        } else
            qWarning("Kite: a container profile without its name (%s): its cookies aren't kept", qPrintable(storage));
    }
    if (kind == 2) return;

    g_profile = profile;
    g_cookies = knownCookies(QByteArray());
    for (const QNetworkCookie &c : std::as_const(g_cookies)) kite_cookie_event(cookieJson(c).constData(), 0, 1);
    auto *store = profile->cookieStore();
    QObject::connect(store, &QWebEngineCookieStore::cookieAdded, profileObject, [](const QNetworkCookie &c) {
        keepCookie(g_cookies, c, true);
        kite_cookie_event(cookieJson(c).constData(), 0, g_initialCookiesDone ? 0 : 1);
    });
    QObject::connect(store, &QWebEngineCookieStore::cookieRemoved, profileObject, [](const QNetworkCookie &c) {
        keepCookie(g_cookies, c, false);
        kite_cookie_event(cookieJson(c).constData(), 1, 0);
    });
    store->loadAllCookies();
    QTimer::singleShot(1500, profileObject, [] {
        g_initialCookiesDone = true;
        // (Left over, as above.)
        if (g_profile) deleteCookiesOf(g_profile, g_cookies, takeBuf(kite_session_cookie_hosts()), true);
    });
}
