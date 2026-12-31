# Where the interface is defined

All paths are under `crates/kite/qml/`, except for plugins. QML files are compiled into the
`org.kde.kite` module, so they can use each other by name.

## Windows

| Window | File | Opened by |
|---|---|---|
| Browser window | `BrowserWindow.qml` | `Main.newWindow` |
| Settings | `PreferencesWindow.qml` | `Main.showPreferences(page, text)` |
| Extensions | `AddonsWindow.qml` | `Main.showAddons` |
| Library (history, bookmarks and downloads) | `LibraryWindow.qml` | `Main.showLibrary(page)` |
| Page Info (a tab's page: what it is made of, its pictures and media, all its site's permissions, its connection and what Kite keeps of the site), laid out like the Library | `PageInfoWindow.qml` | `Main.showPageInfo(tab, section)` |
| Media saver, never shown: a QtWebEngine view of the page's profile (for a page shown by kweb, of the profile such a tab would have there) that fetches what Page Info's Media list is asked to save (`mediafile.js` names the files) | `MediaSaver.qml` | `Main.saveMedia(profile, items)` |
| Blocked requests of a site, from the blocker's menu | `BlockedRequestsWindow.qml` | `LocationBar.qml` |
| JavaScript popups | `PopupWindow.qml` | `Main.qml` (`openPopup`), from `WebTab.onNewWindowRequested`: it stays when that tab is closed (`kwebt/popupkeep.py`) |
| Extension options | `ExtensionOptionsDialog.qml` | `Main` |
| Extension login flow | `AuthFlow.qml` | `Main` |
| Picture-in-picture | `plugins/pip/PipWindow.qml` (in kweb's pages `KwebVideoView.qml` in it: the video alone) | `Main.startPip`; `Main.openVideoWindow` for kweb |
| Profile picker | `crates/kite/cpp/profiles.cpp` | `kite --pick-profile`, its own process |

The profile picker is Qt Widgets, not QML (it runs before QtWebEngine starts). It shows each
profile as a card (`CardDelegate`, `CardList`): its picture in a circle, its name, and under the name
what there is to say about it ("Child's profile", "Default profile", "Open"). The cards are as wide
as their share of the row, as many beside each other as fit. A profile's picture is set with
"Picture…" (also in the card's context menu, and in the New Profile dialog): `PictureDialog` opens an
image file (or takes one dropped on it), which is dragged and zoomed under a round opening
(`CropCanvas`: the wheel, the slider, or the arrow keys and +/−); what's in the opening is kept as
`avatar.png`, 256 pixels a side, in the profile's directory (`Profiles::set_avatar` in kite-core).
Without a picture a card shows a figure drawn in the colour scheme's accent colour. With parental
controls, the picture of a child's profile is anyone's to change; another profile's takes the parent
password, like its name. Kite's own windows show the same pictures in the Profiles menu and the
command palette, through the image provider `image://kiteprofile/<anything>/<name>` in
`cpp/bootstrap.cpp` (what's before the name makes the address a new one, so a changed picture is
asked for again).

Every profile can be renamed while it isn't open, the default one too. The default profile is the
one that opens when none is asked for; it's always there, listed first, can't be deleted and can't be
a child's. It's named "default" until it's renamed. Its name is then the `default` entry of
`profiles.json`, and `--profile default` still opens it (`Profiles::resolve`), which is why no other
profile can be named "default" from then on. Without that entry (the file removed, say), a profile
named "default" is the default one again.

Settings, Extensions and Library are based on `ManagerWindow.qml`, and only one of each is
open at a time (`Main.showSingleton`).

## The browser window

```
BrowserWindow.qml
├─ header
│  ├─ BrowserMenuBar         optional classic menu bar
│  ├─ TabStripSlot           tab bar, when above the address bar
│  ├─ NavigationToolbar      built from the "toolbar.items" setting
│  │  ├─ LocationBar         address bar and its icons
│  │  ├─ ExtensionButtons    extensions button and pinned extensions
│  │  └─ DownloadsButton     downloads button and its panel: those under way and newly ended
│  ├─ BookmarksBar
│  └─ TabStripSlot           tab bar, when below the address bar
├─ SideTabs (left and right) vertical tab list (TabStrip inside)
├─ splitView
│  ├─ Sidebar
│  ├─ content                left pane
│  │  ├─ the WebTabs of the pane (z: -1)
│  │  ├─ FindBar, statusBubble, toastBox
│  └─ rightContent           right pane, in split view
├─ footer: TabStripSlot      tab bar, when below the page
└─ not in the layout: MainMenu, TabSearch, CommandPalette, ExtensionPopup,
   historyMenu, groupMenu, SessionDialogs, CustomizeToolbarDialog, plugin window items
```

`TabStripSlot.qml` holds a horizontal `TabStrip.qml`, which shows `TabButton.qml`s. In split view it
holds one strip per pane. The tab bar's place comes from the `tabs.position` setting. Kite draws the tabs
itself; with `tabs.styleDrawn`, a horizontal tab's shape comes from the application style instead
(`StyledTab.qml`, qqc2-desktop-style's `StyleItem`), and Kite keeps its own when that isn't installed.
When Qt can't load the style the desktop names (`kdeglobals`' `widgetStyle`: not installed, or only on
the system for the Flatpak), it quietly draws with Breeze; Settings → Tabs says so under the setting
(`cpp/desktopstyle.cpp`, the QML singleton `DesktopStyle`).

A tab's drag is `TabButton.qml`'s `dragHandler`. Along its strip it reorders the tab. In split view,
over the other pane's strip or page, it moves the tab there (`BrowserWindow.paneDropAt`, `dragToPane`).
Away from the tab bar, or outside the window, it gives the tab a window of its own (`tabTearAt`,
`moveTabsToNewWindow`): the new window opens the page again, since a view can't change windows.

Each `WebTab.qml` holds the page's own overlays: the certificate warning, permission prompts,
`AutofillPopup.qml`, the bars that offer Widevine and a speech model (`WidevineBar.qml`,
`SpeechModelBar.qml`). Plugins put theirs in its `pageArea` (Reader View's controls).

## Menus

There's no shared menu definition: **the main menu, the menu bar and the tab menu are written
separately**. A new command needs adding to each one where it belongs.

| Menu | Opened by | Defined in |
|---|---|---|
| Main menu (☰) | The toolbar's menu button | `MainMenu.qml`, through `BrowserWindow.openMainMenu`. The About window is `AboutWindow.qml` (`Main.showAbout`), KDE's About page |
| Classic menu bar (File, Edit, View…) | Setting, or tapping Alt | `BrowserMenuBar.qml` |
| Page context menu | Right-click on a page | `PageContextMenu.qml`, including extensions' `menus` entries |
| Tab context menu | Right-click on a tab | `TabButton.qml` |
| Tab bar options | Right-click on the tab bar | `TabBarMenu.qml`, also a submenu of the tab menu |
| Tab group menu | A group's chip or header | `groupMenu` in `BrowserWindow.qml` |
| Toolbar context menu | Right-click on the toolbar | `toolbarMenu` in `NavigationToolbar.qml` |
| Bookmarks button | The toolbar's bookmarks button | `bookmarksMenu` in `NavigationToolbar.qml` |
| Back and forward history | Holding Back or Forward | `historyMenu` in `BrowserWindow.qml` |
| Bookmark folders | Everywhere bookmarks are listed | `BookmarkFolderMenu.qml` (loads itself recursively) |
| Containers, profiles, sessions | Submenus of the above | `ContainerMenu.qml`, `ProfileMenu.qml`, `SessionMenu.qml` |
| Send to Session | Submenu of the tab menu and of a tab group's menu | `SendToSessionMenu.qml`, `BrowserWindow.sendTabsToSession` |
| Address bar's menu, with Paste and Go (Ctrl+Shift+V) and Clear All | Right-click in the address bar, or the menu key | `LocationBarMenu.qml`, through `LocationBar.openMenu`, in place of the desktop style's own |
| Extension's menu | Right-click on an extension's button | `extMenu` in `ExtensionButtons.qml` |
| Library's lists | Right-click in the Library | `LibraryWindow.qml` |

### Address bar icons (`LocationBar.qml`)

| What the user sees | Defined as |
|---|---|
| Suggestions under the address | `popup` |
| Security icon: site info, "Your connection to this site is encrypted", View Certificate, the permissions the site is allowed or is using (and "Autoplay" where something was kept from playing by itself), All Permissions and Page Info | `siteInfo` |
| Key icon: saved logins | `keyMenu` |
| Shield icon: content blocker | `shieldMenu` |
| Star: add or edit a bookmark | `bookmarkPopup` |
| "kweb" (which engine shows the tab), camera and microphone in use, Site Settings, plugins' buttons, private window icon | In the same file |

## Command bars

`CommandBar.qml` is the search field and list that both of these use:

| Bar | File | Where its rows come from |
|---|---|---|
| Command palette (Ctrl+Shift+P) | `CommandPalette.qml` | `Main.shortcutActions`, sessions, profiles, plugins, and settings from `palette.js` |
| Tab search (Ctrl+Shift+E) | `TabSearch.qml` | The open tabs of all windows |

Matching and ranking are in `fuzzy.js` and `CommandBar.refresh`. A setting's score is weighted by
`SETTING_WEIGHT` in `palette.js`, so actions come first. In a child's profile (parental controls),
settings it may not change, and plugins it may not switch, aren't listed.

## The panels and popups

| What | File |
|---|---|
| Extensions panel (extensions, and active plugins with their settings) | `ExtensionButtons.qml` |
| An extension's popup | `ExtensionPopup.qml` |
| Sidebar: bookmarks, history, an extension's panel | `Sidebar.qml` |
| Find in page | `FindBar.qml` |
| Reader view controls | `plugins/reader-view/ReaderViewControls.qml` |
| Form and password suggestions | `AutofillPopup.qml` |
| A tab's page when kweb shows it | `KwebPage.qml` |
| kweb's developer tools | `KwebDevTools.qml`, with a `KwebDev….qml` for each of its parts |

## Dialogs

| Dialog | File |
|---|---|
| Add an extension? | `InstallDialog.qml` |
| An extension asking for permissions | `PermissionDialog.qml` |
| HTTP and proxy login | `AuthDialog.qml` |
| Master password | `MasterPasswordDialog.qml` |
| The parent password (parental controls) | `ParentPasswordDialog.qml` |
| The last crash's report | `CrashReportDialog.qml` |
| Block Element, a panel over the page | `ElementPicker.qml` |
| Before Widevine is downloaded | `WidevineDialog.qml` |
| A page's file input | `PageFileDialog.qml` |
| `alert`, `confirm` and `prompt` of a page kweb shows; its date and time inputs | `KwebDialog.qml`; `KwebPicker.qml` |
| Save, rename and manage sessions, name one for tabs sent to it | `SessionDialogs.qml` |
| Customize Toolbar | `CustomizeToolbarDialog.qml` |
| Where to save a page, a tab's file, a download or a medium of Page Info's list | `SaveDialog.qml`, one made for each question by `Main.askSaveAs` (asked again, a dialog proposes the last file picked where dialogs come from the desktop portal, as in the Flatpak) |
| Print | `crates/kite/cpp/print.cpp` (Qt's own dialog) |
| Rename a tab group, open a file | `BrowserWindow.qml` |

## Settings pages

The list is `pages` in `PreferencesWindow.qml`, and each page is a `Component` in that file:

General, Appearance, Tabs, Browsing, Web Engine, Search Engines, Privacy, Passwords, Content Blocking, Downloads, Site
Settings, Plugins & Extensions, Shortcuts, and Parental Controls (its own file, `ParentalPage.qml`;
see [parental-controls.md](parental-controls.md)). In a child's profile that may not change
settings, only Appearance, Tabs, Site Settings, Shortcuts and Parental Controls can be used, and
on Plugins & Extensions the settings of plugins that are on; the other pages are shown disabled,
with a padlock in the list (`pageLocked`).

Every page is built from the same pieces, defined at the top of `PreferencesWindow.qml`, so they
look alike: a centred `PageColumn` of the same width on every page, a `SectionHeader` (title on the
left, a line after it) for each group, a `Form` (a `FormLayout` lining up its labels with the page's
other forms) under it, `Hint` for the text under a setting, `Check` for a setting's checkbox,
`ListRow` and `RowButton` for the rows of a list, and `UserAgentField`. Changes wait in `pending`
until the `ApplyBar` at the bottom applies them; a page's own buttons can go on the bar's left.

A search field above the sidebar finds what the pages say: their settings, choices,
section titles and the hints under settings, also those of plugins' settings pages (on Plugins &
Extensions) and of Parental Controls. While it has text the sidebar lists only the pages with
matches, each with how many; Enter or a click opens one, scrolled to its first match, which is
marked for a moment. What it searches is read from the pages' QML as Kite has it
(`kite_core::settings_index`, `Browser.settingsIndex`; a test checks it finds every page), and
the command palette offers the same settings, opening the page at them
(`Main.showPreferences(page, text)`).

Ctrl+F goes to that field, or first to the page's own where it has one (a `SettingsSearchField`:
Shortcuts, Passwords, Search Engines, Manage Cookies, Vim Keys …) and from there to the one above
the sidebar; their tooltips say so. It is one shortcut of the window's (`PreferencesWindow.find`).
A `Kirigami.SearchField` takes Ctrl+F for itself, and of two shortcuts with the same key Qt runs
neither, so where a window has its own use for it, or two such fields, they get
`focusSequences: []`: in the browser window, where it is Find in Page, too.

Submenus are pages pushed on top of them. Most are in the same file, such as a site's settings, a
start page file, a plugin's settings and, with `kite --debug`, Dangerous Sites' lists. Two have
files of their own:

| Page | File |
|---|---|
| Manage Cookies | `CookiesPage.qml` |
| Manage Certificate Exceptions | `CertificatesPage.qml` |
| A plugin's settings | `plugins/<id>/…`, see [plugins.md](plugins.md) |

## Small pieces

| Piece | File |
|---|---|
| Tab icon | `TabIcon.qml` |
| The × on tabs | `CloseButton.qml` |
| What small question windows have in common (as high as their text, Esc is "no") | `QuestionWindow.qml` |
| A tool button whose icon stays readable while pressed | `KiteToolButton.qml` |
| The keys held at a click (Ctrl for a new tab) | `ClickKeys.qml` |
| The purple of private windows on an item | `PrivateColors.qml` |
| The items the toolbar can show | `ToolbarItems.qml` |
| Tab tree and group logic (tested with node) | `tabtree.js` |
| The start-up screen of a crashed tab or a page that could not be loaded, with its prompt and Zork I | `PostScreen.qml`; its words in `postscreen.js` (tested with node); the logo in letters in `postlogo.js`, written by `postlogo.py` |
| What copying an error page gives (the start-up screen, the plain crash message, the certificate warning, the menu on an engine's own error page) | `WebTab.copyErrorReport`, `CopyReportButton.qml`; the report is `crates/kite/src/errorreport.rs` |

## Actions and shortcuts

Keyboard shortcuts, the palette and the Shortcuts page all use one list: `coreActions` in `Main.qml`,
plus the actions of plugins that are on. `BrowserWindow.runAction(id)` runs them. To add one, see
[Common changes](architecture.md#common-changes).

Pages that aren't QML, such as `kite:start`, `kite:reader` and `kite:certificate`, are generated in
Rust. See [A kite: page](architecture.md#a-kite-page).
