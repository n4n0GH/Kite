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

#include <QElapsedTimer>
#include <QHash>
#include <QJsonObject>
#include <QImage>
#include <QPointer>
#include <QJSValue>
#include <QQuickItem>
#include <QSet>
#include <QSizeF>
#include <QTimer>
#include <QUrl>
#include <QtQml/qqmlregistration.h>
#include <functional>

struct KwebHandle;

class KwebView : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    // Setting it loads the address.
    Q_PROPERTY(QUrl url READ url WRITE setUrl NOTIFY urlChanged)
    Q_PROPERTY(QString title READ title NOTIFY titleChanged)
    // True from when a page is asked for (a link followed, an address loaded), not only
    // once its server has answered.
    Q_PROPERTY(bool loading READ loading NOTIFY loadingChanged)
    // Where the page is going while its server has not answered yet; empty otherwise.
    Q_PROPERTY(QUrl navigatingUrl READ navigatingUrl NOTIFY navigatingUrlChanged)
    // kweb doesn't say how far a load is, only its stages: 5 while its server
    // hasn't answered, 10, 60, then 100.
    Q_PROPERTY(int loadProgress READ loadProgress NOTIFY loadProgressChanged)
    Q_PROPERTY(bool canGoBack READ canGoBack NOTIFY canGoBackChanged)
    // The page is being told where the user is, or waits for that.
    Q_PROPERTY(bool locating READ locating NOTIFY locatingChanged)
    // Something in the page would have played of itself and may not ("web.autoplay").
    Q_PROPERTY(bool autoplayBlocked READ autoplayBlocked NOTIFY autoplayBlockedChanged)
    // What the page has open: "camera", "microphone", "both", "" for none.
    Q_PROPERTY(QString capturing READ capturing NOTIFY capturingChanged)
    Q_PROPERTY(bool canGoForward READ canGoForward NOTIFY canGoForwardChanged)
    Q_PROPERTY(qreal zoomFactor READ zoomFactor WRITE setZoomFactor NOTIFY zoomFactorChanged)
    // The page's icon as a data: address, or empty.
    Q_PROPERTY(QUrl icon READ icon NOTIFY iconChanged)
    // What the page is told the user prefers (prefers-color-scheme).
    Q_PROPERTY(bool dark READ dark WRITE setDark NOTIFY darkChanged)
    // Forced dark mode for its pages (Settings → "force dark", or the site's own choice).
    Q_PROPERTY(bool forcedDark READ forcedDark WRITE setForcedDark NOTIFY forcedDarkChanged)
    // A view a page opened itself (the token of newViewRequested), to show here instead
    // of a new one. Set before the item is complete.
    Q_PROPERTY(QString adopt READ adopt WRITE setAdopt)
    Q_PROPERTY(bool crashed READ crashed NOTIFY crashedChanged)
    // The tab the page is in, which extensions are told of with its requests.
    Q_PROPERTY(int tabId READ tabId WRITE setTabId NOTIFY tabIdChanged)
    // "Mute Tab": whatever its pages do with their own players, and for the pages to come.
    Q_PROPERTY(bool audioMuted READ audioMuted WRITE setAudioMuted NOTIFY audioMutedChanged)
    Q_PROPERTY(bool asksToLeave READ asksToLeave NOTIFY asksToLeaveChanged)
    // Why, in the engine's words (what the page's thread said as it ended, and where).
    Q_PROPERTY(QString crashReason READ crashReason NOTIFY crashedChanged)
    // Whether a notch of the mouse wheel moves the page in an eased glide instead of one
    // jump, and whether a scroll that a page asks to be smooth (`scroll-behavior`,
    // `scrollTo({behavior: "smooth"})`) is ("web.smoothScrolling", as for QtWebEngine's
    // pages).
    Q_PROPERTY(bool smoothScrolling READ smoothScrolling WRITE setSmoothScrolling)
    // Browsing privately (a private window's): set before the view is made. Its pages
    // keep cookies, storage and the cache apart, in memory only.
    Q_PROPERTY(bool privateBrowsing READ privateBrowsing WRITE setPrivateBrowsing)
    // The container the view's pages belong to (a container tab's id; "" none): its own
    // cookies, storage and cache. Set before the view is made.
    Q_PROPERTY(QString container READ container WRITE setContainer)
    // For the developer tools' device sizes (WebTab.qml): a pixel ratio other than the
    // screen's (0: the screen's), so that the page is drawn with, and told of, that many
    // device pixels to one of its own; and the screen pages are told of (screen.width,
    // outerWidth, …) in place of the real one, in the page's pixels (empty: the real one).
    Q_PROPERTY(qreal pixelRatio READ pixelRatio WRITE setPixelRatio)
    Q_PROPERTY(QSizeF emulatedScreen READ emulatedScreen WRITE setEmulatedScreen)
    // The page's video in Kite's small window (smallWindowWished): {width, height (its own
    // size), paused, ended, muted, time, duration (seconds; -1: a live stream)}, empty while
    // there is none.
    Q_PROPERTY(QVariantMap videoState READ videoState NOTIFY videoStateChanged)
    // The device's user agent ("": the view's own) and whether it has a touch
    // screen: the left mouse button is then a finger (touch events, panning as a finger
    // does, a tap for a click), the pointer without it nothing, and pages are told of a
    // touch screen (navigator.maxTouchPoints, the pointer and hover media features).
    // Both are taken up by the next page the view loads: reload for the one shown.
    Q_PROPERTY(QString deviceUserAgent READ deviceUserAgent WRITE setDeviceUserAgent)
    Q_PROPERTY(bool touchScreen READ touchScreen WRITE setTouchScreen)

public:
    explicit KwebView(QQuickItem *parent = nullptr);
    ~KwebView() override;

    QUrl url() const { return m_url; }
    void setUrl(const QUrl &url);
    QString title() const { return m_title; }
    bool loading() const { return m_loading || !m_navigatingUrl.isEmpty(); }
    int loadProgress() const { return m_navigatingUrl.isEmpty() ? m_progress : 5; }
    QUrl navigatingUrl() const { return m_navigatingUrl; }
    bool canGoBack() const { return m_canGoBack; }
    // The address Back leads to, "" for none.
    Q_INVOKABLE QString pageBefore() const { return m_pageBefore; }
    bool locating() const { return m_locating; }
    bool autoplayBlocked() const { return m_autoplayBlocked; }
    QString capturing() const { return m_capturing; }
    bool canGoForward() const { return m_canGoForward; }
    qreal zoomFactor() const { return m_zoom; }
    void setZoomFactor(qreal zoom);
    // The number the engine has for the view; 0 while there is none.
    quint64 number() const;
    QUrl icon() const { return m_icon; }
    bool dark() const { return m_dark; }
    bool forcedDark() const { return m_forcedDark; }
    bool smoothScrolling() const { return m_smoothScrolling; }
    bool privateBrowsing() const { return m_private; }
    void setPrivateBrowsing(bool on) { m_private = on; }
    QString container() const { return m_container; }
    qreal pixelRatio() const { return m_pixelRatio; }
    void setPixelRatio(qreal ratio);
    QSizeF emulatedScreen() const { return m_emulatedScreen; }
    void setEmulatedScreen(const QSizeF &size);
    QString deviceUserAgent() const { return m_deviceUserAgent; }
    void setDeviceUserAgent(const QString &userAgent);
    bool touchScreen() const { return m_touchScreen; }
    void setTouchScreen(bool touch);
    void setContainer(const QString &id) { m_container = id; }
    void setSmoothScrolling(bool smooth);
    void setDark(bool dark);
    void setForcedDark(bool on);
    QString adopt() const { return m_adopt; }
    void setAdopt(const QString &token) { m_adopt = token; }
    bool crashed() const { return m_crashed; }
    QString crashReason() const { return m_crashReason; }
    int tabId() const { return m_tabId; }
    void setTabId(int tab);
    bool audioMuted() const { return m_audioMuted; }
    void setAudioMuted(bool muted);
    bool asksToLeave() const { return m_asksToLeave; }

    // How many keys and buttons the user has pressed in the page, and touched it: to tell
    // whether anything happened there since something was asked.
    Q_INVOKABLE int userActs() const { return m_userActs; }
    // The page wants to be asked before it is left (asksToLeave): the callback gets true once
    // it may go, after a dialog if it has one to show, or false if the user stays. A page that
    // doesn't answer is not waited for. (url, goBack and goForward ask on their own.)
    Q_INVOKABLE void askToLeave(const QJSValue &then);
    Q_INVOKABLE void goBack();
    Q_INVOKABLE void goForward();
    Q_INVOKABLE void reload() { loadAgain(false); }
    // (Also past a service worker that answers for the page.)
    Q_INVOKABLE void reloadAndBypassCache() { loadAgain(true); }
    // Stops the load there is; the page shown stays.
    Q_INVOKABLE void stop();
    // A download of this engine's (downloadRequested) that nobody takes is called off. (The
    // others go by their number, Browser.kwebDownload, so that they outlive the page:
    // KwebDownload.qml.)
    Q_INVOKABLE void cancelDownload(const QString &id);
    Q_INVOKABLE void copy();
    Q_INVOKABLE void cut();
    Q_INVOKABLE void paste();
    // Without the look it has.
    Q_INVOKABLE void pasteAsText();
    Q_INVOKABLE void undo();
    Q_INVOKABLE void redo();
    Q_INVOKABLE void exitFullScreen();
    // For the developer tools, while they are open: what the network does for this
    // view is told (networkEvent), and what an answer held can be asked for by the
    // request's number: {known, type, length, kept, text | base64}.
    Q_INVOKABLE void watchNetwork(bool watch);
    Q_INVOKABLE QVariantMap networkContent(const QString &id);
    // As WebEngineView's: (code), (code, callback), (code, world, callback). World 0 is
    // the page's own; any other is a world apart, of this page (see kweb::UserScript).
    Q_INVOKABLE void runJavaScript(const QString &code, const QJSValue &a = QJSValue(), const QJSValue &b = QJSValue());
    // The user's answer to permissionAsked.
    Q_INVOKABLE void answerPermission(const QString &id, bool granted);
    // What became of a notification of noticeShown: 0 it was clicked (this one of its buttons, or
    // -1), 1 it is gone, 2 it was not shown.
    Q_INVOKABLE void noticeIs(const QString &id, int what, int button = -1);
    // Closes the camera and the microphone.
    Q_INVOKABLE void stopCapturing();
    // For smallWindowWished: it is there, and how large its picture is (`scale`: the screen's
    // pixels in one of these), also each time that changes; it is closed (`pause`: and the
    // video with it), or can't be; what the user does with the video: "play", "pause",
    // "mute", "unmute", "seek" (to that second).
    Q_INVOKABLE void smallWindowSized(int width, int height, qreal scale);
    Q_INVOKABLE void smallWindowClosed(bool pause);
    Q_INVOKABLE void smallWindowRefused(const QString &why);
    Q_INVOKABLE void videoCommand(const QString &what, double to = 0);
    QVariantMap videoState() const { return m_videoState; }
    QImage videoPicture() const { return m_videoPicture; }
    // For pointerWished: the pointer is held for the page now; it isn't, or no longer; how
    // far the mouse went meanwhile, in the page's pixels.
    Q_INVOKABLE void pointerHeld();
    Q_INVOKABLE void pointerFree(const QString &why = QString());
    Q_INVOKABLE void pointerMoved(double dx, double dy);
    // The scripts of this page, which said that they wait, do so no longer (kweb::View::go_on).
    Q_INVOKABLE void goOn(const QString &document, const QStringList &except = {});
    // Whether the page whose load has just started is the engine's, for one that failed.
    Q_INVOKABLE bool comesFailed() const { return !m_failedUrl.isEmpty() && QUrl(m_failedUrl) == m_url; }
    // In one document, the page's own or a frame's, as worldMessage named it.
    Q_INVOKABLE void runInDocument(const QString &code, int world, const QString &document, const QJSValue &callback = QJSValue());
    // The documents shown, the page's own first: [{frame, parent, document, url}] (kweb::View::list_frames).
    Q_INVOKABLE void listFrames(const QJSValue &callback);
    // As runJavaScript, in the page and in its frames (those of the page's own site). The
    // callback gets the page's answer; the frames' are dropped.
    Q_INVOKABLE void runInFrames(const QString &code, int world = 0, const QJSValue &callback = QJSValue());
    // Saved logins and addresses into the fields of one document, by the engine and not by a
    // script (kweb::View::fill_fields); how many were filled goes to `callback`.
    Q_INVOKABLE void fillFields(const QString &document, const QString &fields, const QJSValue &callback = QJSValue());
    // How many pictures of the page the engine has handed over so far: the
    // developer tools' frames per second count them (KwebDevPerformance.qml). A page
    // that changes nothing hands over none.
    Q_INVOKABLE int framesShown() const { return m_framesShown; }
    // For developer tools: runs the code in the page's own world, as it stands (so a
    // page's policy against eval doesn't matter and its top-level names are in reach),
    // and gives what it evaluates to, or the error it ends with ({message, file, line,
    // column, stack}), to the function `__kwebFormat(value, error)` of another world.
    // The callback gets what that returns.
    Q_INVOKABLE void runFormatted(const QString &code, int formatWorld, const QJSValue &callback = QJSValue());
    // What became of a context menu (contextMenuRequested): "cut", "copy", "paste",
    // "pasteAsText" or "selectAll" for kweb to do, anything else when it was closed or Kite did the entry.
    Q_INVOKABLE void answerContextMenu(const QString &id, const QString &action);
    // Or this word was chosen for the misspelled one that the menu was for.
    Q_INVOKABLE void answerContextMenuWithWord(const QString &id, const QString &word);
    // What was chosen in a drop-down list (selectRequested): the options' numbers.
    // Not a list: the list stays as it was.
    Q_INVOKABLE void answerSelect(const QString &id, const QVariant &options);
    // What was picked for a colour, date or time input (pickRequested): the value as
    // the request's is written ("#rrggbb", "2026-12-09", "14:30", …; empty clears a
    // date or time). With `picked` false the picker was closed without.
    Q_INVOKABLE void answerPick(const QString &id, const QString &value, bool picked);
    // The files picked for a file input (fileDialogRequested): a list of paths. Not a
    // list: none were.
    Q_INVOKABLE void answerFiles(const QString &id, const QVariant &paths);
    // What became of a page's dialog (dialogRequested): whether it was accepted, with the
    // text of a prompt; `noMore`: the page's further dialogs are answered no unseen.
    Q_INVOKABLE void answerDialog(const QString &id, bool accepted, const QString &text, bool noMore);
    // The page as a PDF in this file, then pdfPrintingFinished. `settings` is the paper, in CSS
    // pixels: {width, height, margins: [top, right, bottom, left], margins_chosen, free_size,
    // backgrounds} (kweb_print::Settings); `asked` the page's own question (dialogRequested
    // with the kind "print"), which this answers, or nothing.
    Q_INVOKABLE void printToPdf(const QString &path, const QVariantMap &settings, const QString &asked = QString());
    // The name and password for a server that asks (signInRequested); `given` false: none.
    Q_INVOKABLE void answerSignIn(const QString &id, bool given, const QString &name, const QString &password);
    // Whether the user lets the page read the clipboard (clipboardReadRequested).
    Q_INVOKABLE void answerClipboardRead(const QString &id, bool allowed);
    // Closes a view a page opened (newViewRequested) that isn't going to be shown.
    Q_INVOKABLE void refuse(const QString &token);
    // Whether kweb may show pages in this profile.
    Q_INVOKABLE static bool available();

Q_SIGNALS:
    void urlChanged();
    void titleChanged();
    void loadingChanged();
    void navigatingUrlChanged();
    // The page went to an address for another program, which the engine did not follow.
    void externalRequested(const QString &url);
    // navigator.registerProtocolHandler (url has "%s" for the link).
    void protocolHandlerRequested(const QString &scheme, const QString &url);
    void loadProgressChanged();
    void canGoBackChanged();
    void canGoForwardChanged();
    void zoomFactorChanged();
    void iconChanged();
    void darkChanged();
    void forcedDarkChanged();
    void crashedChanged();
    // The page's content is gone with a crash: `crashed` follows, unless the browser is on
    // its way to another page.
    void contentLost();
    void tabIdChanged();
    void audioMutedChanged();
    // The page asks for something that is the user's to give ("wakeLock").
    void permissionAsked(const QString &id, const QString &what);
    // The page that asked is gone: nobody waits for the answer.
    void permissionWithdrawn(const QString &id);
    void screenOnChanged(bool on);
    // The page would play protected video if there were Widevine (`origin`: who asked, the
    // page or a frame it lets have it). Comes for each time it asks.
    void lacksWidevine(const QString &origin);
    // The page would turn speech into text, for which these models have to be downloaded: the
    // user is to be asked (Browser.allowSpeechModels, refuseSpeechModels). Then: nobody waits
    // for the answer any more.
    void speechModelsWanted(const QString &id, const QStringList &models);
    void speechModelsNotWanted(const QString &id);
    void locatingChanged();
    void autoplayBlockedChanged();
    void capturingChanged();
    // The page was let know where the user is, and the system can't say: 1 its location
    // service refused Kite, 2 there is none.
    void noPlace(int why);
    // The page shows a notification (`icon`: a file, "" for none; `buttons`: what stands on
    // them, pressing one is a click), and takes one away.
    void noticeShown(const QString &id, const QString &origin, const QString &title, const QString &body, const QString &icon, bool stays, const QStringList &buttons);
    void noticeClosed(const QString &id);
    // One was clicked, and the page has nothing against coming to the front.
    void broughtUp();
    // kweb's engine has ended by a fault: no page of its does anything any more.
    void engineEnded(const QString &reason);
    void pointerWished(bool hold, bool unadjusted);
    // A video of the page, so large, for a small window above the others (picture-in-picture),
    // drawn there by KwebVideo; the one there is shows it from now on. Answered with
    // smallWindowSized or smallWindowRefused. Then: it is to close.
    void smallWindowWished(int width, int height);
    void smallWindowOver();
    void videoStateChanged();
    void videoPictureChanged();
    void asksToLeaveChanged();
    void loadStarted(const QUrl &url);
    // (`failed`: what it ended with is the engine's page for a load that failed; loadFailed follows.)
    void loadFinished(const QUrl &url, bool failed);
    void linkHovered(const QUrl &hoveredUrl);
    // The page's tooltip (the title of what is under the pointer), empty for none.
    void tooltipChanged(const QString &text);
    // Addresses (links, files) were dropped on a page that takes no drops, from another
    // program or another tab: browsers open them in the page's place.
    void dropOpenRequested(const QStringList &urls);
    // The page opened another page: make a KwebView with `adopt: token`, or refuse(token).
    // `userLink`: the user opened a link in a new view (a middle click or a Ctrl+click on
    // it), which goes in a tab behind this one unless `inFront` (Shift was held) or the
    // settings say otherwise; `newWindow`: in a new window (a Shift+click).
    void newViewRequested(const QString &token, bool userLink, bool inFront, bool newWindow);
    void windowCloseRequested();
    // A page saves a file: {id, url, name, mime, total (-1: not known)}. It goes on to a
    // file of its own until Browser.kwebDownload names the place for it, or cancelDownload.
    void downloadRequested(const QVariantMap &download);
    // A right click: {id, x, y (in the item), link, image, editable, selection, misspelled
    // (a word typed there that is in no dictionary), suggestions (for it)}. To be answered
    // with answerContextMenu.
    void contextMenuRequested(const QVariantMap &request);
    // A drop-down list was opened: {id, x, y, width, height (the element, in the item),
    // multiple, rows: [{label, option (-1: a group's heading), disabled, selected,
    // grouped}]}. To be answered with answerSelect.
    void selectRequested(const QVariantMap &request);
    // A colour, date or time input wants its picker: {id, kind ("color", "date",
    // "time", "datetime-local", "month", "week"), value, min, max (as the HTML standard
    // writes them, empty for none), step (seconds, 0: any), x, y, width, height (the
    // input, in the item)}. To be answered with answerPick.
    void pickRequested(const QVariantMap &request);
    // A file input wants files: {id, multiple, accept: [".png", …] (empty: any)}. To be
    // answered with answerFiles.
    void fileDialogRequested(const QVariantMap &request);
    // The page asks to read the clipboard (navigator.clipboard.readText, after the user
    // did something). To be answered with answerClipboardRead.
    void clipboardReadRequested(const QString &id);
    // The page shows a message or asks something (alert, confirm, prompt) and stands still
    // until it is answered with answerDialog: {id, kind ("alert", "confirm", "prompt"),
    // origin, message, value (a prompt's text to begin with), again (it has shown one
    // before)}.
    void dialogRequested(const QVariantMap &request);
    void pdfPrintingFinished(const QString &path, bool ok);
    // A server asks for a name and a password itself (HTTP authentication), and the page
    // waits: {id, url, realm (the server's words), refused (what was given before)}. To be
    // answered with answerSignIn.
    void signInRequested(const QVariantMap &request);
    // The page took back the menu, list or dialog with this id.
    void controlClosed(const QString &id);
    void fullScreenRequested(bool on);
    // (Where: the script's address, line and column; an empty address where unknown. When:
    // milliseconds since 1970, with their fractions.)
    void consoleMessage(const QString &level, const QString &message, const QString &url, int line, int column, double time);
    // The page asked the network for something. `kind`: what for ("document", "script",
    // "image", "style", "font", "empty" for fetch and XHR, …); `main`: the page itself;
    // `blocked`: the content blocker refused it. (kweb says no more of a request: not
    // how it ended.)
    void requestStarted(const QString &url, const QString &method, const QString &kind, bool main, bool blocked);
    // A page load Kite sends elsewhere (a warning page of its own): show that instead.
    void diverted(const QString &url);
    // The page couldn't be loaded (kweb shows an error page): its address, whether the
    // server's certificate was why, and the network's words for what went wrong.
    // `waitedMs`: how long ago the page was asked for when the engine gave up (-1 if
    // not known).
    // With a certificate: its `fingerprint` (SHA-256, hex) and whether the user may go on all
    // the same (Browser.acceptKwebCertificate).
    void loadFailed(const QString &url, bool certificate, const QString &reason, int waitedMs, const QString &fingerprint, bool overridable);
    // What the network says of a request while it is watched (watchNetwork):
    // {phase: "answered" | "finished" | "failed", id, …}.
    void networkEvent(const QVariantMap &event);
    // A script in one of the page's worlds (not world 0) wrote to its console, or said
    // something with __kwebPost(level, text). The page can neither see nor forge these.
    // `top`: from the page itself, not a frame; `url`: the document it ran in.
    void worldMessage(int world, bool top, const QString &url, const QString &level, const QString &text, const QString &document);

protected:
    void componentComplete() override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;
    QSGNode *updateGpuNode(class QSGSimpleTextureNode *node);
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseDoubleClickEvent(QMouseEvent *event) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragMoveEvent(QDragMoveEvent *event) override;
    void dragLeaveEvent(QDragLeaveEvent *event) override;
    void dropEvent(QDropEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;
    void touchEvent(QTouchEvent *event) override;
    void mouseUngrabEvent() override;
    void touchUngrabEvent() override;
    void keyPressEvent(QKeyEvent *event) override;
    void keyReleaseEvent(QKeyEvent *event) override;
    void focusInEvent(QFocusEvent *event) override;
    void focusOutEvent(QFocusEvent *event) override;
    void inputMethodEvent(QInputMethodEvent *event) override;
    QVariant inputMethodQuery(Qt::InputMethodQuery query) const override;

private Q_SLOTS:
    // Takes what the engine has for this view. Queued by notify.
    void pump();

private:
    void start();
    void resizeView();
    void tellScreen();
    void tellPlaceIfMoved();
    QPointF m_toldPlace{-1, -1};
    qreal scale() const;
    void key(QKeyEvent *event, bool down);
    void wheelStep();
    void button(QMouseEvent *event, bool down);
    // The page's field that takes text, for an input method, and what that composes there.
    void setTextField(const QJsonObject &field);
    void tabOut(bool forward);
    void finishComposing();
    void typeKey(int key, const QString &text);
    QString m_fieldId;
    // The page is asked whether it may be left (kweb_view_ask_to_leave): `go` once it may. A
    // newer wish takes the place of the one that waits.
    void loadAgain(bool anew);
    void mayLeave(int how, std::function<void()> go, std::function<void()> stay = {});
    void leaveAnswered(bool may);
    void load(const QUrl &url);
    bool m_audioMuted = false;
    int m_tabId = -1;
    // The view is of no more use (its painting ended): let go of, and made anew by a reload.
    bool m_gone = false;
    void letGo();
    bool m_asksToLeave = false;
    quint64 m_leaveAsk = 0;      // (The question on its way; 0: none.)
    QString m_leaveDialog;       // Its dialog, while that is up.
    QTimer m_leaveTimer;
    std::function<void()> m_leaveGo, m_leaveStay;
    Qt::InputMethodHints m_fieldHints = Qt::ImhNone;
    QRectF m_caret;
    bool m_composing = false;

    KwebHandle *m_view = nullptr;
    QUrl m_url;
    QString m_title;
    bool m_loading = false;
    // See navigatingUrl; setNavigating keeps `loading` and `loadProgress` in step.
    QUrl m_navigatingUrl;
    void setNavigating(const QUrl &to);
    // The page on its way has not told its address yet; and it has begun all the same, which
    // is told once the address is there.
    bool m_addressComes = false;
    bool m_startWaits = false;
    // An address no server is asked for (a file, an empty page) that the view was sent to, until
    // it is the one shown.
    QUrl m_sentTo;
    void loadState(const QString &state);
    int m_progress = 0;
    bool m_canGoBack = false;
    QString m_pageBefore;
    bool m_locating = false;
    bool m_autoplayBlocked = false;
    QString m_capturing;
    void setCapturing(const QString &what);
    void setAutoplayBlocked(bool on);
    void setLocating(bool on);
    // Notifications that are shown, with the files of their icons.
    QHash<QString, QString> m_notices;
    void dropNotice(const QString &id);
    bool m_canGoForward = false;
    qreal m_zoom = 1;
    QUrl m_icon;
    bool m_dark = false;
    bool m_forcedDark = false;
    bool m_crashed = false;
    QString m_crashReason;
    // A load the engine said has failed, to be told (loadFailed) when the load of the
    // page it shows instead has ended.
    QString m_failedUrl;
    // The address the browser asked for last, until its page comes; and whether the engine's
    // page for a crashed one is still to come.
    QUrl m_wanted;
    bool m_crashComes = false;
    void afterCrash();
    QString m_failedReason;
    bool m_failedCertificate = false;
    QString m_failedFingerprint;
    bool m_failedOverridable = false;
    int m_failedWaited = -1;
    // Since the page on its way was asked for (a load, a reload, a step in the history,
    // or a link or script of the page itself).
    QElapsedTimer m_askedAt;
    // The engine is loading, or showing, the page it puts in a crashed page's place
    // (Servo's own "Servo crashed!" with a backtrace): none of the view's business, the
    // tab says what happened. Until the user goes somewhere or reloads.
    bool m_crashPage = false;
    // Whether the engine has told of a page's address yet (see the "download" event).
    bool m_shownAPage = false;
    QString m_adopt;
    // The newest picture and whether the scene graph has it yet.
    QImage m_frame;
    // The page's video in the small window: how it stands, and its newest picture.
    QVariantMap m_videoState;
    QImage m_videoPicture;
    bool m_frameNew = false;
    int m_framesShown = 0;
    // When kweb paints on the graphics card for the window to draw from: the size of
    // the one drawn (none yet: empty).
    bool m_gpu = false;
    void *m_gpuImage = nullptr;   // (an EGLImage of kweb's)
    QSize m_gpuSize;
    QHash<quint64, QJSValue> m_callbacks;
    void noAnswer(const QJSValue &callback);
    QMetaObject::Connection m_onScreen, m_screenRate;
    // What of the wheel's notches the page has not been moved by yet (in its own
    // pixels), where the pointer was, and what hands it over bit by bit.
    bool m_smoothScrolling = true;
    bool m_private = false;
    QString m_container;
    qreal m_pixelRatio = 0;
    QSizeF m_emulatedScreen;
    QString m_deviceUserAgent;
    bool m_touchScreen = false;
    // (The mouse's left button held as a finger.)
    bool m_finger = false;
    // The fingers on the page, of a touch screen.
    QSet<int> m_fingers;
    // Drags (kweb's drag and drop). What a page lets be dragged is carried as a drag of
    // the desktop (startDrag): `m_dragId` names the page's drag while that lasts, for a
    // view it comes over (dragEnterEvent) to know it as a page's. `m_pressedAt`: where
    // the left button went down, which is where the picture of what is dragged is held.
    quint64 m_dragId = 0;
    QPointF m_pressedAt;
    int m_userActs = 0;
    void startDrag(const QVariantMap &request);
    // What a drop of the drag over the view would do, as the page last said.
    Qt::DropAction m_dropAnswer = Qt::IgnoreAction;
    bool m_dragFromOutside = false;
    Qt::DropAction answerFor(int action, Qt::DropActions possible) const;
    int dragMoved(const QPointF &at, int asked);
    // When a page's answer was last waited for, and how long; when a move was last told.
    QElapsedTimer m_dragWait;
    qint64 m_dragWaited = 0;
    QElapsedTimer m_dragTold;
    void tellDevice();
    bool finger(QMouseEvent *event, int phase);
    void tellHeld(Qt::KeyboardModifiers modifiers, Qt::MouseButton button = Qt::NoButton, bool down = false);
    bool m_watchNetwork = false;
    QPointF m_wheelLeft;
    QPointF m_wheelAt;
    QTimer m_wheelTimer;
    QElapsedTimer m_wheelClock;
};

// The video a page has in the small window (KwebView::smallWindowWished), as large as fits.
class KwebVideo : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(KwebView *page READ page WRITE setPage NOTIFY pageChanged)

public:
    explicit KwebVideo(QQuickItem *parent = nullptr);
    KwebView *page() const { return m_page; }
    void setPage(KwebView *page);

Q_SIGNALS:
    void pageChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;

private:
    void take();
    QPointer<KwebView> m_page;
    QImage m_picture;
    bool m_new = false;
};
