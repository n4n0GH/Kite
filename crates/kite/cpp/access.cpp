// kweb's pages on the desktop's accessibility bus (AT-SPI).
//
// Qt tells screen readers of Kite's own interface: it has an object on the bus that answers
// for all of it. A page has thousands of elements, and much to say of each that Qt's
// accessibility has no words for (what a heading's level is, which text a link is in …). So
// they are no accessible objects of Qt's: in the place of Qt's object stands one of Kite's,
// which answers for pages itself, says of a view that the page is in it, and hands everything
// else to Qt's.
//
// Pages are at …/accessible/web/<view>/<page>/<element>, elements as links in a text at
// …/<element>/link (what is at one path is one object to who asks, of one kind). What they answer is made in Rust
// (crates/kweb-access); here it is only put into messages.
#include "access.h"
#include "kwebview.h"

#include <QAccessible>
#include <QCoreApplication>
#include <QDBusArgument>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusMetaType>
#include <QDBusObjectPath>
#include <QDBusVariant>
#include <QDBusVirtualObject>
#include <QDataStream>
#include <QHash>
#include <QPointer>
#include <QQuickWindow>

using namespace Qt::StringLiterals;

extern "C" {
struct KiteBuf { unsigned char *ptr; size_t len; size_t cap; };
void kite_buf_free(KiteBuf b);
void kweb_access_start(void (*news)());
void kweb_access_want(int wanted);
void kweb_access_active(quint64 view, int active);
KiteBuf kweb_access_top(quint64 view);
KiteBuf kweb_access_events();
bool kweb_access_answer(quint64 view, quint64 page, quint32 id, const char *interface, const char *member, const unsigned char *arguments, size_t length, const float *place, KiteBuf *answer);
}

// ---- AT-SPI's types ----

struct AxRef { QString service; QDBusObjectPath path; }; // (so)
struct AxRelation { uint kind; QList<AxRef> to; }; // (ua(so))
struct AxRect { int x, y, width, height; }; // (iiii)
struct AxTwo { int one, two; }; // (ii)
struct AxAction { QString name, description, key; }; // (sss)
struct AxSelection { AxRef from; int start; AxRef to; int end; bool backwards; }; // ((so)i(so)ib)
struct AxRange { int start, end; QString content; QDBusVariant text; }; // (iisv)
struct AxRule { // (aiia{ss}iaiiasib)
    QList<int> states; int allStates = 0;
    QMap<QString, QString> attributes; int allAttributes = 0;
    QList<int> roles; int allRoles = 0;
    QStringList interfaces; int allInterfaces = 0;
    bool invert = false;
};
Q_DECLARE_METATYPE(AxRef)
Q_DECLARE_METATYPE(AxRelation)
Q_DECLARE_METATYPE(AxRect)
Q_DECLARE_METATYPE(AxTwo)
Q_DECLARE_METATYPE(AxAction)
Q_DECLARE_METATYPE(AxSelection)
Q_DECLARE_METATYPE(AxRange)
Q_DECLARE_METATYPE(AxRule)

#define AX_STRUCT(Type, write, read) \
    QDBusArgument &operator<<(QDBusArgument &a, const Type &v) { a.beginStructure(); a << write; a.endStructure(); return a; } \
    const QDBusArgument &operator>>(const QDBusArgument &a, Type &v) { a.beginStructure(); a >> read; a.endStructure(); return a; }
AX_STRUCT(AxRef, v.service << v.path, v.service >> v.path)
AX_STRUCT(AxRelation, v.kind << v.to, v.kind >> v.to)
AX_STRUCT(AxRect, v.x << v.y << v.width << v.height, v.x >> v.y >> v.width >> v.height)
AX_STRUCT(AxTwo, v.one << v.two, v.one >> v.two)
AX_STRUCT(AxAction, v.name << v.description << v.key, v.name >> v.description >> v.key)
AX_STRUCT(AxSelection, v.from << v.start << v.to << v.end << v.backwards, v.from >> v.start >> v.to >> v.end >> v.backwards)
AX_STRUCT(AxRange, v.start << v.end << v.content << v.text, v.start >> v.end >> v.content >> v.text)
AX_STRUCT(AxRule,
          v.states << v.allStates << v.attributes << v.allAttributes << v.roles << v.allRoles << v.interfaces << v.allInterfaces << v.invert,
          v.states >> v.allStates >> v.attributes >> v.allAttributes >> v.roles >> v.allRoles >> v.interfaces >> v.allInterfaces >> v.invert)
#undef AX_STRUCT

namespace {

const auto ACCESSIBLE = "/org/a11y/atspi/accessible"_L1;
const auto WEB = "/org/a11y/atspi/accessible/web/"_L1;
const auto PROPERTIES = "org.freedesktop.DBus.Properties"_L1;
const auto INTERFACE = "org.a11y.atspi.Accessible"_L1;

QHash<quint64, KwebView *> g_views;

QByteArray taken(KiteBuf buf)
{
    const QByteArray bytes(reinterpret_cast<const char *>(buf.ptr), qsizetype(buf.len));
    kite_buf_free(buf);
    return bytes;
}

// The path Qt has for a view.
QString pathOf(KwebView *view)
{
    QAccessibleInterface *interface = view ? QAccessible::queryAccessibleInterface(view) : nullptr;
    if (!interface) return u"/org/a11y/atspi/null"_s;
    return ACCESSIBLE + u'/' + QString::number(QAccessible::uniqueId(interface));
}

// Reads what Rust has packed, for one view, and makes values for the bus of it.
class Unpacker
{
public:
    Unpacker(const QByteArray &packed, const QString &service, quint64 view = 0) : m_in(packed), m_service(service), m_view(view) { }

    bool atEnd() const { return m_in.atEnd() || m_in.status() != QDataStream::Ok; }
    void setView(quint64 view) { m_view = view; }
    template<typename T> T number() { T value {}; m_in >> value; return value; }
    QString text() { QByteArray bytes; m_in >> bytes; return QString::fromUtf8(bytes); }

    QString path()
    {
        switch (number<quint8>()) {
        case 0: return u"/org/a11y/atspi/null"_s;
        case 1: return u"/org/a11y/atspi/accessible/root"_s;
        case 2: return pathOf(g_views.value(m_view));
        case 3: return element();
        case 4: return element() + "/link"_L1;
        default:
            m_in.setStatus(QDataStream::ReadCorruptData);
            return u"/org/a11y/atspi/null"_s;
        }
    }
    AxRef reference()
    {
        const QString at = path();
        return { at.endsWith("/null"_L1) ? QString() : m_service, QDBusObjectPath(at) };
    }

    QVariant value()
    {
        switch (number<quint8>()) {
        case 1: return QVariant::fromValue(short(number<qint16>()));
        case 2: return int(number<qint32>());
        case 3: return uint(number<quint32>());
        case 4: return number<quint8>() != 0;
        case 5: return number<double>();
        case 6: return text();
        case 7: return QVariant::fromValue(reference());
        case 8: return QVariant::fromValue(list<AxRef>([this] { return reference(); }));
        case 9: return QVariant::fromValue(list<uint>([this] { return uint(number<quint32>()); }));
        case 10: return QVariant::fromValue(list<int>([this] { return int(number<qint32>()); }));
        case 11: return QStringList(list<QString>([this] { return text(); }));
        case 12: {
            QMap<QString, QString> pairs;
            for (quint32 left = number<quint32>(); left > 0 && !atEnd(); --left) {
                const QString name = text();
                pairs.insert(name, text());
            }
            return QVariant::fromValue(pairs);
        }
        case 13:
            return QVariant::fromValue(list<AxRelation>([this] {
                const uint kind = number<quint32>();
                return AxRelation { kind, list<AxRef>([this] { return reference(); }) };
            }));
        case 14: {
            const int x = number<qint32>(), y = number<qint32>(), width = number<qint32>(), height = number<qint32>();
            return QVariant::fromValue(AxRect { x, y, width, height });
        }
        case 15: {
            const int one = number<qint32>(), two = number<qint32>();
            return QVariant::fromValue(AxTwo { one, two });
        }
        case 16:
            return QVariant::fromValue(list<AxAction>([this] {
                const QString name = text(), description = text();
                return AxAction { name, description, text() };
            }));
        case 17:
            return QVariant::fromValue(list<AxSelection>([this] {
                AxSelection selection;
                selection.from = reference();
                selection.start = number<qint32>();
                selection.to = reference();
                selection.end = number<qint32>();
                selection.backwards = number<quint8>() != 0;
                return selection;
            }));
        case 18:
            return QVariant::fromValue(list<AxRange>([this] {
                AxRange range;
                range.start = number<qint32>();
                range.end = number<qint32>();
                range.content = text();
                range.text = QDBusVariant(text());
                return range;
            }));
        case 19: return QVariant::fromValue(QDBusVariant(value()));
        case 20: {
            QVariantMap map;
            for (quint32 left = number<quint32>(); left > 0 && !atEnd(); --left) {
                const QString name = text();
                map.insert(name, value());
            }
            return map;
        }
        default:
            m_in.setStatus(QDataStream::ReadCorruptData);
            return {};
        }
    }

private:
    QString element()
    {
        const quint64 page = number<quint64>();
        const quint32 id = number<quint32>();
        return WEB + QString::number(m_view) + u'/' + QString::number(page) + u'/' + QString::number(id);
    }

    template<typename T, typename One> QList<T> list(One one)
    {
        QList<T> all;
        for (quint32 left = number<quint32>(); left > 0 && !atEnd(); --left) all.append(one());
        return all;
    }

    QDataStream m_in;
    QString m_service;
    quint64 m_view;
};

struct Address { quint64 view = 0; quint64 page = 0; quint32 id = 0; };

bool parse(const QString &path, Address &address)
{
    if (!path.startsWith(WEB)) return false;
    const auto parts = QStringView(path).sliced(WEB.size()).split(u'/');
    if (parts.size() != 3 && !(parts.size() == 4 && parts[3] == "link"_L1)) return false;
    bool one = false, two = false, three = false;
    address = { parts[0].toULongLong(&one), parts[1].toULongLong(&two), parts[2].toUInt(&three) };
    return one && two && three;
}

// Packs what came with a call; what is of no known type is left out, with all after it.
QByteArray packed(const QVariantList &arguments)
{
    QByteArray bytes;
    QDataStream out(&bytes, QIODevice::WriteOnly);
    const auto text = [&out](const QString &text) { out << text.toUtf8(); };
    const auto reference = [&out](const AxRef &to) {
        Address address;
        if (parse(to.path.path(), address)) out << quint8(3) << address.page << address.id;
        else out << quint8(0);
    };
    for (QVariant argument : arguments) {
        while (argument.metaType() == QMetaType::fromType<QDBusVariant>()) argument = argument.value<QDBusVariant>().variant();
        switch (argument.typeId()) {
        case QMetaType::Short: case QMetaType::UShort: case QMetaType::Int: case QMetaType::UChar:
            out << quint8(1) << qint32(argument.toInt());
            break;
        case QMetaType::UInt:
            out << quint8(2) << quint32(argument.toUInt());
            break;
        case QMetaType::Bool:
            out << quint8(3) << quint8(argument.toBool());
            break;
        case QMetaType::Double:
            out << quint8(4) << argument.toDouble();
            break;
        case QMetaType::QString:
            out << quint8(5);
            text(argument.toString());
            break;
        default: {
            if (argument.metaType() != QMetaType::fromType<QDBusArgument>()) return bytes;
            const auto structure = argument.value<QDBusArgument>();
            const QString signature = structure.currentSignature();
            if (signature == "(aiia{ss}iaiiasib)"_L1) {
                const auto rule = qdbus_cast<AxRule>(structure);
                out << quint8(6) << quint32(rule.states.size());
                for (int state : rule.states) out << qint32(state);
                out << qint32(rule.allStates) << quint32(rule.attributes.size());
                for (const auto &[name, value] : rule.attributes.asKeyValueRange()) {
                    text(name);
                    text(value);
                }
                out << qint32(rule.allAttributes) << quint32(rule.roles.size());
                for (int role : rule.roles) out << qint32(role);
                out << qint32(rule.allRoles) << quint32(rule.interfaces.size());
                for (const QString &interface : rule.interfaces) text(interface);
                out << qint32(rule.allInterfaces) << quint8(rule.invert);
            } else if (signature == "a((so)i(so)ib)"_L1) {
                const auto selections = qdbus_cast<QList<AxSelection>>(structure);
                out << quint8(7) << quint32(selections.size());
                for (const AxSelection &selection : selections) {
                    reference(selection.from);
                    out << qint32(selection.start);
                    reference(selection.to);
                    out << qint32(selection.end);
                }
            } else {
                return bytes;
            }
        }
        }
    }
    return bytes;
}

// What stands in the place of Qt's object.
class Bus : public QDBusVirtualObject
{
public:
    Bus(const QDBusConnection &bus, QDBusVirtualObject *qts) : m_bus(bus), m_qts(qts) { }

    const QDBusConnection &bus() const { return m_bus; }

    QString introspect(const QString &path) const override { return m_qts ? m_qts->introspect(path) : QString(); }

    bool handleMessage(const QDBusMessage &message, const QDBusConnection &connection) override
    {
        const QString path = message.path();
        Address address;
        if (parse(path, address)) return element(address, message, connection);
        if (KwebView *view = viewAt(path)) {
            QVariantList answer;
            if (viewsOwn(view, message, answer)) return connection.send(message.createReply(answer));
        }
        return m_qts && m_qts->handleMessage(message, connection);
    }

    void want()
    {
        if (m_wanted) return;
        m_wanted = true;
        kweb_access_want(1);
    }

    void sendEvents()
    {
        Unpacker in(taken(kweb_access_events()), m_bus.baseService());
        while (!in.atEnd()) {
            in.setView(in.number<quint64>());
            const QString path = in.path();
            const QString group = in.text(), name = in.text(), detail = in.text();
            const int one = in.number<qint32>(), two = in.number<qint32>();
            const QVariant with = in.value();
            QDBusMessage signal = QDBusMessage::createSignal(path, "org.a11y.atspi.Event."_L1 + group, name);
            signal.setArguments({ detail, one, two, QVariant::fromValue(QDBusVariant(with)), QVariantMap() });
            m_bus.send(signal);
        }
    }

private:
    KwebView *viewAt(const QString &path) const
    {
        if (g_views.isEmpty() || !path.startsWith(ACCESSIBLE)) return nullptr;
        bool isNumber = false;
        const QAccessible::Id id = QStringView(path).sliced(ACCESSIBLE.size()).mid(1).toUInt(&isNumber);
        if (!isNumber) return nullptr;
        QAccessibleInterface *interface = QAccessible::accessibleInterface(id);
        return interface ? qobject_cast<KwebView *>(interface->object()) : nullptr;
    }

    // What a view says otherwise than Qt would: that the page is in it.
    bool viewsOwn(KwebView *view, const QDBusMessage &message, QVariantList &answer)
    {
        const QString member = message.member();
        const QVariantList arguments = message.arguments();
        const bool isCount = message.interface() == PROPERTIES && member == "Get"_L1 && arguments.size() == 2
                && arguments[0].toString() == INTERFACE && arguments[1].toString() == "ChildCount"_L1;
        const bool isChild = message.interface() == INTERFACE && member == "GetChildAtIndex"_L1;
        const bool isAll = message.interface() == INTERFACE && member == "GetChildren"_L1;
        if (!isCount && !isChild && !isAll) return false;
        // (Something looks into it: only now is anything made of pages.)
        want();
        Unpacker in(taken(kweb_access_top(view->number())), m_bus.baseService(), view->number());
        const AxRef top = in.reference();
        const bool isThere = !top.service.isEmpty();
        if (isCount) {
            answer = { QVariant::fromValue(QDBusVariant(isThere ? 1 : 0)) };
        } else if (isChild) {
            const bool isFirst = !arguments.isEmpty() && arguments[0].toInt() == 0;
            answer = { QVariant::fromValue(isFirst ? top : AxRef { QString(), QDBusObjectPath(u"/org/a11y/atspi/null"_s) }) };
        } else {
            answer = { QVariant::fromValue(isThere ? QList<AxRef> { top } : QList<AxRef>()) };
        }
        return true;
    }

    bool element(const Address &address, const QDBusMessage &message, const QDBusConnection &connection)
    {
        KwebView *view = g_views.value(address.view);
        // (Introspection is Qt's to answer, with `introspect`.)
        if (!view || message.interface() == "org.freedesktop.DBus.Introspectable"_L1) return false;
        const QPointF inWindow = view->mapToScene(QPointF());
        const QPointF onScreen = view->window() ? view->mapToGlobal(QPointF()) : inWindow;
        const float place[] = { float(inWindow.x()), float(inWindow.y()), float(onScreen.x()), float(onScreen.y()), float(view->zoomFactor()) };
        const QByteArray arguments = packed(message.arguments());
        KiteBuf answer { nullptr, 0, 0 };
        if (!kweb_access_answer(address.view, address.page, address.id, message.interface().toUtf8().constData(), message.member().toUtf8().constData(),
                                reinterpret_cast<const unsigned char *>(arguments.constData()), size_t(arguments.size()), place, &answer)) {
            return connection.send(message.createErrorReply(QDBusError::UnknownObject, u"There is no such element, or it has no such thing"_s));
        }
        Unpacker in(taken(answer), m_bus.baseService(), address.view);
        QVariantList values;
        while (!in.atEnd()) values.append(in.value());
        return connection.send(message.createReply(values));
    }

    QDBusConnection m_bus;
    QPointer<QDBusVirtualObject> m_qts;
    bool m_wanted = false;
};

Bus *g_bus = nullptr;

void registerTypes()
{
    qDBusRegisterMetaType<AxRef>();
    qDBusRegisterMetaType<QList<AxRef>>();
    qDBusRegisterMetaType<AxRelation>();
    qDBusRegisterMetaType<QList<AxRelation>>();
    qDBusRegisterMetaType<AxRect>();
    qDBusRegisterMetaType<AxTwo>();
    qDBusRegisterMetaType<AxAction>();
    qDBusRegisterMetaType<QList<AxAction>>();
    qDBusRegisterMetaType<AxSelection>();
    qDBusRegisterMetaType<QList<AxSelection>>();
    qDBusRegisterMetaType<AxRange>();
    qDBusRegisterMetaType<QList<AxRange>>();
    qDBusRegisterMetaType<QMap<QString, QString>>();
    qDBusRegisterMetaType<AxRule>();
    qDBusRegisterMetaType<QList<int>>();
    qDBusRegisterMetaType<QList<uint>>();
}

void news()
{
    QMetaObject::invokeMethod(qApp, [] { if (g_bus) g_bus->sendEvents(); }, Qt::QueuedConnection);
}

// Takes the place of Qt's object, once that is there.
void takePlace()
{
    if (!QAccessible::isActive() || g_bus) return;
    // (The connection Qt's platform plugin has made for it.)
    QDBusConnection bus(u"a11y"_s);
    if (!bus.isConnected()) return;
    auto *qts = dynamic_cast<QDBusVirtualObject *>(bus.objectRegisteredAt(ACCESSIBLE));
    if (!qts) return;
    registerTypes();
    g_bus = new Bus(bus, qts);
    bus.unregisterObject(ACCESSIBLE);
    if (!bus.registerVirtualObject(ACCESSIBLE, g_bus, QDBusConnection::SubPath)) {
        qWarning("access: no place on the accessibility bus: kweb's pages can't be read by screen readers");
        bus.registerVirtualObject(ACCESSIBLE, qts, QDBusConnection::SubPath);
        delete g_bus;
        g_bus = nullptr;
        return;
    }
    kweb_access_start(news);
}

class Watcher : public QAccessible::ActivationObserver
{
public:
    void accessibilityActiveChanged(bool active) override
    {
        // (Once Qt's own is through with it.)
        if (active) QMetaObject::invokeMethod(qApp, takePlace, Qt::QueuedConnection);
    }
};

} // namespace

void KiteAccess::start()
{
    static Watcher *watcher = nullptr;
    if (watcher) return;
    watcher = new Watcher;
    QAccessible::installActivationObserver(watcher);
    QMetaObject::invokeMethod(qApp, takePlace, Qt::QueuedConnection);
}

void KiteAccess::add(KwebView *view, quint64 number)
{
    start();
    g_views.insert(number, view);
    if (view->hasActiveFocus()) kweb_access_active(number, 1);
}

void KiteAccess::remove(KwebView *view)
{
    g_views.removeIf([view](const auto &known) { return known.value() == view; });
}

void KiteAccess::setActive(KwebView *view, bool active)
{
    // (After what Qt says of the view itself: the focus goes from there into the page.)
    const quint64 number = view->number();
    if (number) QMetaObject::invokeMethod(qApp, [number, active] { kweb_access_active(number, active); }, Qt::QueuedConnection);
}
