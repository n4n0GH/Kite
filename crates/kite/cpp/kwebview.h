// A page shown by kweb, Kite's own web engine (crates/kweb), as a Qt Quick item.
//
// The engine runs on its own thread and paints a page into a picture. This item shows
// the newest picture, passes on what the user does (pointer, wheel, keys) and reports
// what the page does. Its properties and methods carry the names QtWebEngine's
// WebEngineView has for the same things, so the interface around a tab's page can work
// with either (qml/KwebPage.qml fills in what kweb has no answer for yet).
//
// kweb calls back from its own thread (notify); all that does is queue pump() here.
#pragma once

#include <QHash>
#include <QImage>
#include <QJSValue>
#include <QQuickItem>
#include <QUrl>
#include <QtQml/qqmlregistration.h>

struct KwebHandle;

class KwebView : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    // Setting it loads the address.
    Q_PROPERTY(QUrl url READ url WRITE setUrl NOTIFY urlChanged)
    Q_PROPERTY(QString title READ title NOTIFY titleChanged)
    Q_PROPERTY(bool loading READ loading NOTIFY loadingChanged)
    // kweb doesn't say how far a load is, only its stages: 10, 60, then 100.
    Q_PROPERTY(int loadProgress READ loadProgress NOTIFY loadProgressChanged)
    Q_PROPERTY(bool canGoBack READ canGoBack NOTIFY canGoBackChanged)
    Q_PROPERTY(bool canGoForward READ canGoForward NOTIFY canGoForwardChanged)
    Q_PROPERTY(qreal zoomFactor READ zoomFactor WRITE setZoomFactor NOTIFY zoomFactorChanged)
    // The page's icon as a data: address, or empty.
    Q_PROPERTY(QUrl icon READ icon NOTIFY iconChanged)
    // What the page is told the user prefers (prefers-color-scheme).
    Q_PROPERTY(bool dark READ dark WRITE setDark NOTIFY darkChanged)
    // A view a page opened itself (the token of newViewRequested), to show here instead
    // of a new one. Set before the item is complete.
    Q_PROPERTY(QString adopt READ adopt WRITE setAdopt)
    Q_PROPERTY(bool crashed READ crashed NOTIFY crashedChanged)

public:
    explicit KwebView(QQuickItem *parent = nullptr);
    ~KwebView() override;

    QUrl url() const { return m_url; }
    void setUrl(const QUrl &url);
    QString title() const { return m_title; }
    bool loading() const { return m_loading; }
    int loadProgress() const { return m_progress; }
    bool canGoBack() const { return m_canGoBack; }
    bool canGoForward() const { return m_canGoForward; }
    qreal zoomFactor() const { return m_zoom; }
    void setZoomFactor(qreal zoom);
    QUrl icon() const { return m_icon; }
    bool dark() const { return m_dark; }
    void setDark(bool dark);
    QString adopt() const { return m_adopt; }
    void setAdopt(const QString &token) { m_adopt = token; }
    bool crashed() const { return m_crashed; }

    Q_INVOKABLE void goBack();
    Q_INVOKABLE void goForward();
    Q_INVOKABLE void reload();
    Q_INVOKABLE void reloadAndBypassCache() { reload(); }
    // (kweb can't stop a load yet.)
    Q_INVOKABLE void stop() {}
    Q_INVOKABLE void copy();
    Q_INVOKABLE void cut();
    Q_INVOKABLE void paste();
    Q_INVOKABLE void exitFullScreen();
    // As WebEngineView's: (code), (code, callback), (code, world, callback). kweb has
    // one world, the page's own, so the world is not followed.
    Q_INVOKABLE void runJavaScript(const QString &code, const QJSValue &a = QJSValue(), const QJSValue &b = QJSValue());
    // What became of a context menu (contextMenuRequested): "cut", "copy", "paste" or
    // "selectAll" for kweb to do, anything else when it was closed or Kite did the entry.
    Q_INVOKABLE void answerContextMenu(const QString &id, const QString &action);
    // What was chosen in a drop-down list (selectRequested): the options' numbers.
    // Not a list: the list stays as it was.
    Q_INVOKABLE void answerSelect(const QString &id, const QVariant &options);
    // Closes a view a page opened (newViewRequested) that isn't going to be shown.
    Q_INVOKABLE void refuse(const QString &token);
    // Whether kweb may show pages in this profile.
    Q_INVOKABLE static bool available();

Q_SIGNALS:
    void urlChanged();
    void titleChanged();
    void loadingChanged();
    void loadProgressChanged();
    void canGoBackChanged();
    void canGoForwardChanged();
    void zoomFactorChanged();
    void iconChanged();
    void darkChanged();
    void crashedChanged();
    void loadStarted(const QUrl &url);
    void loadFinished(const QUrl &url);
    void linkHovered(const QUrl &hoveredUrl);
    // The page opened another page: make a KwebView with `adopt: token`, or refuse(token).
    void newViewRequested(const QString &token);
    void windowCloseRequested();
    // A right click: {id, x, y (in the item), link, image, editable, selection}. To be
    // answered with answerContextMenu.
    void contextMenuRequested(const QVariantMap &request);
    // A drop-down list was opened: {id, x, y, width, height (the element, in the item),
    // multiple, rows: [{label, option (-1: a group's heading), disabled, selected,
    // grouped}]}. To be answered with answerSelect.
    void selectRequested(const QVariantMap &request);
    // The page took back the menu or list with this id.
    void controlClosed(const QString &id);
    void fullScreenRequested(bool on);
    void consoleMessage(const QString &level, const QString &message);

protected:
    void componentComplete() override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseDoubleClickEvent(QMouseEvent *event) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;
    void keyReleaseEvent(QKeyEvent *event) override;
    void focusInEvent(QFocusEvent *event) override;
    void focusOutEvent(QFocusEvent *event) override;

private Q_SLOTS:
    // Takes what the engine has for this view. Queued by notify.
    void pump();

private:
    void start();
    void resizeView();
    qreal scale() const;
    void key(QKeyEvent *event, bool down);
    void button(QMouseEvent *event, bool down);

    KwebHandle *m_view = nullptr;
    QUrl m_url;
    QString m_title;
    bool m_loading = false;
    int m_progress = 0;
    bool m_canGoBack = false;
    bool m_canGoForward = false;
    qreal m_zoom = 1;
    QUrl m_icon;
    bool m_dark = false;
    bool m_crashed = false;
    QString m_adopt;
    // The newest picture and whether the scene graph has it yet.
    QImage m_frame;
    bool m_frameNew = false;
    QHash<quint64, QJSValue> m_callbacks;
};
