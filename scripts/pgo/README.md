# Building with a profile

`scripts/pgo.sh` makes a release build of Kite with profile-guided optimization: kweb is built once with
counters in it, draws the training pages, and everything is built again with what was counted. The compiler
then knows which branches are taken and which functions run together, and lays the code out for that. It is
the one change that made every part of kweb faster at once (`docs/kweb.md`, "Speed").

    scripts/pgo.sh                   # target/pgo/use/release/kite (and examples/shot, for measuring)
    PGO_STEP=train scripts/pgo.sh    # one step only: gen, train or use
    PGO_PACKAGE=1 scripts/pgo.sh     # Kite alone, and the counting build deleted in between (disk space)

The releases are built with it: the Flatpak's manifest runs it in its build sandbox, without the network
(Speedometer is one of its sources), and the AppImage's workflow has `build-appimage.sh --pgo`. A training page
that does not end well is drawn again, twice at most; then the build fails, as it does when Kite turns out not to
have been built with the profile. So a release is never one without, unnoticed.

It needs `llvm-profdata` of an LLVM no older than rustc's (LLVM's tools, or `rustup component add
llvm-tools`), `python3`, and once the network, for Speedometer.

## What it is trained with

What the training never runs gains nothing, and may lose: LLVM would make it small rather than fast (the
script tells it not to). So Speedometer alone would not do: it has no worker, no storage and no WebGL. `pages/` has the rest of an ordinary day:

| Page | What it does |
|---|---|
| `document.html` | Reading: text in several scripts, tables, floats, grid, flex boxes, columns, forms, a sheet of 900 rules nobody needs, scrolling, themes, a changing width |
| `dom.html` | Applications: lists built in three ways, sorted and thrown away, events, observers, shadow trees, selectors, ranges, editing |
| `drawing.html` | 2D canvases, SVG charts, CSS animations, filters, clips, PNG, JPEG and WebP written and read, WebGL |
| `data.html` | Requests, JSON, streams, workers, IndexedDB, cryptography, WebAssembly, dates, sound that is not played |

A page works for 7 seconds by itself and then sets its title to "done". A new part of the engine that is to be
fast belongs in one of them.

The profile is not in the repository: it is for one compiler, one set of crates and features, and is ignored,
without a word, where those differ. Kite and `shot` built by two commands differ already (cargo gives a crate
the features of what it is asked for), so the script builds them in one, and looks afterwards whether Kite has
the crates of the profile.

## Whether it is any good

`target/kite-test/site/untrained1.html` times eighteen things that no training page did when it was written
(formulas, vertical text, XML, RSA, sound filters …; AES and WebP are trained since): none may be slower than
in the plain build. On 2026-12-22 they took 0.925 of the time (the least 0.75, the most 1.02). In Speedometer
3.1 Kite went from 15.1 to 17.7 that day, 2.1 of it by the profile. The program is 1.7 % larger. From nothing,
the whole takes nine minutes on 24 processor threads, where the plain build takes four. The Flatpak's
build on four (as GitHub's machines have) took 20 minutes: 8.6 for the build that counts, less than one for the
training, 11 for the second; 6.3 GB of memory and 6.2 GB of disk at most.

On real sites (2026-12-22, the same code with and without the profile, `perf/sites`): loading eight of them took 6 %
less processor time (95 % range 4 to 8 %), the page's own thread 7 % less; in Kite's window, with the content blocker,
5 % less for loading (2 to 8 %) and 7 % less for scrolling (3 to 11 %). The number of frames and the time until a page
had loaded did not differ measurably: most of that is the network.
