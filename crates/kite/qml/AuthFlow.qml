import QtQuick
import QtQuick.Window
import QtWebEngine
import org.kde.kirigami as Kirigami

// identity.launchWebAuthFlow: shows the provider's sign-in page and is done when it goes on
// to the extension's own redirect address. One of these for each sign-in, gone after it.
Window {
    id: w
    property WebEngineProfile profile
    property var _done: null
    property var _fail: null
    property bool _silent: false
    // The host of the extension's redirect address (`redirectHost`, from the runtime).
    property string _host: ""
    width: 520; height: 640
    // (The sign-in page in it still has room to be used.)
    minimumWidth: 360; minimumHeight: 400
    title: "Sign in"
    color: Kirigami.Theme.backgroundColor

    function start(details, done, fail) {
        _done = done
        _fail = fail
        _host = details.redirectHost
        _silent = details.interactive === false
        view.active = true
        view.item.url = details.url
        if (!_silent) { visible = true; raise(); requestActivate() }
    }
    // Whether that is where the sign-in ends: the extension's host, or the address on this
    // computer that Firefox has for providers which take no other. No other extension's:
    // what comes with it (a key to the account) would be given to this one.
    function _isEnd(url) {
        const u = url.toLowerCase()
        return u.startsWith("https://" + _host + "/") || u.startsWith("http://127.0.0.1/mozoauth2/" + _host.split(".")[0])
    }
    function _end(url, error) {
        if (!_done) return
        const done = _done, fail = _fail
        _done = _fail = null
        visible = false
        if (error) fail(error)
        else done(url)
        // (Not from within the view's own signal.)
        Qt.callLater(() => { view.active = false; w.destroy() })
    }
    onClosing: _end("", "User cancelled or denied access.")

    // A sign-in without a window ends with the page that would need the user. (A moment
    // later: a page may still go on by itself.)
    Timer {
        id: needsUser
        interval: 1500
        onTriggered: w._end("", "Requires user interaction")
    }
    Loader {
        id: view
        anchors.fill: parent
        active: false
        sourceComponent: WebEngineView {
            // A local file may not read other local files (Chrome's default; Qt's is on).
            settings.localContentCanAccessFileUrls: false
            profile: w.profile
            // (Before it is asked for: nobody is there to answer.)
            onNavigationRequested: request => {
                if (!request.isMainFrame || !w._isEnd(request.url.toString())) return
                request.reject()
                w._end(request.url.toString(), "")
            }
            onUrlChanged: if (w._isEnd(url.toString())) w._end(url.toString(), "")
            onLoadingChanged: load => {
                if (load.status === WebEngineView.LoadStartedStatus) needsUser.stop()
                else if (w._silent) needsUser.restart()
            }
        }
    }
}
