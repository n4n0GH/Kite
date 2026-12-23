import QtQuick
import QtQuick.Controls as QQC2
import QtWebEngine
import org.kde.kirigami as Kirigami
import org.kde.kite
import "contextmenu.js" as ContextMenu
import "plaintext.js" as PlainText

// Web page context menu, including extension `menus` entries.
QQC2.Menu {
    id: menu
    property var tab
    property var req: null
    property string linkUrl: ""
    property string mediaUrl: ""
    // A link to an image, on an image: one set of entries, for where the link goes.
    readonly property bool linkIsImage: ContextMenu.linkLeadsToImage(linkUrl, mediaUrl, mediaType === ContextMenuRequest.MediaTypeImage)
    readonly property string linkNoun: linkIsImage ? "Image" : "Link"
    readonly property bool linkOpenable: !!linkUrl && !!tab && ContextMenu.linkOpenable(linkUrl, tab.url)
    readonly property bool imageOpenable: !!mediaUrl && !!tab && ContextMenu.imageOpenable(mediaUrl, tab.url)
    property int mediaType: 0
    // What the media element under the pointer does now (ContextMenuRequest.MediaLoop, …).
    property int mediaFlags: 0
    property string selection: ""
    // The selected text, if it is an address without being a link on the page.
    property string selectionLink: ""
    property bool editable: false
    // A word typed there that is in no dictionary, and what it might have been.
    property string misspelled: ""
    property var suggestions: []
    property var extItems: []
    property var info: ({})

    // (Asked anew for each menu.)
    property int tick: 0
    function show(request) {
        tick++
        req = request
        linkUrl = request.linkUrl.toString()
        mediaUrl = request.mediaUrl.toString()
        mediaType = request.mediaType
        mediaFlags = request.mediaFlags || 0
        // (Set here: toggling a checkable item ends a binding to its checked.)
        loopItem.checked = (mediaFlags & ContextMenuRequest.MediaLoop) !== 0
        controlsItem.checked = (mediaFlags & ContextMenuRequest.MediaControls) !== 0
        // (Triple-clicking takes the line's end along.)
        selection = request.selectedText.trim()
        selectionLink = !linkUrl && selection ? Browser.selectionUrl(selection) : ""
        editable = request.isContentEditable
        misspelled = request.misspelledWord || ""
        suggestions = misspelled ? Array.from(request.spellCheckerSuggestions || []) : []
        const contexts = []
        if (linkUrl) contexts.push("link")
        if (mediaType === ContextMenuRequest.MediaTypeImage) contexts.push("image")
        if (mediaType === ContextMenuRequest.MediaTypeVideo) contexts.push("video")
        if (mediaType === ContextMenuRequest.MediaTypeAudio) contexts.push("audio")
        if (selection) contexts.push("selection")
        if (editable) contexts.push("editable")
        if (contexts.length === 0) contexts.push("page")
        contexts.push("all")
        info = {contexts: contexts, pageUrl: tab.url, frameUrl: tab.url, linkUrl: linkUrl || undefined, linkText: request.linkText || undefined,
                srcUrl: mediaUrl || undefined, selectionText: selection || undefined, editable: editable,
                mediaType: mediaType === ContextMenuRequest.MediaTypeImage ? "image" : mediaType === ContextMenuRequest.MediaTypeVideo ? "video" : mediaType === ContextMenuRequest.MediaTypeAudio ? "audio" : undefined}
        // (In a page kweb shows: the plugins' entries, and the extensions' if they run there.)
        const extensionsHere = !tab.shownByKweb || !!tab.app.setting("engine.kwebExtensions")
        extItems = tab.isExtensionPage ? [] : tab.window.pluginContextItems(Object.assign({linkIsImage: linkIsImage, position: {x: request.position.x, y: request.position.y}}, info)).concat(extensionsHere ? JSON.parse(Extensions.menus(JSON.stringify(Object.assign({incognito: tab.window.privateMode}, info)))) : [])
        popup()
    }

    function act(a) { tab.view.triggerWebAction(a) }
    // (kweb waits to hear what became of the menu: KwebPage.qml.)
    onClosed: if (tab && tab.shownByKweb) tab.view.contextMenuClosed()
    function saveAs(a) { tab.app.askBeforeNextDownload(); act(a) }

    // Spelling
    Instantiator {
        model: menu.suggestions
        delegate: QQC2.MenuItem {
            required property string modelData
            text: PlainText.menuText(modelData)
            font.bold: true
            onTriggered: menu.tab.view.replaceMisspelledWord(modelData)
        }
        onObjectAdded: (i, o) => menu.insertItem(i, o)
        onObjectRemoved: (i, o) => menu.removeItem(o)
    }
    QQC2.MenuItem { visible: !!menu.misspelled && menu.suggestions.length === 0; height: visible ? implicitHeight : 0; text: "No Suggestions"; enabled: false }
    // (QtWebEngine has no say in what words it knows.)
    QQC2.MenuItem {
        visible: !!menu.misspelled && menu.tab.shownByKweb; height: visible ? implicitHeight : 0
        text: PlainText.menuText("Add “" + (menu.misspelled.length > 24 ? menu.misspelled.substring(0, 24) + "…" : menu.misspelled) + "” to Dictionary")
        icon.name: "list-add"
        onTriggered: {
            const words = menu.tab.app.setting("web.spellcheckWords") || []
            if (!words.includes(menu.misspelled)) Browser.setSetting("web.spellcheckWords", JSON.stringify(words.concat([menu.misspelled])))
        }
    }
    QQC2.MenuSeparator { visible: !!menu.misspelled; height: visible ? implicitHeight : 0 }

    // Navigation (page)
    QQC2.MenuItem { visible: !menu.linkUrl && !menu.selection && !menu.mediaUrl && !menu.editable; height: visible ? implicitHeight : 0; text: "Reload"; icon.name: "view-refresh"; onTriggered: menu.tab.view.reload() }
    // (An engine's own page for a load that failed, where Kite's start-up screen is switched off.)
    QQC2.MenuItem {
        visible: !!menu.tab && menu.tab.loadError !== null && !menu.selection; height: visible ? implicitHeight : 0
        text: "Copy Error Details"; icon.name: "edit-copy"
        onTriggered: menu.tab.copyLoadError()
    }
    QQC2.MenuItem { visible: !menu.linkUrl && !menu.selection && !menu.mediaUrl && !menu.editable; height: visible ? implicitHeight : 0; text: "Back"; icon.name: "go-previous"; enabled: menu.tab && menu.tab.canGoBack; onTriggered: menu.tab.goBack() }
    QQC2.MenuItem { visible: !menu.linkUrl && !menu.selection && !menu.mediaUrl && !menu.editable; height: visible ? implicitHeight : 0; text: "Forward"; icon.name: "go-next"; enabled: menu.tab && menu.tab.view.canGoForward; onTriggered: menu.tab.view.goForward() }
    QQC2.MenuItem { visible: !menu.linkUrl && !menu.selection && !menu.mediaUrl && !menu.editable; height: visible ? implicitHeight : 0; text: "Bookmark Page"; icon.name: "bookmark-new"; onTriggered: { Browser.addBookmark(menu.tab.url, menu.tab.title, ""); menu.tab.window.toast("Bookmarked", "bookmarks") } }
    QQC2.MenuItem { visible: !menu.linkUrl && !menu.selection && !menu.mediaUrl && !menu.editable; height: visible ? implicitHeight : 0; text: "Save Page As…"; icon.name: "document-save-as"; onTriggered: menu.tab.window.savePage(true) }

    // Links
    QQC2.MenuItem { id: openLinkInTab; visible: menu.linkOpenable; height: visible ? implicitHeight : 0; text: "Open " + menu.linkNoun + " in New Tab"; icon.name: "tab-new"; onTriggered: menu.tab.window.openTab(menu.linkUrl, {background: !menu.tab.app.setting("tabs.switchToNewTabFromLink"), index: menu.tab.window.linkTabIndex(menu.tab), openerTabId: menu.tab.tabId, fromLink: true, container: menu.tab.container}) }
    // Split view: in the other pane (starting split view), shown there while
    // this pane stays the active one.
    QQC2.MenuItem { visible: menu.linkOpenable; height: visible ? implicitHeight : 0; text: "Open " + menu.linkNoun + " in New Split Tab"; icon.name: "view-split-left-right"; onTriggered: menu.tab.window.openTab(menu.linkUrl, {background: true, showInPane: true, pane: 1 - menu.tab.pane, openerTabId: menu.tab.tabId, container: menu.tab.container}) }
    // (A property: a Menu declared inside a Menu is always added to it.)
    property ContainerMenu _containerMenu: ContainerMenu {
        title: "Open " + menu.linkNoun + " in Container Tab"
        app: menu.linkOpenable && !menu.tab.window.privateMode ? menu.tab.app : null
        parentMenu: menu
        after: openLinkInTab
        onChosen: c => menu.tab.window.openTab(menu.linkUrl, {background: true, index: menu.tab.window.linkTabIndex(menu.tab), container: c})
    }
    QQC2.MenuItem { visible: menu.linkOpenable; height: visible ? implicitHeight : 0; text: "Open " + menu.linkNoun + " in New Window"; icon.name: "window-new"; onTriggered: menu.tab.app.newWindow({urls: [menu.linkUrl], privateMode: menu.tab.window.privateMode}) }
    QQC2.MenuItem { visible: menu.linkOpenable; height: visible ? implicitHeight : 0; text: "Open " + menu.linkNoun + " in Private Window"; icon.name: "view-private"; enabled: menu.tab.app.parentalSession.allows.privateWindows; onTriggered: menu.tab.app.newWindow({urls: [menu.linkUrl], privateMode: true}) }
    QQC2.MenuItem { visible: !!menu.linkUrl; height: visible ? implicitHeight : 0; text: "Bookmark " + menu.linkNoun; icon.name: "bookmark-new"; onTriggered: Browser.addBookmark(menu.linkUrl, menu.req.linkText || menu.linkUrl, "") }
    QQC2.MenuItem { visible: !!menu.linkUrl; height: visible ? implicitHeight : 0; text: "Save " + menu.linkNoun + " As…"; icon.name: "document-save"; onTriggered: menu.saveAs(WebEngineView.DownloadLinkToDisk) }
    QQC2.MenuItem { visible: !!menu.linkUrl; height: visible ? implicitHeight : 0; text: menu.linkIsImage ? "Copy Image Address" : "Copy Link"; icon.name: "edit-copy"; onTriggered: menu.act(WebEngineView.CopyLinkToClipboard) }

    // Media
    QQC2.MenuItem {
        visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo && menu.tab.app.pipAvailable; height: visible ? implicitHeight : 0
        text: menu.tab && menu.tab.inPip ? "Back from Picture-in-Picture" : "Picture-in-Picture"; icon.name: "kite-pip"
        // The video under the pointer (request position is in view pixels).
        // (kweb knows which it is, in whatever frame.)
        onTriggered: { if (menu.tab.shownByKweb) { menu.act(menu.tab.view.pictureInPictureAction); return }; const z = menu.tab.view.zoomFactor || 1; menu.tab.app.startPip(menu.tab, menu.req.position.x / z, menu.req.position.y / z) }
    }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeImage && !menu.linkIsImage && menu.imageOpenable; height: visible ? implicitHeight : 0; text: "Open Image in New Tab"; icon.name: "tab-new"; onTriggered: menu.tab.window.openTab(menu.mediaUrl, {background: true, index: menu.tab.window.linkTabIndex(menu.tab), container: menu.tab.container}) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeImage && !menu.linkIsImage && menu.imageOpenable; height: visible ? implicitHeight : 0; text: "Open Image in New Split Tab"; icon.name: "view-split-left-right"; onTriggered: menu.tab.window.openTab(menu.mediaUrl, {background: true, showInPane: true, pane: 1 - menu.tab.pane, container: menu.tab.container}) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeImage; height: visible ? implicitHeight : 0; text: "Copy Image"; icon.name: "edit-copy"; onTriggered: menu.act(WebEngineView.CopyImageToClipboard) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeImage && !menu.linkIsImage; height: visible ? implicitHeight : 0; text: "Copy Image Address"; icon.name: "edit-copy"; onTriggered: menu.act(WebEngineView.CopyImageUrlToClipboard) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeImage && !menu.linkIsImage; height: visible ? implicitHeight : 0; text: "Save Image As…"; icon.name: "document-save"; onTriggered: menu.saveAs(WebEngineView.DownloadImageToDisk) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo || menu.mediaType === ContextMenuRequest.MediaTypeAudio; height: visible ? implicitHeight : 0; text: "Save Media As…"; icon.name: "document-save"; onTriggered: menu.saveAs(WebEngineView.DownloadMediaToDisk) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo || menu.mediaType === ContextMenuRequest.MediaTypeAudio; height: visible ? implicitHeight : 0; text: "Copy Media Address"; icon.name: "edit-copy"; onTriggered: menu.act(WebEngineView.CopyMediaUrlToClipboard) }
    QQC2.MenuItem { visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo || menu.mediaType === ContextMenuRequest.MediaTypeAudio; height: visible ? implicitHeight : 0; text: "Play / Pause"; icon.name: "media-playback-start"; onTriggered: menu.act(WebEngineView.ToggleMediaPlayPause) }
    QQC2.MenuItem { id: loopItem; visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo || menu.mediaType === ContextMenuRequest.MediaTypeAudio; height: visible ? implicitHeight : 0; text: "Loop"; checkable: true; onTriggered: menu.act(WebEngineView.ToggleMediaLoop) }
    QQC2.MenuItem { id: controlsItem; visible: menu.mediaType === ContextMenuRequest.MediaTypeVideo; height: visible ? implicitHeight : 0; text: "Show Controls"; checkable: true; onTriggered: menu.act(WebEngineView.ToggleMediaControls) }

    // Selected text that is an address
    QQC2.MenuItem { visible: !!menu.selectionLink; height: visible ? implicitHeight : 0; text: "Open Link"; icon.name: "go-jump"; onTriggered: menu.tab.load(menu.selectionLink) }
    QQC2.MenuItem { visible: !!menu.selectionLink; height: visible ? implicitHeight : 0; text: "Open Link in New Tab"; icon.name: "tab-new"; onTriggered: menu.tab.window.openTab(menu.selectionLink, {background: !menu.tab.app.setting("tabs.switchToNewTabFromLink"), index: menu.tab.window.linkTabIndex(menu.tab), openerTabId: menu.tab.tabId, container: menu.tab.container}) }
    QQC2.MenuItem { visible: !!menu.selectionLink; height: visible ? implicitHeight : 0; text: "Open Link in Private Window"; icon.name: "view-private"; enabled: menu.tab.app.parentalSession.allows.privateWindows; onTriggered: menu.tab.app.newWindow({urls: [menu.selectionLink], privateMode: true}) }
    QQC2.MenuSeparator { visible: !!menu.selectionLink; height: visible ? implicitHeight : 0 }

    // Editing / selection
    QQC2.MenuItem { visible: menu.editable; height: visible ? implicitHeight : 0; text: "Undo"; icon.name: "edit-undo"; onTriggered: menu.act(WebEngineView.Undo) }
    QQC2.MenuItem { visible: menu.editable; height: visible ? implicitHeight : 0; text: "Redo"; icon.name: "edit-redo"; onTriggered: menu.act(WebEngineView.Redo) }
    QQC2.MenuItem { visible: menu.editable; height: visible ? implicitHeight : 0; text: "Cut"; icon.name: "edit-cut"; onTriggered: menu.act(WebEngineView.Cut) }
    QQC2.MenuItem { visible: menu.editable || !!menu.selection; height: visible ? implicitHeight : 0; text: "Copy"; icon.name: "edit-copy"; onTriggered: menu.act(WebEngineView.Copy) }
    QQC2.MenuItem { visible: menu.editable; height: visible ? implicitHeight : 0; text: "Paste"; icon.name: "edit-paste"; onTriggered: menu.act(WebEngineView.Paste) }
    QQC2.MenuItem { visible: menu.editable; height: visible ? implicitHeight : 0; text: "Paste as Plain Text"; onTriggered: menu.act(WebEngineView.PasteAndMatchStyle) }
    QQC2.MenuItem { visible: menu.editable || !!menu.selection; height: visible ? implicitHeight : 0; text: "Select All"; icon.name: "edit-select-all"; onTriggered: menu.act(WebEngineView.SelectAll) }
    QQC2.MenuItem {
        visible: !!menu.selection; height: visible ? implicitHeight : 0
        text: PlainText.menuText("Search " + menu.tab.app.setting("general.searchEngine") + " for “" + (menu.selection.length > 24 ? menu.selection.substring(0, 24) + "…" : menu.selection) + "”")
        icon.name: "search"
        onTriggered: menu.tab.window.openTab(Browser.searchUrl(menu.tab.app.setting("general.searchEngine"), menu.selection), {background: false, index: menu.tab.window.linkTabIndex(menu.tab), container: menu.tab.container})
    }

    // Extension items
    QQC2.MenuSeparator { visible: menu.extItems.length > 0; height: visible ? implicitHeight : 0 }
    // An entry, or a submenu with its entries. (Made here, one after the other: a component can't
    // start an object while another of its own is still being made, which a submenu filling
    // itself with submenus asks of it, and the first of them was left out.)
    function extObject(node, owner) {
        if (node.children && node.children.length > 0) {
            const sub = extSubComp.createObject(owner, {node: node})
            for (const child of node.children) {
                const o = extObject(child, sub)
                if (o instanceof QQC2.Menu) sub.addMenu(o); else sub.addItem(o)
            }
            return sub
        }
        const at = owner ? owner.contentItem : null
        return node.type === "separator" ? sepComp.createObject(at) : extItemComp.createObject(at, {node: node, ctxMenu: menu})
    }
    // (Before the last section: its separator, source, page info and Inspect Element.)
    function extInsertAt() {
        for (let k = count - 1; k >= 0; k--) if (itemAt(k) === lastSection) return k
        return count
    }
    Instantiator {
        model: menu.extItems
        delegate: QtObject {
            required property var modelData
            property QtObject item: menu.extObject(modelData, null)
        }
        onObjectAdded: (i, o) => { if (o.item instanceof QQC2.Menu) menu.insertMenu(menu.extInsertAt(), o.item); else menu.insertItem(menu.extInsertAt(), o.item) }
        onObjectRemoved: (i, o) => { if (o.item instanceof QQC2.Menu) menu.removeMenu(o.item); else menu.removeItem(o.item); o.item.destroy() }
    }
    function clickExt(node) {
        // (From a plugin, pluginContextItems: it does what it does.)
        if (node.run) node.run()
        else Extensions.menuClicked(node.ext, node.id, JSON.stringify(info), tab.tabId)
    }
    property Component extItemComp: Component {
        QQC2.MenuItem {
            property var node
            property var ctxMenu
            text: PlainText.menuText(node.title)
            enabled: node.enabled !== false
            checkable: node.type === "checkbox" || node.type === "radio"
            checked: !!node.checked
            icon.source: node.icon || ""
            icon.name: node.iconName || ""
            icon.color: node.iconName ? palette.text : "transparent"
            onTriggered: ctxMenu.clickExt(node)
        }
    }
    property Component extSubComp: Component {
        QQC2.Menu {
            property var node
            title: PlainText.menuText(node.title)
            icon.source: node.icon || ""
            icon.name: node.iconName || ""
            icon.color: node.iconName ? palette.text : "transparent"
        }
    }
    property Component sepComp: Component { QQC2.MenuSeparator {} }

    QQC2.MenuSeparator { id: lastSection }
    QQC2.MenuItem { text: "View Page Source"; icon.name: "text-html"; enabled: !!menu.tab && !menu.tab.showsSource; onTriggered: menu.tab.window.openTab("view-source:" + menu.tab.url, {background: false, index: menu.tab.window.linkTabIndex(menu.tab), container: menu.tab.container}) }
    QQC2.MenuItem { text: "View Page Info"; icon.name: "documentinfo"; enabled: !!menu.tab; onTriggered: menu.tab.app.showPageInfo(menu.tab) }
    // (Where the blocker isn't working here, nor would a rule.)
    QQC2.MenuItem {
        text: "Block Element…"
        icon.name: "edit-delete-remove"
        visible: menu.tab && menu.tab.canBlockElements(menu.tick)
        height: visible ? implicitHeight : 0
        onTriggered: menu.tab.blockElement(menu.req.position.x, menu.req.position.y)
    }
    QQC2.MenuItem { text: "Inspect Element"; icon.name: "utilities-terminal"; onTriggered: menu.tab.inspectElement(menu.req.position.x, menu.req.position.y) }
}
