import QtQuick
import org.kde.kite

// Plasma Integration in a browser window. The desktop sees one player for the whole
// browser, kept in kite_core::plasma; here is what this window's tabs tell it, and
// what it asks of them.
Item {
    id: root
    property var win
    property var app
    property var plugin

    function setting(key) { return !!app.pluginSetting(plugin, key) }
    property bool devicesOn: setting("kdeConnect")
    // This window's tabs the desktop has been told about: tab → {frame: its document}, by the
    // name the frame gave itself. What the desktop asks of it goes there (WebTab.runInDocument).
    property var told: ({})

    function reportsAllowed() { return setting("mediaControls") && (!win.privateMode || setting("privateWindows")) }
    function forgetAll() {
        for (const id of Object.keys(told)) Browser.plasmaForgetTab(Number(id))
        told = {}
    }
    Connections {
        target: root.win
        function onPluginMessage(tab, message) {
            if (message.plugin !== root.plugin.id) return
            if (message.m.cmd === "share") {
                const frame = JSON.stringify(String(message.m.frame))
                const id = tab.tabId
                root.share(message.m.data, error => {
                    const still = root.win.tabById(id)
                    if (still) still.runInFrames("globalThis.__kitePlasmaShare && __kitePlasmaShare.done(" + frame + ", " + JSON.stringify(error) + ")")
                })
                return
            }
            if (message.m.cmd !== "media" || !root.reportsAllowed()) return
            const state = message.m.state
            if (state) {
                state.title = state.title || tab.title
                // (Without a name and password in front of the host: anything on the
                // session bus reads this.)
                state.url = String(tab.url).replace(/^([a-z][a-z0-9+.-]*:\/\/)[^\/?#@]*@/i, "$1")
                // (Kite fetches it, for the desktop to show: kite_core::plasma::pictures.)
                if (!root.setting("mediaPictures")) state.art = ""
                root.told[tab.tabId] = Object.assign(root.told[tab.tabId] || {}, {[message.m.frame]: message.document})
            } else if (root.told[tab.tabId]) {
                delete root.told[tab.tabId][message.m.frame]
            }
            Browser.plasmaMedia(tab.tabId, String(message.m.frame), JSON.stringify(state))
        }
        function onTabClosed(tabId) {
            if (!root.told[tabId]) return
            delete root.told[tabId]
            Browser.plasmaForgetTab(tabId)
        }
    }
    Connections {
        target: Browser
        function onPlasmaCommand(json) {
            const c = JSON.parse(json)
            const tab = root.win.tabById(c.tab)
            if (!tab) return
            // Its page was put away: nothing there to control any more.
            if (tab.unloaded) {
                delete root.told[c.tab]
                Browser.plasmaForgetTab(c.tab)
            } else if (c.cmd === "raise") {
                root.win.show()
                root.win.raise()
                root.win.requestActivate()
                root.win.setCurrentIndex(root.win.indexOfTab(c.tab))
            } else {
                tab.runInDocument((root.told[c.tab] || {})[c.frame], "globalThis.__kitePlasma && __kitePlasma.command(" + JSON.stringify(c.frame) + ", " + JSON.stringify(c.cmd) + ", " + Number(c.value) + ")")
            }
        }
        function onPlasmaShared(device, url, error) {
            const to = root.sending[device + " " + url]
            if (!to) return
            delete root.sending[device + " " + url]
            root.win.toast(error ? "Couldn't send it to " + to + ": " + error : "Sent to " + to, error ? "dialog-warning" : "kdeconnect")
        }
        function onSettingChanged(key) {
            if (key === "plugins." + root.plugin.id + ".kdeConnect") root.devicesOn = root.setting("kdeConnect")
            if ((key.endsWith(".mediaControls") || key.endsWith(".privateWindows")) && key.startsWith("plugins." + root.plugin.id + ".") && !root.reportsAllowed()) root.forgetAll()
        }
    }

    // Devices come and go. (The daemon isn't asked while this is off, or started.)
    Timer {
        interval: 30000
        repeat: true
        running: root.devicesOn
        triggeredOnStart: true
        onTriggered: Browser.plasmaRefreshDevices()
    }
    // ---- sharing, with KDE's Purpose --------------------------------------------------
    // `done` gets what to tell whoever asked: "", or the name of the error.
    property var shareDialog: null
    function share(data, done) {
        if (!setting("share")) return done("NotAllowedError")
        if (shareDialog) return done("InvalidStateError")
        const component = Qt.createComponent(app.pluginUrl(plugin, "plugins/plasma-integration/ShareDialog.qml"))
        if (component.status !== Component.Ready) {
            console.warn("Sharing isn't available: " + component.errorString())
            win.toast("Sharing isn't available: KDE's Purpose isn't installed", "dialog-warning")
            return done("NotSupportedError")
        }
        // Purpose only knows addresses, and takes a title as well. Text goes as one.
        // (But not a text that is an address of another kind: what takes a share would
        // read "file:///home/…" as that file, to send or attach. The page's own address
        // was checked as one, page-share.js; its text is whatever the page wrote.)
        const words = data.text && !(/^\s*[a-z][a-z0-9+.-]*:/i.test(data.text) && !/^\s*https?:\/\//i.test(data.text)) ? data.text : ""
        const urls = (data.url ? [data.url] : []).concat(words ? [words] : [])
        const dialog = component.createObject(root, {
            transientParent: win,
            inputData: {title: data.title || data.url || data.text, urls: urls, mimeType: data.text ? "text/plain" : "*/*"},
        })
        shareDialog = dialog
        dialog.done.connect((error, message) => {
            shareDialog = null
            if (message) win.toast("Couldn't share: " + message, "dialog-warning")
            done(error)
            dialog.destroy()
        })
        dialog.show()
        dialog.requestActivate()
    }
    readonly property var shareable: /^https?:/i
    function shareItems(info) {
        if (!setting("share")) return []
        const items = []
        if (info.linkUrl && shareable.test(info.linkUrl)) items.push({title: info.linkIsImage ? "Share Image…" : "Share Link…", data: {title: info.linkText || info.linkUrl, url: info.linkUrl}})
        // (A link to an image, on an image: the entry above is that image's.)
        if (info.srcUrl && info.mediaType && !info.linkIsImage && shareable.test(info.srcUrl)) items.push({title: "Share " + {image: "Image", video: "Video", audio: "Audio"}[info.mediaType] + "…", data: {url: info.srcUrl}})
        if (!info.linkUrl && !info.srcUrl && !info.selectionText && !info.editable && shareable.test(info.pageUrl)) items.push({title: "Share Page…", data: {title: win.currentTab ? win.currentTab.title : "", url: info.pageUrl}})
        return items.map(i => ({title: i.title, iconName: "document-share", run: () => root.share(i.data, () => {})}))
    }

    // For the page's context menu: what it could send, and where to.
    function contextItems(info) {
        return shareItems(info).concat(deviceItems(info))
    }
    // What this window sends to devices: device and address → the device's name.
    property var sending: ({})
    function deviceItems(info) {
        if (!setting("kdeConnect")) return []
        const devices = JSON.parse(Browser.plasmaDevices())
        Browser.plasmaRefreshDevices()
        if (devices.length === 0) return []
        const sends = []
        if (info.linkUrl) sends.push({title: info.linkUrl.startsWith("tel:") ? "Call on Device" : info.linkIsImage ? "Send Image to Device" : "Send Link to Device", url: info.linkUrl})
        if (info.srcUrl && info.mediaType && !info.linkIsImage) sends.push({title: "Send " + {image: "Image", video: "Video", audio: "Audio"}[info.mediaType] + " to Device", url: info.srcUrl})
        if (!info.linkUrl && !info.srcUrl && !info.selectionText && !info.editable) sends.push({title: "Send Page to Device", url: info.pageUrl})
        return sends.filter(s => Browser.plasmaCanSend(s.url)).map(s => ({
            title: s.title,
            iconName: "kdeconnect",
            children: devices.map(d => ({title: d.name, iconName: d.icon, run: () => {
                root.sending[d.id + " " + s.url] = d.name
                Browser.plasmaShare(d.id, s.url)
            }})),
        }))
    }
    Component.onDestruction: forgetAll()
}
