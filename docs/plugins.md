# Native plugins

Plugins are optional features that run as part of Kite. Mouse Gestures, Vim Keys,
Picture-in-Picture, Plasma Integration, Reader View, Video Download, Translate and Site Code are plugins that ship with Kite, in `crates/kite/plugins/`. Anyone can write one and
hand it out as a file, and users install it with **Settings → Plugins & Extensions → Install Plugin
from File…**. Users switch plugins on and off there. The toolbar's extensions panel lists those that are on, with a button to their settings.

## Plugins or WebExtensions?

| | Native plugin | WebExtension |
|---|---|---|
| Installed | Compiled in, or from a file | From addons.mozilla.org or a file |
| Can use | Anything in Kite, including QML and internal functions | The `browser.*` API |
| Runs in | Kite's process, **fully trusted** | Isolated pages and worlds, limited by its permissions |
| Compatibility | None promised, internals can change | A stable API |

Prefer a WebExtension when one can do the job. A plugin is for what needs Kite itself, such as its
windows and shortcuts.

## Security

**Nothing limits a plugin once it's on.** It can read saved logins, cookies and history, and see and
change every page, including in private windows. There's no sandbox and no signing, and no review of
what's installed. Installing one is like installing a program, and the install dialog says so.

Kite only makes sure that nothing of a plugin runs before the user agrees:

| Rule | Why |
|---|---|
| Nothing runs until the user turns it on, whatever `defaultEnabled` says | Installing and running are two decisions |
| A file is read and checked before the dialog, and what gets installed is what was read | The file can't change after it was shown |
| Its name, description, version and action names can't contain `<` or control characters | Qt labels render what looks like markup, and an image in there would load just by showing it |
| `icon` has to be an icon theme's name | An address would be fetched just by listing it |
| An archive can't write outside its folder, or create links | Unpacking stays in the plugin's folder |
| It can't take the id of a plugin that ships with Kite | It can't pass for one |

Kite offers no way for a plugin to run an arbitrary program (that would be a way to run anything as you).
Where a plugin needs an external tool, Kite adds a runner locked to that one tool and builds its
arguments itself, so the capability stays bounded (see **Running a program**).

## What a plugin is made of

```
crates/kite/plugins/<id>/
    plugin.json        the manifest, required
    SomeWindow.qml     optional: runs once per browser window while it's on
    SomeSettings.qml   optional: its page in Settings
    page.js            optional: runs in web pages while it's on
    helpers.js         optional: plain logic, ideally with helpers.test.js beside it
```

A plugin can use any of these, and the shipped plugins use most of them. You only need
what your feature needs: a manifest alone is valid, although it doesn't do anything.

## The manifest

| Field | Required | Meaning |
|---|---|---|
| `id` | Yes | The folder's name. Only `a-z`, `0-9` and `-` |
| `name`, `description`, `icon` | Yes | What Settings shows, as plain text. `icon` is an icon theme name |
| `version` | No | Shown when installing |
| `defaultEnabled` | No | On for users who haven't chosen. Default `false` |
| `window` | No | The QML item made once per browser window |
| `app` | No | The QML item made once for the whole browser |
| `settingsPage` | No | The QML item shown under its **Configure** button |
| `siteSettings` | No | The QML item shown in each site's page of Settings → Site Settings |
| `actions` | No | Actions with optional shortcuts. They need `window` |
| `pageScripts` | No | Scripts for web pages |
| `settings` | No | Its settings and their defaults, any JSON. `enabled` and `installation` aren't allowed |

Paths have the form `plugins/<id>/…`, and must be inside the plugin's folder.

**An action** has `id` (`<plugin id>.<name>`), `group` (the heading in Settings → Shortcuts),
`name`, `keys` (a list, can be empty) and `icon`.

**A page script** has these fields:

| Field | Meaning |
|---|---|
| `files` | One or more files, joined in order into one script |
| `worldId` | Which world it runs in. Use `1`, Kite's own. `0` is the page's own, for what only exists there, like `navigator.mediaSession`: the page can reach it, so it gets neither `KITE_PLUGIN_SETTINGS` nor `kitePluginSend` |
| `runsOnSubFrames` | Whether it also runs in frames |
| `injectionPoint` | **Kite's own numbering**: `0` as the document is created, `1` when it's ready, anything else later. Not the numbering of Qt's enum |
| `engines` | Optional: the engines whose pages get it, of `"qtwebengine"` and `"kweb"`. Both if left out. A script that stands in for something one engine lacks belongs to that engine only: in the page's own world, a changed `navigator` or prototype is something bot checks look for |
| `setting` | Optional: one of the plugin's settings. Pages get the script only while that is on. For world `0`, where the script can't look itself |

`kite_core::plugins` checks all of this when the manifest loads, and a test makes it fail the test
run if it's wrong.

## What each part gets

### The app item

For what isn't any one window's. Kite creates it once while the plugin is on, and destroys it when the
plugin is turned off. It's given `app` and `plugin`, as the window item is below. `app` tells it about
downloads with `downloadBegan(id, download, inPrivate)`, `downloadProgress(id, download)`,
`downloadPausedChanged(id, download)` and `downloadEnded(id, download, state)`. To tell the user about a
download itself, instead of Kite's notification, it puts the id in `app.claimedDownloads` when it begins.

### The window item

Kite creates it once per browser window while the plugin is on, and destroys it when the plugin is
turned off, so `Component.onDestruction` is where to tidy up. It has no size and sits in no layout, so
it can't cover the page. Anything it shows, it has to put up itself. It's given three properties:

| Property | What it is |
|---|---|
| `win` | This `BrowserWindow`: `currentTab`, `openTab`, `toast`, `runAction`, `tabById`… |
| `app` | `Main`: `pluginSetting`, `showPreferences`, `shortcutActions`… |
| `plugin` | The manifest, as a JavaScript object |

If the plugin has actions, this item needs a `runAction(id)` function. An action that switches
something on and off can say which it is now with an `actionChecked(id)` function returning `true` or
`false` (`undefined` for the rest): the command palette shows it as On or Off.

To add to a page's context menu, give it a `contextItems(info)` function. `info` says what the menu was
opened on (`linkUrl`, `srcUrl`, `mediaType`, `selectionText`, `editable`, `pageUrl`) and where (`position`,
`{x, y}` in the tab's `pageArea`), and it returns a list of `{title, iconName, run}` or
`{title, iconName, children}`.

To put a button in the address bar, give it a `locationButtons` property: a list of
`{icon, text, highlighted, run(button)}`, kept up to date (for `win.currentTab`, say). `run` gets the
button, to open a popup under it. A new list makes new buttons, which closes a popup on one, so the list
should change only when buttons come or go: `text` and `highlighted` can be functions instead, for what
changes while a button is shown.

The plugin's app item, if it has one, is `app.pluginAppItem(plugin.id)`. It's made alongside the window
items, so look it up once they're all there (`Qt.callLater` in `Component.onCompleted`).

`win.tabOpened(tab)` tells it when a tab is added (those already open are in `win.tabItems`), and
`win.tabClosed(tabId)` when one closes, and `win.pageLoaded(tab)` each time a tab's page has finished
loading. What it shows over a tab's page goes in `tab.pageArea`.

### Downloads of its own

What a plugin saves with a way of its own can be one of Kite's downloads: in the downloads panel, the
Library and Plasma's job list, with pause, cancel and "Try again", going on when its tab is closed. The
app item calls `app.addDownload(plugin, properties, inPrivate)`, with `url`, `downloadDirectory`,
`downloadFileName`, `mimeType` and `how` (what the plugin needs to know to go on with it in a later run; it's
kept in the list), and gets a `PluginDownload` back:

| It has | For |
|---|---|
| `progress(received, total, estimate)` | How far it is, in bytes. `estimate`: the total is only about right |
| `note` | What to show in place of the sizes ("Starting…"); empty again once they tell |
| `complete(path, size)` | The file is there. Its name may differ from the one it began with |
| `fail(why, again)` | It broke off, and why, for the user. `again`: Kite may try again by itself (a lost connection) |

And the app item needs these functions, which are given the `PluginDownload`:

| Function | Is asked |
|---|---|
| `pauseDownload(d)` | To stop for now, keeping what there is |
| `resumeDownload(d)` | To go on: with a paused one, one that failed, or one of an earlier run (then `url`, `how`, `downloadDirectory` and `downloadFileName` are all there is to know it by) |
| `cancelDownload(d)` | To stop, and take away what there is of the file |

`plugins/youtube-download/YouTubeDownloadApp.qml` does it with yt-dlp.

### The settings page

It's given `app` and `plugin`, and is shown under the **Configure** button:

| Call | Does |
|---|---|
| `app.pluginSetting(plugin, "key")` | Reads a setting, falling back to the default in the manifest |
| `app.setPluginSetting(plugin, "key", value)` | Stores it |

They're stored as `plugins.<id>.<key>`, and whether it's on as `plugins.<id>.enabled`, with everything
else in the settings file. To react to a change, connect to `Browser.settingChanged`.

The page sits in the same column as Kite's own Settings pages. To look like them, it can be built from
the same pieces, all in `org.kde.kite`:

| Type | Is |
|---|---|
| `SettingsSectionHeader` | A section's title, with a line after it |
| `SettingsForm` | A section's form (`Kirigami.FormLayout`); the forms of a page line up their labels |
| `SettingsHint` | What a setting does, in small text under it |
| `SettingsSearchField` | A search field for what the page lists (`Kirigami.SearchField`). Ctrl+F goes to it, and from it to the search for all settings |
| `SettingsListRow` | A row of a list, highlighted under the pointer; it holds one `RowLayout` |
| `SettingsRowButton` | A row's icon button, its `text` as a tooltip (`edit-delete` to remove the row) |

### The site settings section

Shown in each site's page of **Settings → Site Settings** while the plugin is on, after Kite's own
sections. It's given `app`, `plugin` and `host`, and the page talks to it as to its own fields:

| It has | The page |
|---|---|
| `load(site)` | Calls it with what is stored for the site (`Browser.siteSettings(host)`) when the page opens and after Apply |
| `changed` | Reads it, with its own fields', to enable **Apply** and **Cancel** |
| `save(host)` | Calls it on **Apply**, before it tells the windows that the site changed |

Kite's own custom CSS and JavaScript are built this way (`plugins/site-code/`), stored with
`Browser.setSiteText(host, "css" | "js", text)`, which knows only Kite's own site texts. A plugin's own
data for a site goes in its settings, keyed by `host` (`app.setPluginSetting`).

### Pictures and text from outside

An `Image`, or a `Text` with an `<img>` in it, doesn't fetch anything from the network: QML would do that
past the content blocker, the proxy and private windows. Ask for a picture yourself (`XMLHttpRequest`) and
show it as a `data:` address. A text that isn't your own (a page's title, a file's name) needs
`textFormat: Text.PlainText`, or it is drawn as markup.

### Running a program

Plugins can't. There's no general way to start a program, on purpose: a plugin is fully trusted
(see **Security**), so a "run any program" door would be a way to run anything as you, which the rest of
a plugin's reach (reading pages, settings, the network) does not add up to. When a plugin needs a
specific tool, Kite adds a runner locked to that tool, and nothing else.

The one so far is `YtDownloader` (in `org.kde.kite`), for the Video Download plugin. It runs only
`yt-dlp`, found on `PATH` or in the home folder beside the AppImage (never a path a plugin names), and Kite builds every argument: a plugin asks it
to save a URL at a quality into a folder, Kite checks the URL is a YouTube video or a post on X (Twitter)
and rebuilds it, checks the quality against a fixed list, and runs yt-dlp with arguments it wrote, and
without any configuration file (`--ignore-config`: yt-dlp reads one from the folder it saves to, and such a
file can name a program to run; the user's own yt-dlp configuration is left out with it). For a post on X,
yt-dlp may use only its parts for X (`--use-extractors`): it follows the link in a post that has no video,
and the post's author could name any address there, one in the user's own network included. So the most a
plugin can make it do is save a video from these two sites; it can't be turned into a way to run something
else. Adding a tool means adding a runner like it in Rust (`crates/kite/src/ytdlp.rs`), not a general one.

`Translator` (in `org.kde.kite`, `crates/kite/src/translator.rs`) is the same idea for the Translate
plugin, though it starts no program: it translates text between two languages on the computer
(`kite_core::translate`, Firefox's models run by the `fxtranslate` engine), lists and removes the models
on disk, and downloads the models Mozilla's list names for a pair of languages, from where the list
says, checked against its hashes, into Kite's own folder for them. A plugin can't make it fetch an
address or write a file of its choosing.

### Page scripts

Each one gets two things that nothing else has:

| Name | What it is |
|---|---|
| `KITE_PLUGIN_SETTINGS` | The plugin's settings **as they were when the page loaded** |
| `kitePluginSend(message)` | Sends any JSON-compatible value to the window |

The script is wrapped in a function, so its variables are private. To be callable from QML, it has to
put something on `globalThis`. World `1` is shared with Kite's other scripts, so use a name that won't
clash, starting with `__kite`.

Scripts apply to pages loaded **after** the plugin is switched on or a setting changes. Tabs already
open need a reload, unless the plugin handles them itself (Vim Keys does).

### Talking between them

| Direction | How |
|---|---|
| Page script to window | `kitePluginSend(m)`, which arrives as `win.pluginMessage(tab, {plugin, m, document})`. Every plugin's window item hears every message, so **check `message.plugin`** first |
| Window to page script | `tab.runInMainFrame(code, answer => …)` for the page itself, or `tab.runInFrames(code, (frame, result, top) => …)` for all frames with their results (`top`: the answer is the top frame's); it returns how many frames it asked. In kweb's pages the frames run the code, but only the page answers |
| Window to the page script that sent a message | `tab.runInDocument(message.document, code)`. In kweb's pages this is the only way into a frame of another site, such as an embedded player, which `runInFrames` doesn't reach. QtWebEngine's messages have no `document`, and the code runs in all frames, so it should check that it is meant (the media controls send a random name for each frame) |

**Page content is untrusted.** The page can't forge the messages, but what your script reads from it
can be anything, and it can imitate whatever a world `0` script tells yours through the DOM. Treat it as text. Never put it into code you run, or into markup.

## Handing out a plugin

Zip the plugin's folder, or what's in it:

```sh
cd crates/kite/plugins/word-count && zip -r ../../../../word-count.zip .
```

The result is what users pick in **Install Plugin from File…**. It's unpacked to
`~/.local/share/kite/plugins/<id>/`, shared by all profiles, and stays off until the user turns it on.
Whether it's on, and its settings, are per profile.

The plugin's folder needs nothing else. Keep the paths in `plugin.json` the same
(`plugins/<id>/…`), and sibling files and `.js` imports work as usual. It can `import org.kde.kite` for
the singletons. Add a `version` to the manifest, since the dialog shows it.

**To update it,** install a newer file with the same `id`. Its files are replaced and its settings
stay. The new version runs after restarting Kite, because Qt keeps what it has loaded.

**To remove it,** use its **Remove…** button. That deletes it for all profiles, and its settings in the
current profile.

**If a plugin causes trouble,** start Kite with `kite --no-plugins`. No plugin runs in that session,
shipped or installed, and what's stored about them doesn't change. They stay listed in Settings, where the
ones you installed can be removed. One with invalid QML only logs an error. One with a broken manifest is
skipped, with the reason in the log.

**Kite makes no compatibility promise.** A plugin uses Kite's internals, so a new version of Kite can
break it. Test yours against each release.

## Shipping a plugin with Kite

Only for plugins that are part of Kite itself. Its files are compiled in, so two lists in
`crates/kite/src/browser.rs` have to know it:

| List | Add |
|---|---|
| `builtin_plugins()` | Its `plugin.json`. Always |
| `PLUGIN_FILES` | Each page script file. Only if it has any |

The test `plugins_are_valid_and_complete` fails if you forget either, or if a named file doesn't exist.
QML files are picked up by `build.rs` by themselves. **Their names must be unique across all of Kite**,
so start them with the plugin's name. (An installed plugin's files aren't part of Kite's QML module, so
this only applies here.)

## Example: Word Count

This plugin counts the words on the current page and estimates a reading time. It shows every part:
an action with a shortcut, a page script, a message back, a setting and a settings page.

Make a folder called `word-count` with these four files.

**`plugins/word-count/plugin.json`**

```json
{
    "id": "word-count",
    "name": "Word Count",
    "description": "Counts the words on a page and estimates how long it takes to read, with Ctrl+Shift+L.",
    "icon": "accessories-text-editor",
    "defaultEnabled": false,
    "window": "plugins/word-count/WordCountWindow.qml",
    "settingsPage": "plugins/word-count/WordCountSettings.qml",
    "actions": [
        {"id": "word-count.show", "group": "Page", "name": "Count words on this page", "keys": ["Ctrl+Shift+L"], "icon": "accessories-text-editor"}
    ],
    "pageScripts": [
        {
            "files": ["plugins/word-count/page.js"],
            "worldId": 1,
            "runsOnSubFrames": false,
            "injectionPoint": 0
        }
    ],
    "settings": {
        "wordsPerMinute": 200
    }
}
```

**`plugins/word-count/page.js`** does the counting, because only a script in the page can read it.

```js
globalThis.__kiteWordCount = () => {
    const text = document.body ? document.body.innerText : ""
    const words = text.split(/\s+/).filter(w => w).length
    const minutes = Math.ceil(words / KITE_PLUGIN_SETTINGS.wordsPerMinute)
    kitePluginSend({cmd: "counted", words: words, minutes: minutes})
}
```

**`plugins/word-count/WordCountWindow.qml`** runs the action and shows the answer.

```qml
import QtQuick

// Word Count in one browser window.
Item {
    id: root
    property var win
    property var app
    property var plugin

    function runAction(id) {
        if (id === "word-count.show" && win.currentTab)
            win.currentTab.runInMainFrame("globalThis.__kiteWordCount && __kiteWordCount()")
    }
    Connections {
        target: root.win
        function onPluginMessage(tab, message) {
            // Every plugin's window hears every message.
            if (message.plugin !== root.plugin.id || message.m.cmd !== "counted") return
            if (tab === root.win.currentTab)
                root.win.toast(message.m.words + " words, about " + message.m.minutes + " min to read", root.plugin.icon)
        }
    }
}
```

**`plugins/word-count/WordCountSettings.qml`** is its page in Settings.

```qml
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kite

// Settings → Plugins & Extensions → Word Count.
ColumnLayout {
    id: root
    property var app
    property var plugin
    spacing: Kirigami.Units.largeSpacing

    SettingsSectionHeader { text: "Reading Time" }
    SettingsForm {
        QQC2.SpinBox {
            Kirigami.FormData.label: "Words read per minute:"
            from: 50
            to: 1000
            stepSize: 10
            value: root.app.pluginSetting(root.plugin, "wordsPerMinute")
            onValueModified: root.app.setPluginSetting(root.plugin, "wordsPerMinute", value)
        }
        SettingsHint { text: "How long a page takes to read is worked out from this." }
    }
}
```

Zip it and install it:

```sh
cd word-count && zip -r ../word-count.zip .
```

1. Open **Settings → Plugins & Extensions**, choose **Install Plugin from File…** and pick
   `word-count.zip`.
2. Read the warning and choose **Install**, then switch on **Word Count**.
3. Reload the page you want to count, since open pages don't have the script yet.
4. Press **Ctrl+Shift+L**. A message at the bottom of the window shows the count.

To ship it with Kite instead, put the folder in `crates/kite/plugins/` and add these lines to
`crates/kite/src/browser.rs`, as described in [Shipping a plugin with Kite](#shipping-a-plugin-with-kite).
This one goes in `builtin_plugins()`:

```rust
        include_str!("../plugins/word-count/plugin.json"),
```

And this one in `PLUGIN_FILES`:

```rust
    ("plugins/word-count/page.js", include_str!("../plugins/word-count/page.js")),
```

Then check it with `cargo test -p kite plugins_are_valid_and_complete`.

There's nothing else to wire up. Because of what it declares, the plugin also has:
- a row in the toolbar's extensions panel while it's on, with a button to its settings
- a **Configure** button in Settings
- its action in **Settings → Shortcuts**, where users can change the keys
- an entry in the command palette, both to switch it and to run the action

## Going further

The existing plugins are the best reference:

| Look at | To see |
|---|---|
| `plugins/pip/` | A small window item, a separate window shared by the whole browser, and page scripts reporting what they find, one for each engine |
| `plugins/gestures/` | The window item using a hook in `bootstrap.cpp`, tested logic in `strokes.js`, and a large settings page |
| `plugins/vim-keys/` | Frames, updating already open tabs, its own `VimBar.qml`, and a page script built from several files |
| `plugins/plasma-integration/` | A page script in the page's own world beside one in Kite's, context menu items, and talking to the desktop (`kite_core::plasma`) |
| `plugins/youtube-download/` | An address bar button with a popup (`locationButtons`), work shared by all windows in its app item (`app.pluginAppItem`), downloads of its own in Kite's list (`app.addDownload`), and a tool-locked runner (`YtDownloader`, `crates/kite/src/ytdlp.rs`) instead of a general one |
| `plugins/translate/` | A context menu item (`contextItems`, placed by `info.position`), a panel over the page in `tab.pageArea`, an engine shared by all windows in its app item, and a bounded runner that isn't a program (`Translator`) |
| `plugins/reader-view/` | A part in every tab (`win.tabOpened`, `tab.pageArea`), scripts run in pages only when needed (`Browser.pluginFile`), a settings page sharing its controls with the page's, and a service Kite keeps for it (`kite:reader`, `kite_core::reader`) |

If a plugin needs something Kite doesn't offer, add it to Kite (a hook in `BrowserWindow.qml`, say) and
use it from the plugin. For a plugin shipped with Kite, put the feature's logic in the plugin's folder, so
that nothing of it runs while it's off.
