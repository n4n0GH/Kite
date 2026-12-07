import QtQuick
import org.kde.kite

// Translate for the whole browser: the one translator (Kite's offline engine, see
// translator.rs), so a model loaded for one window serves them all, and the
// downloads, which go on whichever window started them. The panel is in
// TranslateWindow.qml.
Item {
    id: root
    property var app
    property var plugin

    // The languages there are models for, [{code, name}] sorted by name; asked for
    // when first needed. `offline`: from the copy kept last time.
    property var languages: []
    property bool offline: false
    property string languagesError: ""
    property bool languagesLoading: false
    function ensureLanguages() {
        if (languagesLoading || (languages.length > 0 && !offline)) return
        languagesLoading = true
        languagesError = ""
        translator.listLanguages()
    }
    function codes() { return languages.map(l => l.code) }
    function name(code) { return translator.languageName(code) }
    function detect(text) { return translator.detect(text) }

    // Downloads under way, by "src>trg": {done, total}. Replaced, not changed in place.
    property var downloads: ({})
    signal downloadEnded(string src, string trg, string error)
    function download(src, trg) {
        const d = Object.assign({}, downloads)
        d[src + ">" + trg] = {done: 0, total: 0}
        downloads = d
        translator.download(src, trg)
    }

    // Answers by request: what a pair still needs, and translations.
    property var preparing: ({})
    function prepare(src, trg, done) {
        const key = src + ">" + trg
        const waiting = preparing[key] || []
        preparing[key] = waiting.concat([done])
        if (waiting.length === 0) translator.prepare(src, trg)
    }
    property int nextId: 1
    property var waiting: ({})
    function translate(text, src, trg, done) {
        const id = nextId++
        waiting[id] = done
        translator.translate(id, text, src, trg)
        return id
    }
    // A model removed in Settings: let go of what is loaded.
    function forget() { translator.forget() }

    Translator {
        id: translator
        onLanguages: (json, offline, error) => {
            root.languagesLoading = false
            root.languages = JSON.parse(json)
            root.offline = offline
            root.languagesError = error
        }
        onPrepared: (src, trg, bytes, error) => {
            const key = src + ">" + trg
            const waiting = root.preparing[key] || []
            delete root.preparing[key]
            for (const done of waiting) done(bytes, error)
        }
        onProgress: (src, trg, done, total) => {
            const d = Object.assign({}, root.downloads)
            d[src + ">" + trg] = {done: done, total: total}
            root.downloads = d
        }
        onDownloaded: (src, trg, error) => {
            const d = Object.assign({}, root.downloads)
            delete d[src + ">" + trg]
            root.downloads = d
            root.downloadEnded(src, trg, error)
        }
        onTranslated: (id, text, error) => {
            const done = root.waiting[id]
            delete root.waiting[id]
            if (done) done(text, error)
        }
    }
}
