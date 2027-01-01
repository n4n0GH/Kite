// A page shown by kweb as a Qt Quick item: see kwebview.h.
#include "kwebview.h"
#include "kitebuf.h"
#include "access.h"

#include <QElapsedTimer>
#include <QScreen>
#include <QBuffer>
#include <QClipboard>
#include <QLocale>
#include <QCoreApplication>
#include <QCursor>
#include <QDateTime>
#include <QDir>
#include <QDrag>
#include <QImage>
#include <QMimeData>
#include <QPainter>
#include <QPointer>
#include <QRegularExpression>
#include <QFile>
#include <QFileInfo>
#include <QFontInfo>
#include <QPixmap>
#include <QSet>
#include <QSettings>
#include <QStandardPaths>
#include <QtEndian>
#include <optional>
#include <QGuiApplication>
#include <QInputMethod>
#include <QInputMethodEvent>
#include <QTextFormat>
#include <QPalette>
#include <QColor>
#include <QJSEngine>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMutex>
#include <QSemaphore>
#include <QThread>
#include <memory>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QSGSimpleTextureNode>
#include <QSGTexture>
#include <QOpenGLContext>
#include <QOpenGLExtraFunctions>
#include <QSGRendererInterface>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <utility>

extern "C" {
int kweb_available();
void kweb_shutdown();
KwebHandle *kweb_view_new(const char *url, quint32 width, quint32 height, float scale, int dark, int privateBrowsing, const char *container, void (*notify)(void *), void *ctx);
KwebHandle *kweb_view_adopt(quint64 token, void (*notify)(void *), void *ctx);
void kweb_view_refuse(quint64 token);
void kweb_view_free(KwebHandle *view);
quint64 kweb_view_number(KwebHandle *view);
KiteBuf kweb_view_events(KwebHandle *view);
KiteBuf kweb_view_frame(KwebHandle *view, quint32 *width, quint32 *height);
void kweb_set_gpu_share(void *eglDisplay, void *eglContext);
bool kweb_view_paints_shared(KwebHandle *view);
struct KwebGpuFrame { void *image; quint32 width; quint32 height; };
bool kweb_view_take_gpu_frame(KwebHandle *view, KwebGpuFrame *frame);
KiteBuf kweb_view_favicon(KwebHandle *view, quint32 *width, quint32 *height);
void kweb_view_load(KwebHandle *view, const char *url);
void kweb_view_do(KwebHandle *view, int what);
void kweb_view_resize(KwebHandle *view, quint32 width, quint32 height, float scale);
void kweb_view_set_screen(KwebHandle *view, const qint32 *screen, const qint32 *window);
void kweb_view_set_frame_rate(KwebHandle *view, double hz);
void kweb_view_set_device(KwebHandle *view, const char *userAgent, int touch);
void kweb_download_cancel(quint64 id);
void kweb_view_set(KwebHandle *view, int what, int on);
void kweb_view_set_tab(KwebHandle *view, qint64 tab);
void kweb_view_answer_permission(KwebHandle *view, quint64 id, int granted);
KiteBuf kweb_view_notice_icon(KwebHandle *view, quint64 id, quint32 *width, quint32 *height);
void kweb_view_notice_is(KwebHandle *view, quint64 id, int what, int button);
void kweb_view_pointer_held(KwebHandle *view, const char *why);
void kweb_view_pointer_moved(KwebHandle *view, double dx, double dy);
void kweb_view_small_window(KwebHandle *view, int width, int height, float scale);
void kweb_view_small_window_over(KwebHandle *view, int pause, const char *refused);
void kweb_view_video_command(KwebHandle *view, int what, double to);
KiteBuf kweb_view_video_picture(KwebHandle *view, quint32 *width, quint32 *height);
void kweb_view_zoom(KwebHandle *view, float zoom);
void kweb_view_watch_network(KwebHandle *view, int on);
KiteBuf kweb_view_net_content(KwebHandle *view, uint64_t id);
quint64 kweb_view_evaluate(KwebHandle *view, const char *script, quint32 world, int frames);
void kweb_view_go_on(KwebHandle *view, const char *document, const char *except);
quint64 kweb_view_evaluate_in_document(KwebHandle *view, const char *script, quint32 world, const char *document);
quint64 kweb_view_list_frames(KwebHandle *view);
quint64 kweb_view_fill_fields(KwebHandle *view, const char *document, const char *fields);
quint64 kweb_view_evaluate_formatted(KwebHandle *view, const char *script, quint32 format);
void kweb_view_answer_menu(KwebHandle *view, quint64 id, int action);
void kweb_view_replace_misspelled(KwebHandle *view, quint64 id, const char *text, size_t len);
void kweb_view_answer_select(KwebHandle *view, quint64 id, const quint32 *options, size_t count, int keep);
void kweb_view_answer_files(KwebHandle *view, quint64 id, const char *paths);
void kweb_view_answer_pick(KwebHandle *view, quint64 id, const char *value);
quint64 kweb_view_ask_to_leave(KwebHandle *view, int how);
void kweb_view_answer_sign_in(KwebHandle *view, quint64 id, const char *name, const char *password);
void kweb_view_compose(KwebHandle *view, const char *text, quint32 caret, quint32 target_start, quint32 target_end);
void kweb_view_commit_text(KwebHandle *view, const char *text);
void kweb_view_answer_dialog(KwebHandle *view, quint64 id, int accepted, const char *text, int no_more);
void kweb_view_print(KwebHandle *view, const char *path, const char *settings, quint64 asked);
void kweb_set_accent(const char *color);
void kweb_set_interface_font(const char *family);
void kweb_set_date_formats(const char *date, const char *time, const char *months, const char *am, const char *pm, const char *week);
void kweb_view_answer_clipboard_read(KwebHandle *view, quint64 id, int allowed);
void kweb_view_held(KwebHandle *view, quint32 qtModifiers, quint32 buttons);
void kweb_view_mouse_move(KwebHandle *view, float x, float y);
void kweb_view_mouse_left(KwebHandle *view);
void kweb_view_drag_enter(KwebHandle *view, float x, float y, quint64 source, const char *items, const char *effectAllowed, int proposed);
int kweb_view_drag_move(KwebHandle *view, float x, float y, int proposed, int waitMs);
void kweb_view_drag_leave(KwebHandle *view);
void kweb_view_drag_drop(KwebHandle *view, float x, float y);
void kweb_view_drag_end(KwebHandle *view, quint64 id, int action);
void kweb_view_mouse_button(KwebHandle *view, float x, float y, int button, int down);
void kweb_view_wheel(KwebHandle *view, float x, float y, double dx, double dy);
void kweb_view_touch(KwebHandle *view, int id, int phase, float x, float y);
void kweb_view_key(KwebHandle *view, int down, int qtKey, const char *text, quint32 scanCode, quint32 qtModifiers, int repeat);
}

// bootstrap.cpp: how far a notch of the wheel moves a page, and whether a wheel event
// is a mouse's.
int kiteWheelPixels();
bool kiteWheelIsNotches(const QWheelEvent *w);
QPointF kiteTouchpadPixels(const QWheelEvent *w);

// ---- the clipboard, for the engine's thread ----
// Qt's clipboard belongs to the user interface's thread, and on Wayland can only be read
// while one of Kite's windows has the keyboard. So what it holds is kept here whenever
// it changes, for the engine to read; what the engine puts there is handed over.
namespace {
QMutex g_clipboardLock;
QByteArray g_clipboardText;
bool g_clipboardWatched = false;

void watchClipboard()
{
    if (g_clipboardWatched) return;
    g_clipboardWatched = true;
    auto *clipboard = QGuiApplication::clipboard();
    const auto keep = [clipboard] {
        const QByteArray text = clipboard->text().toUtf8();
        QMutexLocker lock(&g_clipboardLock);
        g_clipboardText = text;
    };
    QObject::connect(clipboard, &QClipboard::dataChanged, qApp, keep);
    keep();
    QObject::connect(qApp, &QCoreApplication::aboutToQuit, qApp, [] { kweb_shutdown(); });
    // The desktop's accent colour, for the form controls of kweb's pages.
    {
        const QPalette palette = QGuiApplication::palette();
        const QColor accent = palette.color(QPalette::Active, QPalette::Accent);
        kweb_set_accent((accent.isValid() ? accent : palette.color(QPalette::Active, QPalette::Highlight)).name(QColor::HexRgb).toUtf8().constData());
    }
    // The font that the desktop's windows are written in: `system-ui` in kweb's pages.
    // (The one that is there for it: the setting may name an alias such as "Sans Serif".)
    kweb_set_interface_font(QFontInfo(QGuiApplication::font()).family().toUtf8().constData());
    // How dates and times are written here (Plasma's regional settings, through
    // QLocale): what date and time inputs show their values in.
    {
        const QLocale locale;
        QStringList months;
        for (int m = 1; m <= 12; ++m) months << locale.standaloneMonthName(m, QLocale::LongFormat);
        kweb_set_date_formats(locale.dateFormat(QLocale::ShortFormat).toUtf8().constData(),
                              locale.timeFormat(QLocale::ShortFormat).toUtf8().constData(),
                              months.join(QLatin1Char('\n')).toUtf8().constData(),
                              locale.amText().toUtf8().constData(), locale.pmText().toUtf8().constData(),
                              QCoreApplication::translate("KwebView", "Week").toUtf8().constData());
    }
}

void notifyView(void *ctx)
{
    // (From the engine's thread. A view that is gone by then never gets it: queued calls
    // to a deleted object are dropped, and the engine stops calling when the view is freed.)
    QMetaObject::invokeMethod(static_cast<KwebView *>(ctx), "pump", Qt::QueuedConnection);
}

Qt::CursorShape cursorShape(const QString &name)
{
    static const QHash<QString, Qt::CursorShape> shapes = {
        {QStringLiteral("none"), Qt::BlankCursor}, {QStringLiteral("default"), Qt::ArrowCursor},
        {QStringLiteral("pointer"), Qt::PointingHandCursor}, {QStringLiteral("context-menu"), Qt::ArrowCursor},
        {QStringLiteral("help"), Qt::WhatsThisCursor}, {QStringLiteral("progress"), Qt::BusyCursor},
        {QStringLiteral("wait"), Qt::WaitCursor}, {QStringLiteral("cell"), Qt::CrossCursor},
        {QStringLiteral("crosshair"), Qt::CrossCursor}, {QStringLiteral("text"), Qt::IBeamCursor},
        {QStringLiteral("vertical-text"), Qt::IBeamCursor}, {QStringLiteral("alias"), Qt::DragLinkCursor},
        {QStringLiteral("copy"), Qt::DragCopyCursor}, {QStringLiteral("move"), Qt::SizeAllCursor},
        {QStringLiteral("no-drop"), Qt::ForbiddenCursor}, {QStringLiteral("not-allowed"), Qt::ForbiddenCursor},
        {QStringLiteral("grab"), Qt::OpenHandCursor}, {QStringLiteral("grabbing"), Qt::ClosedHandCursor},
        {QStringLiteral("e-resize"), Qt::SizeHorCursor}, {QStringLiteral("w-resize"), Qt::SizeHorCursor},
        {QStringLiteral("ew-resize"), Qt::SizeHorCursor}, {QStringLiteral("col-resize"), Qt::SplitHCursor},
        {QStringLiteral("n-resize"), Qt::SizeVerCursor}, {QStringLiteral("s-resize"), Qt::SizeVerCursor},
        {QStringLiteral("ns-resize"), Qt::SizeVerCursor}, {QStringLiteral("row-resize"), Qt::SplitVCursor},
        {QStringLiteral("ne-resize"), Qt::SizeBDiagCursor}, {QStringLiteral("sw-resize"), Qt::SizeBDiagCursor},
        {QStringLiteral("nesw-resize"), Qt::SizeBDiagCursor}, {QStringLiteral("nw-resize"), Qt::SizeFDiagCursor},
        {QStringLiteral("se-resize"), Qt::SizeFDiagCursor}, {QStringLiteral("nwse-resize"), Qt::SizeFDiagCursor},
        {QStringLiteral("all-scroll"), Qt::SizeAllCursor}, {QStringLiteral("zoom-in"), Qt::ArrowCursor},
        {QStringLiteral("zoom-out"), Qt::ArrowCursor},
    };
    return shapes.value(name, Qt::ArrowCursor);
}

// ---- cursors Qt has no shape for, from the cursor theme ----
// CSS names a few cursors Qt's shapes lack: `zoom-in` and `zoom-out` (a picture that
// opens larger, krautchan.org's thumbnails), `context-menu`, `cell`, `vertical-text`.
// Cursor themes have them under the same names (the freedesktop cursor names), as
// Xcursor files: read here and made into a cursor of the theme's size at the screen's
// scale. Without the theme's, a zoom cursor is the pointing hand (it can be clicked)
// and the others the nearest Qt shape.
QStringList cursorDirs()
{
    QStringList dirs;
    const QByteArray path = qgetenv("XCURSOR_PATH");
    if (!path.isEmpty()) {
        for (const QString &dir : QString::fromLocal8Bit(path).split(QLatin1Char(':'), Qt::SkipEmptyParts))
            dirs << QDir::cleanPath(dir.startsWith(QLatin1Char('~')) ? QDir::homePath() + dir.mid(1) : dir);
        return dirs;
    }
    const QByteArray dataHome = qgetenv("XDG_DATA_HOME");
    dirs << (dataHome.isEmpty() ? QDir::homePath() + QLatin1String("/.local/share") : QString::fromLocal8Bit(dataHome)) + QLatin1String("/icons");
    dirs << QDir::homePath() + QLatin1String("/.icons");
    const QByteArray dataDirs = qgetenv("XDG_DATA_DIRS");
    for (const QString &dir : QString::fromLocal8Bit(dataDirs.isEmpty() ? QByteArray("/usr/local/share:/usr/share") : dataDirs).split(QLatin1Char(':'), Qt::SkipEmptyParts))
        dirs << dir + QLatin1String("/icons");
    dirs << QStringLiteral("/usr/share/pixmaps");
    return dirs;
}

// The theme and size: XCURSOR_THEME and XCURSOR_SIZE (Plasma sets them for its
// programs), else Plasma's settings, else Plasma's own theme.
QString cursorThemeName()
{
    const QByteArray env = qgetenv("XCURSOR_THEME");
    if (!env.isEmpty()) return QString::fromLocal8Bit(env);
    const QString name = QSettings(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation) + QLatin1String("/kcminputrc"), QSettings::IniFormat)
                             .value(QStringLiteral("Mouse/cursorTheme")).toString();
    return name.isEmpty() ? QStringLiteral("breeze_cursors") : name;
}

int cursorThemeSize()
{
    bool ok = false;
    int size = qEnvironmentVariableIntValue("XCURSOR_SIZE", &ok);
    if (ok && size > 0) return size;
    size = QSettings(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation) + QLatin1String("/kcminputrc"), QSettings::IniFormat)
               .value(QStringLiteral("Mouse/cursorSize")).toInt();
    return size > 0 ? size : 24;
}

// The cursor's file in the theme or the themes it inherits from.
QString cursorFile(const QStringList &dirs, const QString &theme, const QString &name, int depth = 0)
{
    for (const QString &dir : dirs) {
        const QString file = dir + QLatin1Char('/') + theme + QLatin1String("/cursors/") + name;
        if (QFileInfo::exists(file)) return file;
    }
    if (depth > 4) return {};
    for (const QString &dir : dirs) {
        const QString index = dir + QLatin1Char('/') + theme + QLatin1String("/index.theme");
        if (!QFileInfo::exists(index)) continue;
        QSettings settings(index, QSettings::IniFormat);
        const QVariant inherits = settings.value(QStringLiteral("Icon Theme/Inherits"));
        const QStringList parents = inherits.typeId() == QMetaType::QStringList ? inherits.toStringList() : inherits.toString().split(QLatin1Char(','), Qt::SkipEmptyParts);
        for (const QString &parent : parents) {
            const QString found = cursorFile(dirs, parent.trimmed(), name, depth + 1);
            if (!found.isEmpty()) return found;
        }
        break;
    }
    return {};
}

// An Xcursor file's picture nearest `pixels` in size (the first, if it is animated).
// The format: "Xcur", the header's length, a version, the number of entries, then for
// each entry its type, size and place; a picture (type 0xfffd0002) has a header of nine
// 32-bit numbers (length, type, size, version, width, height, hot spot x and y, delay)
// and then its pixels, premultiplied ARGB, all little-endian.
std::optional<QCursor> xcursor(const QString &file, int logical, qreal scale)
{
    QFile f(file);
    if (!f.open(QIODevice::ReadOnly) || f.size() > 16 * 1024 * 1024) return std::nullopt;
    const QByteArray data = f.readAll();
    const auto u32 = [&data](qsizetype at, quint32 *out) {
        if (at < 0 || at + 4 > data.size()) return false;
        *out = qFromLittleEndian<quint32>(data.constData() + at);
        return true;
    };
    quint32 headerLength, entries;
    if (!data.startsWith("Xcur") || !u32(4, &headerLength) || !u32(12, &entries) || entries > 4096) return std::nullopt;
    const int wanted = qMax(1, qRound(logical * scale));
    quint32 bestSize = 0, bestAt = 0;
    for (quint32 i = 0; i < entries; i++) {
        quint32 type, size, at;
        if (!u32(headerLength + i * 12, &type) || !u32(headerLength + i * 12 + 4, &size) || !u32(headerLength + i * 12 + 8, &at)) return std::nullopt;
        if (type != 0xfffd0002u) continue;
        // The smallest at least as large as wanted, else the largest.
        const bool better = !bestSize || (size >= quint32(wanted) ? (bestSize < quint32(wanted) || size < bestSize) : (bestSize < quint32(wanted) && size > bestSize));
        if (better) { bestSize = size; bestAt = at; }
    }
    quint32 chunkLength, width, height, hotX, hotY;
    if (!bestSize || !u32(bestAt, &chunkLength) || !u32(bestAt + 16, &width) || !u32(bestAt + 20, &height) || !u32(bestAt + 24, &hotX) || !u32(bestAt + 28, &hotY))
        return std::nullopt;
    if (!width || !height || width > 1024 || height > 1024 || qsizetype(bestAt) + chunkLength + qsizetype(width) * height * 4 > data.size()) return std::nullopt;
    QImage image(int(width), int(height), QImage::Format_ARGB32_Premultiplied);
    const char *pixels = data.constData() + bestAt + chunkLength;
    for (quint32 y = 0; y < height; y++) {
        auto *line = reinterpret_cast<quint32 *>(image.scanLine(int(y)));
        for (quint32 x = 0; x < width; x++) line[x] = qFromLittleEndian<quint32>(pixels + (y * width + x) * 4);
    }
    // Shown at the theme's size: a picture made for a larger one is scaled down by Qt.
    QPixmap pixmap = QPixmap::fromImage(image);
    const qreal ratio = qreal(bestSize) / logical;
    pixmap.setDevicePixelRatio(ratio);
    return QCursor(pixmap, qRound(hotX / ratio), qRound(hotY / ratio));
}

QCursor cursorFor(const QString &name, qreal scale)
{
    static const QSet<QString> fromTheme = {QStringLiteral("zoom-in"), QStringLiteral("zoom-out"), QStringLiteral("context-menu"), QStringLiteral("cell"), QStringLiteral("vertical-text")};
    if (!fromTheme.contains(name)) return QCursor(cursorShape(name));
    static QHash<QString, std::optional<QCursor>> made;
    const QString key = name + QLatin1Char('@') + QString::number(scale);
    auto it = made.find(key);
    if (it == made.end()) {
        const QString file = cursorFile(cursorDirs(), cursorThemeName(), name);
        it = made.insert(key, file.isEmpty() ? std::nullopt : xcursor(file, cursorThemeSize(), scale));
    }
    if (*it) return **it;
    return QCursor(name.startsWith(QLatin1String("zoom-")) ? Qt::PointingHandCursor : cursorShape(name));
}

void freeBuf(void *info)
{
    auto *buf = static_cast<KiteBuf *>(info);
    kite_buf_free(*buf);
    delete buf;
}

// A picture from the engine, without copying it: the image owns the engine's bytes.
QImage imageOf(KiteBuf buf, quint32 width, quint32 height, QImage::Format format)
{
    if (!width || !height || buf.len < size_t(width) * height * 4) {
        kite_buf_free(buf);
        return {};
    }
    return QImage(buf.ptr, int(width), int(height), int(width) * 4, format, freeBuf, new KiteBuf(buf));
}
}

extern "C" char *kite_cpp_kweb_clipboard_text()
{
    QMutexLocker lock(&g_clipboardLock);
    return g_clipboardText.isNull() ? nullptr : strdup(g_clipboardText.constData());
}

extern "C" void kite_cpp_kweb_set_clipboard_text(const char *text, size_t len)
{
    const QString s = QString::fromUtf8(text, qsizetype(len));
    {
        QMutexLocker lock(&g_clipboardLock);
        g_clipboardText = s.toUtf8();
    }
    QMetaObject::invokeMethod(qApp, [s] { QGuiApplication::clipboard()->setText(s); }, Qt::QueuedConnection);
}

// ---- the clipboard with all its kinds, for pages' copies and pastes ----
// Text, HTML and pictures, packed as: for each kind, its name's length (32 bits, little
// endian), the name, the data's length, the data. Pictures are PNG.
namespace {
void packKind(QByteArray &out, const QByteArray &kind, const QByteArray &data)
{
    char n[4];
    qToLittleEndian<quint32>(quint32(kind.size()), n);
    out.append(n, 4).append(kind);
    qToLittleEndian<quint32>(quint32(data.size()), n);
    out.append(n, 4).append(data);
}
}

// What the clipboard holds (malloc'd, `*len` bytes; null for nothing), from a page's
// thread: Qt's clipboard is read on its own thread, waited for at most 3 seconds (a busy
// interface gives the text it last saw).
extern "C" unsigned char *kite_cpp_kweb_clipboard_read(size_t *len)
{
    struct Got {
        QString text, html;
        QImage image;
        bool read = false;
    };
    auto got = std::make_shared<Got>();
    auto ready = std::make_shared<QSemaphore>();
    const auto readIt = [got, ready] {
        if (const QMimeData *data = QGuiApplication::clipboard()->mimeData()) {
            if (data->hasText()) got->text = data->text();
            if (data->hasHtml()) got->html = data->html();
            if (data->hasImage()) got->image = qvariant_cast<QImage>(data->imageData());
            got->read = true;
        }
        ready->release();
    };
    if (QThread::currentThread() == qApp->thread())
        readIt();
    else
        QMetaObject::invokeMethod(qApp, readIt, Qt::QueuedConnection);
    QByteArray out;
    if (ready->tryAcquire(1, 3000)) {
        if (!got->text.isEmpty()) packKind(out, "text/plain", got->text.toUtf8());
        if (!got->html.isEmpty()) packKind(out, "text/html", got->html.toUtf8());
        if (!got->image.isNull()) {
            QByteArray png;
            QBuffer buffer(&png);
            buffer.open(QIODevice::WriteOnly);
            if (got->image.save(&buffer, "PNG")) packKind(out, "image/png", png);
        }
    } else {
        QMutexLocker lock(&g_clipboardLock);
        if (!g_clipboardText.isEmpty()) packKind(out, "text/plain", g_clipboardText);
    }
    *len = size_t(out.size());
    if (out.isEmpty()) return nullptr;
    auto *p = static_cast<unsigned char *>(malloc(out.size()));
    if (p) memcpy(p, out.constData(), out.size());
    return p;
}

// Puts these kinds on the clipboard at once (packed as above; none: emptied), from any thread.
extern "C" void kite_cpp_kweb_clipboard_write(const unsigned char *packed, size_t len)
{
    QString text, html;
    QByteArray png;
    size_t at = 0;
    const auto take = [&](QByteArray &into) {
        if (at + 4 > len) return false;
        const quint32 n = qFromLittleEndian<quint32>(packed + at);
        at += 4;
        if (at + n > len) return false;
        into = QByteArray(reinterpret_cast<const char *>(packed + at), qsizetype(n));
        at += n;
        return true;
    };
    QByteArray kind, data;
    while (take(kind) && take(data)) {
        if (kind == "text/plain") text = QString::fromUtf8(data);
        else if (kind == "text/html") html = QString::fromUtf8(data);
        else if (kind == "image/png") png = data;
    }
    {
        QMutexLocker lock(&g_clipboardLock);
        g_clipboardText = text.toUtf8();
    }
    QMetaObject::invokeMethod(qApp, [text, html, png] {
        if (text.isEmpty() && html.isEmpty() && png.isEmpty()) {
            QGuiApplication::clipboard()->clear();
            return;
        }
        auto *data = new QMimeData;
        if (!text.isEmpty()) data->setText(text);
        if (!html.isEmpty()) data->setHtml(html);
        if (!png.isEmpty()) {
            const QImage image = QImage::fromData(png, "PNG");
            if (!image.isNull()) data->setImageData(image);
        }
        QGuiApplication::clipboard()->setMimeData(data);
    }, Qt::QueuedConnection);
}

KwebView::KwebView(QQuickItem *parent) : QQuickItem(parent)
{
    setFlag(ItemHasContents);
    m_wheelTimer.setInterval(10);
    m_wheelTimer.setTimerType(Qt::PreciseTimer);
    connect(&m_wheelTimer, &QTimer::timeout, this, &KwebView::wheelStep);
    // (A page whose script is busy with something else is left without its say.)
    m_leaveTimer.setSingleShot(true);
    m_leaveTimer.setInterval(800);
    connect(&m_leaveTimer, &QTimer::timeout, this, [this] { if (m_leaveAsk && m_leaveDialog.isEmpty()) leaveAnswered(true); });
    setFlag(ItemIsFocusScope, false);
    setAcceptedMouseButtons(Qt::AllButtons);
    setAcceptHoverEvents(true);
    // (What is dragged over the page, from it or from elsewhere: dragEnterEvent.)
    setFlag(ItemAcceptsDrops);
    // Fingers on a touch screen go to the engine as they are: it pans and zooms the
    // page with them as the page's `touch-action` lets it, tells the page of them
    // (touch events), and makes a tap a click. (Not taken, Qt would hand them over as
    // a mouse's, and a finger drawn over the page would select text.)
    setAcceptTouchEvents(true);
    setActiveFocusOnTab(true);
    // A picture of another size than the item (while the engine catches up with a
    // resize) is shown as it is, from the top left, and cut at the item's edge.
    setClip(true);
}

KwebView::~KwebView()
{
    for (const QString &icon : std::as_const(m_notices)) {
        if (!icon.isEmpty()) QFile::remove(icon);
    }
    KiteAccess::remove(this);
    if (m_view) kweb_view_free(m_view);
}

quint64 KwebView::number() const
{
    return m_view ? kweb_view_number(m_view) : 0;
}

bool KwebView::available() { return kweb_available() != 0; }

qreal KwebView::scale() const
{
    // (The developer tools' device sizes give a pixel ratio of their own.)
    if (m_pixelRatio > 0) return m_pixelRatio;
    return window() ? window()->effectiveDevicePixelRatio() : 1.0;
}

void KwebView::setPixelRatio(qreal ratio)
{
    ratio = ratio > 0 ? qBound(0.5, ratio, 4.0) : 0;
    if (qFuzzyCompare(ratio + 1, m_pixelRatio + 1)) return;
    m_pixelRatio = ratio;
    if (m_view) resizeView();
    update();
}

void KwebView::tellDevice()
{
    if (m_view) kweb_view_set_device(m_view, m_deviceUserAgent.toUtf8().constData(), m_touchScreen);
}

void KwebView::setDeviceUserAgent(const QString &userAgent)
{
    if (userAgent == m_deviceUserAgent) return;
    m_deviceUserAgent = userAgent;
    tellDevice();
}

void KwebView::setTouchScreen(bool touch)
{
    if (touch == m_touchScreen) return;
    // (A finger that was down is lifted.)
    if (m_finger && m_view) kweb_view_touch(m_view, 0, 3, 0, 0);
    m_finger = false;
    m_touchScreen = touch;
    tellDevice();
    if (touch && m_view) kweb_view_mouse_left(m_view);
}

void KwebView::setEmulatedScreen(const QSizeF &size)
{
    if (size == m_emulatedScreen) return;
    m_emulatedScreen = size;
    tellScreen();
}

void KwebView::componentComplete()
{
    QQuickItem::componentComplete();
    start();
}

// glEGLImageTargetTexture2DOES, as the context has it; null: it hasn't.
using ImageToTexture = void (*)(GLenum target, void *image);
static ImageToTexture imageToTexture(QOpenGLContext *context)
{
    return reinterpret_cast<ImageToTexture>(context->getProcAddress("glEGLImageTargetTexture2DOES"));
}

// kweb paints into textures that the window draws, when the window draws with OpenGL on
// EGL (Wayland): it is told Kite's EGL display and Qt's global share context (made since
// Kite sets Qt::AA_ShareOpenGLContexts) before its engine starts, at the first view.
// (The context for its config only: kweb's own shares nothing with it.)
static void shareGpuWithKweb()
{
    if (QQuickWindow::graphicsApi() != QSGRendererInterface::OpenGL) return;
    if (!QGuiApplication::platformName().startsWith(QLatin1String("wayland"))) return;
    QOpenGLContext *share = QOpenGLContext::globalShareContext();
    if (!share) return;
    auto *egl = share->nativeInterface<QNativeInterface::QEGLContext>();
    if (!egl || !imageToTexture(share)) return;
    kweb_set_gpu_share(egl->display(), egl->nativeContext());
}

// What is done before the engine starts, whoever starts it (also a site's service worker, with
// no page there).
extern "C" void kite_cpp_before_kweb()
{
    static const bool shared = (shareGpuWithKweb(), true);
    Q_UNUSED(shared);
    watchClipboard();
}

static bool asksServer(const QUrl &url, const QUrl &shown);

void KwebView::start()
{
    if (m_view || !isComponentComplete() || !available()) return;
    // (Not before it has a size: the engine lays the page out for the view's width.)
    if (width() < 1 || height() < 1) return;
    if (m_adopt.isEmpty() && m_url.isEmpty()) return;
    kite_cpp_before_kweb();
    const qreal s = scale();
    const bool adopts = !m_adopt.isEmpty();
    if (adopts) {
        // (It is good for this once: a view made in place of this one goes by the address.)
        m_view = kweb_view_adopt(std::exchange(m_adopt, QString()).toULongLong(), notifyView, this);
        if (m_view) kweb_view_resize(m_view, quint32(qMax(1.0, width() * s)), quint32(qMax(1.0, height() * s)), float(s));
    } else {
        m_view = kweb_view_new(m_url.toString(QUrl::FullyEncoded).toUtf8().constData(), quint32(qMax(1.0, width() * s)), quint32(qMax(1.0, height() * s)), float(s), m_dark, m_private, m_container.toUtf8().constData(), notifyView, this);
    }
    if (!m_view) return;
    // (A view made for an address is on its way there; one adopted says so itself.)
    if (!adopts && asksServer(m_url, QUrl())) setNavigating(m_url);
    tellScreen();
    if (!m_deviceUserAgent.isEmpty() || m_touchScreen) tellDevice();
    if (!qFuzzyCompare(m_zoom, 1.0)) kweb_view_zoom(m_view, float(m_zoom));
    kweb_view_set(m_view, 1, isVisible());
    kweb_view_set(m_view, 0, hasActiveFocus());
    kweb_view_set(m_view, 3, m_smoothScrolling);
    if (m_watchNetwork) kweb_view_watch_network(m_view, 1);
    if (m_audioMuted) kweb_view_set(m_view, 4, 1);
    if (m_forcedDark) kweb_view_set(m_view, 6, 1);
    kweb_view_set_tab(m_view, m_tabId);
    KiteAccess::add(this, number());
}

// The page is on its way to an address whose server has not answered yet (or, with an
// empty one, no longer is): shown as loading for that time. The engine tells of a page's
// load only once the first of it has come, which a slow site takes seconds for; until
// then a tab opened from a link said "New Tab" and nothing more.
void KwebView::setNavigating(const QUrl &to)
{
    if (to == m_navigatingUrl) return;
    const bool wasLoading = loading();
    const int wasProgress = loadProgress();
    m_navigatingUrl = to;
    m_addressComes = !to.isEmpty() && to != m_url;
    Q_EMIT navigatingUrlChanged();
    if (loadProgress() != wasProgress) Q_EMIT loadProgressChanged();
    if (loading() != wasLoading) Q_EMIT loadingChanged();
}

static bool isEmptyPage(const QUrl &url)
{
    return url.isEmpty() || url == QUrl(QStringLiteral("about:blank"));
}

// How far the load of the page is, as the engine tells it: "started", "showing" (there is
// something to see), or that it has ended.
void KwebView::loadState(const QString &state)
{
    // (Its address never came: it is the one that is shown.)
    const bool waited = m_startWaits;
    m_startWaits = false;
    if (state != QLatin1String("started")) m_sentTo = QUrl();
    if (waited && state != QLatin1String("started")) loadState(QStringLiteral("started"));
    const bool started = state == QLatin1String("started");
    const bool showing = state == QLatin1String("showing");
    // The load of the engine's page for a crashed one is no load of the tab's: it
    // would take the tab's word of the crash away the moment it was put up.
    const bool busy = started || showing;
    if (m_crashPage) { if (!busy) afterCrash(); return; }
    const bool wasLoading = loading();
    const int wasProgress = loadProgress();
    // (The page that was on its way has come. An end, of the page before's
    // load, leaves the one on its way as it is; so does the empty page a new
    // view starts with, whose load is told after the navigation away from it.)
    const bool blank = isEmptyPage(m_url);
    if (busy && !blank) m_wanted.clear();
    if (busy && !blank && !m_navigatingUrl.isEmpty()) { m_navigatingUrl = QUrl(); Q_EMIT navigatingUrlChanged(); }
    m_progress = started ? 10 : showing ? 60 : 100;
    if (loadProgress() != wasProgress) Q_EMIT loadProgressChanged();
    if (started && m_crashed) { m_crashed = false; Q_EMIT crashedChanged(); }
    if (busy != m_loading) {
        m_loading = busy;
        if (loading() != wasLoading) Q_EMIT loadingChanged();
        // (The page before's icon is not this one's: it says so if it has one.)
        if (busy) m_icon = QUrl();
        if (busy) setAutoplayBlocked(false);
        // (The load that failed is that of the engine's page for it, which has
        // now ended: see "loadfailed" below.)
        // Only if that page is the one shown: one left meanwhile for another
        // address has nothing to say about what is there now.
        const bool failed = !busy && !m_failedUrl.isEmpty() && QUrl(m_failedUrl) == m_url;
        if (busy) Q_EMIT loadStarted(m_url);
        else Q_EMIT loadFinished(m_url, failed);
        if (!busy && !m_failedUrl.isEmpty()) {
            const QString url = m_failedUrl, reason = m_failedReason;
            m_failedUrl.clear();
            if (failed) Q_EMIT loadFailed(url, m_failedCertificate, reason, m_failedWaited, m_failedFingerprint, m_failedOverridable);
        }
    } else {
        if (loading() != wasLoading) Q_EMIT loadingChanged();
        // (Another page, which came before the one before had loaded to its end.)
        if (started) {
            m_icon = QUrl();
            setAutoplayBlocked(false);
            Q_EMIT loadStarted(m_url);
        }
    }
}

// Whether loading `url` in a view that shows `shown` asks a server for a page: a web
// address, and not only another place in the page that is shown (a fragment), which
// brings no load to end the wait.
static bool asksServer(const QUrl &url, const QUrl &shown)
{
    if (url.scheme() != QLatin1String("http") && url.scheme() != QLatin1String("https")) return false;
    return !(url.hasFragment() && url.adjusted(QUrl::RemoveFragment) == shown.adjusted(QUrl::RemoveFragment));
}

// The view is of no more use: closed, with the page in it. The tab shows its crash, and a
// reload makes another (`reload`).
void KwebView::letGo()
{
    if (!m_view || !m_gone) return;
    kweb_view_free(m_view);
    m_view = nullptr;
    setLocating(false);
    setCapturing({});
    for (const QString &id : m_notices.keys()) { dropNotice(id); Q_EMIT noticeClosed(id); }
    m_gpu = false;
    m_gpuImage = {};   // (The view's, gone with it.)
    m_frame = QImage();
    m_frameNew = false;
    m_fingers.clear();
    for (const QJSValue &callback : std::exchange(m_callbacks, {})) noAnswer(callback);
    // (Its history was the view's.)
    if (m_canGoBack) { m_canGoBack = false; Q_EMIT canGoBackChanged(); }
    if (m_canGoForward) { m_canGoForward = false; Q_EMIT canGoForwardChanged(); }
    m_pageBefore.clear();
    update();
    // (Asked for while the page crashed: see `afterCrash`.)
    if (!m_wanted.isEmpty()) setUrl(QUrl(m_wanted));
}

void KwebView::setUrl(const QUrl &url)
{
    m_wanted.clear();
    letGo();   // (If it is gone, and still there.)
    m_gone = false;
    m_failedUrl.clear();
    m_askedAt.start();
    if (!m_view) {
        if (m_url != url) {
            m_url = url;
            Q_EMIT urlChanged();
        }
        // (The view before went with its page's crash: the next one's news are its own. They
        // were taken for the crashed page's, and "crashed" stayed over the new page.)
        m_crashPage = m_crashComes = false;
        if (m_crashed) { m_crashed = false; Q_EMIT crashedChanged(); }
        start();
        return;
    }
    // (Another place in the same page is not left for.)
    if (asksServer(url, m_url) || url.scheme() != m_url.scheme()) mayLeave(0, [this, url] { load(url); });
    else load(url);
}

void KwebView::load(const QUrl &url)
{
    const bool asks = m_crashPage || asksServer(url, m_url);
    m_wanted = asks ? url : QUrl();
    const bool served = asksServer(url, m_crashPage ? QUrl() : m_url);
    if (served) setNavigating(url);
    const bool another = url.adjusted(QUrl::RemoveFragment) != m_url.adjusted(QUrl::RemoveFragment);
    m_sentTo = !served && another ? url : QUrl();
    // (The engine takes nothing before its page for the crashed one is there: afterCrash.)
    if (m_crashComes) return;
    m_crashPage = false;
    kweb_view_load(m_view, url.toString(QUrl::FullyEncoded).toUtf8().constData());
}

// The engine has put its page in the crashed one's place. An address that was asked for before
// the crash was told, or since, is loaded now. (Asked of the crashed page's thread it went with
// that, and "crashed" stayed over it if it came: a crash is told only once its report is
// written, which can take a second. Tried once: it may be the one that crashes.)
void KwebView::afterCrash()
{
    if (!m_crashComes) return;
    m_crashComes = false;
    if (m_wanted.isEmpty() || !m_view) return;
    load(QUrl(m_wanted));
    m_wanted.clear();
}

// ---- leaving a page that asks first ("Leave this page?") ----

void KwebView::mayLeave(int how, std::function<void()> go, std::function<void()> stay)
{
    if (!m_view || !m_asksToLeave || m_crashed) { go(); return; }
    if (m_leaveStay) m_leaveStay();
    m_leaveGo = std::move(go);
    m_leaveStay = std::move(stay);
    // (Asked already: its answer is for this wish too.)
    if (m_leaveAsk) return;
    m_leaveAsk = kweb_view_ask_to_leave(m_view, how);
    m_leaveTimer.start();
}

void KwebView::leaveAnswered(bool may)
{
    m_leaveAsk = 0;
    m_leaveDialog.clear();
    m_leaveTimer.stop();
    const auto then = may ? std::exchange(m_leaveGo, {}) : std::exchange(m_leaveStay, {});
    m_leaveGo = {};
    m_leaveStay = {};
    if (then) then();
}

void KwebView::askToLeave(const QJSValue &then)
{
    mayLeave(0, [then]() mutable { then.call({true}); }, [then]() mutable { then.call({false}); });
}

void KwebView::answerPermission(const QString &id, bool granted)
{
    if (m_view) kweb_view_answer_permission(m_view, id.toULongLong(), granted);
}

void KwebView::noticeIs(const QString &id, int what, int button)
{
    if (what != 0) dropNotice(id);
    if (m_view) kweb_view_notice_is(m_view, id.toULongLong(), what, button);
}

void KwebView::dropNotice(const QString &id)
{
    const QString icon = m_notices.take(id);
    if (!icon.isEmpty()) QFile::remove(icon);
}

void KwebView::setCapturing(const QString &what)
{
    if (what == m_capturing) return;
    m_capturing = what;
    Q_EMIT capturingChanged();
}

void KwebView::stopCapturing()
{
    if (m_view) kweb_view_set(m_view, 5, 1);
}

void KwebView::setAutoplayBlocked(bool on)
{
    if (on == m_autoplayBlocked) return;
    m_autoplayBlocked = on;
    Q_EMIT autoplayBlockedChanged();
}

void KwebView::setLocating(bool on)
{
    if (on == m_locating) return;
    m_locating = on;
    Q_EMIT locatingChanged();
}

static bool saveIcon(const QImage &icon, const QString &file)
{
    return (icon.width() > 128 || icon.height() > 128 ? icon.scaled(128, 128, Qt::KeepAspectRatio, Qt::SmoothTransformation) : icon).save(file, "PNG");
}

// The icon of a service worker's notification, for kwebview.rs. (On any thread.)
extern "C" int kite_cpp_save_icon(const uchar *rgba, quint32 width, quint32 height, const char *file)
{
    const QImage icon(rgba, int(width), int(height), qsizetype(width) * 4, QImage::Format_RGBA8888);
    return !icon.isNull() && saveIcon(icon, QString::fromUtf8(file));
}

// A notification's icon as a file, which is what the desktop takes ("": none). (Not in the
// Flatpak: the desktop doesn't see its files.)
static QString noticeIconFile(const QImage &icon, const QString &id)
{
    const QString folder = QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation);
    if (icon.isNull() || folder.isEmpty() || QFile::exists(QStringLiteral("/.flatpak-info"))) return {};
    const QString file = QStringLiteral("%1/kite-notice-%2-%3.png").arg(folder).arg(QCoreApplication::applicationPid()).arg(id);
    return saveIcon(icon, file) ? file : QString();
}

void KwebView::pointerHeld()
{
    if (m_view) kweb_view_pointer_held(m_view, nullptr);
}

void KwebView::pointerFree(const QString &why)
{
    if (m_view) kweb_view_pointer_held(m_view, why.toUtf8().constData());
}

void KwebView::pointerMoved(double dx, double dy)
{
    if (m_view) kweb_view_pointer_moved(m_view, dx, dy);
}

void KwebView::smallWindowSized(int width, int height, qreal scale)
{
    if (m_view) kweb_view_small_window(m_view, width, height, float(scale));
}

void KwebView::smallWindowClosed(bool pause)
{
    if (m_view) kweb_view_small_window_over(m_view, pause, nullptr);
}

void KwebView::smallWindowRefused(const QString &why)
{
    if (m_view) kweb_view_small_window_over(m_view, 0, why.toUtf8().constData());
}

void KwebView::videoCommand(const QString &what, double to)
{
    static const QStringList commands = {QStringLiteral("play"), QStringLiteral("pause"), QStringLiteral("mute"), QStringLiteral("unmute"), QStringLiteral("seek")};
    if (m_view) kweb_view_video_command(m_view, int(commands.indexOf(what)), to);
}

void KwebView::setTabId(int tab)
{
    if (tab == m_tabId) return;
    m_tabId = tab;
    if (m_view) kweb_view_set_tab(m_view, tab);
    Q_EMIT tabIdChanged();
}

void KwebView::setAudioMuted(bool muted)
{
    if (muted == m_audioMuted) return;
    m_audioMuted = muted;
    if (m_view) kweb_view_set(m_view, 4, muted);
    Q_EMIT audioMutedChanged();
}

void KwebView::setZoomFactor(qreal zoom)
{
    zoom = qBound(0.25, zoom, 5.0);
    if (qFuzzyCompare(zoom, m_zoom)) return;
    m_zoom = zoom;
    if (m_view) kweb_view_zoom(m_view, float(zoom));
    Q_EMIT zoomFactorChanged();
}

void KwebView::setSmoothScrolling(bool smooth)
{
    m_smoothScrolling = smooth;
    if (m_view) kweb_view_set(m_view, 3, smooth);
}

void KwebView::setForcedDark(bool on)
{
    if (on == m_forcedDark) return;
    m_forcedDark = on;
    if (m_view) kweb_view_set(m_view, 6, on);
    Q_EMIT forcedDarkChanged();
}

void KwebView::setDark(bool dark)
{
    if (dark == m_dark) return;
    m_dark = dark;
    if (m_view) kweb_view_set(m_view, 2, dark);
    Q_EMIT darkChanged();
}

void KwebView::watchNetwork(bool watch)
{
    if (watch == m_watchNetwork) return;
    m_watchNetwork = watch;
    if (m_view) kweb_view_watch_network(m_view, watch);
}

QVariantMap KwebView::networkContent(const QString &id)
{
    if (!m_view) return {{QStringLiteral("known"), false}};
    KiteBuf buf = kweb_view_net_content(m_view, id.toULongLong());
    const QVariantMap said = QJsonDocument::fromJson(QByteArray::fromRawData(reinterpret_cast<const char *>(buf.ptr), qsizetype(buf.len))).object().toVariantMap();
    kite_buf_free(buf);
    return said;
}

// (What asks for another page: a failed load not yet told is no longer of interest,
// and the wait for the new one starts.)
void KwebView::goBack()
{
    mayLeave(1, [this] { m_wanted.clear(); m_crashPage = false; m_failedUrl.clear(); m_askedAt.start(); if (m_view) kweb_view_do(m_view, 1); });
}
void KwebView::goForward()
{
    mayLeave(2, [this] { m_wanted.clear(); m_crashPage = false; m_failedUrl.clear(); m_askedAt.start(); if (m_view) kweb_view_do(m_view, 2); });
}
void KwebView::loadAgain(bool anew)
{
    // A crashed page is loaded anew by its address. The engine's reload starts from the
    // page it put in the crashed one's place, which is sandboxed: the page came back
    // with its scripts blocked.
    const bool afresh = m_crashPage && m_view && !m_url.isEmpty();
    // (Its view was let go of with the crash: another.)
    if (m_gone) { m_wanted.clear(); letGo(); }
    if (m_gone && !m_view && !m_url.isEmpty()) {
        m_gone = m_crashPage = false;
        m_adopt.clear();
        m_askedAt.start();
        if (m_crashed) { m_crashed = false; Q_EMIT crashedChanged(); }
        start();
        return;
    }
    m_crashPage = false;
    m_failedUrl.clear();
    m_askedAt.start();
    if (afresh) { m_crashPage = true; load(QUrl(m_url)); }
    else if (m_view) kweb_view_do(m_view, anew ? 11 : 0);
}
// (The browser's Stop: what is loading stops, a script that keeps the page busy ends.)
void KwebView::stop()
{
    m_failedUrl.clear();
    m_wanted.clear();
    if (m_crashComes && !m_crashed) { m_crashed = true; Q_EMIT crashedChanged(); }
    if (m_crashComes) setNavigating(QUrl());
    if (m_view) kweb_view_do(m_view, 7);
}
void KwebView::exitFullScreen() { if (m_view) kweb_view_do(m_view, 3); }
void KwebView::copy() { if (m_view) kweb_view_do(m_view, 4); }
void KwebView::cut() { if (m_view) kweb_view_do(m_view, 5); }
void KwebView::paste() { if (m_view) kweb_view_do(m_view, 6); }
void KwebView::pasteAsText() { if (m_view) kweb_view_do(m_view, 8); }
void KwebView::undo() { if (m_view) kweb_view_do(m_view, 9); }
void KwebView::redo() { if (m_view) kweb_view_do(m_view, 10); }
void KwebView::refuse(const QString &token) { kweb_view_refuse(token.toULongLong()); }

void KwebView::answerContextMenu(const QString &id, const QString &action)
{
    if (!m_view) return;
    static const QHash<QString, int> actions = {{QStringLiteral("cut"), 1}, {QStringLiteral("copy"), 2}, {QStringLiteral("paste"), 3}, {QStringLiteral("selectAll"), 4},
                                                {QStringLiteral("mediaPlayPause"), 5}, {QStringLiteral("mediaLoop"), 6}, {QStringLiteral("mediaControls"), 7},
                                                {QStringLiteral("pasteAsText"), 8}, {QStringLiteral("undo"), 9}, {QStringLiteral("redo"), 10}, {QStringLiteral("pictureInPicture"), 11}};
    kweb_view_answer_menu(m_view, id.toULongLong(), actions.value(action, 0));
}

void KwebView::answerContextMenuWithWord(const QString &id, const QString &word)
{
    const QByteArray text = word.toUtf8();
    if (m_view) kweb_view_replace_misspelled(m_view, id.toULongLong(), text.constData(), size_t(text.size()));
}

void KwebView::answerSelect(const QString &id, const QVariant &options)
{
    if (!m_view) return;
    // (From QML a list arrives as a list of variants or wrapped in a script value.)
    const QVariant value = options.userType() == qMetaTypeId<QJSValue>() ? options.value<QJSValue>().toVariant() : options;
    if (!value.canConvert<QVariantList>() || value.typeId() == QMetaType::QString || value.isNull()) {
        kweb_view_answer_select(m_view, id.toULongLong(), nullptr, 0, 1);
        return;
    }
    QList<quint32> chosen;
    for (const QVariant &o : value.toList()) chosen.append(o.toUInt());
    kweb_view_answer_select(m_view, id.toULongLong(), chosen.constData(), size_t(chosen.size()), 0);
}

void KwebView::answerPick(const QString &id, const QString &value, bool picked)
{
    if (!m_view) return;
    const QByteArray text = value.toUtf8();
    kweb_view_answer_pick(m_view, id.toULongLong(), picked ? text.constData() : nullptr);
}

void KwebView::answerDialog(const QString &id, bool accepted, const QString &text, bool noMore)
{
    if (!m_view) return;
    kweb_view_answer_dialog(m_view, id.toULongLong(), accepted ? 1 : 0, text.toUtf8().constData(), noMore ? 1 : 0);
}

void KwebView::printToPdf(const QString &path, const QVariantMap &settings, const QString &asked)
{
    if (!m_view) {
        QMetaObject::invokeMethod(this, [this, path] { Q_EMIT pdfPrintingFinished(path, false); }, Qt::QueuedConnection);
        return;
    }
    const QByteArray to = path.toUtf8();
    kweb_view_print(m_view, to.constData(), QJsonDocument(QJsonObject::fromVariantMap(settings)).toJson(QJsonDocument::Compact).constData(), asked.toULongLong());
}

void KwebView::answerSignIn(const QString &id, bool given, const QString &name, const QString &password)
{
    if (!m_view) return;
    const QByteArray n = name.toUtf8(), p = password.toUtf8();
    kweb_view_answer_sign_in(m_view, id.toULongLong(), given ? n.constData() : nullptr, p.constData());
}

void KwebView::answerClipboardRead(const QString &id, bool allowed)
{
    if (!m_view) return;
    kweb_view_answer_clipboard_read(m_view, id.toULongLong(), allowed ? 1 : 0);
}

void KwebView::answerFiles(const QString &id, const QVariant &paths)
{
    if (!m_view) return;
    const QVariant value = paths.userType() == qMetaTypeId<QJSValue>() ? paths.value<QJSValue>().toVariant() : paths;
    if (!value.canConvert<QVariantList>() || value.typeId() == QMetaType::QString || value.isNull()) {
        kweb_view_answer_files(m_view, id.toULongLong(), nullptr);
        return;
    }
    QJsonArray list;
    for (const QVariant &p : value.toList()) list.append(p.toString());
    kweb_view_answer_files(m_view, id.toULongLong(), QJsonDocument(list).toJson(QJsonDocument::Compact).constData());
}

// Whoever asks for something of the page gets an answer, if only that there is none
// (`undefined`): without a view, or when the view goes before the page has answered.
void KwebView::noAnswer(const QJSValue &callback)
{
    if (callback.isCallable()) QMetaObject::invokeMethod(this, [callback] { callback.call(); }, Qt::QueuedConnection);
}

void KwebView::runJavaScript(const QString &code, const QJSValue &a, const QJSValue &b)
{
    const QJSValue callback = b.isCallable() ? b : a;
    if (!m_view) { noAnswer(callback); return; }
    const quint32 world = a.isNumber() ? quint32(qMax(0, a.toInt())) : 0;
    const quint64 id = kweb_view_evaluate(m_view, code.toUtf8().constData(), world, 0);
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::runFormatted(const QString &code, int formatWorld, const QJSValue &callback)
{
    if (!m_view) { noAnswer(callback); return; }
    const quint64 id = kweb_view_evaluate_formatted(m_view, code.toUtf8().constData(), quint32(qMax(1, formatWorld)));
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::runInDocument(const QString &code, int world, const QString &document, const QJSValue &callback)
{
    if (!m_view) { noAnswer(callback); return; }
    const quint64 id = kweb_view_evaluate_in_document(m_view, code.toUtf8().constData(), quint32(qMax(0, world)), document.toUtf8().constData());
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::goOn(const QString &document, const QStringList &except)
{
    if (m_view) kweb_view_go_on(m_view, document.toUtf8().constData(), except.join(QLatin1Char('\n')).toUtf8().constData());
}

void KwebView::listFrames(const QJSValue &callback)
{
    if (!m_view) { noAnswer(callback); return; }
    const quint64 id = kweb_view_list_frames(m_view);
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::fillFields(const QString &document, const QString &fields, const QJSValue &callback)
{
    if (!m_view) { noAnswer(callback); return; }
    const quint64 id = kweb_view_fill_fields(m_view, document.toUtf8().constData(), fields.toUtf8().constData());
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::runInFrames(const QString &code, int world, const QJSValue &callback)
{
    if (!m_view) { noAnswer(callback); return; }
    const quint64 id = kweb_view_evaluate(m_view, code.toUtf8().constData(), quint32(qMax(0, world)), 1);
    if (callback.isCallable()) m_callbacks.insert(id, callback);
}

void KwebView::resizeView()
{
    if (!m_view) { start(); return; }
    const qreal s = scale();
    kweb_view_resize(m_view, quint32(qMax(1.0, width() * s)), quint32(qMax(1.0, height() * s)), float(s));
    tellScreen();
}

// The screen and the window, for what pages read as screen.width, outerWidth, screenX
// (kweb::Screen): in device pixels, as the view's size is given.
void KwebView::tellScreen()
{
    QQuickWindow *w = window();
    if (!m_view || !w) return;
    QScreen *screen = w->screen();
    if (!screen) return;
    // The page's animations go at the screen's rate (kweb's frame clock).
    kweb_view_set_frame_rate(m_view, screen->refreshRate());
    const qreal s = scale();
    if (m_emulatedScreen.width() >= 1 && m_emulatedScreen.height() >= 1) {
        // A device's screen, which the page fills.
        const qint32 sw = qint32(m_emulatedScreen.width() * s), sh = qint32(m_emulatedScreen.height() * s);
        const qint32 sizes[4] = {sw, sh, sw, sh};
        const qint32 place[6] = {0, 0, sw, sh, 0, 0};
        kweb_view_set_screen(m_view, sizes, place);
        return;
    }
    const QRect all = screen->geometry(), free = screen->availableGeometry();
    const QRect frame = w->frameGeometry();
    const qint32 sizes[4] = {qint32(all.width() * s), qint32(all.height() * s), qint32(free.width() * s), qint32(free.height() * s)};
    // Where the view is in the window with its frame: mouse events have their place on
    // the screen from it (screenX), and one that claims the screen's top left corner
    // for a click in the middle of a page is taken for a script's by bot checks.
    const QPointF inWindow = mapToScene(QPointF(0, 0)) + QPointF(w->geometry().topLeft() - frame.topLeft());
    m_toldPlace = mapToScene(QPointF(0, 0)) + QPointF(w->geometry().topLeft());
    const qint32 place[6] = {qint32((frame.x() - all.x()) * s), qint32((frame.y() - all.y()) * s), qint32(frame.width() * s), qint32(frame.height() * s),
                             qint32(inWindow.x() * s), qint32(inWindow.y() * s)};
    kweb_view_set_screen(m_view, sizes, place);
}

// The view's place on the screen changes without its size when the window is moved (where
// the system says so: X11) or something above the view goes: told again before the
// pointer's next event, which is what reads it.
void KwebView::tellPlaceIfMoved()
{
    QQuickWindow *w = window();
    if (!m_view || !w) return;
    const QPointF now = mapToScene(QPointF(0, 0)) + QPointF(w->geometry().topLeft());
    if (now == m_toldPlace) return;
    tellScreen();
}

void KwebView::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickItem::geometryChange(newGeometry, oldGeometry);
    if (newGeometry.size() != oldGeometry.size()) resizeView();
}

void KwebView::itemChange(ItemChange change, const ItemChangeData &value)
{
    QQuickItem::itemChange(change, value);
    switch (change) {
    case ItemVisibleHasChanged:
        if (m_view) kweb_view_set(m_view, 1, value.boolValue);
        else if (value.boolValue) start();
        break;
    case ItemSceneChange:
        // (On another screen, or one whose rate is set anew: its size and its rate. On
        // Wayland the window doesn't know that it was moved.)
        disconnect(m_onScreen);
        disconnect(m_screenRate);
        if (value.window) {
            const auto onScreen = [this](QScreen *screen) {
                disconnect(m_screenRate);
                if (screen) m_screenRate = connect(screen, &QScreen::refreshRateChanged, this, &KwebView::tellScreen);
            };
            onScreen(value.window->screen());
            m_onScreen = connect(value.window, &QWindow::screenChanged, this, [this, onScreen](QScreen *screen) { onScreen(screen); tellScreen(); });
        }
        [[fallthrough]];
    case ItemDevicePixelRatioHasChanged:
        // (After the change has settled: the new window isn't the item's yet.)
        QMetaObject::invokeMethod(this, [this] { resizeView(); }, Qt::QueuedConnection);
        break;
    default:
        break;
    }
}

void KwebView::pump()
{
    if (!m_view) return;
    KiteBuf buf = kweb_view_events(m_view);
    const QJsonArray events = QJsonDocument::fromJson(QByteArray::fromRawData(reinterpret_cast<const char *>(buf.ptr), qsizetype(buf.len))).array();
    kite_buf_free(buf);
    bool frame = false;
    for (const QJsonValue &value : events) {
        if (!m_view) return;   // (One of them had the view let go of.)
        const QJsonObject e = value.toObject();
        const QString t = e.value(QLatin1String("t")).toString();
        // (KWEB_TRACE_EVENTS: what each view is told, in order, for telling why one shows what it does.)
        static const bool trace = qEnvironmentVariableIsSet("KWEB_TRACE_EVENTS");
        if (trace && t != QLatin1String("frame")) {
            fprintf(stderr, "KWEBTRACE %p %s\n", (void *)this, QJsonDocument(e).toJson(QJsonDocument::Compact).left(160).constData());
            fflush(stderr);
        }
        if (t == QLatin1String("frame")) {
            frame = true;
            // (KWEB_TRACE_FRAMES: the time of each picture the engine has ready, for
            // counting how evenly a page is drawn while it scrolls.)
            static const bool traceFrames = qEnvironmentVariableIsSet("KWEB_TRACE_FRAMES");
            if (traceFrames) {
                static QElapsedTimer since;
                if (!since.isValid()) since.start();
                fprintf(stderr, "KWEBFRAME %lld\n", static_cast<long long>(since.elapsed()));
                fflush(stderr);
            }
        } else if (t == QLatin1String("url")) {
            const QUrl url(e.value(QLatin1String("url")).toString());
            m_shownAPage = true;
            if (url != m_url) { m_url = url; Q_EMIT urlChanged(); }
            // (The empty page a new view starts with is not the one on its way.)
            if (!isEmptyPage(url) || url == m_navigatingUrl || url == m_sentTo) {
                m_addressComes = false;
                m_sentTo = QUrl();
                if (m_startWaits) loadState(QStringLiteral("started"));
            }
        } else if (t == QLatin1String("title")) {
            const QString title = e.value(QLatin1String("title")).toString();
            // (Not the title of the engine's page for a crashed one: the tab keeps its page's.)
            if (title != m_title && !m_crashPage) { m_title = title; Q_EMIT titleChanged(); }
        } else if (t == QLatin1String("protocolHandler")) {
            Q_EMIT protocolHandlerRequested(e.value(QLatin1String("scheme")).toString(), e.value(QLatin1String("url")).toString());
        } else if (t == QLatin1String("external")) {
            // An address for another program the page went to (mailto:, smb://…).
            Q_EMIT externalRequested(e.value(QLatin1String("url")).toString());
        } else if (t == QLatin1String("navigating")) {
            // The page is on its way somewhere (a link, a script, a new view's first
            // page), or that was called off (an empty address).
            if (!e.value(QLatin1String("url")).toString().isEmpty()) m_askedAt.start();
            else m_wanted.clear();
            setNavigating(QUrl(e.value(QLatin1String("url")).toString()));
        } else if (t == QLatin1String("load")) {
            // (Told by the page's own thread, and its address by another: a start may come first,
            // while `m_url` is still the page's before.)
            const QString state = e.value(QLatin1String("state")).toString();
            if (state == QLatin1String("started") && (m_addressComes || !m_sentTo.isEmpty()) && !m_crashPage) m_startWaits = true;
            else loadState(state);
        } else if (t == QLatin1String("hover")) {
            Q_EMIT linkHovered(QUrl(e.value(QLatin1String("url")).toString()));
        } else if (t == QLatin1String("tooltip")) {
            Q_EMIT tooltipChanged(e.value(QLatin1String("text")).toString());
        } else if (t == QLatin1String("dragStart")) {
            // (Not from within this: carrying a drag runs the event loop until it ends.)
            const QVariantMap request = e.toVariantMap();
            QMetaObject::invokeMethod(this, [this, request] { startDrag(request); }, Qt::QueuedConnection);
        } else if (t == QLatin1String("dropOpen")) {
            Q_EMIT dropOpenRequested(e.value(QLatin1String("urls")).toVariant().toStringList());
        } else if (t == QLatin1String("cursor")) {
            setCursor(cursorFor(e.value(QLatin1String("name")).toString(), window() ? window()->effectiveDevicePixelRatio() : qApp->devicePixelRatio()));
        } else if (t == QLatin1String("history")) {
            const bool back = e.value(QLatin1String("back")).toBool();
            const bool forward = e.value(QLatin1String("forward")).toBool();
            if (back != m_canGoBack) { m_canGoBack = back; Q_EMIT canGoBackChanged(); }
            if (forward != m_canGoForward) { m_canGoForward = forward; Q_EMIT canGoForwardChanged(); }
            m_pageBefore = e.value(QLatin1String("before")).toString();
        } else if (t == QLatin1String("favicon")) {
            quint32 w = 0, h = 0;
            // (In two steps: the call must have filled in the size before it is read.)
            const KiteBuf pixels = kweb_view_favicon(m_view, &w, &h);
            const QImage icon = imageOf(pixels, w, h, QImage::Format_RGBA8888);
            if (!icon.isNull()) {
                QByteArray png;
                QBuffer out(&png);
                out.open(QIODevice::WriteOnly);
                (icon.width() > 64 ? icon.scaled(64, 64, Qt::KeepAspectRatio, Qt::SmoothTransformation) : icon).save(&out, "PNG");
                m_icon = QUrl(QStringLiteral("data:image/png;base64,") + QString::fromLatin1(png.toBase64()));
                Q_EMIT iconChanged();
            }
        } else if (t == QLatin1String("fullscreen")) {
            Q_EMIT fullScreenRequested(e.value(QLatin1String("on")).toBool());
        } else if (t == QLatin1String("console")) {
            Q_EMIT consoleMessage(e.value(QLatin1String("level")).toString(), e.value(QLatin1String("message")).toString(),
                                  e.value(QLatin1String("url")).toString(), e.value(QLatin1String("line")).toInt(),
                                  e.value(QLatin1String("column")).toInt(), e.value(QLatin1String("time")).toDouble());
        } else if (t == QLatin1String("request")) {
            Q_EMIT requestStarted(e.value(QLatin1String("url")).toString(), e.value(QLatin1String("method")).toString(),
                                  e.value(QLatin1String("kind")).toString(), e.value(QLatin1String("main")).toBool(),
                                  e.value(QLatin1String("blocked")).toBool());
        } else if (t == QLatin1String("loadfailed")) {
            // The engine says so as it starts on the page it shows in the failed one's
            // place, before that page's load is told as started: said on at once, the
            // start that follows would read as a new load and take the word back. It
            // is kept until that load has ended (above).
            m_failedUrl = e.value(QLatin1String("url")).toString();
            m_failedCertificate = e.value(QLatin1String("certificate")).toBool();
            m_failedFingerprint = e.value(QLatin1String("fingerprint")).toString();
            m_failedOverridable = e.value(QLatin1String("overridable")).toBool();
            m_failedReason = e.value(QLatin1String("reason")).toString();
            m_failedWaited = m_askedAt.isValid() ? int(qMin<qint64>(m_askedAt.elapsed(), INT_MAX)) : -1;
            if (m_failedUrl.isEmpty()) m_failedUrl = m_url.toString();
        } else if (t == QLatin1String("permission")) {
            Q_EMIT permissionAsked(e.value(QLatin1String("id")).toString(), e.value(QLatin1String("what")).toString());
        } else if (t == QLatin1String("permissionWithdrawn")) {
            Q_EMIT permissionWithdrawn(e.value(QLatin1String("id")).toString());
        } else if (t == QLatin1String("capturing")) {
            setCapturing(e.value(QLatin1String("what")).toString());
        } else if (t == QLatin1String("locating")) {
            setLocating(e.value(QLatin1String("on")).toBool());
        } else if (t == QLatin1String("autoplayBlocked")) {
            setAutoplayBlocked(true);
        } else if (t == QLatin1String("lacksWidevine")) {
            Q_EMIT lacksWidevine(e.value(QLatin1String("origin")).toString());
        } else if (t == QLatin1String("speechModels")) {
            Q_EMIT speechModelsWanted(e.value(QLatin1String("id")).toString(), e.value(QLatin1String("models")).toVariant().toStringList());
        } else if (t == QLatin1String("speechModelsOver")) {
            Q_EMIT speechModelsNotWanted(e.value(QLatin1String("id")).toString());
        } else if (t == QLatin1String("noPlace")) {
            Q_EMIT noPlace(e.value(QLatin1String("why")).toInt());
        } else if (t == QLatin1String("notice")) {
            const QString id = e.value(QLatin1String("id")).toString();
            QString icon;
            if (e.value(QLatin1String("icon")).toBool()) {
                quint32 w = 0, h = 0;
                const KiteBuf pixels = kweb_view_notice_icon(m_view, id.toULongLong(), &w, &h);
                icon = noticeIconFile(imageOf(pixels, w, h, QImage::Format_RGBA8888), id);
            }
            m_notices.insert(id, icon);
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::noticeShown)))
                Q_EMIT noticeShown(id, e.value(QLatin1String("origin")).toString(), e.value(QLatin1String("title")).toString(), e.value(QLatin1String("body")).toString(), icon,
                                   e.value(QLatin1String("stays")).toBool(), e.value(QLatin1String("buttons")).toVariant().toStringList());
            else
                noticeIs(id, 2);
        } else if (t == QLatin1String("noticeClosed")) {
            const QString id = e.value(QLatin1String("id")).toString();
            dropNotice(id);
            Q_EMIT noticeClosed(id);
        } else if (t == QLatin1String("bringUp")) {
            Q_EMIT broughtUp();
        } else if (t == QLatin1String("screenOn")) {
            Q_EMIT screenOnChanged(e.value(QLatin1String("on")).toBool());
        } else if (t == QLatin1String("pointer")) {
            Q_EMIT pointerWished(e.value(QLatin1String("hold")).toBool(), e.value(QLatin1String("unadjusted")).toBool());
        } else if (t == QLatin1String("smallWindow")) {
            Q_EMIT smallWindowWished(e.value(QLatin1String("width")).toInt(), e.value(QLatin1String("height")).toInt());
        } else if (t == QLatin1String("smallWindowOver")) {
            m_videoState.clear();
            m_videoPicture = QImage();
            Q_EMIT smallWindowOver();
            Q_EMIT videoStateChanged();
            Q_EMIT videoPictureChanged();
        } else if (t == QLatin1String("video")) {
            m_videoState = e.value(QLatin1String("state")).toObject().toVariantMap();
            Q_EMIT videoStateChanged();
        } else if (t == QLatin1String("videoPicture")) {
            quint32 w = 0, h = 0;
            const KiteBuf pixels = kweb_view_video_picture(m_view, &w, &h);
            const QImage image = imageOf(pixels, w, h, QImage::Format_RGB32);
            if (!image.isNull()) {
                m_videoPicture = image;
                Q_EMIT videoPictureChanged();
            }
        } else if (t == QLatin1String("engineEnded")) {
            Q_EMIT engineEnded(e.value(QLatin1String("reason")).toString());
        } else if (t == QLatin1String("divert")) {
            Q_EMIT diverted(e.value(QLatin1String("url")).toString());
        } else if (t == QLatin1String("net")) {
            Q_EMIT networkEvent(e.toVariantMap());
        } else if (t == QLatin1String("message")) {
            Q_EMIT worldMessage(e.value(QLatin1String("world")).toInt(), e.value(QLatin1String("top")).toBool(),
                                e.value(QLatin1String("url")).toString(), e.value(QLatin1String("level")).toString(),
                                e.value(QLatin1String("text")).toString(), e.value(QLatin1String("document")).toString());
        } else if (t == QLatin1String("opened")) {
            const QString token = e.value(QLatin1String("token")).toString();
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::newViewRequested)))
                Q_EMIT newViewRequested(token, e.value(QLatin1String("userLink")).toBool(), e.value(QLatin1String("inFront")).toBool(),
                                        e.value(QLatin1String("newWindow")).toBool());
            else refuse(token);
        } else if (t == QLatin1String("close")) {
            Q_EMIT windowCloseRequested();
        } else if (t == QLatin1String("download")) {
            // The address a view was made for turned out to be a file to save: the view
            // shows no page, and has no address (as QtWebEngine's has none then). It
            // kept the file's, and a session restored with the tab fetched the file again.
            if (!m_shownAPage && !m_url.isEmpty()) { m_url = QUrl(); Q_EMIT urlChanged(); }
            // (Nobody to ask where it goes: it is called off.)
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::downloadRequested))) Q_EMIT downloadRequested(e.toVariantMap());
            else kweb_download_cancel(e.value(QLatin1String("id")).toString().toULongLong());
        } else if (t == QLatin1String("pick")) {
            // (As for a list: the place in the item's own pixels.)
            QVariantMap request = e.toVariantMap();
            const qreal s = scale();
            for (const char *k : {"x", "y", "width", "height"})
                request[QLatin1String(k)] = request.value(QLatin1String(k)).toDouble() / s;
            const QString id = request.value(QStringLiteral("id")).toString();
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::pickRequested))) Q_EMIT pickRequested(request);
            else answerPick(id, QString(), false);
        } else if (t == QLatin1String("menu") || t == QLatin1String("select")) {
            // (Places are the engine's device pixels: the item's own from here on.)
            QVariantMap request = e.toVariantMap();
            const qreal s = scale();
            for (const char *k : {"x", "y", "width", "height"})
                if (request.contains(QLatin1String(k))) request[QLatin1String(k)] = request.value(QLatin1String(k)).toDouble() / s;
            const QString id = request.value(QStringLiteral("id")).toString();
            if (t == QLatin1String("menu")) {
                if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::contextMenuRequested))) Q_EMIT contextMenuRequested(request);
                else answerContextMenu(id, QString());
            } else {
                if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::selectRequested))) Q_EMIT selectRequested(request);
                else answerSelect(id, QVariant());
            }
        } else if (t == QLatin1String("signin")) {
            // (Nobody to ask: nobody.)
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::signInRequested))) Q_EMIT signInRequested(e.toVariantMap());
            else answerSignIn(e.value(QLatin1String("id")).toString(), false, QString(), QString());
        } else if (t == QLatin1String("tabbedOut")) {
            tabOut(e.value(QLatin1String("forward")).toBool());
        } else if (t == QLatin1String("field")) {
            setTextField(e);
        } else if (t == QLatin1String("dialog")) {
            // (Nobody to ask: no. The page stands still until it is answered.)
            // ("Leave this page?" is for the user to answer, however long that takes; with
            // nobody to ask the page is left.)
            const bool leave = e.value(QLatin1String("kind")).toString() == QLatin1String("leave");
            if (leave && m_leaveAsk) m_leaveDialog = e.value(QLatin1String("id")).toString();
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::dialogRequested))) Q_EMIT dialogRequested(e.toVariantMap());
            else answerDialog(e.value(QLatin1String("id")).toString(), leave, QString(), false);
        } else if (t == QLatin1String("printed")) {
            Q_EMIT pdfPrintingFinished(e.value(QLatin1String("path")).toString(), e.value(QLatin1String("ok")).toBool());
        } else if (t == QLatin1String("asksToLeave")) {
            const bool asks = e.value(QLatin1String("on")).toBool();
            if (asks != m_asksToLeave) { m_asksToLeave = asks; Q_EMIT asksToLeaveChanged(); }
        } else if (t == QLatin1String("clipboardRead")) {
            // (Nobody to ask: refused.)
            const QString id = e.value(QLatin1String("id")).toString();
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::clipboardReadRequested))) Q_EMIT clipboardReadRequested(id);
            else answerClipboardRead(id, false);
        } else if (t == QLatin1String("files")) {
            const QString id = e.value(QLatin1String("id")).toString();
            if (isSignalConnected(QMetaMethod::fromSignal(&KwebView::fileDialogRequested))) Q_EMIT fileDialogRequested(e.toVariantMap());
            else answerFiles(id, QVariant());
        } else if (t == QLatin1String("controlClosed")) {
            Q_EMIT controlClosed(e.value(QLatin1String("id")).toString());
        } else if (t == QLatin1String("evaluated")) {
            const quint64 id = e.value(QLatin1String("id")).toString().toULongLong();
            if (m_leaveAsk && id == m_leaveAsk) {
                leaveAnswered(e.value(QLatin1String("value")).toString() != QLatin1String("false"));
                continue;
            }
            QJSValue callback = m_callbacks.take(id);
            if (!callback.isCallable()) continue;
            QJSEngine *js = qjsEngine(this);
            QJSValue result;
            if (js && e.contains(QLatin1String("value"))) {
                // (A JSON value of any kind: in a list, as the parser wants a list or an object.)
                const QJsonArray wrapped = QJsonDocument::fromJson("[" + e.value(QLatin1String("value")).toString().toUtf8() + "]").array();
                if (!wrapped.isEmpty()) result = js->toScriptValue(wrapped.at(0).toVariant());
            }
            callback.call({result});
        } else if (t == QLatin1String("gone")) {
            // After "crashed": no page of the engine's comes, and the view takes no address.
            m_gone = true;
            m_crashComes = false;
            m_startWaits = false;
            if (!m_crashed) { m_crashed = true; Q_EMIT crashedChanged(); }
            setNavigating(QUrl());
            if (m_loading) { m_loading = false; Q_EMIT loadingChanged(); }
        } else if (t == QLatin1String("crashed")) {
            qWarning("kweb: a page's content failed: %s", qPrintable(e.value(QLatin1String("reason")).toString()));
            m_crashReason = e.value(QLatin1String("reason")).toString();
            setTextField({});
            m_gone = m_gone || e.value(QLatin1String("gone")).toBool();
            m_crashPage = true;
            m_crashComes = !m_gone;
            // (Should no load of the engine's page be told.)
            if (m_crashComes) QTimer::singleShot(3000, this, &KwebView::afterCrash);
            if (m_leaveAsk) leaveAnswered(true);
            Q_EMIT contentLost();
            // (On the way elsewhere, by the browser's word: the tab stays that, `afterCrash`.)
            if (!m_wanted.isEmpty() && !m_gone) continue;
            if (!m_crashed) { m_crashed = true; Q_EMIT crashedChanged(); }
            const bool wasLoading = loading();
            m_loading = false;
            if (!m_navigatingUrl.isEmpty()) { m_navigatingUrl = QUrl(); Q_EMIT navigatingUrlChanged(); }
            if (wasLoading) Q_EMIT loadingChanged();
        }
    }
    // (Not while its events are gone through. Its page ends with it, and is silent.)
    if (m_gone) { QMetaObject::invokeMethod(this, &KwebView::letGo, Qt::QueuedConnection); return; }
    if (frame) m_framesShown++;
    if (frame && (m_gpu || kweb_view_paints_shared(m_view))) {
        // (The texture is taken on the render thread, in updatePaintNode.)
        m_gpu = true;
        m_frameNew = true;
        update();
    } else if (frame) {
        quint32 w = 0, h = 0;
        // (The page paints every pixel: what the alpha bytes hold doesn't matter.)
        const KiteBuf pixels = kweb_view_frame(m_view, &w, &h);
        const QImage image = imageOf(pixels, w, h, QImage::Format_RGBX8888);
        if (!image.isNull()) {
            m_frame = image;
            m_frameNew = true;
            update();
        }
    }
}

QSGNode *KwebView::updatePaintNode(QSGNode *old, UpdatePaintNodeData *)
{
    if (m_gpu) return updateGpuNode(static_cast<QSGSimpleTextureNode *>(old));
    auto *node = static_cast<QSGSimpleTextureNode *>(old);
    if (m_frame.isNull() || !window()) {
        delete node;
        return nullptr;
    }
    if (!node) {
        node = new QSGSimpleTextureNode;
        node->setOwnsTexture(true);
        node->setFiltering(QSGTexture::Linear);
        m_frameNew = true;
    }
    if (m_frameNew) {
        m_frameNew = false;
        node->setTexture(window()->createTextureFromImage(m_frame, QQuickWindow::TextureIsOpaque));
    }
    const qreal s = scale();
    node->setRect(0, 0, m_frame.width() / s, m_frame.height() / s);
    return node;
}

// A node that draws one of kweb's pictures, through a texture of the window's own made of
// it, which goes with the node (on the render thread, as the scene graph deletes nodes).
class KwebPictureNode : public QSGSimpleTextureNode
{
public:
    explicit KwebPictureNode(void *picture) : image(picture)
    {
        QOpenGLContext *context = QOpenGLContext::currentContext();
        QOpenGLFunctions *gl = context->functions();
        gl->glGenTextures(1, &name);
        gl->glBindTexture(GL_TEXTURE_2D, name);
        if (const ImageToTexture import = imageToTexture(context)) import(GL_TEXTURE_2D, picture);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        gl->glBindTexture(GL_TEXTURE_2D, 0);
    }
    ~KwebPictureNode() override
    {
        if (QOpenGLContext *context = QOpenGLContext::currentContext()) context->functions()->glDeleteTextures(1, &name);
    }
    GLuint name = 0;
    void *image = nullptr;
};

// The picture kweb painted on the graphics card, drawn from there: taken when there's a new
// one (the card waits until it is done); the one shown until now goes back to kweb with a
// fence after the frames that drew it. kweb's OpenGL context is none of the window's share
// group (crates/kweb/src/gpu.rs says why), so the picture comes as an EGL image. GL's rows
// go up, the scene graph's down: the texture is turned over.
QSGNode *KwebView::updateGpuNode(QSGSimpleTextureNode *node)
{
    QOpenGLContext *context = QOpenGLContext::currentContext();
    if (!window() || !m_view || !context) {
        delete node;
        return nullptr;
    }
    if (m_frameNew) {
        m_frameNew = false;
        KwebGpuFrame frame{};
        if (kweb_view_take_gpu_frame(m_view, &frame)) {
            m_gpuImage = frame.image;
            m_gpuSize = QSize(int(frame.width), int(frame.height));
            delete node;   // (made anew below, with the new picture)
            node = nullptr;
        }
    }
    if (!m_gpuImage) {
        delete node;
        return nullptr;
    }
    if (!node) {
        auto *picture = new KwebPictureNode(m_gpuImage);
        node = picture;
        node->setOwnsTexture(true);   // (Qt's wrapper; the texture itself is the node's.)
        node->setFiltering(QSGTexture::Linear);
        node->setTextureCoordinatesTransform(QSGSimpleTextureNode::MirrorVertically);
        node->setTexture(QNativeInterface::QSGOpenGLTexture::fromNative(picture->name, window(), m_gpuSize, QQuickWindow::TextureIsOpaque));
    }
    const qreal s = scale();
    node->setRect(0, 0, m_gpuSize.width() / s, m_gpuSize.height() / s);
    return node;
}

// ---- drags --------------------------------------------------------------------------
//
// As browsers have it, a drag is the desktop's. A page's drag (a link, a picture,
// selected text, an element the page lets be dragged: the engine's "dragStart") is
// carried by Qt, so that it can be dropped on Kite's tab bar, on another tab's page and
// in other programs; and whatever is dragged over the view, from wherever, is told to
// the engine, whose page under the pointer says what a drop would do.

// What a page marks its drag with besides its data. Chromium's name for "this was put
// together by a web page", which Chromium reads too: a page can write a file's address
// into a drag, and a drop of that must not be taken for a file the user dragged.
static const QString PAGE_DRAG = QStringLiteral("chromium/x-renderer-taint");

void KwebView::startDrag(const QVariantMap &request)
{
    const quint64 id = request.value(QStringLiteral("id")).toString().toULongLong();
    if (!m_view) return;
    if (!window() || m_dragId) {
        kweb_view_drag_end(m_view, id, 0);
        return;
    }
    auto *mime = new QMimeData;
    const QVariantList items = request.value(QStringLiteral("items")).toList();
    for (const QVariant &item : items) {
        const QVariantList pair = item.toList();
        if (pair.size() != 2) continue;
        const QString type = pair.at(0).toString();
        const QString data = pair.at(1).toString();
        if (type == QLatin1String("text/plain")) {
            mime->setText(data);
        } else if (type == QLatin1String("text/html")) {
            mime->setHtml(data);
        } else if (type == QLatin1String("text/uri-list")) {
            // (RFC 2483: an address a line, "#" lines are comments.)
            QList<QUrl> urls;
            const QStringList lines = data.split(QRegularExpression(QStringLiteral("[\\r\\n]+")), Qt::SkipEmptyParts);
            for (const QString &line : lines) {
                const QUrl url(line.trimmed());
                if (!line.startsWith(QLatin1Char('#')) && url.isValid() && !url.scheme().isEmpty()) urls.append(url);
            }
            if (!urls.isEmpty()) mime->setUrls(urls);
        }
        // (A page's own types stay in the engine, which hands them to the page that is
        // dropped on. Other programs have no use for them.)
    }
    mime->setData(PAGE_DRAG, QByteArray());

    auto *drag = new QDrag(this);
    drag->setMimeData(mime);
    // A picture of what is dragged, as the page shows it, held where the button went
    // down on it; a large one is made smaller, as browsers do.
    const qreal s = scale();
    const QRectF box = QRectF(request.value(QStringLiteral("x")).toDouble() / s, request.value(QStringLiteral("y")).toDouble() / s,
                              request.value(QStringLiteral("width")).toDouble() / s, request.value(QStringLiteral("height")).toDouble() / s)
                           .intersected(QRectF(0, 0, width(), height()));
    if (box.width() >= 1 && box.height() >= 1) {
        const QImage shot = window()->grabWindow();
        const qreal ratio = shot.width() / qMax<qreal>(1, window()->width());
        const QRectF inWindow = mapRectToScene(box);
        QImage cut = shot.copy(QRectF(inWindow.x() * ratio, inWindow.y() * ratio, inWindow.width() * ratio, inWindow.height() * ratio).toRect());
        if (!cut.isNull()) {
            qreal shrink = qMin<qreal>(1, qMin(400 / box.width(), 300 / box.height()));
            if (shrink < 1) cut = cut.scaled((QSizeF(cut.size()) * shrink).toSize(), Qt::KeepAspectRatio, Qt::SmoothTransformation);
            // (Seen through, so that what is under it shows.)
            QImage faint(cut.size(), QImage::Format_ARGB32_Premultiplied);
            faint.fill(Qt::transparent);
            QPainter painter(&faint);
            painter.setOpacity(0.7);
            painter.drawImage(0, 0, cut);
            painter.end();
            faint.setDevicePixelRatio(ratio);
            drag->setPixmap(QPixmap::fromImage(faint));
            const QPointF held = (m_pressedAt - box.topLeft()) * shrink;
            drag->setHotSpot(QPoint(qBound(0, int(held.x()), int(box.width() * shrink)), qBound(0, int(held.y()), int(box.height() * shrink))));
        }
    }

    // What the page lets be done with it (its effectAllowed).
    const QString allowed = request.value(QStringLiteral("effectAllowed")).toString();
    Qt::DropActions actions;
    if (allowed == QLatin1String("uninitialized") || allowed == QLatin1String("all")) actions = Qt::CopyAction | Qt::MoveAction | Qt::LinkAction;
    if (allowed.contains(QLatin1String("copy"), Qt::CaseInsensitive)) actions |= Qt::CopyAction;
    if (allowed.contains(QLatin1String("move"), Qt::CaseInsensitive)) actions |= Qt::MoveAction;
    if (allowed.contains(QLatin1String("link"), Qt::CaseInsensitive)) actions |= Qt::LinkAction;
    const Qt::DropAction first = actions.testFlag(Qt::CopyAction) ? Qt::CopyAction : actions.testFlag(Qt::LinkAction) ? Qt::LinkAction : Qt::MoveAction;

    m_dragId = id;
    QPointer<KwebView> self(this);
    // (Runs until the drag is dropped or given up.)
    const Qt::DropAction done = actions ? drag->exec(actions, first) : Qt::IgnoreAction;
    if (!actions) drag->deleteLater();
    if (!self) return;
    m_dragId = 0;
    if (m_view) kweb_view_drag_end(m_view, id, done == Qt::CopyAction || done == Qt::MoveAction || done == Qt::LinkAction ? int(done) : 0);
}

// What the keys held ask of a drag (as the desktop's file managers read them): Control
// copies, Shift moves, both link. Nothing held: nothing in particular.
static int askedAction(Qt::KeyboardModifiers modifiers)
{
    const bool control = modifiers.testFlag(Qt::ControlModifier);
    const bool shift = modifiers.testFlag(Qt::ShiftModifier);
    return control && shift ? int(Qt::LinkAction) : control ? int(Qt::CopyAction) : shift ? int(Qt::MoveAction) : 0;
}

// The page's answer as the one for the desktop. A drag from another program is never
// moved into a page: the program would take a move for done and delete what it gave,
// whatever the page did with it.
Qt::DropAction KwebView::answerFor(int action, Qt::DropActions possible) const
{
    Qt::DropAction answer = action == Qt::CopyAction || action == Qt::MoveAction || action == Qt::LinkAction ? Qt::DropAction(action) : Qt::IgnoreAction;
    if (m_dragFromOutside && answer == Qt::MoveAction) answer = possible.testFlag(Qt::CopyAction) ? Qt::CopyAction : Qt::IgnoreAction;
    if (answer != Qt::IgnoreAction && !possible.testFlag(answer)) answer = possible.testFlag(Qt::CopyAction) ? Qt::CopyAction : Qt::IgnoreAction;
    return answer;
}

// Tells the page a move of what is dragged over it, and returns what a drop would do
// there. The page says so once a picture, while a mouse tells up to a thousand moves a
// second, each of which wants an answer: waited for at every move, Kite was seconds
// behind the pointer and showed nothing new until the drag was over (GitHub's pinned
// repositories, 2026-12-19). So most moves get the answer before. One is waited for where
// it counts: when the moves come slower, for the last of them is what a drop goes by, and
// there is no telling the desktop better once the pointer rests. An answer that is out of
// date the other way (a drop would be taken) does no harm, since the page has the last
// word on the drop, and is waited for at a slow pointer only. Never more than half the time.
int KwebView::dragMoved(const QPointF &at, int asked)
{
    constexpr int WAIT = 25;
    bool wait = !m_dragWait.isValid();
    if (!wait && m_dragWait.elapsed() >= m_dragWaited) {
        const qint64 pause = m_dragTold.elapsed();
        wait = m_dropAnswer == Qt::IgnoreAction ? pause >= 4 || m_dragWait.elapsed() >= 60 : pause >= 30;
    }
    QElapsedTimer waited;
    waited.start();
    const int answer = kweb_view_drag_move(m_view, float(at.x()), float(at.y()), asked, wait ? WAIT : 0);
    if (wait) {
        m_dragWaited = waited.elapsed();
        m_dragWait.start();
    }
    m_dragTold.start();
    // (KWEB_TRACE_FRAMES: for telling how far the drag is behind the pointer.)
    static const bool trace = qEnvironmentVariableIsSet("KWEB_TRACE_FRAMES");
    if (trace) {
        fprintf(stderr, "KWEBDRAGMOVE %lld %d %d -> %d in %lld us\n", static_cast<long long>(QDateTime::currentMSecsSinceEpoch()), int(at.x()), int(at.y()), answer, static_cast<long long>(waited.nsecsElapsed() / 1000));
        fflush(stderr);
    }
    return answer;
}

void KwebView::dragEnterEvent(QDragEnterEvent *event)
{
    if (!m_view || m_touchScreen) {
        event->ignore();
        return;
    }
    const QMimeData *mime = event->mimeData();
    // A page's drag of Kite's own: the engine has its data as the page set it.
    const auto *from = qobject_cast<KwebView *>(event->source());
    const quint64 source = from ? from->m_dragId : 0;
    m_dragFromOutside = source == 0;
    QJsonArray items;
    if (!source) {
        // Files of the user's, from a file manager: files to the page, and nothing that
        // names where they are. Not what another browser's page wrote into its drag
        // (Chromium and Firefox mark theirs): those are addresses like any other.
        const QStringList formats = mime->formats();
        bool fromPage = formats.contains(PAGE_DRAG);
        for (const QString &format : formats)
            fromPage = fromPage || format.startsWith(QLatin1String("text/x-moz-")) || format.startsWith(QLatin1String("application/x-moz-"));
        QStringList addresses;
        bool files = false;
        // (Files are named, but which is not to be had: Qt hands files between programs
        // on Wayland through the desktop's portal, and gives none when that fails. What
        // else the drag holds is then likely their paths as text, which no page is given.)
        bool named = formats.contains(QStringLiteral("application/vnd.portal.filetransfer"));
        const QList<QUrl> urls = mime->urls();
        for (const QUrl &url : urls) {
            named = named || url.isLocalFile();
            if (url.isLocalFile() && !fromPage && QFileInfo(url.toLocalFile()).isFile()) {
                files = true;
                items.append(QJsonObject{{QStringLiteral("path"), url.toLocalFile()}});
            } else if (!url.isLocalFile()) {
                // (A file's address that a page wrote is nothing to a page here: not a
                // file to read, and not an address for Kite to open if no page takes it.)
                addresses.append(url.toString(QUrl::FullyEncoded));
            }
        }
        if (!files && !(named && !fromPage)) {
            if (!addresses.isEmpty()) items.append(QJsonObject{{QStringLiteral("mime"), QStringLiteral("text/uri-list")}, {QStringLiteral("data"), addresses.join(QStringLiteral("\r\n"))}});
            if (mime->hasText()) items.append(QJsonObject{{QStringLiteral("mime"), QStringLiteral("text/plain")}, {QStringLiteral("data"), mime->text()}});
            else if (!addresses.isEmpty()) items.append(QJsonObject{{QStringLiteral("mime"), QStringLiteral("text/plain")}, {QStringLiteral("data"), addresses.join(QLatin1Char('\n'))}});
            if (mime->hasHtml()) items.append(QJsonObject{{QStringLiteral("mime"), QStringLiteral("text/html")}, {QStringLiteral("data"), mime->html()}});
        }
    }
    const Qt::DropActions possible = event->possibleActions();
    const bool copy = possible.testFlag(Qt::CopyAction), move = possible.testFlag(Qt::MoveAction), link = possible.testFlag(Qt::LinkAction);
    const char *allowed = copy && move && link ? "all" : copy && move ? "copyMove" : copy && link ? "copyLink" : move && link ? "linkMove" : copy ? "copy" : move ? "move" : link ? "link" : "none";
    const QPointF p = event->position() * scale();
    kweb_view_drag_enter(m_view, float(p.x()), float(p.y()), source, QJsonDocument(items).toJson(QJsonDocument::Compact).constData(), allowed, askedAction(event->modifiers()));
    // (Taken whatever a drop here would do: the moves are wanted, and each has its answer.)
    m_dragWait.invalidate();
    m_dropAnswer = answerFor(dragMoved(p, askedAction(event->modifiers())), possible);
    event->setDropAction(m_dropAnswer);
    event->accept();
}

void KwebView::dragMoveEvent(QDragMoveEvent *event)
{
    if (!m_view) {
        event->ignore();
        return;
    }
    const QPointF p = event->position() * scale();
    m_dropAnswer = answerFor(dragMoved(p, askedAction(event->modifiers())), event->possibleActions());
    if (m_dropAnswer == Qt::IgnoreAction) {
        event->ignore();
        return;
    }
    event->setDropAction(m_dropAnswer);
    event->accept();
}

void KwebView::dragLeaveEvent(QDragLeaveEvent *)
{
    m_dropAnswer = Qt::IgnoreAction;
    if (m_view) kweb_view_drag_leave(m_view);
}

void KwebView::dropEvent(QDropEvent *event)
{
    if (!m_view) {
        event->ignore();
        return;
    }
    const QPointF p = event->position() * scale();
    kweb_view_drag_drop(m_view, float(p.x()), float(p.y()));
    // (What the page makes of it, it makes in its own time: the desktop is told what
    // the page said a drop here would do.)
    event->setDropAction(m_dropAnswer == Qt::IgnoreAction ? Qt::CopyAction : m_dropAnswer);
    event->accept();
    m_dropAnswer = Qt::IgnoreAction;
}

// The engine takes the keys and buttons held from the last key and button that any page got:
// a Ctrl let go of in the find bar was still held for it, and a click opened a new tab. So it
// is told whenever they are not what it has. `before`: the button this event is about, as it
// was before it.
static int s_heldKeys = 0;
static Qt::MouseButtons s_heldButtons = Qt::NoButton;
void KwebView::tellHeld(Qt::KeyboardModifiers modifiers, Qt::MouseButton button, bool down)
{
    if (!m_view) return;
    const int keys = int(modifiers & (Qt::ShiftModifier | Qt::ControlModifier | Qt::AltModifier | Qt::MetaModifier));
    const Qt::MouseButtons now = m_touchScreen ? Qt::NoButton : QGuiApplication::mouseButtons();
    const Qt::MouseButtons before = m_touchScreen ? now : (now & ~Qt::MouseButtons(button)) | (down ? Qt::NoButton : button);
    if (keys != s_heldKeys || before != s_heldButtons) kweb_view_held(m_view, quint32(keys), quint32(before));
    s_heldKeys = keys;
    s_heldButtons = down ? before | button : before & ~Qt::MouseButtons(button);
}

void KwebView::button(QMouseEvent *event, bool down)
{
    if (!m_view) return;
    tellHeld(event->modifiers(), event->button(), down);
    const QPointF p = event->position() * scale();
    kweb_view_mouse_button(m_view, float(p.x()), float(p.y()), int(event->button()), down);
    event->accept();
}

// The left button as a finger, where the view stands in for a device with a touch
// screen (phase: 0 down, 1 moved, 2 up): true when the event was taken as that. The
// other buttons stay the mouse's (the context menu).
bool KwebView::finger(QMouseEvent *event, int phase)
{
    if (!m_touchScreen || !m_view) return false;
    if (phase == 0 && event->button() != Qt::LeftButton) return false;
    if (phase != 0 && !m_finger) return phase == 1;   // (the pointer without a finger down: nothing)
    if (phase == 2 && event->button() != Qt::LeftButton) return false;
    tellHeld(event->modifiers());
    const QPointF p = event->position() * scale();
    m_finger = phase != 2;
    kweb_view_touch(m_view, 0, phase, float(p.x()), float(p.y()));
    event->accept();
    return true;
}

void KwebView::mousePressEvent(QMouseEvent *event)
{
    // (What is being composed stays where it is; the click puts the caret elsewhere.)
    finishComposing();
    forceActiveFocus(Qt::MouseFocusReason);
    ++m_userActs;
    tellPlaceIfMoved();
    if (finger(event, 0)) return;
    if (event->button() == Qt::LeftButton) m_pressedAt = event->position();
    button(event, true);
}

void KwebView::mouseReleaseEvent(QMouseEvent *event)
{
    if (finger(event, 2)) return;
    button(event, false);
}

// (Qt sends the second press of a double click as this instead of a press. The page
// counts clicks itself.)
void KwebView::mouseDoubleClickEvent(QMouseEvent *event)
{
    mousePressEvent(event);
}

void KwebView::mouseMoveEvent(QMouseEvent *event)
{
    if (!m_view) return;
    if (finger(event, 1)) return;
    tellHeld(event->modifiers());
    const QPointF p = event->position() * scale();
    kweb_view_mouse_move(m_view, float(p.x()), float(p.y()));
}

void KwebView::hoverMoveEvent(QHoverEvent *event)
{
    if (!m_view) return;
    // (A touch screen knows of no pointer that is only over it.)
    if (m_touchScreen) return;
    tellPlaceIfMoved();
    tellHeld(event->modifiers());
    const QPointF p = event->position() * scale();
    kweb_view_mouse_move(m_view, float(p.x()), float(p.y()));
}

void KwebView::touchEvent(QTouchEvent *event)
{
    if (!m_view) {
        event->ignore();
        return;
    }
    const bool cancelled = event->type() == QEvent::TouchCancel;
    if (event->type() == QEvent::TouchBegin) {
        finishComposing();
        ++m_userActs;
        tellPlaceIfMoved();
    }
    tellHeld(event->modifiers());
    for (const QEventPoint &point : event->points()) {
        const QPointF p = point.position() * scale();
        int phase;
        if (cancelled) {
            phase = 3;
        } else {
            switch (point.state()) {
            case QEventPoint::Pressed: phase = 0; break;
            case QEventPoint::Updated: phase = 1; break;
            case QEventPoint::Released: phase = 2; break;
            default: continue; // A finger that did not move.
            }
        }
        if (phase == 0) forceActiveFocus(Qt::MouseFocusReason);
        if (phase < 2) m_fingers.insert(point.id());
        else m_fingers.remove(point.id());
        kweb_view_touch(m_view, point.id(), phase, float(p.x()), float(p.y()));
    }
    event->accept();
}

// The mouse or the fingers are another's now (a menu opened, the tab was switched) without
// having been let go of here. The page is told that a finger is gone; a button's release it
// sees with the next move (tellHeld).
void KwebView::mouseUngrabEvent()
{
    if (!m_finger) return;
    m_finger = false;
    if (m_view) kweb_view_touch(m_view, 0, 3, 0, 0);
}

void KwebView::touchUngrabEvent()
{
    const QSet<int> left = std::exchange(m_fingers, {});
    for (const int finger : left)
        if (m_view) kweb_view_touch(m_view, finger, 3, 0, 0);
}

void KwebView::hoverLeaveEvent(QHoverEvent *)
{
    if (m_view) kweb_view_mouse_left(m_view);
}

void KwebView::wheelEvent(QWheelEvent *event)
{
    if (!m_view) return;
    // Ctrl and the wheel is the window's (zooming).
    if (event->modifiers() & Qt::ControlModifier) { event->ignore(); return; }
    tellHeld(event->modifiers());
    const QPointF p = event->position() * scale();
    // A wheel says how far it turned, in eighths of a degree: one notch (120) moves the
    // page as far as it does with QtWebEngine, the system's lines of text or what "Mouse
    // wheel" in Settings says. A touchpad moves it as far as it does there, too, by its
    // own setting (both in bootstrap.cpp).
    // (Which of the two it is, is not said by a distance in pixels: a wheel's event
    // has one too, of a line a notch, and the page crept by that.)
    const bool notches = kiteWheelIsNotches(event);
    QPointF d = notches ? QPointF(event->angleDelta()) / 120.0 * kiteWheelPixels() : kiteTouchpadPixels(event);
    if (event->modifiers() & Qt::ShiftModifier && qFuzzyIsNull(d.x())) d = QPointF(d.y(), 0);
    d *= scale();
    event->accept();
    if (!notches || !m_smoothScrolling) {
        // A touchpad's own small steps are smooth as they come.
        m_wheelTimer.stop();
        m_wheelLeft = QPointF();
        kweb_view_wheel(m_view, float(p.x()), float(p.y()), d.x(), d.y());
        return;
    }
    // A notch is three lines at once: a jump. The page is moved by it over a moment
    // instead, quickly at first and then easing out (wheelStep). More notches before it
    // is there add to the way; a notch the other way drops what was left of the way.
    if (m_wheelLeft.x() * d.x() < 0) m_wheelLeft.setX(0);
    if (m_wheelLeft.y() * d.y() < 0) m_wheelLeft.setY(0);
    m_wheelLeft += d;
    m_wheelAt = p;
    if (!m_wheelTimer.isActive()) {
        m_wheelClock.start();
        m_wheelTimer.start();
        wheelStep();
    }
}

void KwebView::wheelStep()
{
    if (!m_view) { m_wheelTimer.stop(); m_wheelLeft = QPointF(); return; }
    // Each step takes a share of what is left, by the time since the step before: after
    // 55 ms about a third of the way is left, after a fifth of a second next to nothing.
    const qreal elapsed = qBound<qreal>(4, m_wheelClock.restart(), 50);
    const qreal share = 1 - std::exp(-elapsed / 55.0);
    const auto part = [share](qreal left) {
        if (qAbs(left) <= 1) return left;
        const qreal step = left * share;
        // (At least a pixel: the tail of the glide is not to creep.)
        return qAbs(step) < 1 ? (left < 0 ? -1.0 : 1.0) : step;
    };
    const QPointF step(part(m_wheelLeft.x()), part(m_wheelLeft.y()));
    m_wheelLeft -= step;
    kweb_view_wheel(m_view, float(m_wheelAt.x()), float(m_wheelAt.y()), step.x(), step.y());
    if (qFuzzyIsNull(m_wheelLeft.x()) && qFuzzyIsNull(m_wheelLeft.y())) {
        m_wheelLeft = QPointF();
        m_wheelTimer.stop();
    }
}

void KwebView::key(QKeyEvent *event, bool down)
{
    if (!m_view) { event->ignore(); return; }
    s_heldKeys = -1;   // (The engine goes by this key until it is told otherwise.)
    kweb_view_key(m_view, down, event->key(), event->text().toUtf8().constData(), event->nativeScanCode(), quint32(event->modifiers()), event->isAutoRepeat());
    event->accept();
}

void KwebView::keyPressEvent(QKeyEvent *event)
{
    if (!event->isAutoRepeat()) ++m_userActs;
    key(event, true);
}
void KwebView::keyReleaseEvent(QKeyEvent *event) { key(event, false); }

// ---- input methods ----
// Chinese, Japanese and Korean, accents made with dead keys, emoji from a panel: text that
// comes as QInputMethodEvents. Qt (and on Wayland the compositor) turns the input method on
// only for an item that says it takes text, so the item says so while a field of the page
// has the focus ("field" events, kweb::Event::TextField), and the page gets plain keys else:
// its own shortcuts and Vim keys. With an input method running, on Wayland, every letter
// comes as text that is already typed; a page gets that as the key it was.

void KwebView::setTextField(const QJsonObject &field)
{
    const bool on = field.value(QLatin1String("on")).toBool();
    const QString id = field.value(QLatin1String("id")).toString();
    // (The page has moved the focus while something was composed, and kept that as it was.)
    if (m_composing && (!on || id != m_fieldId)) {
        m_composing = false;
        if (hasActiveFocus()) QGuiApplication::inputMethod()->reset();
    }
    m_fieldId = id;
    Qt::InputMethodQueries changed = Qt::ImCursorRectangle | Qt::ImAnchorRectangle;
    if (on) {
        const QString kind = field.value(QLatin1String("kind")).toString();
        Qt::InputMethodHints hints = field.value(QLatin1String("multiline")).toBool() ? Qt::ImhMultiLine : Qt::ImhNone;
        if (kind == QLatin1String("password"))
            hints |= Qt::ImhHiddenText | Qt::ImhSensitiveData | Qt::ImhNoPredictiveText | Qt::ImhNoAutoUppercase;
        else if (kind == QLatin1String("email")) hints |= Qt::ImhEmailCharactersOnly | Qt::ImhNoAutoUppercase;
        else if (kind == QLatin1String("url")) hints |= Qt::ImhUrlCharactersOnly | Qt::ImhNoAutoUppercase;
        else if (kind == QLatin1String("number")) hints |= Qt::ImhFormattedNumbersOnly;
        else if (kind == QLatin1String("tel")) hints |= Qt::ImhDialableCharactersOnly;
        // (What is typed in a private window is not for a keyboard to learn from.)
        if (m_private) hints |= Qt::ImhSensitiveData | Qt::ImhNoPredictiveText;
        if (hints != m_fieldHints) changed |= Qt::ImHints;
        m_fieldHints = hints;
        // (The engine's device pixels: the item's own from here on.)
        const qreal s = scale();
        const auto at = [&](const char *name) { return field.value(QLatin1String(name)).toDouble() / s; };
        m_caret = QRectF(at("x"), at("y"), qMax(1.0, at("width")), at("height"));
    }
    if (on != flags().testFlag(ItemAcceptsInputMethod)) {
        setFlag(ItemAcceptsInputMethod, on);
        changed |= Qt::ImEnabled | Qt::ImHints;
        // Qt 6.12.1 on Wayland (6.12.0 and 6.11 not, and it is mended in what becomes 6.12.2:
        // QWaylandInputContext::update) asks whether an item takes text only as it gets the
        // focus: the input method stayed off for a field clicked in a page that had it, and on
        // after one. So the focus goes to the window and back, as far as Qt's input methods know.
        static const bool asksOnlyWithFocus = QGuiApplication::platformName().startsWith(QLatin1String("wayland")) && !qstrcmp(qVersion(), "6.12.1");
        if (asksOnlyWithFocus && window() && QGuiApplication::focusObject() == this) {
            Q_EMIT window()->focusObjectChanged(window());
            Q_EMIT window()->focusObjectChanged(this);
        }
    }
    if (hasActiveFocus()) QGuiApplication::inputMethod()->update(changed);
}

QVariant KwebView::inputMethodQuery(Qt::InputMethodQuery query) const
{
    switch (query) {
    case Qt::ImEnabled: return flags().testFlag(ItemAcceptsInputMethod);
    case Qt::ImHints: return QVariant::fromValue(int(m_fieldHints));
    case Qt::ImCursorRectangle:
    case Qt::ImAnchorRectangle: return m_caret;
    case Qt::ImInputItemClipRectangle: return boundingRect();
    default: return QQuickItem::inputMethodQuery(query);
    }
}

void KwebView::inputMethodEvent(QInputMethodEvent *event)
{
    event->accept();
    if (!m_view) return;
    // An on-screen keyboard's Backspace, and a word it corrects: what is before the caret
    // goes first. (Other replacements need the text of the field, which is not told.)
    if (!m_composing && event->replacementLength() > 0 && event->replacementStart() == -event->replacementLength())
        for (int i = 0; i < qMin(event->replacementLength(), 64); ++i) typeKey(Qt::Key_Backspace, QString());
    const QString commit = event->commitString();
    if (!commit.isEmpty()) {
        // One letter that was not composed is a key to the page: one typed while an input
        // method is on, or with an accent from a dead key. (Pages listen for keys.)
        const QList<uint> letters = commit.toUcs4();
        if (!m_composing && letters.size() == 1 && QChar::isPrint(letters.first())) {
            const QString capital = commit.toUpper();
            typeKey(capital.size() == 1 ? capital.at(0).unicode() : 0, commit);
        } else {
            kweb_view_commit_text(m_view, commit.toUtf8().constData());
        }
        m_composing = false;
    }
    const QString composed = event->preeditString();
    if (composed.isEmpty()) {
        if (m_composing) kweb_view_compose(m_view, "", 0, 0, 0);
        m_composing = false;
        return;
    }
    int caret = int(composed.size()), from = 0, to = 0;
    for (const QInputMethodEvent::Attribute &a : event->attributes()) {
        // (A caret of no length is one that is not to be seen: at its place all the same.)
        if (a.type == QInputMethodEvent::Cursor) caret = qBound(0, a.start, int(composed.size()));
        // The part being converted is told by a background of its own.
        if (a.type == QInputMethodEvent::TextFormat && a.length != 0 && a.length < composed.size()
            && a.value.value<QTextFormat>().toCharFormat().background().style() != Qt::NoBrush) {
            from = qBound(0, qMin(a.start, a.start + a.length), int(composed.size()));
            to = qBound(0, qMax(a.start, a.start + a.length), int(composed.size()));
        }
    }
    m_composing = true;
    kweb_view_compose(m_view, composed.toUtf8().constData(), quint32(caret), quint32(from), quint32(to));
}

// A key pressed and let go, as the page is to see it.
void KwebView::typeKey(int key, const QString &text)
{
    const QByteArray typed = text.toUtf8();
    const bool capital = text.size() == 1 && text.at(0).isUpper();
    for (const int down : {1, 0})
        kweb_view_key(m_view, down, key, typed.constData(), 0, quint32(capital ? Qt::ShiftModifier : Qt::NoModifier), 0);
}

// What is being composed stays in the page as it is, and the input method begins anew.
void KwebView::finishComposing()
{
    if (!m_composing) return;
    m_composing = false;
    if (m_view) kweb_view_commit_text(m_view, nullptr);
    if (hasActiveFocus()) QGuiApplication::inputMethod()->reset();
}

void KwebView::focusInEvent(QFocusEvent *event)
{
    QQuickItem::focusInEvent(event);
    if (m_view) kweb_view_set(m_view, 0, 1);
    KiteAccess::setActive(this, true);
    // With Tab from Kite's own controls: to the first thing of the page, or to its last.
    if (m_view && (event->reason() == Qt::TabFocusReason || event->reason() == Qt::BacktabFocusReason))
        kweb_view_set(m_view, 7, event->reason() == Qt::TabFocusReason);
}

// Tab at the page's end: Kite's next control has the focus then, as after QtWebEngine's pages.
void KwebView::tabOut(bool forward)
{
    // (The user may have gone elsewhere meanwhile.)
    if (!hasActiveFocus()) return;
    QQuickItem *next = nextItemInFocusChain(forward);
    if (next && next != this && !isAncestorOf(next)) next->forceActiveFocus(forward ? Qt::TabFocusReason : Qt::BacktabFocusReason);
    // (Nothing else to go to: round to the other end of the page.)
    else if (m_view) kweb_view_set(m_view, 7, forward);
}

void KwebView::focusOutEvent(QFocusEvent *event)
{
    finishComposing();
    QQuickItem::focusOutEvent(event);
    // A menu or list opened for the page takes the keyboard while it is up. The page
    // isn't told: to it that would be the user leaving, and it would take its list back
    // (and many a page closes what it has open when it loses the keyboard).
    // (A screen reader is: it reads the menu now, and the page's element after it again.)
    KiteAccess::setActive(this, false);
    if (event->reason() == Qt::PopupFocusReason) return;
    if (m_view) kweb_view_set(m_view, 0, 0);
}

void KwebView::cancelDownload(const QString &id)
{
    kweb_download_cancel(id.toULongLong());
}

KwebVideo::KwebVideo(QQuickItem *parent) : QQuickItem(parent)
{
    setFlag(ItemHasContents);
}

void KwebVideo::setPage(KwebView *page)
{
    if (page == m_page) return;
    if (m_page) m_page->disconnect(this);
    m_page = page;
    if (page) connect(page, &KwebView::videoPictureChanged, this, &KwebVideo::take);
    take();
    Q_EMIT pageChanged();
}

void KwebVideo::take()
{
    m_picture = m_page ? m_page->videoPicture() : QImage();
    m_new = true;
    update();
}

QSGNode *KwebVideo::updatePaintNode(QSGNode *old, UpdatePaintNodeData *)
{
    auto *node = static_cast<QSGSimpleTextureNode *>(old);
    if (m_picture.isNull() || !window()) {
        delete node;
        return nullptr;
    }
    if (!node) {
        node = new QSGSimpleTextureNode;
        node->setOwnsTexture(true);
        node->setFiltering(QSGTexture::Linear);
        m_new = true;
    }
    if (m_new) {
        m_new = false;
        node->setTexture(window()->createTextureFromImage(m_picture, QQuickWindow::TextureIsOpaque));
    }
    const QSizeF size = QSizeF(m_picture.size()).scaled(QSizeF(width(), height()), Qt::KeepAspectRatio);
    node->setRect(QRectF(QPointF((width() - size.width()) / 2, (height() - size.height()) / 2), size));
    return node;
}
