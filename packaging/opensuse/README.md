# Kite on openSUSE (draft)

A package for the Open Build Service (build.opensuse.org), built from a release's source
against openSUSE Tumbleweed's Qt, KDE Frameworks and GStreamer. Not published: OBS needs an
account of the maintainer's, and the package lives in a project of theirs there.

**On hold (2026-12-16):** new openSUSE accounts are made through SUSE ID (id.suse.com), and
build.opensuse.org doesn't take SUSE ID logins yet: the website calls the password invalid
and `osc` gets HTTP 401. Publishing waits until it does.

| File | What it is |
|---|---|
| `kite.spec` | The package. Builds as the Flatpak does (`flatpak/io.github.n4n0gh.kite.yml`): cargo offline from vendored crates, kweb's patched Servo crates made by `prepare.sh`, SpiderMonkey as Servo publishes it unless built `--with mozjs_from_source` |
| `make-sources.sh` | Makes `kite-<version>-vendor.tar.zst` (Source1) from a release tag: `vendor/` (`cargo vendor --locked`) and `kweb-sources/` (the published `.crate` files of the Servo crates in `crates/kweb/servo-patches/crates.txt`) |
| `_constraints` | Asks OBS for a worker that can link Servo: 30 GB of disk, 16 GB of memory |
| `kite.changes` | The package's changelog, as OBS wants it (`osc vc` adds entries); the name and address in it are placeholders for the maintainer's |

## Status

Checked on 2026-12-16 against v1.1.1: `make-sources.sh` makes the tarball (131 MB, 948
vendored crates and the 32 Servo crates), the spec's `%prep` runs, and cargo resolves and
fetches the whole workspace offline from it. **Not built in full yet**, neither with
`osc build` nor on OBS: a release build of Kite takes long, and the build dependencies'
names are Tumbleweed's of that day, taken from the `.pc` and QML files on this machine
(`rpm -qf`).

## Publishing it

1. An account on build.opensuse.org; `osc` (`zypper in osc`), configured with it.
2. A package in the home project: `osc mkpac` in a checkout of `home:<user>`, or
   `osc meta pkg -e home:<user> kite`; add the openSUSE_Tumbleweed repository to the
   project (x86_64).
3. Into the package's checkout: `kite.spec`, `kite.changes`, `_constraints`, and the
   sources: `make-sources.sh <version> <checkout>` for Source1; Source0, Source2, Source3,
   Source5 and Source6 are downloaded by `osc` from their addresses in the spec (`osc service runall
   download_files`, or fetched by hand), and their checksums are what OBS keeps.
4. `osc build openSUSE_Tumbleweed x86_64` builds it locally first (in a chroot, as OBS
   does); then `osc addremove` and `osc commit`.
5. Users add the repository: `zypper ar obs://home:<user>/openSUSE_Tumbleweed kite` (or the
   one-click install on software.opensuse.org), then `zypper in kite`. Discover lists it from
   the repository's metadata (the metainfo file is in the package).

For each release: `Version:` in the spec, a `kite.changes` entry (`osc vc`), a new Source1
from `make-sources.sh`, and Source2, Source3, Source5 and Source6 when
`crates/kweb/pdfjs/pdfjs.txt`, mozjs (`flatpak/kweb-sources.json`) or
`crates/kweb-dictation/parakeet/sources.txt` change. A GitHub workflow with an OBS token could do it on each
tag.

## Into openSUSE itself

Through a development project (`KDE:Extra` fits: Qt and KDE applications outside KDE's own
releases; its maintainers accept the package), then a submit request to `openSUSE:Factory`,
which is Tumbleweed. What Factory's reviews will want, as far as known:

- **No prebuilt binaries:** build `--with mozjs_from_source` (make it the default there).
  `mozjs_sys` carries SpiderMonkey's source and builds it when `MOZJS_FROM_SOURCE` is set;
  slower, and its extra build dependencies in the spec are a guess until it has run.
- **Licenses:** `License:` must name every license of what is linked: the ~980 crates
  (`cargo license` gives the list), pdf.js (Apache-2.0), parakeet.cpp
  and ggml (MIT), with their texts.
- **Bundled C libraries:** kweb draws fonts with the system's FreeType, but builds others in
  (SpiderMonkey, SQLite, AWS-LC, the font checker OTS, ANGLE's shader translator); reviewers
  may ask why the system's are not used. kweb needs the versions its crates come with.
- **rpmlint:** a clean run (`osc build` prints it).
- **Leap:** Leap 16's Qt is older than what Kite needs; Package Hub can follow once a Leap
  has a new enough Qt.
