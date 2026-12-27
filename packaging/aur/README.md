# Kite on the AUR (drafts)

Two packages, as asked for in issue #7. Neither is published: the AUR needs an account
of the maintainer's with an SSH key, and each package lives in a git repository of its
own there (`ssh://aur@aur.archlinux.org/<name>.git`), holding the `PKGBUILD` and the
`.SRCINFO` that `makepkg --printsrcinfo` writes from it.

**On hold (2026-12-13):** the AUR is not registering new accounts for now, after a
flood of new accounts made to attack it. Check from time to time whether registration
(aur.archlinux.org/register) is open again; until then nothing can be published.

The name is `kite-browser`: the AUR has other programs called Kite (a Kubernetes
dashboard, a trading terminal), and plain `kite` would read as one of them.

| Package | What it installs | For each release |
|---|---|---|
| `kite-browser-bin` | The release's AppImage in `/opt/kite-browser`, started by `/usr/bin/kite`; the desktop file, icon and metainfo from the tag | `pkgver`, the AppImage's checksum (the release lists it as the asset's digest) |
| `kite-browser` | Kite built from the tag's source against Arch's Qt, KDE Frameworks and GStreamer | `pkgver`, the tarball's checksum; `_pdfjs`/`_mozjs`/`_parakeet`/`_ggml` and their checksums when `crates/kweb/pdfjs/pdfjs.txt`, mozjs or `crates/kweb-dictation/parakeet/sources.txt` change (`flatpak/kweb-sources.json` has them) |

The AppImage can't be unpacked into the system: it brings its own loader and libraries,
and Kite starts itself again (profiles, the profile picker) through `APPIMAGE`, which only
its runtime sets. So the `-bin` package keeps it whole and needs FUSE (`fuse3`).

The source package builds as the Flatpak does (`flatpak/io.github.n4n0gh.kite.yml`):
`cargo fetch`, then `prepare.sh` makes kweb's patched Servo crates from cargo's cache and
pdf.js from its zip and parakeet.cpp from its archives, and SpiderMonkey is Servo's published build (`MOZJS_ARCHIVE`). On
2026-12-13 Arch had the versions this is built against elsewhere: QtWebEngine 6.140.0,
KDE Frameworks 6.32, Rust 1.100, GStreamer 1.28. Kite uses no private Qt headers, so
Arch's Qt updates need no rebuild unless a library's soname changes.

Not tried on Arch yet: neither draft has been built with `makepkg`. The checksums are
1.0.9's.
