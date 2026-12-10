# Kite developer documentation

| Read this | For |
|---|---|
| [in-plain-words.md](in-plain-words.md) | The short version of all of these, for readers who don't write Rust, QML or C++ every day: what the parts are, what happens when, and the words the code uses |
| [architecture.md](architecture.md) | The core components, how Rust, C++ and QML are glued together, and how the main things flow through them |
| [ui.md](ui.md) | Which file defines which window, menu, dialog and settings page |
| [parental-controls.md](parental-controls.md) | Child profiles: the parent password, the lists of blocked sites, safe search, what a child's profile may do, and what none of it holds against |
| [plugins.md](plugins.md) | The native plugin system: writing, handing out and installing plugins, with a complete example |
| [kweb.md](kweb.md) | kweb, Kite's own web engine on Servo (experimental, off by default): how it is put together, what works, what is missing against QtWebEngine, and what extensions and plugins need from it |
| [kweb-status.md](kweb-status.md) | What kweb supports: the kinds of `<input>` and every CSS property, each as supported, partial or not (written by `kweb-status/make.py`) |
| [performance.md](performance.md) | Kite measured against Falkon and Firefox (November 2026): startup, memory, idle CPU, Speedometer, and what the measuring changed in Kite |

What Kite can do, and how to build and package it, is in the [main README](../README.md).
How it compares with other browsers is in [FEATURE_COMPARISON.md](../FEATURE_COMPARISON.md).

These pages name files and functions rather than line numbers, so they stay useful as the code
moves. If you rename something they mention, update them too.
