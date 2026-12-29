// Minimal C++ bootstrap: QtWebEngine must be initialised before the
// application object exists, URL schemes must be registered before that, and
// the KDE desktop style needs a QApplication. Everything else lives in Rust
// (src/) and QML (qml/).
#include <QApplication>
#include <QPalette>
#include <QPixmap>
#include <QUrl>
#include <QBuffer>
#include <QIcon>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickImageProvider>
#include <QQuickWindow>
#include <QSet>
#include <QQuickItem>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPointingDevice>
#include <QKeySequence>
#include <QMimeData>
#include <QDateTime>
#include <QElapsedTimer>
#include <QTimer>
#include <QHash>
#include <QHoverEvent>
#include <QPointer>
#include <QVersionNumber>
#include <QWheelEvent>
#include <atomic>
#include <QStyleHints>

#include "imeguard.h"
#include "popupfocus.h"

// The QtWebEngineQuick headers are not always packaged (openSUSE ships the
// runtime only), so declare the single exported entry point we need.
namespace QtWebEngineQuick { void initialize(); }

void kite_register_schemes();
void kite_install_profile_hooks(QObject *profile, int kind);
extern "C" void kite_log(int level, const char *category, const char *message);
extern "C" void kite_favicon_ready(const char *pageUrl, const unsigned char *png, size_t len);

static QQmlApplicationEngine *g_engine = nullptr;

// The QML engine's garbage. Let go before freed memory is handed back to the system
// (Browser.trimMemory). On the GUI thread.
// (Not trimComponentCache(), for the compiled types of components no object is made of any
// more: Qt 6.12.1 lets go of scripts with them that other components still use. With
// the Settings window opened before, the command palette ended Kite at the next letter,
// kwebt/palettecrash.py.)
extern "C" void kite_cpp_release_qml()
{
    if (g_engine) g_engine->collectGarbage();
}

// Input the QML side can't see because web pages consume it first:
// * tapping Alt alone shows the menu bar briefly (like Firefox and Falkon):
//   BrowserWindow.altTapped();
// * presses while that menu bar is shown: BrowserWindow.windowPressed(x, y),
//   so a click elsewhere hides it again;
// * a window losing focus closes its open menus (e.g. right-clicking the
//   title bar opens the window manager's menu, a click Qt Quick never sees);
// * mouse gestures: see holdForGesture() below.
// Scroll distance per mouse wheel notch on pages ("web.wheelScrollPixels",
// set from Rust; 0 = the system's). QtWebEngine scrolls a notch by the
// system's wheel scroll lines × 20 px, so a notch is scaled to the chosen
// distance before it reaches the page.
static std::atomic<int> g_wheelPixels{0};
extern "C" void kite_cpp_set_wheel_pixels(int px) { g_wheelPixels = px; }
static int systemWheelPixels() { return QGuiApplication::styleHints()->wheelScrollLines() * 20; }
extern "C" int kite_cpp_system_wheel_pixels() { return qApp ? systemWheelPixels() : 60; }
// The distance a notch moves a page by, for kweb (kwebview.cpp), which is told in
// pixels: the chosen one, or the system's as QtWebEngine has it.
int kiteWheelPixels()
{
    const int px = g_wheelPixels;
    return px > 0 ? px : systemWheelPixels();
}
// How far a touchpad moves pages ("web.touchpadSpeed", set from Rust), in percent of
// what QtWebEngine makes of its events.
static std::atomic<int> g_touchpadSpeed{100};
extern "C" void kite_cpp_set_touchpad_speed(int percent) { g_touchpadSpeed = percent; }
// Whether a wheel event is a turn of a mouse's wheel, which moves a page by notches,
// and not a touchpad's, which moves it by pixels. That it has a distance in pixels
// does not tell: since Qt 6.12 every wheel event has one on Wayland, a mouse's too
// (15 px a notch, a line of text), and with the libinput driver on X11 as well. A
// touchpad's scroll has a beginning and an end and is marked as made up by the system
// (Wayland), or comes from a device that says it is a touchpad (X11; on Wayland every
// wheel event names the seat's one device, which Qt calls a touchpad).
bool kiteWheelIsNotches(const QWheelEvent *w)
{
    if (w->pixelDelta().isNull()) return true;
    if (w->angleDelta().isNull() || w->phase() != Qt::NoScrollPhase) return false;
    if (w->source() != Qt::MouseEventNotSynthesized) return false;
    static const bool x11 = QGuiApplication::platformName() == QLatin1String("xcb");
    if (!x11) return true;
    const QPointingDevice *device = w->pointingDevice();
    return !device || device->type() != QInputDevice::DeviceType::TouchPad;
}
// How far a touchpad's scroll moves a page, for kweb. QtWebEngine never looks at the
// distance in pixels an event has: it takes the angle, as for a wheel, which Qt makes of
// the fingers' way (12 for a pixel on Wayland), and so moves a page by six pixels for
// each. The same here, or the same fingers scroll one engine six times as far as the other.
QPointF kiteTouchpadPixels(const QWheelEvent *w)
{
    const QPointF d = w->angleDelta().isNull() ? QPointF(w->pixelDelta()) : QPointF(w->angleDelta()) / 120.0 * systemWheelPixels();
    return d * g_touchpadSpeed / 100.0;
}

// A window's scale can change after it's shown: on Wayland, a new window
// learns its fractional scale from the compositor only once it's on screen.
// Qt follows, but QtWebEngine re-renders pages at the new scale only when a
// view's size changes, so a page drawn first stays stretched (blurry) until
// the window is resized. The same nudge, too short to see: the content one
// pixel shorter, then back.
class KiteScaleFilter : public QObject {
public:
    using QObject::QObject;
    bool eventFilter(QObject *obj, QEvent *e) override
    {
        if (e->type() == QEvent::DevicePixelRatioChange) {
            if (auto *win = qobject_cast<QQuickWindow *>(obj)) {
                QPointer<QQuickWindow> w(win);
                QTimer::singleShot(0, win, [w] {
                    if (!w || !w->contentItem()) return;
                    QQuickItem *content = w->contentItem();
                    const QSizeF size = content->size();
                    if (size.height() < 2) return;
                    content->setSize(QSizeF(size.width(), size.height() - 1));
                    // Back after the layouts have passed it on (they do so
                    // before the next frame), at whatever size the window is.
                    QTimer::singleShot(100, w, [w] {
                        if (w && w->contentItem()) w->contentItem()->setSize(QSizeF(w->width(), w->height()));
                    });
                });
            }
        }
        return QObject::eventFilter(obj, e);
    }
};

// Qt Quick gives a hover event the pointer's place in the item it goes to, but leaves its
// previous place (`oldPos`) in the window's coordinates; QtWebEngine tells the page the
// difference of the two as the mouse's movement. Over a page below Kite's toolbars every
// hover moved the mouse by their height, also the hover Qt Quick sends of its own every
// 100 ms while the window animates (QT_QUICK_FRAME_SYNCHRONOUS_HOVER_INTERVAL), where the
// pointer stands still: monkeytype.com took that for a moving mouse and ended its typing
// mode after every key, hiding the timer (issue #5). Here the previous place is put into
// the item's coordinates too, for the pages' views, so a still pointer moves by nothing.
// (Only while it is still in the window's: should Qt map it some day, it is left alone.)
class KiteHoverOldPos : public QHoverEvent {
public:
    static void fix(QQuickItem *item, QHoverEvent *e)
    {
        QPointF QHoverEvent::*old = &KiteHoverOldPos::m_oldPos;
        const QPointF previous = e->*old;
        const QPointF mapped = item->mapFromScene(previous);
        // In the window's coordinates it is nearer the scene place than the item's.
        if ((previous - e->scenePosition()).manhattanLength() < (previous - e->position()).manhattanLength())
            e->*old = mapped;
    }
};

class KiteHoverFilter : public QObject {
public:
    using QObject::QObject;
protected:
    bool eventFilter(QObject *obj, QEvent *e) override
    {
        if (e->type() != QEvent::HoverMove && e->type() != QEvent::HoverEnter && e->type() != QEvent::HoverLeave) return false;
        if (!obj->inherits("QtWebEngineCore::RenderWidgetHostViewQtDelegateItem")) return false;
        if (auto *item = qobject_cast<QQuickItem *>(obj)) KiteHoverOldPos::fix(item, static_cast<QHoverEvent *>(e));
        return false;
    }
};

class KiteInputFilter;
static KiteInputFilter *g_inputFilter = nullptr;

class KiteInputFilter : public QObject {
public:
    explicit KiteInputFilter(QObject *parent) : QObject(parent) { g_inputFilter = this; }
    ~KiteInputFilter() override { if (g_inputFilter == this) g_inputFilter = nullptr; }
    // The user's last right-click again (js/context_menu.js: a page cancelled Kite's
    // menu without showing its own, and lets this one pass). Only a recent one, and
    // not while one of Kite's own menus is open.
    void replayContextClick()
    {
        if (!m_lastRight.window || !m_lastRight.when.isValid() || m_lastRight.when.elapsed() > 3000) return;
        QQuickWindow *win = m_lastRight.window;
        if (popupOpen(win)) return;
        const auto &r = m_lastRight;
        QMouseEvent press(QEvent::MouseButtonPress, r.local, r.scene, r.global, Qt::RightButton, Qt::RightButton, r.modifiers, r.device);
        QMouseEvent release(QEvent::MouseButtonRelease, r.local, r.scene, r.global, Qt::RightButton, Qt::NoButton, r.modifiers, r.device);
        m_lastRight.when.invalidate();
        m_replaying = true;
        QCoreApplication::sendEvent(win, &press);
        if (m_lastRight.window) QCoreApplication::sendEvent(win, &release);
        m_replaying = false;
    }
protected:
    bool eventFilter(QObject *obj, QEvent *e) override
    {
        // Every event reaches the window first; ignore its re-deliveries.
        auto *win = qobject_cast<QQuickWindow *>(obj);
        if (!win) return false;
        switch (e->type()) {
        case QEvent::KeyPress: {
            auto *k = static_cast<QKeyEvent *>(e);
            m_altAlone = k->key() == Qt::Key_Alt && !k->isAutoRepeat() && (k->modifiers() & ~Qt::AltModifier) == Qt::NoModifier;
            break;
        }
        case QEvent::KeyRelease: {
            auto *k = static_cast<QKeyEvent *>(e);
            // Only browser windows have a menu bar (not Preferences, …).
            if (k->key() == Qt::Key_Alt && !k->isAutoRepeat() && m_altAlone && win->metaObject()->indexOfMethod("altTapped()") >= 0)
                QMetaObject::invokeMethod(win, "altTapped", Qt::QueuedConnection);
            m_altAlone = false;
            break;
        }
        case QEvent::MouseButtonPress: {
            // (Browser windows: WebTab.qml tells a click from a page taking the keyboard itself.)
            if (win->metaObject()->indexOfProperty("lastPointerPress") >= 0)
                win->setProperty("lastPointerPress", double(QDateTime::currentMSecsSinceEpoch()));
            m_altAlone = false;
            if (!m_replaying) {
                auto *m = static_cast<QMouseEvent *>(e);
                if (m->button() == Qt::RightButton) {
                    m_lastRight = {win, m->position(), m->scenePosition(), m->globalPosition(), m->modifiers(), m->pointingDevice(), {}};
                    m_lastRight.when.start();
                }
                if (m->button() == m_swallowRelease) m_swallowRelease = Qt::NoButton;
                if (m_held) {
                    // Another button ends it. The page never saw this one go down.
                    m_swallowRelease = m_heldButton;
                    endGesture(false);
                } else if (holdForGesture(win, m)) {
                    return true;
                }
            }
            if (win->property("menuBarPeek").toBool()) {
                const QPointF p = static_cast<QMouseEvent *>(e)->scenePosition();
                QMetaObject::invokeMethod(win, "windowPressed", Q_ARG(QVariant, p.x()), Q_ARG(QVariant, p.y()));
            }
            break;
        }
        case QEvent::Wheel: {
            m_altAlone = false;
            auto *w = static_cast<QWheelEvent *>(e);
            // Not Ctrl+wheel (zoom), and only over pages.
            if (m_rescaling || (w->modifiers() & Qt::ControlModifier)) break;
            const double f = kiteWheelIsNotches(w) ? double(kiteWheelPixels()) / systemWheelPixels() : g_touchpadSpeed / 100.0;
            if (qFuzzyCompare(f, 1.0) || !overWebView(win, w->scenePosition())) break;
            const QPoint a = w->angleDelta();
            QWheelEvent scaled(w->position(), w->globalPosition(), w->pixelDelta(), QPoint(qRound(a.x() * f), qRound(a.y() * f)),
                               w->buttons(), w->modifiers(), w->phase(), w->inverted(), w->source(), w->pointingDevice());
            m_rescaling = true;
            QCoreApplication::sendEvent(win, &scaled);
            m_rescaling = false;
            return true;
        }
        case QEvent::MouseButtonRelease: {
            auto *m = static_cast<QMouseEvent *>(e);
            if (m->button() == m_swallowRelease) {
                m_swallowRelease = Qt::NoButton;
                return true;
            }
            if (m_held && m_heldWindow == win && m->button() == m_heldButton) {
                if (m_gesturing) endGesture(true);
                else replayClick();
                return true;
            }
            break;
        }
        case QEvent::ContextMenu:
            // The menu's own event, from a held press: the replayed click opens it.
            if (m_held && m_heldWindow == win) return true;
            break;
        case QEvent::MouseMove: {
            auto *m = static_cast<QMouseEvent *>(e);
            if (m_held && m_heldWindow == win) {
                const QPointF at = m->scenePosition();
                if (!m_gesturing && (at - m_heldScene).manhattanLength() >= 12) {
                    m_gesturing = true;
                    QMetaObject::invokeMethod(win, "gestureStarted", Q_ARG(double, m_heldScene.x()), Q_ARG(double, m_heldScene.y()));
                }
                if (m_gesturing) QMetaObject::invokeMethod(win, "gestureMoved", Q_ARG(double, at.x()), Q_ARG(double, at.y()));
                return true;
            }
            if (m->buttons() == Qt::NoButton && overlayScrollbars())
                revealScrollbar(win, m->scenePosition());
            break;
        }
        case QEvent::WindowDeactivate:
            if (m_held && m_heldWindow == win) endGesture(false);
            closeMenus(win);
            break;
        // A drag over a browser window (from a page, or another app): the
        // window reveals a hidden tab bar to drop on (BrowserWindow.qml) if
        // the tab bar can take what is dragged (TabStrip.qml: URLs, text).
        // Pointer moves of pages that capture the mouse (games) are mouse
        // events, never drags; a page's own drag of custom data (e.g. game
        // pieces) is not shown the tab bar.
        case QEvent::DragEnter: {
            const QMimeData *data = static_cast<QDragEnterEvent *>(e)->mimeData();
            const bool usable = data && (!data->urls().isEmpty() || !data->text().trimmed().isEmpty());
            if (usable && win->metaObject()->indexOfMethod("dragEntered()") >= 0)
                QMetaObject::invokeMethod(win, "dragEntered", Qt::QueuedConnection);
            break;
        }
        case QEvent::DragLeave:
        case QEvent::Drop:
            if (win->metaObject()->indexOfMethod("dragLeft()") >= 0)
                QMetaObject::invokeMethod(win, "dragLeft", Qt::QueuedConnection);
            break;
        default:
            break;
        }
        return false;
    }
private:
    // Mouse gestures. A page acts on a button as soon as it is pressed (Chromium
    // even opens its menu then), before anyone can tell a click from a gesture.
    // So a press of the window's "gestureButton" on a tab's page is held back.
    // If the pointer travels, it is a gesture: the page never hears of it, and
    // the window is told. If not, the release replays the click for the page.
    // Shift, or a menu being open, leaves the press to do what it always does.
    bool holdForGesture(QQuickWindow *win, QMouseEvent *m)
    {
        const int wanted = win->property("gestureButton").toInt();
        if (!wanted || int(m->button()) != wanted || m->buttons() != m->button()) return false;
        if (m->modifiers() & Qt::ShiftModifier) return false;
        if (popupOpen(win)) return false;
        QQuickItem *view = viewAt(win, m->scenePosition(), true);
        if (!view || !view->property("kiteTabPage").toBool()) return false;
        m_held = true;
        m_gesturing = false;
        m_heldWindow = win;
        m_heldButton = m->button();
        m_heldLocal = m->position();
        m_heldScene = m->scenePosition();
        m_heldGlobal = m->globalPosition();
        m_heldModifiers = m->modifiers();
        m_heldDevice = m->pointingDevice();
        return true;
    }
    void endGesture(bool finished)
    {
        const bool told = m_gesturing;
        m_held = m_gesturing = false;
        if (told && m_heldWindow) QMetaObject::invokeMethod(m_heldWindow, finished ? "gestureFinished" : "gestureCancelled");
    }
    void replayClick()
    {
        m_held = false;
        if (!m_heldWindow) return;
        QMouseEvent press(QEvent::MouseButtonPress, m_heldLocal, m_heldScene, m_heldGlobal, m_heldButton, m_heldButton, m_heldModifiers, m_heldDevice);
        QMouseEvent release(QEvent::MouseButtonRelease, m_heldLocal, m_heldScene, m_heldGlobal, m_heldButton, Qt::NoButton, m_heldModifiers, m_heldDevice);
        m_replaying = true;
        QCoreApplication::sendEvent(m_heldWindow, &press);
        if (m_heldWindow) QCoreApplication::sendEvent(m_heldWindow, &release);
        m_replaying = false;
    }
    static bool popupOpen(QQuickWindow *win)
    {
        for (QQuickItem *layer : win->contentItem()->childItems()) {
            if (!layer->inherits("QQuickOverlay") || !layer->isVisible()) continue;
            for (QQuickItem *item : layer->childItems()) {
                QObject *popup = item->parent();
                if (item->isVisible() && !(popup && popup->inherits("QQuickToolTip"))) return true;
            }
        }
        return false;
    }
    struct RightClick {
        QPointer<QQuickWindow> window;
        QPointF local, scene, global;
        Qt::KeyboardModifiers modifiers;
        const QPointingDevice *device = nullptr;
        QElapsedTimer when;
    } m_lastRight;
    bool m_replaying = false;
    bool m_held = false;
    bool m_gesturing = false;
    QPointer<QQuickWindow> m_heldWindow;
    Qt::MouseButton m_heldButton = Qt::NoButton;
    Qt::MouseButton m_swallowRelease = Qt::NoButton;
    QPointF m_heldLocal, m_heldScene, m_heldGlobal;
    Qt::KeyboardModifiers m_heldModifiers;
    const QPointingDevice *m_heldDevice = nullptr;

    bool m_rescaling = false;
    // Is a page (WebEngineView) the topmost item under this point?
    static bool overWebView(QQuickWindow *win, QPointF scenePos) { return viewAt(win, scenePos); }
    // (`pagesOfKweb`: also a page shown by kweb, Kite's own engine: for mouse gestures.
    // What makes up for something of QtWebEngine's asks without.)
    static QQuickItem *viewAt(QQuickWindow *win, QPointF scenePos, bool pagesOfKweb = false)
    {
        QQuickItem *it = win->contentItem()->parentItem() ? win->contentItem()->parentItem() : win->contentItem();
        while (it) {
            if (it->inherits("QQuickWebEngineView") || (pagesOfKweb && it->inherits("KwebView"))) return it;
            it = childUnder(it, scenePos);
        }
        return nullptr;
    }
    // What is below counts where an item has nothing: the popups' layer, which covers
    // the window while anything shows in it (even a tooltip elsewhere), and an item
    // that neither draws nor takes the mouse, as the part a plugin lays over a tab's
    // page (Reader View's, which made a page under it no page to the gestures).
    static QQuickItem *childUnder(QQuickItem *item, QPointF scenePos)
    {
        QList<QQuickItem *> kids = item->childItems();
        std::stable_sort(kids.begin(), kids.end(), [](QQuickItem *a, QQuickItem *b) { return a->z() < b->z(); });
        for (auto k = kids.crbegin(); k != kids.crend(); ++k) {
            QQuickItem *child = *k;
            const QPointF p = child->mapFromScene(scenePos);
            if (!child->isVisible() || !child->contains(p)) continue;
            const bool passes = child->inherits("QQuickOverlay")
                || (!(child->flags() & QQuickItem::ItemHasContents) && child->acceptedMouseButtons() == Qt::NoButton);
            if (passes && !child->childAt(p.x(), p.y())) continue;
            return child;
        }
        return nullptr;
    }
    // Overlay page scrollbars (main.rs: Chromium's FluentOverlayScrollbar)
    // hide while idle, and Chromium doesn't bring them back when the pointer
    // comes near (it only shows them for scrolling input). So: when the
    // pointer moves near a page's right edge, the page gets a tiny wheel
    // nudge, 1/120 of a notch down and back (half a pixel each way, the
    // page ends where it was), which shows the scrollbar there.
    static bool overlayScrollbars()
    {
        static const bool on = qEnvironmentVariable("QTWEBENGINE_CHROMIUM_FLAGS").contains(QLatin1String("FluentOverlayScrollbar"));
        return on;
    }
    static QQuickItem *webViewAt(QQuickWindow *win, const QPointF &scenePos)
    {
        QQuickItem *item = win->contentItem();
        while (item) {
            if (item->inherits("QQuickWebEngineView")) return item;
            QQuickItem *child = item->childAt(item->mapFromScene(scenePos).x(), item->mapFromScene(scenePos).y());
            if (!child) return nullptr;
            item = child;
        }
        return nullptr;
    }
    void revealScrollbar(QQuickWindow *win, const QPointF &scenePos)
    {
        constexpr qreal zone = 32;      // px from the page's right edge
        constexpr qint64 every = 700;   // ms between nudges (the bar shows ~1 s)
        QQuickItem *view = webViewAt(win, scenePos);
        const bool near = view && view->mapFromScene(scenePos).x() >= view->width() - zone;
        if (!near) { m_scrollbarNear = false; return; }
        if (m_scrollbarNear && m_lastNudge.isValid() && m_lastNudge.elapsed() < every) return;
        m_scrollbarNear = true;
        m_lastNudge.start();
        QPointer<QQuickWindow> w(win);
        // A complete scroll gesture (begin … end), so Chromium doesn't wait
        // for the end of a scroll that never comes (keeping the bar shown).
        auto send = [w, scenePos](int angle, Qt::ScrollPhase phase) {
            if (!w) return;
            QWheelEvent ev(scenePos, w->mapToGlobal(scenePos), QPoint(), QPoint(0, angle), Qt::NoButton, Qt::NoModifier, phase, false);
            QCoreApplication::sendEvent(w, &ev);
        };
        // After the move event is through.
        QTimer::singleShot(0, win, [send] {
            send(0, Qt::ScrollBegin);
            send(-1, Qt::ScrollUpdate);
        });
        QTimer::singleShot(30, win, [send] {
            send(1, Qt::ScrollUpdate);
            send(0, Qt::ScrollEnd);
        });
    }
    bool m_scrollbarNear = false;
    QElapsedTimer m_lastNudge;
    // Menus are shown in the window's popup overlay; their items' QObject
    // parent is the QQuickMenu. (Dialogs stay open.)
    static void closeMenus(QQuickWindow *win)
    {
        for (QQuickItem *layer : win->contentItem()->childItems()) {
            if (!layer->inherits("QQuickOverlay")) continue;
            for (QQuickItem *item : layer->childItems()) {
                QObject *popup = item->parent();
                if (popup && popup->inherits("QQuickMenu") && popup->property("opened").toBool())
                    QMetaObject::invokeMethod(popup, "close");
            }
        }
    }
    bool m_altAlone = false;
};

// Store a page's favicon in Kite's icon cache (for the speed dial). The
// image comes from QtWebEngine's own "favicon" image provider, which
// already holds the icon the page loaded, so the site isn't contacted again.
// Qt's favicon image provider answers a request from the first web view
// showing that icon. An unloaded (discarded) view still shows its icon but
// has no page behind it, and reading the icon from it crashes. Kite takes
// unloaded views out of the provider's list and puts them back once they
// are loaded again. FaviconProviderHelper is private to QtWebEngineQuick;
// these members are exported.
class QQuickWebEngineView : public QQuickItem {};
class FaviconProviderHelper : public QObject {
public:
    static FaviconProviderHelper *instance();
    void attach(QPointer<QQuickWebEngineView> view);
    void detach(QPointer<QQuickWebEngineView> view);
};

// Views Kite took out of the provider's list (unloaded tabs), to leave them out.
static QList<QPointer<QQuickWebEngineView>> g_faviconOut;

static void collectViews(QQuickItem *in, QList<QQuickItem *> &out)
{
    for (QQuickItem *c : in->childItems()) {
        if (c->inherits("QQuickWebEngineView")) out.append(c);
        collectViews(c, out);
    }
}

static QQuickItem *findItem(QQuickItem *in, const QString &name)
{
    for (QQuickItem *c : in->childItems()) {
        if (c->objectName() == name) return c;
        if (QQuickItem *f = findItem(c, name)) return f;
    }
    return nullptr;
}

extern "C" void kite_cpp_replay_context_click()
{
    // (Not from inside the page's message being handled.)
    if (g_inputFilter) QTimer::singleShot(0, g_inputFilter, [] { if (g_inputFilter) g_inputFilter->replayContextClick(); });
}

// ---- pages opened by pages ---------------------------------------------------------
// A page that another page opened (window.open) is at first drawn by an item its
// opener's view made, with a helper (the "widget delegate") that keeps a pointer to
// that opener's view: at every mouse, touch or hover event it asks it whether a press
// may take the focus. The item moves into the new tab's view; the helper's pointer
// doesn't. Once the opener's tab is closed the pointer is null, and the next movement
// of the pointer over the opened page crashes
// (WebEngineQuickWidgetDelegate::ActiveFocusOnPress, QtWebEngine 6.11 and 6.140).
//
// Kite gives such an item a helper of its own, which asks the view the item is in.
// The interface is private to QtWebEngine: it is declared here as in its
// render_widget_host_view_qt_delegate_item.h, and used only with the versions that
// header was read for (kite_cpp_adopted_view). The members called are exported.
namespace QtWebEngineCore {
class WebContentsAdapterClient;
class WidgetDelegate {
public:
    virtual ~WidgetDelegate() = default;
    virtual void InitAsPopup(const QRect &screenRect) = 0;
    virtual void SetInputMethodEnabled(bool) { }
    virtual void SetInputMethodHints(Qt::InputMethodHints) { }
    virtual void SetClearColor(const QColor &) { }
    virtual bool ActiveFocusOnPress() = 0;
    virtual void MoveWindow(const QPoint &) { }
    virtual void Bind(WebContentsAdapterClient *) = 0;
    virtual void Unbind() = 0;
    virtual void Destroy() = 0;
    virtual void Resize(int, int) { }
    virtual QWindow *Window() { return nullptr; }
    virtual void SetCursor(const QCursor &) { }
    virtual void unhandledWheelEvent(QWheelEvent *) { }
};
// (A QQuickItem first of all, which is all that's used of it.)
class RenderWidgetHostViewQtDelegateItem : public QQuickItem {
public:
    void setWidgetDelegate(WidgetDelegate *delegate);
};
}
// (A WebContentsAdapterClient and nothing else, so a pointer to one is a pointer to it.)
class QQuickWebEngineViewPrivate {
public:
    static void bindViewAndDelegateItem(QQuickWebEngineViewPrivate *viewPrivate, QtWebEngineCore::RenderWidgetHostViewQtDelegateItem *delegateItem);
};

// As QtWebEngineQuick's own, but for the view asked: the one the item is in now.
class KiteWidgetDelegate : public QtWebEngineCore::WidgetDelegate {
public:
    explicit KiteWidgetDelegate(QtWebEngineCore::RenderWidgetHostViewQtDelegateItem *item) : m_item(item) {}
    ~KiteWidgetDelegate() override { if (auto *i = item()) i->setWidgetDelegate(nullptr); }
    void InitAsPopup(const QRect &screenRect) override { if (auto *i = item()) i->setPosition(screenRect.topLeft()); }
    void Bind(QtWebEngineCore::WebContentsAdapterClient *client) override
    {
        QQuickWebEngineViewPrivate::bindViewAndDelegateItem(reinterpret_cast<QQuickWebEngineViewPrivate *>(client), item());
    }
    void Unbind() override { QQuickWebEngineViewPrivate::bindViewAndDelegateItem(nullptr, item()); }
    void Destroy() override { delete this; }
    bool ActiveFocusOnPress() override
    {
        QQuickItem *view = m_item ? m_item->parentItem() : nullptr;
        return view && (view->property("activeFocusOnPress").toBool() || view->hasActiveFocus());
    }

private:
    QtWebEngineCore::RenderWidgetHostViewQtDelegateItem *item() const { return static_cast<QtWebEngineCore::RenderWidgetHostViewQtDelegateItem *>(m_item.data()); }
    QPointer<QQuickItem> m_item; // the engine's; it destroys this helper as it goes
};

extern "C" const char *kite_cpp_webengine_version();

// The view's item for its page gets Kite's helper; whether there was one to give it to.
static bool giveKiteWidgetDelegate(QQuickItem *view)
{
    bool given = false;
    const auto children = view->childItems();
    for (QQuickItem *c : children) {
        if (!c->inherits("QtWebEngineCore::RenderWidgetHostViewQtDelegateItem")) continue;
        given = true;
        if (c->property("_kite_widget_delegate").toBool()) continue;
        c->setProperty("_kite_widget_delegate", true);
        auto *item = static_cast<QtWebEngineCore::RenderWidgetHostViewQtDelegateItem *>(c);
        // (The engine's helper is let go of, not destroyed: there's no reaching it. A few bytes.)
        item->setWidgetDelegate(nullptr);
        item->setWidgetDelegate(new KiteWidgetDelegate(item));
    }
    return given;
}

// A view (by objectName) was just given the page another page opened.
extern "C" void kite_cpp_adopted_view(const char *viewName)
{
    // QtWebEngine 6.11 and 6.140 have the interface declared above (and the fault).
    static const bool known = [] {
        const QVersionNumber v = QVersionNumber::fromString(QString::fromLatin1(kite_cpp_webengine_version()));
        return v.majorVersion() == 6 && (v.minorVersion() == 11 || v.minorVersion() == 140);
    }();
    if (!known) return;
    const QString name = QString::fromUtf8(viewName);
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        auto *q = qobject_cast<QQuickWindow *>(w);
        if (!q) continue;
        QQuickItem *view = findItem(q->contentItem(), name);
        if (!view || !view->inherits("QQuickWebEngineView")) continue;
        if (giveKiteWidgetDelegate(view)) return;
        // The item comes into the view a moment after the page was handed over: at the
        // view's next change of children, and not from inside the engine's own moving of it.
        auto *once = new QObject(view);
        QObject::connect(view, &QQuickItem::childrenChanged, once, [view, once] {
            QMetaObject::invokeMethod(once, [view, once] {
                if (giveKiteWidgetDelegate(view)) once->deleteLater();
            }, Qt::QueuedConnection);
        });
        return;
    }
}

extern "C" void kite_cpp_favicon_track(const char *viewName, bool track)
{
    const QString name = QString::fromUtf8(viewName);
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        auto *q = qobject_cast<QQuickWindow *>(w);
        if (!q) continue;
        QQuickItem *item = findItem(q->contentItem(), name);
        if (!item || !item->inherits("QQuickWebEngineView")) continue;
        QPointer<QQuickWebEngineView> view(static_cast<QQuickWebEngineView *>(item));
        g_faviconOut.removeAll(nullptr);
        if (track) {
            g_faviconOut.removeAll(view);
            FaviconProviderHelper::instance()->attach(view);
        } else {
            if (!g_faviconOut.contains(view)) g_faviconOut.append(view);
            FaviconProviderHelper::instance()->detach(view);
        }
        return;
    }
}

// Keyboard shortcuts (Settings → Shortcuts): a pressed key as a portable
// sequence ("Ctrl+Shift+T"), and a stored sequence as shown to the user.
// The returned text stays valid until the next call.
extern "C" const char *kite_cpp_key_text(int key, int modifiers)
{
    static QByteArray buf;
    const auto mods = Qt::KeyboardModifiers(modifiers) & (Qt::ControlModifier | Qt::ShiftModifier | Qt::AltModifier | Qt::MetaModifier);
    buf = QKeySequence(QKeyCombination(mods, Qt::Key(key))).toString(QKeySequence::PortableText).toUtf8();
    return buf.constData();
}

extern "C" const char *kite_cpp_key_native(const char *sequence)
{
    static QByteArray buf;
    buf = QKeySequence::fromString(QString::fromUtf8(sequence), QKeySequence::PortableText).toString(QKeySequence::NativeText).toUtf8();
    return buf.constData();
}

// The provider answers from the first view in its list showing the icon, which
// needn't be the tab asking: a view can have a page without the favicon helper
// Qt only adds when the view is made (one woken from unloading), and reading
// that one's icon crashes Kite. So while asking (the provider answers right
// away, on this thread), the asking tab's view is the only one in the list;
// the others go back afterwards, except unloaded ones. Those are taken out
// again too: Qt puts a view back in the list by itself (a crash report showed
// all of Kite's unloaded views in it), so being in g_faviconOut doesn't mean
// being out.
extern "C" void kite_cpp_save_favicon(const char *pageUrl, const char *iconUrl, const char *viewName)
{
    static const QString prefix = QStringLiteral("image://favicon/");
    const QString icon = QString::fromUtf8(iconUrl);
    if (!g_engine || !icon.startsWith(prefix)) return;
    auto *provider = dynamic_cast<QQuickAsyncImageProvider *>(g_engine->imageProvider(QStringLiteral("favicon")));
    if (!provider) return;
    const QString self = QString::fromUtf8(viewName);
    QList<QQuickItem *> views;
    for (QWindow *w : QGuiApplication::topLevelWindows())
        if (auto *q = qobject_cast<QQuickWindow *>(w)) collectViews(q->contentItem(), views);
    bool found = false;
    QList<QPointer<QQuickWebEngineView>> others;
    for (QQuickItem *v : views) {
        if (v->objectName() == self) { found = true; continue; }
        QPointer<QQuickWebEngineView> view(static_cast<QQuickWebEngineView *>(v));
        FaviconProviderHelper::instance()->detach(view);
        if (!g_faviconOut.contains(view)) others.append(view);
    }
    // (Without the asking view in a window, there's no telling which would answer.)
    QQuickImageResponse *response = found ? provider->requestImageResponse(icon.mid(prefix.size()), QSize(64, 64)) : nullptr;
    for (const auto &view : others)
        if (view) FaviconProviderHelper::instance()->attach(view);
    if (!response) return;
    const QByteArray page(pageUrl);
    // The response may finish on another thread; handle it on the GUI thread.
    QObject::connect(response, &QQuickImageResponse::finished, g_engine, [response, page] {
        QImage image;
        if (response->errorString().isEmpty()) {
            if (QQuickTextureFactory *factory = response->textureFactory()) {
                image = factory->image();
                delete factory;
            }
        }
        response->deleteLater();
        if (image.isNull()) return;
        QByteArray png;
        QBuffer buffer(&png);
        buffer.open(QIODevice::WriteOnly);
        image.save(&buffer, "PNG");
        kite_favicon_ready(page.constData(), reinterpret_cast<const unsigned char *>(png.constData()), size_t(png.size()));
    }, Qt::QueuedConnection);
}

// The icons Kite's own interface draws (image://kitefavicon/..., what WebTab
// makes of a view's image://favicon/ address): Qt's provider asked on Kite's
// terms.
//
// Saving an icon (above) isn't the only way to Qt's provider. Every icon item
// showing a tab's icon asks it too, each time it is drawn afresh (tab search,
// a tab in a new window, a change of colors), and gets the answer from the
// first view in the list whose icon has that address. A view that was unloaded
// keeps the address, has no favicon helper for good, and is put back in the list
// by Qt whenever a script is run in it: such a request, with no other tab of
// the site ahead of it in the list, read its icon and crashed Kite
// (WebContentsAdapter::icon(), 2026-11-15, from an icon's updatePolish).
//
// So the interface never asks Qt's provider itself. It asks this one, which
// takes every view Kite has unloaded out of the list again, and only then
// passes the request on, on the thread the list belongs to.
class KiteFaviconResponse : public QQuickImageResponse {
public:
    QQuickTextureFactory *textureFactory() const override { return QQuickTextureFactory::textureFactoryForImage(m_image); }
    void done(const QImage &image)
    {
        m_image = image;
        emit finished();
    }

private:
    QImage m_image;
};

// The profiles' pictures, as the profile picker shows them (profiles.cpp), for the
// Profiles menu and the command palette: image://kiteprofile/<anything>/<name>.
// What's before the name only makes the address another one, so that a picture that
// was changed isn't shown as it was (it's part of the path: an icon asks without what
// follows a "?").
QPixmap kiteProfilePicture(const QString &profile, int size, const QPalette &palette);

class KiteProfilePictureProvider : public QQuickImageProvider {
public:
    KiteProfilePictureProvider() : QQuickImageProvider(QQuickImageProvider::Pixmap) {}
    QPixmap requestPixmap(const QString &id, QSize *size, const QSize &requestedSize) override
    {
        const QString name = QUrl::fromPercentEncoding(id.section(QLatin1Char('/'), -1).toUtf8());
        const int wanted = qMax(requestedSize.width(), requestedSize.height());
        const int side = wanted > 0 ? qBound(16, wanted, 256) : 64;
        if (size) *size = QSize(side, side);
        return kiteProfilePicture(name, side, QGuiApplication::palette());
    }
};

class KiteFaviconProvider : public QQuickAsyncImageProvider {
public:
    // (Called on the interface's thread by an icon, on a loader's by an image.)
    QQuickImageResponse *requestImageResponse(const QString &id, const QSize &requestedSize) override
    {
        auto *response = new KiteFaviconResponse;
        const QPointer<KiteFaviconResponse> waiting(response);
        // Never answered before the caller has the response in hand.
        QMetaObject::invokeMethod(qApp, [id, requestedSize, waiting] { ask(id, requestedSize, waiting); }, Qt::QueuedConnection);
        return response;
    }

private:
    static void ask(const QString &id, const QSize &requestedSize, const QPointer<KiteFaviconResponse> &waiting)
    {
        if (!waiting) return;
        auto *qt = g_engine ? dynamic_cast<QQuickAsyncImageProvider *>(g_engine->imageProvider(QStringLiteral("favicon"))) : nullptr;
        if (!qt) {
            waiting->done(QImage());
            return;
        }
        g_faviconOut.removeAll(nullptr);
        for (const auto &view : std::as_const(g_faviconOut)) FaviconProviderHelper::instance()->detach(view);
        // (Qt's provider reads the list before this returns.)
        QQuickImageResponse *answer = qt->requestImageResponse(id, requestedSize);
        QObject::connect(answer, &QQuickImageResponse::finished, qApp, [answer, waiting] {
            QImage image;
            if (answer->errorString().isEmpty()) {
                if (QQuickTextureFactory *factory = answer->textureFactory()) {
                    image = factory->image();
                    delete factory;
                }
            }
            answer->deleteLater();
            if (waiting) waiting->done(image);
        }, Qt::QueuedConnection);
    }
};

// All Qt and QML output (including web page consoles, see Main.qml
// logConsole) goes to Kite's logger, filtered with RUST_LOG. Qt's default
// handler would send it to the journal whenever stderr isn't a terminal.
static void kiteMessageHandler(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    int level = 4; // debug
    switch (type) {
    case QtInfoMsg: level = 3; break;
    case QtWarningMsg: level = 2; break;
    case QtCriticalMsg:
    case QtFatalMsg: level = 1; break;
    default: break;
    }
    const QByteArray text = message.toUtf8();
    kite_log(level, context.category ? context.category : "default", text.constData());
}

// The main and private profiles: at start, or later when QtWebEngine is first needed
// (Main.qml ensureQt: in kweb mode it isn't started until then). Each once.
extern "C" void kite_cpp_hook_main_profiles()
{
    static QSet<QObject *> hooked;
    if (!g_engine || g_engine->rootObjects().isEmpty()) return;
    QObject *root = g_engine->rootObjects().first();
    const std::pair<const char *, int> which[] = {{"profile", 0}, {"privateProfile", 1}};
    for (const auto &[name, kind] : which) {
        QObject *p = root->property(name).value<QObject *>();
        if (p && !hooked.contains(p)) {
            hooked.insert(p);
            kite_install_profile_hooks(p, kind);
        }
    }
}

// Container tabs' profiles are created later (Main.qml containerProfile()):
// hook the ones not hooked yet.
extern "C" void kite_cpp_hook_container_profiles()
{
    static QSet<QObject *> hooked;
    if (!g_engine || g_engine->rootObjects().isEmpty()) return;
    const QVariantMap profiles = g_engine->rootObjects().first()->property("containerProfiles").toMap();
    for (const QVariant &v : profiles) {
        QObject *p = v.value<QObject *>();
        if (p && !hooked.contains(p)) {
            hooked.insert(p);
            kite_install_profile_hooks(p, 2);
        }
    }
}

// A container tab's profile, if one of its tabs was opened this session (Main.qml
// containerProfile()), else null.
QObject *kiteContainerProfile(const QString &id)
{
    if (!g_engine || g_engine->rootObjects().isEmpty()) return nullptr;
    const QVariantMap profiles = g_engine->rootObjects().first()->property("containerProfiles").toMap();
    return profiles.value(id).value<QObject *>();
}

// Makes a container's profile if it isn't there, and has it take up its cookies (Main.qml).
void kiteWakeContainer(const QString &id)
{
    if (g_engine && !g_engine->rootObjects().isEmpty())
        QMetaObject::invokeMethod(g_engine->rootObjects().first(), "wakeContainer", Q_ARG(QVariant, id));
}

extern "C" void kite_init_dns();

extern "C" int kite_bootstrap(int argc, char **argv, const char *version)
{
    qInstallMessageHandler(kiteMessageHandler);
    kite_register_schemes();
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE"))
        qputenv("QT_QUICK_CONTROLS_STYLE", "org.kde.desktop");
    // Chromium flags are set by main.rs (they depend on settings).
    QtWebEngineQuick::initialize();

    static int s_argc = argc;
    QApplication app(s_argc, argv);
    QApplication::setApplicationName(QStringLiteral("kite"));
    QApplication::setOrganizationName(QStringLiteral("kde"));
    QApplication::setApplicationDisplayName(QStringLiteral("Kite"));
    // Kite's own icons (crates/kite/icons/kite/, names start with "kite-", and copies
    // of Breeze ones for themes without them):
    // an icon theme in the resources used after the user's theme (it
    // inherits Breeze, the usual fallback), for QIcon lookups; Kirigami's
    // lookup (QML icons) only searches the user's theme and the fallback
    // search paths, so the 22 px icons are there too.
    QIcon::setThemeSearchPaths(QIcon::themeSearchPaths() << QStringLiteral(":/qt/qml/org/kde/kite/icons"));
    QIcon::setFallbackThemeName(QStringLiteral("kite"));
    QIcon::setFallbackSearchPaths(QIcon::fallbackSearchPaths() << QStringLiteral(":/qt/qml/org/kde/kite/icons/kite/22"));
    QApplication::setApplicationVersion(QString::fromUtf8(version));
    QApplication::setDesktopFileName(QStringLiteral("io.github.n4n0gh.kite"));
    // (An installed icon if there is one. Nothing need be installed: where the desktop
    // takes the icon from the window, that's enough for the taskbar.)
    QApplication::setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.n4n0gh.kite"), QIcon(QStringLiteral(":/qt/qml/org/kde/kite/icons/io.github.n4n0gh.kite.svg"))));
    QApplication::setQuitOnLastWindowClosed(false);

    QQmlApplicationEngine engine;
    g_engine = &engine;
    engine.addImageProvider(QStringLiteral("kitefavicon"), new KiteFaviconProvider);
    engine.addImageProvider(QStringLiteral("kiteprofile"), new KiteProfilePictureProvider);
    kite_init_dns();
    app.installEventFilter(new KiteInputFilter(&app));
    app.installEventFilter(new KiteHoverFilter(&app));
    app.installEventFilter(new KiteScaleFilter(&app));
    app.installEventFilter(new KiteImeGuard(&app));
    app.installEventFilter(new KitePopupFocus(&app));
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app,
                     [] { QCoreApplication::exit(1); }, Qt::QueuedConnection);
    // Install network hooks on each profile as soon as QML creates it.
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreated, &app, [](QObject *obj, const QUrl &) {
        if (!obj) return;
        // (None yet in kweb mode: QtWebEngine starts when first needed, Main.qml ensureQt.)
        kite_cpp_hook_main_profiles();
        QMetaObject::invokeMethod(obj, "start", Qt::QueuedConnection);
    });
    engine.loadFromModule("org.kde.kite", "Main");
    const int code = app.exec();
    g_engine = nullptr;
    return code;
}
