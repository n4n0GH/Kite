import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Dialogs as Dialogs
import QtWebEngine
import org.kde.kirigami as Kirigami
import org.kde.kite
import "postscreen.js" as Post

// A tab's page when kweb shows it (Kite's own engine: crates/kweb, cpp/kwebview.h)
// instead of QtWebEngine. WebTab makes one when the tab is to be shown by kweb and
// hands it out as the tab's `view`, so it answers to what the interface asks of a
// WebEngineView. What kweb can't do yet says so instead of failing quietly.
KwebView {
    id: page

    // The WebTab.
    required property var wt
    anchors.fill: parent
    // (What screen readers find the page in: cpp/access.cpp.)
    Accessible.role: Accessible.Pane
    Accessible.name: title
    // Pages are told what the desktop prefers (`prefers-color-scheme`), as QtWebEngine's are:
    // Qt's colour scheme, which KDE's platform theme sets from the colours chosen. A page that
    // names no colour scheme of its own stays light (2026-12-21; Servo turned its text light on
    // a white canvas). (Qt::ColorScheme::Dark is 2.)
    dark: Application.styleHints.colorScheme === 2
    // Forced dark mode, as QtWebEngine's pages have it (Settings → Appearance, or the site's
    // own choice in Site Settings; "Always force light" is a page script, for both engines).
    forcedDark: wt.siteDarkMode === 1 || (wt.siteDarkMode === 0 && wt.app.liveSettings["appearance.forceDarkMode"] === true)

    // (A tab's page, for the mouse gestures' input filter: bootstrap.cpp.)
    readonly property bool kiteTabPage: true

    // A notch of the wheel moves the page in a glide, as in QtWebEngine's pages.
    smoothScrolling: !!wt.app.liveSettings["web.smoothScrolling"]
    // A private window's page browses privately: its cookies, storage and cache apart and
    // in memory only, gone when the last private one closes (kweb, Servo's private set).
    privateBrowsing: !!wt.window.privateMode
    // A container tab's page: the container's own cookies, storage and cache.
    container: wt.container || ""

    // Where the pointer is over the page (WebTab.pointer), for the link preview to keep
    // out of its way. Passive: the page still gets every hover event.
    HoverHandler { id: pointerWatch }
    readonly property point pointer: pointerWatch.point.position
    readonly property bool pointerInside: pointerWatch.hovered

    // The page's tooltips (the title of what the pointer rests on, as browsers show it):
    // after a moment's rest, below the pointer where it was then, until the pointer moves
    // to something else or leaves, the page or a box in it scrolls, a key is pressed (as
    // Firefox: what the tooltip told of may no longer be under the pointer), or ten
    // seconds have gone. Made only while shown.
    property string tooltipWanted: ""
    property string tooltipShown: ""
    property point tooltipAt
    onTooltipChanged: text => {
        tooltipWanted = text
        tooltipShown = ""
        if (text) tooltipWait.restart(); else tooltipWait.stop()
    }
    onPointerInsideChanged: if (!pointerInside) { tooltipWait.stop(); tooltipShown = "" }
    function hideTooltip() { tooltipWait.stop(); tooltipShown = "" }
    onScrolledChanged: hideTooltip()
    onBoxScrolledChanged: hideTooltip()
    // (Seen before the engine has the key, and passed on to it.)
    Keys.onPressed: event => { hideTooltip(); event.accepted = false }
    Timer {
        id: tooltipWait
        interval: 600
        onTriggered: if (page.pointerInside && page.tooltipWanted) { page.tooltipAt = page.pointer; page.tooltipShown = page.tooltipWanted }
    }
    Loader {
        active: page.tooltipShown !== ""
        sourceComponent: PageToolTip {
            parent: page
            visible: true
            delay: 0  // (tooltipWait has waited)
            timeout: 10000
            onVisibleChanged: if (!visible) page.tooltipShown = ""
            text: page.tooltipShown
            // Below and right of the pointer, kept inside the page.
            x: Math.max(0, Math.min(page.tooltipAt.x + 4, page.width - implicitWidth))
            y: page.tooltipAt.y + 22 + implicitHeight <= page.height ? page.tooltipAt.y + 22 : Math.max(0, page.tooltipAt.y - implicitHeight - 6)
        }
    }

    // Addresses dropped on a page that takes no drops, from another program or another
    // tab (a link, a file from the file manager): opened in its place, as browsers do,
    // the first here and the rest in tabs behind. Not scripts (a dragged "javascript:"
    // bookmarklet), nor Kite's own pages or data: documents (as TabStrip's drops).
    onDropOpenRequested: urls => {
        const usable = urls.filter(u => /^(https?|file|ftp):/i.test(u))
        if (usable.length === 0) return
        page.url = usable[0]
        for (let i = 1; i < usable.length; ++i) wt.window.openTab(usable[i], {background: true})
    }

    // What unloading the tab would lose (WebTab.keepLoadedReason), by the documents of the page
    // it is in: sound and speech, which the engine says itself (view_sound.rs; also the tab's
    // sound mark), and text typed into a form and not sent (js/kweb_keep.js).
    property var sounding: ({})
    property var typedIn: ({})
    readonly property bool recentlyAudible: Object.keys(sounding).length > 0
    readonly property bool typedText: Object.keys(typedIn).length > 0
    function noted(of, document, is) {
        const next = Object.assign({}, of)
        if (is) next[document] = true
        else delete next[document]
        return next
    }
    onRecentlyAudibleChanged: {
        if (!wt || !wt.window) return
        wt.window.setTabProperty(wt.tabId, "audible", recentlyAudible)
        wt.sendUpdate({audible: recentlyAudible})
    }
    onTypedTextChanged: if (wt) wt.formDirty = typedText

    // ---- what a WebEngineView has and kweb doesn't yet ----
    // (As it was while the tab was shown by the other engine, or before it was unloaded.)
    audioMuted: wt.soundMuted
    tabId: wt.tabId
    onAudioMutedChanged: if (wt) wt.soundMuted = audioMuted
    // (QtWebEngine's, for what is fetched beside the page: null until that is started, see
    // Main.profileFor.)
    readonly property var profile: wt.window.privateMode ? wt.app.privateProfile : (wt.app.containerProfiles[wt.container] || wt.app.profile)
    readonly property var history: ({backItems: null, forwardItems: null})
    function notYet(what) { wt.window.toast("kweb can't " + what + " yet. Switch this tab to QtWebEngine for it (Ctrl+Shift+P, “engine”).", "dialog-information") }
    // The page as a frame of QtWebEngine's reads, for what asks the page's frames
    // (WebTab.runInFrames, ExtCall.documentOf). `url` is the document kweb has loaded,
    // not one it is on its way to.
    readonly property QtObject mainFrame: QtObject {
        readonly property url url: page.url
        readonly property bool isValid: true
        readonly property var children: []
        readonly property size size: Qt.size(page.width, page.height)
        function runJavaScript(code, a, b) { page.runJavaScript(code, a, b) }
    }
    // Find in page (FindBar.qml): kweb searches the page's text as it is shown and marks
    // what it found, as Chromium does (dom/findinpage.rs in servo-script); _findScript,
    // in Kite's own world, goes through the page's frames of its origin, picks the match
    // the bar is at and brings it into view. `flags` are QtWebEngine's: 1 backward, 2
    // match case. Text "" closes: the match the bar was at is left selected.
    function findText(text, flags, then) {
        const f = typeof flags === "number" ? flags : 0
        const done = typeof flags === "function" ? flags : then
        page.runJavaScript(_findScript + "(" + JSON.stringify(text || "") + ", " + !!(f & 2) + ", " + !!(f & 1) + ")", 1, json => {
            let r = {count: 0, active: 0}
            try { r = JSON.parse(json) } catch (e) {}
            if (wt.window) wt.window.findResult(r.count, r.active)
            if (typeof done === "function") done({numberOfMatches: r.count, activeMatch: r.active})
        })
    }
    readonly property string _findScript: `(function (text, matchCase, backward) {
  const st = globalThis.__kiteFind || (globalThis.__kiteFind = {query: null, matchCase: false, docs: [], counts: [], at: -1, range: null});
  const answer = (count, active) => JSON.stringify({count, active});
  const clear = () => {
    for (const d of st.docs) { try { __kwebFindClear(d); } catch (e) {} }
    st.docs = []; st.counts = [];
  };
  if (!text) {
    const r = st.range;
    clear(); st.query = null; st.at = -1; st.range = null;
    // As Chromium: the match the bar was at stays selected, and a link it is in
    // has the focus (Enter follows it).
    if (r && !r.collapsed && r.startContainer.isConnected) {
      try {
        const sel = r.startContainer.ownerDocument.defaultView.getSelection();
        sel.removeAllRanges(); sel.addRange(r);
        const p = r.startContainer.parentElement;
        const a = p && p.closest('a[href]');
        if (a) a.focus({preventScroll: true});
      } catch (e) {}
    }
    return answer(0, 0);
  }
  // The documents searched: the page's and those of its frames that are of its origin.
  const docs = [];
  const gather = d => {
    docs.push(d);
    for (const f of d.querySelectorAll('iframe, frame')) {
      let c = null;
      try { c = f.contentDocument; } catch (e) {}
      if (c && c.documentElement && !docs.includes(c)) gather(c);
    }
  };
  gather(document);
  const same = st.query === text && st.matchCase === matchCase;
  // Where to go on from: the match the bar was at, or else what is selected.
  let anchor = st.range && st.range.startContainer.isConnected ? st.range : null;
  if (!anchor && !same) {
    const sel = getSelection();
    if (sel.rangeCount && !sel.isCollapsed) anchor = sel.getRangeAt(0);
  }
  const anchorDoc = anchor ? anchor.startContainer.ownerDocument : null;
  clear();
  let total = 0, from = -1;
  st.counts = docs.map(d => {
    const [count, after] = __kwebFind(text, matchCase, d, d === anchorDoc ? anchor : null);
    if (d === anchorDoc && after >= 0) from = total + after;
    total += count;
    return count;
  });
  st.docs = docs; st.query = text; st.matchCase = matchCase;
  if (!total) { st.at = -1; st.range = null; return answer(0, 0); }
  const place = i => {
    for (let d = 0; d < docs.length; d++) {
      if (i < st.counts[d]) return [d, i];
      i -= st.counts[d];
    }
    return [0, 0];
  };
  // Marks match i as the one the bar is at (and no other), and a range of it. With
  // reveal, what the page hides until it is found (hidden="until-found", a closed
  // <details>) is shown.
  const activate = (i, reveal) => {
    const [d, k] = place(i);
    docs.forEach((doc, n) => { if (n !== d && st.counts[n]) __kwebFindActivate(-1, doc); });
    return __kwebFindActivate(k, docs[d], !!reveal);
  };
  let at;
  if (same && st.at >= 0) {
    // Next or previous, from where the bar was (the page may have changed: as near
    // as there is).
    const base = from >= 0 ? from : Math.min(st.at, total - 1);
    const on = from >= 0 && anchor && (() => {
      const r = activate(from);
      return r && r.startContainer === anchor.startContainer && r.startOffset === anchor.startOffset;
    })();
    at = backward ? base - 1 : (on || from < 0 ? base + 1 : base);
  } else if (from >= 0) {
    // Typed on, or a new search: the first match from where the bar was (or the
    // selection), the one before it going backward.
    at = backward ? from - 1 : from;
  } else {
    // The first match in view or after it, in the page's own document.
    const view = st.counts[0] ? [0, st.counts[0]] : null;
    at = 0;
    if (view) {
      let lo = 0, hi = view[1];
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        const r = __kwebFindActivate(mid, docs[0]);
        // (One in a box that hides its contents counts as being where that box is.)
        let rect = r && r.getBoundingClientRect();
        for (let e = r && r.startContainer.parentElement; e; e = e.parentElement)
          if (e.matches('[hidden], details:not([open])')) rect = e.getBoundingClientRect();
        if (rect && rect.bottom < 0) lo = mid + 1; else hi = mid;
      }
      at = lo < view[1] ? lo : 0;
    }
    if (backward) at -= 1;
  }
  at = ((at % total) + total) % total;
  const r = activate(at, true);
  st.at = at; st.range = r;
  if (r) {
    // Into view, as Chromium brings it: in the middle of each box that scrolls it
    // is in, and of the window, where it was out of them.
    const doc = r.startContainer.ownerDocument, view = doc.defaultView;
    const up = n => n.parentElement || (n.parentNode && n.parentNode.host) || null;
    for (let el = up(r.startContainer); el; el = up(el)) {
      if (el === doc.body || el === doc.documentElement) break;
      if (el.scrollHeight <= el.clientHeight && el.scrollWidth <= el.clientWidth) continue;
      const cs = view.getComputedStyle(el);
      if (!/auto|scroll|hidden/.test(cs.overflowX + cs.overflowY)) continue;
      const b = r.getBoundingClientRect(), e = el.getBoundingClientRect();
      const top = e.top + el.clientTop, left = e.left + el.clientLeft;
      let dy = 0, dx = 0;
      if (b.top < top || b.bottom > top + el.clientHeight) dy = b.top + b.height / 2 - (top + el.clientHeight / 2);
      if (b.left < left || b.right > left + el.clientWidth) dx = b.left + b.width / 2 - (left + el.clientWidth / 2);
      if (dx || dy) el.scrollTo({top: el.scrollTop + dy, left: el.scrollLeft + dx, behavior: 'instant'});
    }
    const b = r.getBoundingClientRect();
    if (b.top < 0 || b.bottom > view.innerHeight || b.left < 0 || b.right > view.innerWidth)
      view.scrollBy({top: b.top < 0 || b.bottom > view.innerHeight ? b.top + b.height / 2 - view.innerHeight / 2 : 0,
                     left: b.left < 0 || b.right > view.innerWidth ? b.left + b.width / 2 - view.innerWidth / 2 : 0, behavior: 'instant'});
    if (view.frameElement && view.frameElement.scrollIntoView) {
      const fb = view.frameElement.getBoundingClientRect(), pv = view.frameElement.ownerDocument.defaultView;
      if (fb.top < 0 || fb.bottom > pv.innerHeight) view.frameElement.scrollIntoView({block: 'center', behavior: 'instant'});
    }
  }
  return answer(total, at + 1);
})`
    // ---- saving ----
    // Save Page As (BrowserWindow.savePage): "HTML only" is the page's file as the site
    // sent it, a download of kweb's to `path`; "complete" and MHTML are the page as it is
    // now with its resources (savePage, pagesave.rs). `path` empty: a file shown in the tab
    // (a picture, a PDF) saved as a download is (Main.saveShownFile).
    function save(path, format) {
        const u = page.url.toString()
        if (path === "") { saveUrl(u, "", false); return }
        if (format === WebEngineDownloadRequest.SingleHtmlSaveFormat) {
            // (For a minute: a later download of that address is one like any other.)
            _saveTo[u] = {path: path, until: Date.now() + 60000}
            saveUrl(u, "", false)
            return
        }
        savePage(path, format === WebEngineDownloadRequest.MimeHtmlSaveFormat ? 2 : 0)
    }
    // An address saved, not shown (Save Link/Picture As, the file shown in the tab): the
    // window goes there marked to save the response (__kwebAskToSave), which becomes a
    // download of kweb's, and the page stays. `ask`: where to, whatever the settings.
    function saveUrl(u, name, ask) {
        if (!u) return
        if (ask) wt.app.askBeforeNextDownload()
        if (/^data:/i.test(u)) { saveDataUrl(u, name); return }
        page.runJavaScript("__kwebAskToSave(" + JSON.stringify(u) + ", " + JSON.stringify(name || "") + "); location.assign(" + JSON.stringify(u) + ")", 1, () => {})
    }
    // A picture of the page's own making (a data: address): written by Kite, where asked.
    function saveDataUrl(u, name) {
        const type = (/^data:([^;,]*)/i.exec(u) || [])[1] || ""
        const ext = {"image/png": ".png", "image/jpeg": ".jpg", "image/gif": ".gif", "image/webp": ".webp", "image/svg+xml": ".svg"}[type.toLowerCase()] || ""
        wt.app.askSaveAs({window: wt.window, title: "Save As", folder: wt.app.saveAsFolder(wt.window.privateMode), name: (name || "download") + ext, filter: 0, filters: [],
            answered: (path, picked) => { if (!Browser.writeDataUrl(u, path)) wt.window.toast("That couldn't be saved.", "dialog-warning") }})
    }
    // Addresses to be saved to a place already chosen ("HTML only"), by address.
    property var _saveTo: ({})
    // The page as it is now, with its resources: the page's DOM copied, each resource's
    // address put in place by a mark, the addresses listed (in Kite's world, unseen by the
    // page's scripts); Kite fetches them and writes the page (pagesave.rs).
    function savePage(path, format) {
        page.runJavaScript(_serializer, 1, json => {
            const id = json ? Browser.savePageResources(json, path, format) : ""
            if (!id) { wt.window.toast("This page couldn't be saved.", "dialog-warning"); return }
            const at = path.lastIndexOf("/")
            const d = Qt.createComponent("KwebPageSave.qml").createObject(wt.app, {jobId: id, url: page.url,
                downloadDirectory: path.substring(0, at), downloadFileName: path.substring(at + 1),
                savePageFormat: format === 2 ? WebEngineDownloadRequest.MimeHtmlSaveFormat : WebEngineDownloadRequest.CompleteHtmlSaveFormat})
            if (!d) return
            if (wt.window.privateMode) wt.app._privateDownloads.push(d)
            wt.app.startDownload(d)
        })
    }
    readonly property string _serializer: `(() => {
        const abs = u => { try { return new URL(u, document.baseURI).href } catch (e) { return null } };
        const resources = [], index = new Map();
        const ref = u => {
            const a = u && abs(u.trim());
            if (!a || !/^https?:/i.test(a)) return null;
            let n = index.get(a);
            if (n === undefined) { n = resources.length; index.set(a, n); resources.push(a); }
            return '\\u0001KITERES' + n + '\\u0001';
        };
        const cssUrls = text => text.replace(/url\\(\\s*(['"]?)([^'")]+)\\1\\s*\\)/g, (m, q, u) => { const r = ref(u); return r ? 'url(' + q + r + q + ')' : m; });
        const root = document.documentElement.cloneNode(true);
        const live = Array.from(document.querySelectorAll('img'));
        Array.from(root.querySelectorAll('img')).forEach((img, i) => {
            const src = live[i] && live[i].currentSrc;
            if (src) img.setAttribute('src', src);
            img.removeAttribute('srcset'); img.removeAttribute('sizes'); img.removeAttribute('loading');
        });
        root.querySelectorAll('picture source, base').forEach(e => e.remove());
        for (const el of root.querySelectorAll('img[src], script[src], input[src], embed[src], video[poster]')) {
            const attr = el.localName === 'video' ? 'poster' : 'src';
            const r = ref(el.getAttribute(attr)); if (r) el.setAttribute(attr, r);
        }
        for (const el of root.querySelectorAll('link[href]')) {
            const rel = (el.getAttribute('rel') || '').toLowerCase();
            const r = /stylesheet|icon/.test(rel) ? ref(el.getAttribute('href')) : abs(el.getAttribute('href'));
            if (r) el.setAttribute('href', r);
        }
        for (const el of root.querySelectorAll('a[href], area[href], form[action], iframe[src], video[src], audio[src], source[src]')) {
            const attr = el.hasAttribute('href') ? 'href' : el.hasAttribute('action') ? 'action' : 'src';
            const v = el.getAttribute(attr);
            if (/^javascript:/i.test(v)) continue;
            const a = abs(v); if (a) el.setAttribute(attr, a);
        }
        for (const el of root.querySelectorAll('style')) el.textContent = cssUrls(el.textContent);
        for (const el of root.querySelectorAll('[style]')) el.setAttribute('style', cssUrls(el.getAttribute('style')));
        root.querySelectorAll('meta[charset], meta[http-equiv]').forEach(m => { if (m.hasAttribute('charset') || /content-type/i.test(m.getAttribute('http-equiv'))) m.remove(); });
        let head = root.querySelector('head');
        if (!head) { head = document.createElement('head'); root.prepend(head); }
        const meta = document.createElement('meta'); meta.setAttribute('charset', 'utf-8'); head.prepend(meta);
        const t = document.doctype;
        const doctype = t ? '<!DOCTYPE ' + t.name + (t.publicId ? ' PUBLIC "' + t.publicId + '"' : '') + (t.systemId ? ' "' + t.systemId + '"' : '') + '>\\n' : '';
        return JSON.stringify({html: doctype + root.outerHTML, url: location.href, resources: resources});
    })()`
    function goBackOrForward(offset) { if (offset < 0) goBack(); else if (offset > 0) goForward() }
    function fullScreenCancelled() { exitFullScreen() }
    // What the menus ask of a WebEngineView, as far as kweb can do it.
    function triggerWebAction(action) {
        switch (action) {
        case WebEngineView.Back: goBack(); break
        case WebEngineView.Forward: goForward(); break
        case WebEngineView.Reload: reload(); break
        case WebEngineView.ReloadAndBypassCache: reloadAndBypassCache(); break
        case WebEngineView.Cut: engineAction("cut"); break
        case WebEngineView.Copy: engineAction("copy"); break
        case WebEngineView.Paste: engineAction("paste"); break
        case WebEngineView.PasteAndMatchStyle: engineAction("pasteAsText"); break
        case WebEngineView.Undo: engineAction("undo"); break
        case WebEngineView.Redo: engineAction("redo"); break
        case WebEngineView.SelectAll: engineAction("selectAll"); break
        case WebEngineView.CopyLinkToClipboard: if (_menu) Browser.copyText(_menu.link); break
        case WebEngineView.CopyImageUrlToClipboard: if (_menu) Browser.copyText(_menu.image); break
        // (Save … As: PageContextMenu.saveAs asked to be asked where, before.)
        case WebEngineView.DownloadLinkToDisk: if (_menu) saveUrl(_menu.link, "", false); break
        case WebEngineView.DownloadImageToDisk: if (_menu) saveUrl(_menu.image || _menu.link, "", false); break
        case WebEngineView.DownloadMediaToDisk: if (_menu) saveUrl(_menu.mediaUrl || _menu.image || _menu.link, "", false); break
        case WebEngineView.CopyMediaUrlToClipboard: if (_menu && _menu.mediaUrl) Browser.copyText(_menu.mediaUrl); break
        case WebEngineView.ToggleMediaPlayPause: engineAction("mediaPlayPause"); break
        case WebEngineView.ToggleMediaLoop: engineAction("mediaLoop"); break
        case WebEngineView.ToggleMediaControls: engineAction("mediaControls"); break
        // (Kite's own number: PageContextMenu.qml.)
        case page.pictureInPictureAction: engineAction("pictureInPicture"); break
        case WebEngineView.CopyImageToClipboard: if (_menu && _menu.image) copyPicture(_menu.image); break
        default: notYet("do that")
        }
    }

    // Copy Image: the picture fetched and decoded by Kite (Browser.copyImage), with this
    // page as the referrer; a word if it could not be.
    property string _copyingPicture: ""
    function copyPicture(u) {
        _copyingPicture = u
        Browser.copyImage(u, page.url.toString(), "")
    }
    Connections {
        target: Browser
        function onPictureCopied(u, ok) {
            if (u !== page._copyingPicture) return
            page._copyingPicture = ""
            if (!ok) wt.window.toast("The picture could not be copied.", "dialog-warning")
        }
    }

    // ---- the context menu ----
    // kweb says where the right click was and on what (a link, a picture, a field,
    // selected text); the menu is Kite's own page menu, which is handed a request that
    // reads like QtWebEngine's. kweb waits for an answer to each: an entry only it can
    // carry out (cut, copy, paste, select all), or that the menu is done with.
    property var _menu: null
    onContextMenuRequested: request => {
        if (_menu) answerContextMenu(_menu.id, "")
        _menu = request
        const show = text => {
            // (By its number: what a property hands back is not the object put into it.)
            if (!_menu || _menu.id !== request.id) return
            // (A picture inside a video's poster or controls is the video's.)
            const media = request.media === "video" ? ContextMenuRequest.MediaTypeVideo : request.media === "audio" ? ContextMenuRequest.MediaTypeAudio
                        : request.image ? ContextMenuRequest.MediaTypeImage : ContextMenuRequest.MediaTypeNone
            const flags = (request.mediaLoop ? ContextMenuRequest.MediaLoop : 0) | (request.mediaControls ? ContextMenuRequest.MediaControls : 0)
            wt.pageContextMenu().show({linkUrl: request.link, mediaUrl: request.media ? request.mediaUrl : request.image, mediaType: media, mediaFlags: flags,
                                       selectedText: text || "", isContentEditable: request.editable, linkText: "", position: Qt.point(request.x, request.y),
                                       misspelledWord: request.misspelled, spellCheckerSuggestions: request.suggestions})
        }
        // (The engine only says that text is selected there. The text is the page's to tell.)
        if (request.selection) runJavaScript("String(window.getSelection())", show)
        else show("")
    }
    // An entry of the menu that is kweb's to do. Without a menu (a shortcut, the Edit
    // menu) it is done as an editing command.
    function engineAction(name) {
        if (_menu) { const id = _menu.id; _menu = null; answerContextMenu(id, name) }
        else if (name === "copy") copy()
        else if (name === "cut") cut()
        else if (name === "paste") paste()
        else if (name === "pasteAsText") pasteAsText()
        else if (name === "undo") undo()
        else if (name === "redo") redo()
        else notYet("select everything from here")
    }
    // (As QtWebEngine's view has it.)
    function replaceMisspelledWord(word) {
        if (_menu) { const id = _menu.id; _menu = null; answerContextMenuWithWord(id, word) }
    }
    // From the page menu when it closes. A moment later: the entry that was clicked,
    // if one was, gets its turn first.
    function contextMenuClosed() {
        const request = _menu
        if (request) Qt.callLater(() => { if (_menu && _menu.id === request.id) { _menu = null; answerContextMenu(request.id, "") } })
    }

    // ---- drop-down lists ----
    // A <select> that is clicked asks for its list to be shown: a popup at the element.
    property var _select: null
    // The list that was closed last without a choice: where its element is, and when. (The
    // press that closes a list goes to the page as well: on the element itself it would
    // open it again.)
    property var _selectLeft: null
    onSelectRequested: request => {
        const left = _selectLeft
        _selectLeft = null
        if (left && Date.now() - left.when < 300 && left.x === request.x && left.y === request.y) {
            page.answerSelect(request.id, request.multiple ? request.rows.filter(r => r.selected && r.option >= 0).map(r => r.option) : undefined)
            return
        }
        if (_select) _select.close()
        _select = selectComponent.createObject(page, {request: request})
        _select.open()
        _select.contentItem.forceActiveFocus(Qt.PopupFocusReason)
    }
    // ---- the page reading the clipboard ----
    // navigator.clipboard.readText, after the user did something: as Firefox, a "Paste"
    // entry at the pointer, which only a click on it (or Enter) answers yes.
    HoverHandler { id: pointerAt }
    onClipboardReadRequested: id => {
        const at = pointerAt.point.position
        const menu = pasteComponent.createObject(page, {requestId: id})
        menu.popup(at.x > 0 || at.y > 0 ? at : Qt.point(page.width / 2, page.height / 3))
    }
    Component {
        id: pasteComponent
        QQC2.Menu {
            id: pasteMenu
            required property string requestId
            property bool allowed: false
            QQC2.MenuItem {
                text: "Paste"
                icon.name: "edit-paste"
                onTriggered: pasteMenu.allowed = true
            }
            onClosed: {
                page.answerClipboardRead(requestId, allowed)
                destroy()
            }
        }
    }

    // ---- colour, date and time inputs ----
    // An input that is clicked (or whose showPicker() a page called) asks for its picker:
    // the desktop's colour dialog for a colour, a calendar or clock at the input for the
    // others (KwebPicker.qml).
    property var _pick: null
    onPickRequested: request => {
        if (_pick) { _pick.close(); _pick = null }
        if (request.kind === "color") {
            const dialog = colourDialog.createObject(page, {requestId: request.id, selectedColor: request.value})
            _pick = dialog
            dialog.open()
            return
        }
        const picker = pickerComponent.createObject(page, {request: request})
        _pick = picker
        picker.open()
    }
    Component {
        id: pickerComponent
        KwebPicker {
            onPicked: value => { page.answerPick(request.id, value, true); if (page._pick === this) page._pick = null }
            onDismissed: { page.answerPick(request.id, "", false); if (page._pick === this) page._pick = null }
        }
    }
    Component {
        id: colourDialog
        Dialogs.ColorDialog {
            id: colours
            required property string requestId
            property bool answered: false
            // (The page hears of each colour looked at, and of the one chosen: "input"
            // and "change", as from other browsers' pickers. kweb tells both at the end.)
            function finish(picked) {
                if (answered) return
                answered = true
                const c = selectedColor
                const hex = n => Math.round(n * 255).toString(16).padStart(2, "0")
                page.answerPick(requestId, picked ? "#" + hex(c.r) + hex(c.g) + hex(c.b) : "", picked)
                if (page._pick === colours) page._pick = null
                destroy()
            }
            onAccepted: finish(true)
            onRejected: finish(false)
        }
    }

    // ---- the page's dialogs (alert, confirm, prompt) ----
    // Over the page and nothing else of the window (KwebDialog.qml): the tab can be left,
    // closed or sent elsewhere meanwhile, and a tab behind shows its dialog once looked at.
    property var _dialog: null
    readonly property bool dialogOpen: _dialog !== null
    // (`print(); close()`: the page closes itself while its paper is still written.)
    property bool _closeOncePrinted: false
    onPdfPrintingFinished: (path, ok) => {
        wt.app.pdfFinished(wt, path, ok)
        if (_closeOncePrinted) windowCloseRequested()
    }
    onDialogRequested: request => {
        // window.print(): Kite's print dialog (Main.qml), which answers the page.
        if (request.kind === "print") {
            if (!wt.shownInPane) wt.activate()
            wt.app.printTab(wt, request.id)
            return
        }
        closeDialog()
        hideTooltip()
        const dialog = dialogComponent.createObject(page, {request: request})
        if (!dialog) { answerDialog(request.id, request.kind === "leave", "", false); return }
        // (A tab that is closed from behind another: its question is for now.)
        if (request.kind === "leave" && !wt.shownInPane) wt.activate()
        // The keys go to it where they would go to the page: not while something is
        // being typed elsewhere (as PostScreen.qml's).
        const f = wt.window.activeFocusItem
        const typing = f && f !== page && (f.cursorPosition !== undefined || f.editable === true)
        _dialog = dialog
        if (activeFocus || (wt.window.currentTab === wt && wt.window.active && !typing)) dialog.takeFocus()
    }
    // (The keyboard given to the page while its dialog waits, as when the tab is gone back
    // to: the dialog's.)
    onActiveFocusChanged: if (activeFocus && _dialog) _dialog.takeFocus()
    function closeDialog() {
        const dialog = _dialog
        if (!dialog) return
        const focused = dialog.activeFocus
        _dialog = null
        dialog.visible = false
        dialog.destroy()
        if (focused) page.forceActiveFocus()
    }
    Component {
        id: dialogComponent
        KwebDialog {
            onAnswered: (accepted, text, noMore) => {
                const id = request.id
                page.closeDialog()
                page.answerDialog(id, accepted, text, noMore)
            }
        }
    }

    // ---- servers that ask for a name and a password themselves ----
    // Kite's dialog for it, as for QtWebEngine's pages (AuthDialog.qml), given a request of
    // the shape QtWebEngine's has. It waits while the tab is not looked at.
    property var _signIn: null
    onSignInRequested: request => {
        const id = request.id
        _signIn = {id: id, url: request.url, realm: request.realm, refused: request.refused,
                   type: AuthenticationDialogRequest.AuthenticationTypeHTTP,
                   dialogAccept: (name, password) => page.answerSignIn(id, true, name, password),
                   dialogReject: () => page.answerSignIn(id, false, "", "")}
        wt.askAuthentication(_signIn)
    }

    // ---- file inputs ----
    // Kite's dialog for a page's file input (PageFileDialog.qml, as for QtWebEngine's
    // pages), given a request of the shape QtWebEngine's has.
    onFileDialogRequested: request => {
        const files = {
            mode: request.folder ? FileDialogRequest.FileModeUploadFolder : request.multiple ? FileDialogRequest.FileModeOpenMultiple : FileDialogRequest.FileModeOpen,
            acceptedMimeTypes: request.accept || [],
            defaultFileName: "",
            dialogAccept: paths => page.answerFiles(request.id, paths),
            dialogReject: () => page.answerFiles(request.id, null)
        }
        kwebFileDialog.createObject(wt, {request: files, parentWindow: wt.window, app: wt.app, site: Browser.hostOf(page.url.toString())})
    }
    Component {
        id: kwebFileDialog
        PageFileDialog {}
    }
    onControlClosed: id => {
        if (_menu && _menu.id === id) { _menu = null; wt.pageContextMenu().close() }
        if (_dialog && _dialog.request.id === id) closeDialog()
        if (_signIn && _signIn.id === id) { wt.authenticationGone(_signIn); _signIn = null }
        if (_select && _select.request.id === id) { _select.answered = true; _select.close() }
        if (_pick && (_pick.requestId === id || (_pick.request && _pick.request.id === id))) { _pick.answered = true; _pick.close(); _pick = null }
    }
    Component {
        id: selectComponent
        QQC2.Popup {
            id: pop
            required property var request
            // What is chosen in a list that takes several.
            property var chosen: request.rows.filter(r => r.selected && r.option >= 0).map(r => r.option)
            property bool answered: false
            function answer(options) {
                if (answered) return
                answered = true
                page.answerSelect(request.id, options)
                close()
            }
            function pick(row) {
                if (!row || row.option < 0 || row.disabled) return
                if (!request.multiple) { answer([row.option]); return }
                chosen = chosen.includes(row.option) ? chosen.filter(o => o !== row.option) : chosen.concat([row.option])
            }
            // As wide as its widest row needs: the label in the rows' own font (bold for a
            // group's heading), the rows' padding, the tick of a list that takes several,
            // the scrollbar's room, the popup's border, and a little to spare.
            readonly property real widest: {
                let w = 0
                for (const r of request.rows)
                    w = Math.max(w, Math.ceil((r.option < 0 ? boldMetrics : metrics).advanceWidth(r.label)) + (r.grouped ? Kirigami.Units.gridUnit : 0))
                return w + probe.leftPadding + probe.rightPadding
                    + (request.multiple ? Math.ceil(metrics.advanceWidth("✓")) + Kirigami.Units.smallSpacing : 0)
                    + barProbe.implicitWidth + pop.leftPadding + pop.rightPadding + Kirigami.Units.smallSpacing * 2
            }
            FontMetrics { id: metrics; font: probe.font }
            FontMetrics { id: boldMetrics; font.family: probe.font.family; font.pointSize: probe.font.pointSize; font.bold: true }
            QQC2.ScrollBar { id: barProbe; visible: false; orientation: Qt.Vertical }

            // Typing finds a row, as in Firefox: the letters typed within a second make
            // up what a row's text starts with; the same letter again goes on to the
            // next row that starts with it.
            property string typed: ""
            Timer { id: typedEnds; interval: 1000; onTriggered: pop.typed = "" }
            function find(text) {
                const rows = request.rows
                const again = typed.length > 0 && [...(typed + text)].every(c => c.toLowerCase() === text.toLowerCase())
                typed = again ? text : typed + text
                typedEnds.restart()
                const start = again || typed.length === 1 ? list.currentIndex + 1 : list.currentIndex
                for (let k = 0; k < rows.length; k++) {
                    const i = (start + k) % rows.length
                    const r = rows[i]
                    if (r.option < 0 || r.disabled) continue
                    if (r.label.trim().toLowerCase().startsWith(typed.toLowerCase())) {
                        list.currentIndex = i
                        list.positionViewAtIndex(i, ListView.Contain)
                        return
                    }
                }
            }
            // About a row's height, known before there are rows: a list that waits for
            // its rows to say how high it is stays empty. Once they are there they say.
            QQC2.ItemDelegate { id: probe; visible: false; text: "X" }
            onOpened: list.positionViewAtIndex(list.currentIndex, ListView.Contain)
            // (For screen readers: it is no dialog.)
            onAboutToShow: contentItem.parent.Accessible.role = Accessible.Pane
            width: Math.min(page.width, Math.max(request.width, widest))
            x: Math.max(0, Math.min(request.x, page.width - width))
            // Under the element, or above it where there is no room below.
            y: request.y + request.height + height <= page.height || request.y < height ? Math.min(request.y + request.height, Math.max(0, page.height - height)) : request.y - height
            padding: 1
            focus: true
            closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
            contentItem: ListView {
                id: list
                implicitHeight: Math.min(contentHeight > 0 ? contentHeight : pop.request.rows.length * probe.implicitHeight, Math.max(probe.implicitHeight * 3, Math.min(page.height * 0.6, Kirigami.Units.gridUnit * 24)))
                reuseItems: false
                clip: true
                focus: true
                boundsBehavior: Flickable.StopAtBounds
                model: pop.request.rows
                currentIndex: Math.max(0, pop.request.rows.findIndex(r => r.selected))
                keyNavigationEnabled: false
                // The next row that can be chosen, up or down: headings and options
                // that are switched off are stepped over.
                function step(by) {
                    const rows = pop.request.rows
                    for (let i = currentIndex + by; i >= 0 && i < rows.length; i += by)
                        if (rows[i].option >= 0 && !rows[i].disabled) { currentIndex = i; positionViewAtIndex(i, ListView.Contain); return }
                }
                Keys.onDownPressed: step(1)
                Keys.onUpPressed: step(-1)
                function take() { if (pop.request.multiple) pop.answer(pop.chosen); else pop.pick(pop.request.rows[currentIndex]) }
                Keys.onReturnPressed: take()
                Keys.onEnterPressed: take()
                // (As in Firefox and Chromium: Tab takes what is marked, and stays there.)
                Keys.onTabPressed: take()
                Keys.onBacktabPressed: take()
                Accessible.role: Accessible.List
                // (A space while typing is part of what is typed.)
                Keys.onSpacePressed: pop.typed !== "" ? pop.find(" ") : pop.pick(pop.request.rows[currentIndex])
                Keys.onEscapePressed: pop.close()
                Keys.onPressed: event => {
                    if (event.text.length === 1 && event.text > " " && event.text !== "\u007f"
                            && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))) {
                        pop.find(event.text)
                        event.accepted = true
                    }
                }
                QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: bar }
                delegate: QQC2.ItemDelegate {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property bool heading: modelData.option < 0
                    // (Beside the scrollbar, not under it.)
                    width: list.width - (bar.size < 1 ? bar.width : 0)
                    enabled: !modelData.disabled && !heading
                    highlighted: list.currentIndex === index && !heading
                    Accessible.name: modelData.label
                    // (As the tick says it, where several can be chosen. Qt tells no reader when
                    // something is selected, but when it is checked.)
                    Accessible.role: heading ? Accessible.StaticText : pop.request.multiple ? Accessible.CheckBox : Accessible.ListItem
                    Accessible.checkable: !heading && pop.request.multiple
                    Accessible.checked: checked
                    // (Qt reads this one, for what is a check box. A click doesn't change it.)
                    checked: pop.request.multiple && pop.chosen.includes(modelData.option)
                    onHoveredChanged: if (hovered && !heading) list.currentIndex = index
                    onClicked: pop.pick(modelData)
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label {
                            // (A character, not an icon: icon themes disagree on a tick's name.)
                            visible: pop.request.multiple
                            opacity: pop.chosen.includes(row.modelData.option) ? 1 : 0
                            text: "✓"
                            color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            Layout.leftMargin: row.modelData.grouped ? Kirigami.Units.gridUnit : 0
                            text: row.modelData.label
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            font.bold: row.heading
                            // (A heading is not to be chosen, but reads as text, not as switched off.)
                            opacity: row.heading || row.enabled ? 1 : 0.5
                            color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        }
                    }
                }
            }
            onAboutToHide: if (!answered) page._selectLeft = {x: request.x, y: request.y, when: Date.now()}
            // Closed without a choice (Escape, a click elsewhere): a list that takes
            // several keeps what was ticked, the other stays as it was.
            onClosed: {
                if (!answered) {
                    answered = true
                    page.answerSelect(request.id, request.multiple ? chosen : undefined)
                }
                if (page._select === pop) page._select = null
                destroy()
            }
        }
    }

    // ---- what the page does, for the tab ----
    onUrlChanged: {
        const u = url.toString()
        const host = Browser.hostOf(u)
        if (host !== wt.lastHost) {
            wt.lastHost = host
            wt.applySiteSettings()
            wt.leftForMidi(u)
        }
        // (A same-document navigation, perhaps, as for QtWebEngine's pages.)
        if (!loading && /^(https?|file):/i.test(u)) Qt.callLater(wt.sameDocumentNavigated, page, u, wt.loadsStarted)
        // (No script runs in an empty page or Kite's own, to say that it has no video.)
        if (!/^(https?|file|ftp):/i.test(u)) { _videos = {}; _videosOf = ""; wt.hasVideo = false }
        wt.sendUpdate({url: u})
        // (A load starts at the address before it; the icon known for this one, until
        // the page names its own.)
        if (loading) wt.window.setTabProperty(wt.tabId, "icon", Browser.cachedFavicon(u))
    }
    onTitleChanged: {
        wt.sendUpdate({title: title})
        if (!loading) Browser.updateTitle(url.toString(), title, wt.window.privateMode)
    }
    onIconChanged: {
        const s = icon.toString()
        wt.window.setTabProperty(wt.tabId, "icon", s)
        if (/^(https?|data):/.test(s)) wt.sendUpdate({favIconUrl: s})
    }
    // ---- what extensions hear of where the tab goes ----
    // As from Firefox: that it goes somewhere as soon as it does (`navigatingUrl`; what one has
    // ready for the site, as uBlock Origin has, is then there before the page's first script);
    // and once, when it is there, that it is, or that it won't come (called off, a download,
    // another asked for instead). What an extension puts into the page then goes into that one,
    // and runs before the page's own scripts: these wait for it (runtime.rs, `hold`). So the
    // page has to be there itself, which it says (`kite-start`), and its address with it, which
    // comes another way: either may be first.
    property string _goesTo: ""
    property string _comes: ""
    property bool _comesFailed: false
    property var _begun: null
    // (The page that is there, until it has loaded.)
    property string _loads: ""
    function goesTo(u) {
        if (u === _goesTo) return
        goesNowhere()
        _goesTo = u
        wt.pageAsked(u)
    }
    function goesNowhere() {
        const u = _goesTo
        _goesTo = ""
        if (u !== "") wt.navEvent("onErrorOccurred", {url: u, error: "NS_BINDING_ABORTED"})
    }
    // (Empty as well when the page has come: `onLoadStarted` follows at once.)
    onNavigatingUrlChanged: {
        if (!wt) return
        if (navigatingUrl.toString() !== "") goesTo(navigatingUrl.toString())
        else Qt.callLater(() => { if (page && wt && navigatingUrl.toString() === "") goesNowhere() })
    }
    // The page that comes is there, if all is known of it. (`now`: it has loaded, and says
    // nothing of itself: no HTML.)
    function arrives(now) {
        if (_comes === "") return
        const u = _comes, plain = a => a.split("#")[0]
        const begun = _begun && plain(_begun.url) === plain(u) ? _begun : null
        if (!begun && !now && /^(https?|file|kite):/i.test(u)) return
        _comes = ""; _begun = null
        wt.pageCame(true)
        // (The engine's page for one that failed is no page of the site's: `onLoadFailed`.)
        if (_comesFailed || wt.window.indexOfTab(wt.tabId) < 0) { if (begun && begun.waits) page.goOn(begun.document); return }
        _loads = u
        wt.pageCommitted(u, begun ? {document: begun.document, waits: begun.waits, scripts: scriptsIn(begun.document)} : {})
    }
    function scriptsIn(document) { return Object.keys(_extWorlds).filter(ctx => _extWorlds[ctx].document === document) }
    // A page that was kept is shown again: no load is told of.
    function shownAgain(u, document) {
        _goesTo = ""; _comes = ""; _begun = null; _loads = ""
        wt.pageAsked(u)
        wt.sendUpdate({status: "loading"})
        wt.pageCame(true)
        wt.pageCommitted(u, {document: document, waits: false, scripts: scriptsIn(document)})
        wt.navEvent("onDOMContentLoaded", {url: u})
        wt.navEvent("onCompleted", {url: u})
        wt.sendUpdate({status: "complete"})
        Browser.recordVisit(u, title, wt.window.privateMode)
    }
    onLoadStarted: u => {
        scrolled = {x: 0, y: 0, width: 0, height: 0, viewWidth: 0, viewHeight: 0, left: 0, top: 0, boxWidth: 0, boxHeight: 0}
        barWidth = "auto"; barColor = null
        boxScrolled = null
        // (The one before had not loaded to its end.)
        if (_loads !== "") wt.navEvent("onErrorOccurred", {url: _loads, error: "NS_BINDING_ABORTED"})
        _loads = ""
        // (Not of the empty page that a new view starts with, on its way to an address.)
        if (navigatingUrl.toString() === "") {
            // (Asked for without a server: a file, an empty page.)
            if (_goesTo === "") goesTo(u.toString())
            _goesTo = ""
            _comes = u.toString()
            _comesFailed = comesFailed()
        }
        wt.pageStarted(u.toString())
        wt.widevineFor = null
        if (wt.certError && wt.certError.kweb) wt.certError = null
        wt.certPassedOver = /^https:/i.test(u.toString()) && Browser.kwebCertificatePassedOver(Browser.hostOf(u.toString()))
        wt.window.setTabProperty(wt.tabId, "icon", Browser.cachedFavicon(u.toString()))
        wt.sendUpdate({status: "loading", url: u.toString()})
        arrives(false)
    }
    // (`failed`: what is there is the engine's page for a load that failed, `onLoadFailed`.)
    onLoadFinished: (u, failed) => {
        arrives(true)
        _loads = ""
        if (!failed) wt.pageFinished(u.toString(), title)
    }
    onLinkHovered: hoveredUrl => wt.hoveredLink = hoveredUrl.toString()
    // (An address for another program: asked about, as for QtWebEngine's tabs; unless a site
    // was allowed to open links of its kind, mailto: say, which goes to that site.)
    onExternalRequested: url => {
        const handler = wt.linkHandlerFor(url)
        if (handler !== "") page.url = handler
        else wt.externalPrompt = url
    }
    // A site asks to open links of a kind (navigator.registerProtocolHandler): asked in the
    // bar and kept with the site's settings, as for QtWebEngine's pages (WebTab.qml,
    // onRegisterProtocolHandlerRequested).
    onProtocolHandlerRequested: (scheme, url) => wt.askLinkHandler(scheme, url)
    onCrashedChanged: if (crashed) { wt.crashInfo = {kweb: true, reason: crashReason, how: "", at: Date.now()}; wt.crashed = true; wt.pageGone(); wt.app.videoWindowOver(wt) }
    onContentLost: { dropContexts(); sounding = {}; typedIn = {} }
    // What a page opens is a tab shown by kweb too. One nobody looks at opens its
    // tab in the background, as with QtWebEngine; so does a link the user opened in a
    // new tab (a middle click or a Ctrl+click), unless Shift was held or the settings
    // say to switch to it ("tabs.switchToNewTabFromLink"). A Shift+click opens a new
    // window (as "Open Link in New Window" does), or a tab in front for those who have
    // pop-ups open in tabs ("tabs.openPopupsInTabs").
    onNewViewRequested: (token, userLink, inFront, newWindow) => {
        if (newWindow && !wt.app.setting("tabs.openPopupsInTabs")) {
            const w = wt.app.newWindow({empty: true, privateMode: wt.window.privateMode})
            w.openTab("", {kwebAdopt: token, container: wt.container, background: false, fromLink: true})
            return
        }
        wt.window.openTab("", {kwebAdopt: token, container: wt.container, background: !wt.shownInPane || (userLink && !inFront && !newWindow && !wt.app.setting("tabs.switchToNewTabFromLink")), index: wt.window.linkTabIndex(wt), openerTabId: wt.tabId, fromLink: true})
    }
    // (window.close(): the page has had its say.)
    onWindowCloseRequested: if (wt.app.preparesToPrint(wt)) _closeOncePrinted = true; else wt.window.closeTab(wt.window.indexOfTab(wt.tabId), false, true)
    // A page load Kite sends to a page of its own (a warning about a dangerous site): the
    // tab shows it, with QtWebEngine as Kite's pages are.
    onDiverted: url => Qt.callLater(() => wt.load(url))
    // What a page asks the user for. (One of another page is answered no as that is left.)
    onPermissionAsked: (id, what) => {
        if (what === "wakeLock") wt.requestWakeLock(granted => page.answerPermission(id, granted))
        else if (what === "geolocation" || what === "notifications") wt.requestSiteAnswer(what, granted => page.answerPermission(id, granted))
        else if (what === "camera" || what === "microphone" || what === "cameraAndMicrophone") wt.requestCapture(id, what, granted => page.answerPermission(id, granted))
        else answerPermission(id, false)
    }
    onPermissionWithdrawn: id => wt.withdrawCapture(id)
    onScreenOnChanged: on => wt.setWakeLock(on)
    onLacksWidevine: origin => wt.offerWidevine(origin)
    onSpeechModelsWanted: (id, models) => wt.wantSpeechModels(id, models)
    onSpeechModelsNotWanted: id => wt.dropSpeechWish(id)
    onNoPlace: why => wt.window.toast(why === 1 ? "The system's location service has refused Kite. It decides by the system's own settings." : "This system has no location service (GeoClue), so the site can't be told where you are.", "mark-location", 8000)
    // Notifications of the page, as the desktop shows them: by their number, until they are gone.
    property var _notices: ({})
    onNoticeShown: (id, origin, title, body, icon, stays, buttons) => {
        const p = page, clicked = (token, button) => { wt.app.noticeToken = token; p.noticeIs(id, 0, button) }
        const notice = wt.app.showNotification(title, Browser.hostOf(origin) + (body !== "" ? "\n" + body : ""), icon,
            () => clicked(notice.xdgActivationToken || "", -1),
            () => { if (p && p._notices[id]) { delete p._notices[id]; p.noticeIs(id, 1) } },
            Array.from(buttons, (label, i) => ({label: label, run: token => clicked(token, i)})), stays ? -1 : 0)
        _notices[id] = notice
    }
    onNoticeClosed: id => { const n = _notices[id]; delete _notices[id]; if (n) n.close() }
    onBroughtUp: { Browser.useActivationToken(wt.app.noticeToken); wt.app.noticeToken = ""; wt.activate() }
    // No page of kweb's does anything any more: the tab goes on with QtWebEngine.
    onEngineEnded: reason => { const t = wt; t.app.kwebHasEnded(reason); Qt.callLater(() => t.leaveEndedKweb()) }
    // ---- picture-in-picture (Main.qml openVideoWindow) ----
    readonly property int pictureInPictureAction: -11
    // The video each document of the page would show (plugins/pip/kweb.js): {playing, area}
    // by the document.
    property var _videos: ({})
    property string _videosOf: ""  // The page's own document.
    function videoIn(document, top, video) {
        const other = top && document !== _videosOf
        if (other) _videosOf = document
        const next = other ? {} : Object.assign({}, _videos)
        if (video) next[document] = {playing: video.playing === true, area: Number(video.area) || 0}
        else delete next[document]
        _videos = next
        wt.hasVideo = Object.keys(next).length > 0
    }
    // The main one in the small window: a playing one, else the biggest.
    function showVideoApart(then) {
        const best = Object.entries(_videos).sort((a, b) => b[1].playing - a[1].playing || b[1].area - a[1].area)[0]
        if (!best) { then(false); return }
        page.runInDocument("globalThis.__kitePip ? __kitePip.toggle() : false", 1, best[0], said => {
            if (String(said) === "true") { then(true); return }
            // (A frame that is gone tells nothing any more: the next one.)
            videoIn(best[0], false, null)
            showVideoApart(then)
        })
    }
    onSmallWindowWished: (width, height) => wt.app.openVideoWindow(wt, width, height)
    onSmallWindowOver: wt.app.videoWindowOver(wt)

    // The pointer held for a page (requestPointerLock): Kite has the desktop do it, as for
    // QtWebEngine's pages (WebTab.qml, cpp/pointerlock.cpp).
    onPointerWished: (hold, unadjusted) => {
        // (The end of the lock before is the page's own doing: not told of it, it would take
        // it for the end of the one it asks for now.)
        wt.plQuiet = true
        const why = hold ? wt.askPointerLock(unadjusted) : (wt.releasePointerLock(), "")
        wt.plQuiet = false
        if (why) pointerFree(why)
    }
    // Kite made https of this address (HTTPS-only, or a name typed alone) and there is no
    // secure connection: http instead, asked or not, as for QtWebEngine's pages (WebTab.qml).
    // (kweb's error page has the address asked for, the http one: the upgrade was made
    // inside the request, kwebview.rs.)
    // Any other load that failed for the network's reasons: the start-up screen says what
    // is known of it (PostScreen.qml), over the engine's own page for it.
    onLoadFailed: (url, certificate, reason, waitedMs, fingerprint, overridable) => {
        wt.pageFailed(url, reason)
        const secure = url.replace(/^http:/, "https:")
        const instead = !certificate && Post.httpMayHelp(reason, 0) ? Browser.insteadOfHttps(secure) : ""
        if (instead) wt.goInstead(instead)
        else if (certificate) wt.kwebCertificateFailed(url, fingerprint, reason, overridable)
        else
            wt.loadError = {kweb: true, url: url, shown: String(wt.url), reason: reason, code: 0, at: Date.now(), waitedMs: waitedMs}
    }
    // A file the page saves: Kite decides where it goes as for any download
    // (Main.onDownloadRequested), with an object that answers as QtWebEngine's does.
    onDownloadRequested: info => {
        const d = wt.app.newKwebDownload({page: page, kwebId: info.id,
            url: info.url, mimeType: info.mime, suggestedFileName: info.name, totalBytes: info.total})
        // The page's own file, to a place already chosen (Save Page As, "HTML only").
        const to = d ? _saveTo[info.url] : undefined
        delete _saveTo[info.url]
        if (to && Date.now() < to.until) {
            const at = to.path.lastIndexOf("/")
            d.downloadDirectory = to.path.substring(0, at)
            d.downloadFileName = to.path.substring(at + 1)
            if (wt.window.privateMode) wt.app._privateDownloads.push(d)
            wt.app.startDownload(d)
            return
        }
        if (d) {
            // (A private window's: kept out of what outlives it, as QtWebEngine's are.)
            if (wt.window.privateMode) wt.app._privateDownloads.push(d)
            wt.app.onDownloadRequested(d)
        }
        else page.cancelDownload(info.id)
    }
    onFullScreenRequested: on => {
        if (on && !wt.shownInPane) { exitFullScreen(); return }
        if (on) wt.window.enterContentFullScreen(wt)
        else if (wt.window.fullScreenTab === wt) wt.window.exitContentFullScreen(true)
    }
    // ---- Kite's scripts, plugins' and extensions' in the page (Main.installKwebScripts) ----
    // They run in worlds of their own (world 1: Kite's and the plugins', as in
    // QtWebEngine; 10 and up: one per extension). What a world writes to its console
    // comes here and nowhere else: the page can't read it, and can't write such a line.
    // So a message is taken at its word about the world it is from, which is what the
    // secrets in these messages are for in QtWebEngine, where the console is shared.
    //
    // The worlds keep names apart; they are not the wall QtWebEngine's are (docs/kweb.md).
    // The content scripts' contexts here: the world each runs in (answers are sent
    // there), and what it takes to sign it off when the page goes without a word.
    property var _extWorlds: ({})
    // A page says when it goes (pagehide), a view that is closed or whose page crashed
    // does not: its contexts are signed off for it, or the runtime would go on waiting
    // for answers from them.
    function dropContexts() {
        const gone = _extWorlds
        _extWorlds = ({})
        // (A tab that is closing signs off all of its view's contexts itself.)
        if (!wt || !wt.extBridge || !wt.window) return
        for (const ctx in gone) Extensions.call(wt.extBridge.viewKey, wt.tabId, wt.window.windowId, gone[ctx].url, gone[ctx].token, ctx, "_.unregister", "[]", 0)
    }
    Component.onDestruction: { dropContexts(); const left = _notices; _notices = ({}); for (const id in left) left[id].close() }
    onWorldMessage: (world, top, url, level, text, document) => {
        // The developer tools' script (world 2), which the tools hear themselves (KwebDevTools.qml).
        if (world === 2) return
        // The page begins, or is shown again (servo-script `worlds.rs`, STARTS).
        if (level === "kite-start") {
            if (world !== 1 || !top) return
            if (text === "again") { shownAgain(url, document); return }
            _begun = {document: document, url: url, waits: text === "waits"}
            arrives(false)
            return
        }
        // Where the page is scrolled to (js/kweb_scroll.js).
        if (level === "kite-scroll") {
            if (world !== 1 || !top) return
            const parts = text.split(" ")
            const n = parts.slice(0, 6).map(Number)
            // (And where in the window what scrolls is: the page, or the box in its place.)
            const box = parts.slice(8, 12).map(Number)
            const at = box.length === 4 && box.every(isFinite) ? box : [0, 0, n[4], n[5]]
            if (n.length === 6 && n.every(isFinite)) scrolled = {x: n[0], y: n[1], width: n[2], height: n[3], viewWidth: n[4], viewHeight: n[5], left: at[0], top: at[1], boxWidth: at[2], boxHeight: at[3]}
            // The page's `scrollbar-width` and the handle's colour from `scrollbar-color`.
            barWidth = ["thin", "none"].includes(parts[6]) ? parts[6] : "auto"
            const c = (parts[7] || "").split(",").map(Number)
            barColor = c.length === 4 && c.every(isFinite) && c[3] > 0 ? Qt.rgba(c[0] / 255, c[1] / 255, c[2] / 255, c[3] / 255) : null
            return
        }
        // A document begins to be heard, or is silent again (view_sound.rs).
        if (level === "kite-sound") {
            if (world === 1 && /^[a-]$/.test(text)) sounding = noted(sounding, document, text === "a")
            return
        }
        // Typed text of a document (js/kweb_keep.js).
        if (level === "kite-keep") {
            if (world !== 1 || !/^[nd-]$/.test(text)) return
            if (text !== "n") typedIn = noted(typedIn, document, text === "d")
            // (Another page: whatever the one before did not say the end of.)
            else if (top) { sounding = {}; typedIn = {} }
            return
        }
        // A smaller box that scrolls, under the pointer or focused (js/kweb_scroll.js):
        // the same numbers, for its own bars; "" when there is none.
        if (level === "kite-scrollbox") {
            if (world !== 1 || !top) return
            const parts = text.split(" ")
            const n = parts.slice(0, 6).concat(parts.slice(8, 12)).map(Number)
            if (parts.length < 12 || !n.every(isFinite)) { boxScrolled = null; return }
            boxScrolled = {x: n[0], y: n[1], width: n[2], height: n[3], viewWidth: n[4], viewHeight: n[5], left: n[6], top: n[7], boxWidth: n[8], boxHeight: n[9]}
            boxBarWidth = ["thin", "none"].includes(parts[6]) ? parts[6] : "auto"
            const c = (parts[7] || "").split(",").map(Number)
            boxBarColor = c.length === 4 && c.every(isFinite) && c[3] > 0 ? Qt.rgba(c[0] / 255, c[1] / 255, c[2] / 255, c[3] / 255) : null
            return
        }
        // Logins and form autofill (webext/js/kweb_forms.js).
        if (level === "kite-forms") {
            if (world !== 1) return
            let said = null
            try { said = JSON.parse(text) } catch (e) {}
            if (said && Array.isArray(said.a)) formSaid(String(said.m), said.a, top, url, document)
            return
        }
        // Web MIDI (kweb's own, servo-script dom/midi): what Kite's script says for QtWebEngine's
        // pages through the bridge (js/webmidi.js); answers go back by WebTab.midiToPage.
        if (level === "kite-midi") {
            if (world !== 1 || !top) return
            let said = null
            try { said = JSON.parse(text) } catch (e) {}
            if (!said || typeof said.detail !== "string") return
            if (said.kind === "kite-midi-request") wt.requestMidi(said.detail)
            else if (said.kind === "kite-midi-op") wt.midiOp(said.detail)
            return
        }
        // An extension's content script calling the extension API (content_transport.js).
        if (level === "kite-ext") {
            if (world < 10 || !wt.app.setting("engine.kwebExtensions")) return
            let call = null
            try { call = JSON.parse(text) } catch (e) {}
            if (!call || typeof call.ctx !== "string" || typeof call.method !== "string") return
            if (call.method === "_.unregister") delete _extWorlds[call.ctx]
            else _extWorlds[call.ctx] = {world: world, token: String(call.token), url: url, document: document}
            Extensions.call(wt.extBridge.viewKey, wt.tabId, wt.window.windowId, url, String(call.token), call.ctx, call.method,
                            JSON.stringify(call.args === undefined ? [] : call.args), call.id | 0)
            return
        }
        // A plugin's page script, known by the secret it was given (Main.pluginScripts).
        if (world === 1 && text.startsWith("kiteplugin")) {
            const plugin = Browser.pluginOfSecret(text)
            if (plugin !== "") {
                let said = null
                try { said = JSON.parse(text.substring(text.indexOf(":") + 1)) } catch (e) {}
                if (said) wt.window.pluginMessage(wt, {plugin: plugin, m: said.m, document: document, top: top})
                return
            }
        }
        if (world === 1 && text.startsWith(wt.app.frameSecret)) {
            // The content blocker asking which generic rules apply (js/adblock_content.js).
            const said = text.substring(wt.app.frameSecret.length)
            if (said.startsWith("ab:")) wt.adblockFound(said.substring(3), document)
            // (js/context_menu.js: the last right click again, past the page.)
            else if (said === "cm:") { if (wt.visible) Browser.replayContextClick() }
            // (Kite's other frame messages have nobody to hear them in a kweb page yet.)
            return
        }
        const log = world >= 10 ? wt.app.extensionConsole : wt.app.pageConsole
        const line = "[tab " + wt.tabId + ", world " + world + "] " + text
        if (level === "error") console.error(log, line)
        else if (level === "warn") console.warn(log, line)
        else console.info(log, line)
    }
    // ---- saved logins, addresses and new passwords (the same for QtWebEngine: WebTab) ----
    // Whose document it is, the engine says. Nothing saved is handed to a script in the
    // page: Kite's says which fields there are, and the engine writes into them
    // (kite_core::fillfields, servo-script's fill.rs).
    property string formPage: ""        // the page's own document, as it last said it is there
    function formSaid(what, args, top, url, document) {
        // (Going elsewhere from the address bar gives the page before the keyboard back while
        // the next one comes, and it may say so when that has said it is here already: its
        // suggestions would stand over the new page. What was sent off is heard all the same.)
        if (top && document !== formPage && !["here", "formSubmitted", "autofillSubmit"].includes(what)) return
        switch (what) {
        case "here":
            if (top) { formPage = document; wt.kwebFormsGone() }
            else wt.kwebFormsGone(document)
            break
        case "loginFormFound":
            wt.kwebLoginForm(document, url, top, args[0] === true)
            break
        case "formSubmitted": {
            const r = JSON.parse(Passwords.formSubmitted(url, wt.window.privateMode, String(args[0])))
            if (r) wt.savePrompt = r
            break
        }
        case "autofillSubmit": {
            const r = JSON.parse(FormFill.formSubmitted(url, wt.window.privateMode, String(args[0])))
            if (r) wt.addressPrompt = r
            break
        }
        case "autofillFocus": {
            const f = JSON.parse(String(args[0]))
            f.url = url
            const shown = () => { formBridge.document = document; formBridge.url = url; wt.showAutofill(formBridge, f) }
            if (top) shown()
            else formFrameOffset(url, Number(args[1]), Number(args[2]), at => {
                if (at) { f.x += at.x; f.y += at.y }
                else {
                    const zoom = page.zoomFactor || 1
                    f.x = wt.pointer.x / zoom; f.y = wt.pointer.y / zoom; f.w = 0; f.h = 0
                }
                shown()
            })
            break
        }
        case "autofillBlur": wt.closeAutofill(); break
        case "autofillKey": wt.autofillKey(String(args[0])); break
        }
    }
    // Where a frame is in the page, if the page can tell which it is (as WebTab.frameOffset).
    function formFrameOffset(url, width, height, then) {
        const list = "JSON.stringify(Array.from(document.querySelectorAll('iframe, frame')).map(e => { const r = e.getBoundingClientRect(); return {src: e.src, x: r.left + e.clientLeft, y: r.top + e.clientTop, w: e.clientWidth, h: e.clientHeight} }))"
        page.runJavaScript(list, 1, json => {
            let all = []
            try { all = JSON.parse(json || "[]") } catch (e) {}
            let hits = all.filter(e => e.src === url)
            if (hits.length !== 1) hits = all.filter(e => e.w === width && e.h === height)
            then(hits.length === 1 ? hits[0] : null)
        })
    }
    // Has the page's script say which fields there are, and the engine write what `values`
    // makes of that.
    function fillForm(document, plan, values) {
        page.runInDocument("globalThis." + plan + " ? " + plan + "() : '[]'", 1, document, said => {
            const fields = values(typeof said === "string" ? said : "[]")
            const done = () => page.runInDocument("globalThis.__kiteFilled && __kiteFilled()", 1, document)
            if (fields === "[]") done()
            else page.fillFields(document, fields, done)
        })
    }
    function fillLogin(document, url, id) { fillForm(document, "__kiteLoginPlan", plan => Passwords.fillFields(url, id, plan)) }
    // What the suggestions call, as WebTab's bridges.
    QtObject {
        id: formBridge
        property string document: ""
        property string url: ""
        function autofillMenu(open) { page.runInDocument("globalThis.__kiteFormsMenu && __kiteFormsMenu(" + (open ? "true" : "false") + ")", 1, document) }
        function fillAddressOf(id) { const u = url; page.fillForm(document, "__kiteAddressPlan", plan => FormFill.fillFields(u, id, plan)) }
        function fillPassword(password) { page.fillForm(document, "__kitePasswordPlan", plan => FormFill.passwordFields(password, plan)) }
    }

    // Runs code in the document of one of those contexts, a frame's as may be: in its own
    // world (-1), or another. `then` hears the outcome; false if there is no such context.
    function hasContext(ctx) { return ctx in _extWorlds }
    function runInContext(ctx, code, world, then) {
        const at = _extWorlds[ctx]
        if (!at) return false
        page.runInDocument(code, world < 0 ? at.world : world, at.document, then)
        return true
    }
    // What the extensions' runtime has for the content scripts here: answers to their
    // calls, and messages. Each handed to the document it is for and to no other: an
    // answer can hold what another site's frame in the page is not to come by.
    Connections {
        target: wt.extBridge.channel
        function onDeliver(json) {
            let d = null
            try { d = JSON.parse(json) } catch (e) { return }
            const ctxs = d.kind === "reply" ? [d.ctx] : d.kind === "deliver" ? (d.ctxs || []) : []
            for (const c of ctxs) page.runInContext(c, "globalThis.__kiteDown && __kiteDown(" + JSON.stringify(json) + ")", -1)
        }
    }

    // ---- the page's scroll bars ----
    // kweb's engine draws none. Kite draws its own over the page, to look and behave as
    // the overlay scroll bars of QtWebEngine's pages do: a thin grey handle that shows
    // when the page scrolls or the pointer comes to the edge, widens under the pointer,
    // can be dragged, and goes again. With "appearance.overlayScrollbars" off they stay.
    // For the page itself, or the large box that scrolls in its place (pdf.js's viewer),
    // drawn along that box. And a smaller box that scrolls (a text area, a box with
    // `overflow: auto`), the one under the pointer or else the focused one, has a pair of
    // its own (boxScrolled), as kweb's engine draws none for such boxes either.
    property var scrolled: ({x: 0, y: 0, width: 0, height: 0, viewWidth: 0, viewHeight: 0, left: 0, top: 0, boxWidth: 0, boxHeight: 0})
    // What the page asks of its scroll bars: "auto", "thin" or "none", and a colour or null.
    property string barWidth: "auto"
    property var barColor: null
    property var boxScrolled: null
    property string boxBarWidth: "auto"
    property var boxBarColor: null
    readonly property bool overlayBars: !!wt.app.setting("appearance.overlayScrollbars")
    function scrollPageTo(x, y) {
        page.runJavaScript("(e => e && e.scrollTo({left: " + Math.round(x) + ", top: " + Math.round(y)
                           + ", behavior: 'instant'}))((globalThis.__kiteScrollTarget && globalThis.__kiteScrollTarget()) || document.scrollingElement || document.documentElement)", 1)
    }
    function scrollBoxTo(x, y) {
        page.runJavaScript("(e => e && e.scrollTo({left: " + Math.round(x) + ", top: " + Math.round(y)
                           + ", behavior: 'instant'}))(globalThis.__kiteScrollBox && globalThis.__kiteScrollBox())", 1)
    }
    readonly property rect boxBarBox: boxScrolled
        ? Qt.rect(boxScrolled.left * _z, boxScrolled.top * _z, boxScrolled.boxWidth * _z, boxScrolled.boxHeight * _z)
        : Qt.rect(0, 0, 0, 0)
    // Where the bars go: along what scrolls, in the view's units.
    readonly property real _z: page.zoomFactor > 0 ? page.zoomFactor : 1
    readonly property rect barBox: scrolled.boxWidth > 0 && scrolled.boxHeight > 0
        ? Qt.rect(scrolled.left * _z, scrolled.top * _z, scrolled.boxWidth * _z, scrolled.boxHeight * _z)
        : Qt.rect(0, 0, width, height)
    component PageScrollBar: Item {
        id: bar
        property bool vertical: true
        // Of the page, along this bar: where it is, how long it is, how much of it shows.
        property real at: 0
        property real length: 0
        property real shown: 0
        // What the page asks of these bars (`scrollbar-width`, `scrollbar-color`).
        property string styleWidth: page.barWidth
        property var styleColor: page.barColor
        // Shown whenever needed, not only on scrolling (a box's bars, which are there only
        // while the box is under the pointer or has the focus).
        property bool alwaysShown: false
        signal moved(real to)
        readonly property bool needed: shown > 0 && length > shown + 1 && styleWidth !== "none"
        readonly property real track: vertical ? height : width
        readonly property real handleLength: needed ? Math.max(32, Math.min(track, track * shown / length)) : 0
        readonly property real handleAt: needed ? (track - handleLength) * Math.max(0, Math.min(1, at / (length - shown))) : 0
        // Scrolled a moment ago.
        property bool lit: false
        readonly property bool showing: needed && (!page.overlayBars || alwaysShown || lit || near.hovered || grip.pressed)
        visible: needed
        onAtChanged: { lit = true; idle.restart() }
        Timer { id: idle; interval: 1200; onTriggered: bar.lit = false }
        HoverHandler { id: near }
        Rectangle {
            property real thickness: (near.hovered || grip.pressed ? 8 : 4) * (bar.styleWidth === "thin" ? 0.5 : 1)
            x: bar.vertical ? bar.width - width - 2 : bar.handleAt
            y: bar.vertical ? bar.handleAt : bar.height - height - 2
            width: bar.vertical ? thickness : bar.handleLength
            height: bar.vertical ? bar.handleLength : thickness
            radius: thickness / 2
            // A grey that reads on light and dark pages alike (as js/scrollbars.js has it).
            // (Or the colour the page gives its scroll bars' handle.)
            color: bar.styleColor !== null ? bar.styleColor : Qt.rgba(0.5, 0.5, 0.5, grip.pressed ? 0.95 : 0.75)
            opacity: bar.showing ? 1 : 0
            Behavior on opacity { NumberAnimation { duration: 180 } }
            Behavior on thickness { NumberAnimation { duration: 100 } }
        }
        // The handle, to drag. Only while it shows: an edge of a page is the page's.
        MouseArea {
            id: grip
            x: bar.vertical ? 0 : bar.handleAt
            y: bar.vertical ? bar.handleAt : 0
            width: bar.vertical ? bar.width : bar.handleLength
            height: bar.vertical ? bar.handleLength : bar.height
            enabled: bar.showing
            acceptedButtons: Qt.LeftButton
            preventStealing: true
            property real held: 0
            onPressed: mouse => held = bar.vertical ? mouse.y : mouse.x
            onPositionChanged: mouse => {
                if (!pressed || bar.track <= bar.handleLength) return
                const here = mapToItem(bar, mouse.x, mouse.y)
                const along = (bar.vertical ? here.y : here.x) - held
                bar.moved(Math.max(0, Math.min(1, along / (bar.track - bar.handleLength))) * (bar.length - bar.shown))
            }
            onWheel: wheel => wheel.accepted = false
        }
    }
    PageScrollBar {
        vertical: true
        z: 10
        x: Math.min(page.barBox.x + page.barBox.width, page.width) - width
        y: page.barBox.y
        height: Math.min(page.barBox.height, page.height - y) - (horizontalBar.needed ? 12 : 0)
        width: 14
        at: page.scrolled.y; length: page.scrolled.height; shown: page.scrolled.viewHeight
        onMoved: to => page.scrollPageTo(page.scrolled.x, to)
    }
    PageScrollBar {
        id: horizontalBar
        vertical: false
        z: 10
        x: page.barBox.x
        y: Math.min(page.barBox.y + page.barBox.height, page.height) - height
        width: Math.min(page.barBox.width, page.width - x) - 12
        height: 14
        at: page.scrolled.x; length: page.scrolled.width; shown: page.scrolled.viewWidth
        onMoved: to => page.scrollPageTo(to, page.scrolled.y)
    }
    // The smaller box's, inside its edges (as Firefox's), cut to the view.
    PageScrollBar {
        vertical: true
        z: 11
        visible: needed && page.boxScrolled !== null && y < page.height && x > 0
        x: page.boxBarBox.x + page.boxBarBox.width - width
        y: Math.max(0, page.boxBarBox.y)
        // (Short of the corner: a text area's resize grip is there.)
        height: Math.max(0, Math.min(page.boxBarBox.y + page.boxBarBox.height, page.height) - y - 12)
        width: 12
        styleWidth: page.boxBarWidth; styleColor: page.boxBarColor
        alwaysShown: true
        at: page.boxScrolled ? page.boxScrolled.y : 0
        length: page.boxScrolled ? page.boxScrolled.height : 0
        shown: page.boxScrolled ? page.boxScrolled.viewHeight : 0
        onMoved: to => page.scrollBoxTo(page.boxScrolled.x, to)
    }
    PageScrollBar {
        vertical: false
        z: 11
        visible: needed && page.boxScrolled !== null && y > 0 && y < page.height
        x: Math.max(0, page.boxBarBox.x)
        y: page.boxBarBox.y + page.boxBarBox.height - height
        width: Math.max(0, Math.min(page.boxBarBox.x + page.boxBarBox.width, page.width) - x - 10)
        height: 12
        styleWidth: page.boxBarWidth; styleColor: page.boxBarColor
        alwaysShown: true
        at: page.boxScrolled ? page.boxScrolled.x : 0
        length: page.boxScrolled ? page.boxScrolled.width : 0
        shown: page.boxScrolled ? page.boxScrolled.viewWidth : 0
        onMoved: to => page.scrollBoxTo(to, page.boxScrolled.y)
    }

    // The latest lines of this page's console, for the developer tools to begin with
    // (KwebDevConsole.qml): what a page said before they were opened is often what they
    // are opened for. Of the page shown only, and no more than these.
    property var consoleLines: []
    onRequestStarted: (url, method, kind, main, blocked) => { if (main) consoleLines = [] }
    onConsoleMessage: (level, message, url, line, column, time) => {
        consoleLines.push({level: level, text: message, url: url, line: line, column: column, time: time})
        if (consoleLines.length > 200) consoleLines.shift()
        const log = wt.app.pageConsole
        if (level === "error") console.error(log, message)
        else if (level === "warning") console.warn(log, message)
        else console.info(log, message)
    }
}
