#
# spec file for package kite
#
# Kite built from its source on the Open Build Service (draft: packaging/opensuse/README.md).
# As the Flatpak's build does it: cargo works offline from vendored crates (Source1, made by
# make-sources.sh), and prepare.sh makes kweb's patched Servo crates from their published
# .crate files (in Source1 too), pdf.js from its zip (Source2) and parakeet.cpp from Source5
# and Source6. SpiderMonkey is Servo's
# published build (Source3) unless the package is built --with mozjs_from_source, which
# openSUSE Factory needs: it builds no prebuilt binaries.
#
# License: GPL-3.0-or-later. The crates, pdf.js, parakeet.cpp and ggml linked or bundled have their own
# licenses; see README.md in this folder before a submission to Factory.

%bcond_with mozjs_from_source
# (LTO through C and Rust at once breaks SpiderMonkey's and WebRender's builds in other
# packages of Servo; left out until tried.)
%global _lto_cflags %{nil}

Name:           kite
Version:        1.1.10
Release:        0
Summary:        Web browser for KDE Plasma with its own engine (kweb) beside QtWebEngine
License:        GPL-3.0-or-later
URL:            https://github.com/n4n0GH/Kite
Source0:        %{url}/archive/refs/tags/v%{version}.tar.gz#/Kite-%{version}.tar.gz
# make-sources.sh: vendor/ (cargo vendor) and kweb-sources/ (Servo's crates of crates.txt).
Source1:        kite-%{version}-vendor.tar.zst
# The pdf.js release kweb shows PDF documents with (crates/kweb/pdfjs/pdfjs.txt).
Source2:        https://github.com/mozilla/pdf.js/releases/download/v6.5.438/pdfjs-6.5.438-dist.zip
# Servo's build of SpiderMonkey for mozjs_sys (flatpak/kweb-sources.json).
Source3:        https://github.com/servo/mozjs/releases/download/mozjs-sys-v153.8.0-0/libmozjs-x86_64-unknown-linux-gnu.tar.gz
# Servo, SpiderMonkey and WebRender in one link: about 10 GB of disk and 16 GB of memory.
Source4:        _constraints
# What kweb turns speech into text with (crates/kweb-dictation/parakeet/sources.txt).
Source5:        https://github.com/mudler/parakeet.cpp/archive/623a968bccbd2214588df398fcce687cd4218dea.tar.gz#/parakeet.cpp-623a968bccbd2214588df398fcce687cd4218dea.tar.gz
Source6:        https://github.com/ggml-org/ggml/archive/e705c5fed490514458bdd2eaddc43bd098fcce9b.tar.gz#/ggml-e705c5fed490514458bdd2eaddc43bd098fcce9b.tar.gz
ExclusiveArch:  x86_64
BuildRequires:  cargo
BuildRequires:  clang
BuildRequires:  clang-devel
BuildRequires:  cmake
BuildRequires:  gperf
BuildRequires:  hicolor-icon-theme
BuildRequires:  llvm-devel
BuildRequires:  pkgconfig
BuildRequires:  python3
BuildRequires:  qt6-base-common-devel
BuildRequires:  rust
BuildRequires:  unzip
BuildRequires:  zstd
BuildRequires:  pkgconfig(Qt6Core)
BuildRequires:  pkgconfig(Qt6DBus)
BuildRequires:  pkgconfig(Qt6Gui)
BuildRequires:  pkgconfig(Qt6Network)
BuildRequires:  pkgconfig(Qt6PrintSupport)
BuildRequires:  pkgconfig(Qt6Qml)
BuildRequires:  pkgconfig(Qt6Quick)
BuildRequires:  pkgconfig(Qt6WebEngineCore)
BuildRequires:  pkgconfig(Qt6Widgets)
# Kite links libQt6WebEngineQuick.so.6 itself (it has no .pc file).
BuildRequires:  libQt6WebEngineQuick6
BuildRequires:  pkgconfig(egl)
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(freetype2)
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  pkgconfig(gstreamer-app-1.0)
BuildRequires:  pkgconfig(gstreamer-audio-1.0)
BuildRequires:  pkgconfig(gstreamer-base-1.0)
BuildRequires:  pkgconfig(gstreamer-codecparsers-1.0)
BuildRequires:  pkgconfig(gstreamer-gl-1.0)
BuildRequires:  pkgconfig(gstreamer-pbutils-1.0)
BuildRequires:  pkgconfig(gstreamer-play-1.0)
BuildRequires:  pkgconfig(gstreamer-sdp-1.0)
BuildRequires:  pkgconfig(gstreamer-video-1.0)
BuildRequires:  pkgconfig(gstreamer-webrtc-1.0)
BuildRequires:  pkgconfig(libdrm)
BuildRequires:  pkgconfig(libva)
BuildRequires:  pkgconfig(openssl)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(wayland-egl)
BuildRequires:  pkgconfig(xkbcommon)
%if %{with mozjs_from_source}
# SpiderMonkey's own build (mozjs_sys carries its source).
BuildRequires:  m4
BuildRequires:  make
BuildRequires:  perl
BuildRequires:  which
%endif
# QML modules Kite imports at run time (none is found by the automatic dependencies).
Requires:       kf6-kirigami-imports
Requires:       kf6-qqc2-desktop-style
Requires:       qt6-declarative-imports
Requires:       qt6-webchannel-imports
Requires:       qt6-webengine-imports
# kweb plays audio and video through GStreamer.
Requires:       gstreamer-plugins-base
Requires:       gstreamer-plugins-good
Recommends:     gstreamer-plugins-bad
Recommends:     gstreamer-plugins-libav
# Saved passwords and sealed cookies.
Recommends:     kwallet6
# The developer tools' code colouring, notifications, the share dialog of Plasma Integration.
Recommends:     kf6-knotifications-imports
Recommends:     kf6-purpose
Recommends:     kf6-syntax-highlighting-imports
# The YouTube Download plugin.
Suggests:       yt-dlp

%description
Kite is a web browser for KDE Plasma, in Rust and Qt Quick with Kirigami. Pages are shown by
QtWebEngine or by kweb, Kite's own engine built on Servo, chosen per tab. It has tree-style
tabs, a content blocker of its own, Firefox WebExtensions, plugins (Vim keys, mouse
gestures, Plasma Integration and more), containers, profiles with parental controls, and
developer tools for kweb pages.

%prep
%autosetup -n Kite-%{version} -a1
# Cargo takes crates.io's crates from vendor/.
mkdir -p .cargo
printf '[source.crates-io]\nreplace-with = "vendored-sources"\n\n[source.vendored-sources]\ndirectory = "vendor"\n' > .cargo/config.toml
# Some crates (mozjs's glue) make C headers with cbindgen as they build, which asks cargo
# about the crate on its own: with the Cargo.lock it was published with, which names newer
# versions than Kite's and so crates not vendored here. Without it cargo takes the vendored
# ones. (cargo vendor lists every file of a crate with its checksum: the lock file leaves
# that list too.)
for script in vendor/*/build.rs; do
    if grep -q 'cbindgen::generate' "$script"; then
        dir=$(dirname "$script")
        rm -f "$dir/Cargo.lock"
        python3 -c 'import json, sys; p = sys.argv[1]; d = json.load(open(p)); d["files"].pop("Cargo.lock", None); json.dump(d, open(p, "w"))' "$dir/.cargo-checksum.json"
    fi
done
# kweb's patched Servo crates, pdf.js and parakeet.cpp (third_party/), from kweb-sources/.
cp %{SOURCE2} %{SOURCE5} %{SOURCE6} kweb-sources/
KITE_SOURCES=$PWD/kweb-sources crates/kweb/servo-patches/prepare.sh

%build
export CARGO_HOME=$PWD/.cargo-home
export CARGO_NET_OFFLINE=true
export QMAKE=%{_bindir}/qmake6
%if %{with mozjs_from_source}
export MOZJS_FROM_SOURCE=1
%else
export MOZJS_ARCHIVE=%{SOURCE3}
%endif
cargo build --frozen --release -p kite

%install
install -Dm755 target/release/kite -t %{buildroot}%{_bindir}
install -Dm644 data/io.github.n4n0gh.kite.desktop -t %{buildroot}%{_datadir}/applications
install -Dm644 data/io.github.n4n0gh.kite.svg -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -Dm644 data/io.github.n4n0gh.kite.metainfo.xml -t %{buildroot}%{_datadir}/metainfo

%check
export CARGO_HOME=$PWD/.cargo-home
export CARGO_NET_OFFLINE=true
cargo test --frozen --release -p kite-core

%files
%license LICENSE
%doc README.md
%{_bindir}/kite
%{_datadir}/applications/io.github.n4n0gh.kite.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.n4n0gh.kite.svg
%{_datadir}/metainfo/io.github.n4n0gh.kite.metainfo.xml

%changelog
