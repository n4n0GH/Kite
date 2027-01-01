#!/usr/bin/env bash
# Build a Kite AppImage:
#   packaging/appimage/build-appimage.sh [--no-build] [--pgo] [--standalone | --install]
#
# Builds Kite in release mode and bundles it with Qt, QtWebEngine and the KDE
# QML modules it uses into dist/Kite-<version>-<arch>.AppImage, using
# linuxdeploy and linuxdeploy-plugin-qt (downloaded on first use into
# target/appimage-tools, or taken from $LINUXDEPLOY / $LINUXDEPLOY_PLUGIN_QT).
#
# With --pgo Kite is built with a profile, as the releases are (scripts/pgo.sh): twice as
# long to build, and some 5 % less work for the processor afterwards.
#
# On a terminal, it first asks what to do with the AppImage. --standalone and
# --install answer in advance, and without a terminal it's standalone:
#   standalone  it stays in dist/, for you to place and run
#   install     it's also installed for this user, or replaces the Kite already
#               installed: see install-appimage.sh
#
# Portability: it runs on systems with an older glibc than the build system's by
# carrying its own: see add_own_glibc.
#
# Environment:
#   QMAKE           qmake of the Qt to bundle (default: qmake6)
#   ARCH            target architecture (default: uname -m)
#   CARGO           cargo binary (default: cargo, or ~/.cargo/bin/cargo)
#   KITE_TOOLS_DIR  where linuxdeploy is cached (default: target/appimage-tools)
#   KITE_TOOLS_UNCHECKED  1 to use the downloaded tools without comparing them
#                   with the checksums below (to try a newer one)
#   KITE_DIST_DIR   where the AppImage goes (default: dist)
#   APPIMAGETOOL    what packs the AppImage (default: the one in linuxdeploy's AppImage)
#   LDAI_UPDATE_INFORMATION  where AppImageUpdate finds a newer Kite (default: this
#                   project's releases on GitHub; empty leaves it out)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
ARCH=${ARCH:-$(uname -m)}
QMAKE=${QMAKE:-$(command -v qmake6 || command -v qmake)}
CARGO=${CARGO:-$(command -v cargo || echo "$HOME/.cargo/bin/cargo")}
TOOLS=${KITE_TOOLS_DIR:-$ROOT/target/appimage-tools}
WORK=$ROOT/target/appimage
APPDIR=$WORK/AppDir
DIST=${KITE_DIST_DIR:-$ROOT/dist}
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
BUILD=1
PGO=0
ACTION=ask
for arg in "$@"; do
    case $arg in
        --no-build) BUILD=0 ;;
        --pgo) PGO=1 ;;
        --standalone) ACTION=standalone ;;
        --install) ACTION=install ;;
        *) echo "usage: $0 [--no-build] [--pgo] [--standalone | --install]" >&2; exit 2 ;;
    esac
done

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }

# ---- what to do with it --------------------------------------------------------
# Before anything else, as the build takes a while.
source "$ROOT/packaging/appimage/install-appimage.sh"
ask_action() {
    local path choice first_action second_action
    if (( ${#INSTALLED[@]} > 0 )); then
        echo "Kite is already installed:"
        for path in "${INSTALLED[@]}"; do
            printf '  %s (%s)\n' "$path" "$(appimage_version "$path")"
        done
        echo "What should happen to the new AppImage?"
        echo "  1) Update: replace what's listed above with $VERSION"
        echo "  2) Standalone: leave it in $DIST, and leave the installed Kite as it is"
        first_action=install second_action=standalone
    else
        echo "What should happen to the new AppImage?"
        echo "  1) Standalone: leave it in $DIST, for you to place and run"
        echo "  2) Install: copy it to $KITE_NEW_PATH, with a desktop file and icon"
        first_action=standalone second_action=install
    fi
    while :; do
        read -r -p "Choice [1]: " choice || { echo; exit 1; }
        case ${choice:-1} in
            1) ACTION=$first_action; return ;;
            2) ACTION=$second_action; return ;;
        esac
    done
}
if [[ $ACTION != standalone ]]; then
    find_installed
    if [[ $ACTION == ask ]]; then
        if [[ -t 0 ]]; then ask_action; else ACTION=standalone; fi
    fi
    [[ $ACTION == install ]] && check_can_install
fi

QT_PLUGINS=$("$QMAKE" -query QT_INSTALL_PLUGINS)
QT_QML=$("$QMAKE" -query QT_INSTALL_QML)

# ---- tools -------------------------------------------------------------------
# The tools as this script was written for and tried with (sha256). They come from
# "continuous" releases, which are whatever was built last: without this, a build took
# and ran whatever was there that day, and the runtime among them becomes the start of
# every AppImage made. A download that is another file stops the build. To move on to a
# newer one: look at what changed upstream, try it with KITE_TOOLS_UNCHECKED=1, then put
# its checksum here.
declare -A TOOL_SHA256=(
    [linuxdeploy-x86_64.AppImage]=e22cb6defec1045bf7a3e110cb24175d0d83ae18060f3a05762f8eaf7e8f58c9
    [linuxdeploy-plugin-qt-x86_64.AppImage]=cfc1055b2b9dbc08412b579f20990b7b41a17b61beaa5847dc9477c96c9e9617
    [runtime-x86_64]=617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46
)
checked() { # name file: is the file the one named above?
    local want=${TOOL_SHA256[$1]:-} got
    [[ ${KITE_TOOLS_UNCHECKED:-} == 1 ]] && return 0
    if [[ -z $want ]]; then
        say "No checksum is known for $1 (another architecture?): used as downloaded" >&2
        return 0
    fi
    got=$(sha256sum "$2" | cut -d' ' -f1)
    [[ $got == "$want" ]] && return 0
    printf '%s\n' "$1 is not the file this script expects:" "  expected sha256 $want" "  it has          $got" \
        "Its \"continuous\" release has moved on, or the download isn't what it should be." \
        "See the comment at TOOL_SHA256 in $0 for how to go on." >&2
    return 1
}
fetch() { # name url
    local dest=$TOOLS/$1
    if [[ ! -x $dest ]]; then
        say "Downloading $1" >&2
        mkdir -p "$TOOLS"
        curl -fL --retry 3 -o "$dest.part" "$2"
        checked "$1" "$dest.part" || { rm -f "$dest.part"; exit 1; }
        chmod +x "$dest.part"
        mv "$dest.part" "$dest"
    else
        # (One kept from an earlier build is looked at too.)
        checked "$1" "$dest" || exit 1
    fi
    echo "$dest"
}
LD_URL=https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$ARCH.AppImage
LDQT_URL=https://github.com/linuxdeploy/linuxdeploy-plugin-qt/releases/download/continuous/linuxdeploy-plugin-qt-$ARCH.AppImage
LINUXDEPLOY=${LINUXDEPLOY:-$(fetch "linuxdeploy-$ARCH.AppImage" "$LD_URL")}
LINUXDEPLOY_PLUGIN_QT=${LINUXDEPLOY_PLUGIN_QT:-$(fetch "linuxdeploy-plugin-qt-$ARCH.AppImage" "$LDQT_URL")}
# The AppImage runtime, fetched here rather than by appimagetool (whose own
# download can hang).
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-$ARCH
# (Exported on a line of its own: `export X=$(…)` succeeds whatever becomes of the download.)
LDAI_RUNTIME_FILE=${LDAI_RUNTIME_FILE:-$(fetch "runtime-$ARCH" "$RUNTIME_URL")}
export LDAI_RUNTIME_FILE
# linuxdeploy finds plugins named linuxdeploy-plugin-* next to itself or on PATH.
ln -sf "$LINUXDEPLOY_PLUGIN_QT" "$TOOLS/linuxdeploy-plugin-qt"
export PATH=$TOOLS:$PATH
# Work without FUSE (containers, CI).
export APPIMAGE_EXTRACT_AND_RUN=1

# ---- build -----------------------------------------------------------------------
# kweb's Servo crates, with its patches, pdf.js and parakeet.cpp (crates/kweb/servo-patches/prepare.sh):
# made once, as on a fresh checkout. (Not over what is there: changes made in it and not yet
# written into the patches would be lost.)
if (( BUILD )) && [[ ! -d $ROOT/third_party/servo || ! -d $ROOT/third_party/pdfjs || ! -d $ROOT/third_party/parakeet ]]; then
    say "Preparing kweb's Servo crates, pdf.js and parakeet.cpp (third_party)"
    "$ROOT/crates/kweb/servo-patches/prepare.sh"
fi
BIN=$ROOT/target/release/kite
(( PGO )) && BIN=$ROOT/target/pgo/use/release/kite
if (( BUILD && PGO )); then
    say "Building Kite $VERSION (release, with a profile)"
    CARGO=$CARGO PGO_PACKAGE=1 "$ROOT/scripts/pgo.sh"
elif (( BUILD )); then
    say "Building Kite $VERSION (release)"
    (cd "$ROOT" && "$CARGO" build --release --locked -p kite)
fi
[[ -x $BIN ]] || { echo "missing $BIN (build without --no-build first)" >&2; exit 1; }

# ---- AppDir ------------------------------------------------------------------------
say "Preparing AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m755 "$BIN" "$APPDIR/usr/bin/kite"
install -m644 "$ROOT/data/io.github.n4n0gh.kite.desktop" "$APPDIR/usr/share/applications/"
# (The version, for programs that keep AppImages: they read it here.)
sed -i "0,/^Type=.*/s//&\nX-AppImage-Version=$VERSION/" "$APPDIR/usr/share/applications/io.github.n4n0gh.kite.desktop"
install -m644 "$ROOT/data/io.github.n4n0gh.kite.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/"
# What software centres and AppImage catalogs describe Kite with: its licence, screenshot
# and releases.
install -Dm644 "$ROOT/data/io.github.n4n0gh.kite.metainfo.xml" "$APPDIR/usr/share/metainfo/io.github.n4n0gh.kite.metainfo.xml"

# .DirIcon, the picture file managers and AppImage catalogs show for the file itself. It has
# to be a PNG, which neither linuxdeploy nor appimagetool makes from an SVG.
DIR_ICON=usr/share/icons/hicolor/256x256/apps/io.github.n4n0gh.kite.png
render_icon() { # svg, png, size
    if command -v rsvg-convert >/dev/null; then
        rsvg-convert -w "$3" -h "$3" -o "$2" "$1"
    elif command -v inkscape >/dev/null; then
        inkscape --export-type=png --export-filename="$2" -w "$3" -h "$3" "$1" >/dev/null 2>&1
    else
        return 1
    fi
}
NO_DIR_ICON="No .DirIcon: it needs rsvg-convert or inkscape to make a PNG of the icon. The AppImage works without it, but has no picture of its own in file managers, and AppImage catalogs reject it."
mkdir -p "$APPDIR/$(dirname "$DIR_ICON")"
if render_icon "$ROOT/data/io.github.n4n0gh.kite.svg" "$APPDIR/$DIR_ICON" 256 && [[ -s $APPDIR/$DIR_ICON ]]; then
    ln -s "$DIR_ICON" "$APPDIR/.DirIcon"
    NO_DIR_ICON=
else
    rm -rf "$APPDIR/usr/share/icons/hicolor/256x256"
    say "$NO_DIR_ICON"
fi

# Things Kite loads at runtime that no QML file imports, so the QML scanner
# can't see them: the org.kde.desktop Qt Quick Controls style (set in
# cpp/bootstrap.cpp) and Kirigami's matching platform plugin; the styles of
# Kirigami's forms, which its About page (AboutWindow.qml) is made of and which
# the forms pick one of as they start; and the Wayland client plugins.
EXTRA_QML=$WORK/extra-qml
mkdir -p "$EXTRA_QML"
cat > "$EXTRA_QML/RuntimeImports.qml" <<'EOF'
import QtQuick
import org.kde.desktop
import org.kde.qqc2desktopstyle.private
import org.kde.purpose
import org.kde.kirigami.forms.private.templates
import org.kde.kirigami.forms.private.flat
import org.kde.kirigami.forms.private.cards
Item {}
EOF
copy_plugins() { # dir under the Qt plugin path
    [[ -d $QT_PLUGINS/$1 ]] || return 0
    mkdir -p "$APPDIR/usr/plugins/$(dirname "$1")"
    cp -a "$QT_PLUGINS/$1" "$APPDIR/usr/plugins/$1"
}
copy_plugins kf6/kirigami/platform
copy_plugins printsupport
# KDE's look, icons and file dialogs. The system's can't load against the bundled Qt.
copy_plugins platformthemes
copy_plugins styles
# What KDE's file dialog lists folders with: without it, the list stays empty.
if [[ -f $QT_PLUGINS/kf6/kio/kio_file.so ]]; then
    mkdir -p "$APPDIR/usr/plugins/kf6/kio"
    cp -a "$QT_PLUGINS/kf6/kio/kio_file.so" "$APPDIR/usr/plugins/kf6/kio/"
fi
# How KDE's libraries talk to Wayland and X11, the file dialog's among them.
copy_plugins kf6/kwindowsystem
# kweb plays sound and video with GStreamer, whose libraries the scan finds but whose
# plugins are loaded by name at run time: those its player builds pipelines of (playbin,
# decodebin, appsrc and appsink, conversion, the sinks), the demuxers and decoders of what
# pages play (WebM, MP4, Ogg; VP8/9, Opus, Vorbis, FLAC; H.264, AAC and AV1 through
# gst-libav, on the ffmpeg QtWebEngine has here too), cameras (crates/kweb-capture;
# many give JPEG), and calls (crates/kweb-rtc: RTP packing, the jitter buffer, G.711; echo cancelling), and a
# shared screen (PipeWire, from the desktop's portal). Then video decoded on the graphics card
# (va: AMD's and Intel's; nvcodec: NVIDIA's; the drivers are the system's), VP8 and VP9 with
# transparency (codecalpha), AV1 written (aom), and files of older kinds (MPEG-TS, AVI, FLV).
# Their own libraries are bundled below. Not here: an encoder for H.264 (x264, openh264), whose
# patents may still hold in some countries; calls use VP8 then.
GST_PLUGINS_FROM=$(pkg-config --variable=pluginsdir gstreamer-1.0 2>/dev/null || echo /usr/lib64/gstreamer-1.0)
GST_PLUGINS=(coreelements app audioconvert audiofx audioresample audiorate audiotestsrc audiobuffersplit
    playback typefindfunctions videoconvertscale videorate volume rawparse subparse pbtypes
    opengl ogg opus vorbis flac autodetect pulseaudio matroska isomp4 vpx audioparsers wavparse
    id3demux interleave deinterlace videoparsersbad proxy libav dav1d video4linux2 jpeg
    rtp rtpmanager alaw mulaw webrtcdsp audiomixer pipewire
    va nvcodec codecalpha aom mpegtsdemux avi flv)
mkdir -p "$APPDIR/usr/lib/gstreamer-1.0"
for p in "${GST_PLUGINS[@]}"; do
    if [[ -f $GST_PLUGINS_FROM/libgst$p.so ]]; then
        cp -L "$GST_PLUGINS_FROM/libgst$p.so" "$APPDIR/usr/lib/gstreamer-1.0/"
    else
        say "GStreamer plugin $p is not on this system: left out"
    fi
done
# Sharing (ShareDialog.qml, a plugin's, which the scanner doesn't look at): the ways
# that don't need accounts or other applications' libraries. Running one takes the
# system's purposeprocess, so without KDE on the system sharing just reports failing.
for p in clipboardplugin emailplugin kdeconnectplugin saveasplugin barcodeplugin; do
    [[ -f $QT_PLUGINS/kf6/purpose/$p.so ]] || continue
    mkdir -p "$APPDIR/usr/plugins/kf6/purpose"
    cp -a "$QT_PLUGINS/kf6/purpose/$p.so" "$APPDIR/usr/plugins/kf6/purpose/"
done
[[ -d /usr/share/kf6/purpose ]] && { mkdir -p "$APPDIR/usr/share/kf6"; cp -a /usr/share/kf6/purpose "$APPDIR/usr/share/kf6/"; }
for d in wayland-decoration-client wayland-graphics-integration-client wayland-shell-integration; do copy_plugins "$d"; done
# QtWebEngine has a kind of spelling dictionaries of its own. On systems without them, Kite
# makes them from the usual ones, Hunspell's, with this (crates/kite/src/spelldicts.rs).
CONVERTER=$("$QMAKE" -query QT_INSTALL_LIBEXECS)/qwebengine_convert_dict
if [[ -x $CONVERTER ]]; then
    install -Dm755 "$CONVERTER" "$APPDIR/usr/libexec/qwebengine_convert_dict"
else
    say "QtWebEngine's qwebengine_convert_dict is not on this system: left out"
fi

# Started through a symlink, as linuxdeploy would have it, Qt doesn't find qt.conf beside
# the executable, and takes its plugins and QML from where Qt was on the build machine:
# on other distributions, a different Qt's, which it can't load.
# Some distributions (openSUSE) keep ICU's data in a file of its own, and libicudata is
# then a stub. Without that file, pages crash as soon as they format a date, reported
# as "V8 process OOM (DateTimePatternGeneratorCache::CreateGenerator)".
if [[ -d /usr/share/icu ]]; then
    mkdir -p "$APPDIR/usr/share"
    cp -a /usr/share/icu "$APPDIR/usr/share/"
fi
# On a system with an older glibc than this one's, which couldn't load what's bundled,
# Kite runs on a copy of this one, through its loader: see add_own_glibc below. Everywhere
# else it's left out of it, and the system's drivers can need a glibc newer than this.
GLIBC_VERSION=$(getconf GNU_LIBC_VERSION | cut -d' ' -f2)
LOADER=$(basename "$(readelf -l "$BIN" | sed -n 's/.*interpreter: \(.*\)]/\1/p')")
APPRUN=$WORK/AppRun
# (All that are there are gone through, and a driver that can't be loaded is passed over.)
LIBVA_FOLDERS=/usr/lib64/dri-nonfree:/usr/lib64/dri-freeworld:/usr/lib64/dri:/usr/lib/$ARCH-linux-gnu/dri:/usr/lib/dri
cat > "$APPRUN" <<EOF
#!/bin/sh
HERE="\$(dirname "\$(readlink -f "\$0")")"
for d in "\$HERE"/usr/share/icu/*; do [ -d "\$d" ] && export ICU_DATA="\$d"; done
# (kweb's GStreamer: the plugins carried here only, its registry of them in the user's
# cache, kept apart by Kite's version, and scanned in-process: the scanner program would
# need the system's libraries.)
export GST_PLUGIN_SYSTEM_PATH_1_0="\$HERE/usr/lib/gstreamer-1.0"
export GST_PLUGIN_PATH_1_0="\$HERE/usr/lib/gstreamer-1.0"
export GST_REGISTRY_1_0="\${XDG_CACHE_HOME:-\$HOME/.cache}/kite/gstreamer-registry-$VERSION.bin"
export GST_REGISTRY_FORK=no
# (Where the system has its drivers for video on the graphics card: the libva carried here knows
# only the folder of the system it was built on.)
if [ -z "\${LIBVA_DRIVERS_PATH:-}" ]; then
    export LIBVA_DRIVERS_PATH=$LIBVA_FOLDERS
fi
# Older than $GLIBC_VERSION, or not telling? KITE_OWN_GLIBC=1 or 0 decides instead, for testing.
own=\${KITE_OWN_GLIBC:-}
if [ -z "\$own" ]; then
    have=\$(getconf GNU_LIBC_VERSION 2>/dev/null | cut -d' ' -f2)
    major=\${have%%.*}; minor=\${have#*.}; minor=\${minor%%.*}
    case "\$major\$minor" in
        ''|*[!0-9]*) own=1 ;;
        *) if [ "\$major" -lt ${GLIBC_VERSION%%.*} ] || { [ "\$major" -eq ${GLIBC_VERSION%%.*} ] && [ "\$minor" -lt ${GLIBC_VERSION#*.} ]; }; then own=1; else own=0; fi ;;
    esac
fi
if [ "\$own" = 1 ]; then
    # (Read by QtWebEngineProcess's own wrapper.)
    export KITE_OWN_GLIBC=1
    exec "\$HERE/usr/glibc/kite" --library-path "\$HERE/usr/glibc:\$HERE/usr/lib" --argv0 "\$HERE/usr/bin/kite" "\$HERE/usr/bin/kite" "\$@"
fi
export KITE_OWN_GLIBC=0
exec "\$HERE/usr/bin/kite" "\$@"
EOF
chmod +x "$APPRUN"

# Some distributions (openSUSE) keep builds of libraries for newer CPUs too, and the system's
# own loader, which the scan asks, picks those on this CPU. Bundled, they'd crash on any CPU
# without what they were built for, so the plain builds go in instead.
use_plain_cpu_builds() {
    local libdir file name variant
    libdir=$(dirname "$(ldd "$BIN" | awk '$1 == "libc.so.6" {print $3}')")
    for file in "$APPDIR"/usr/lib/*; do
        [[ -f $file && ! -L $file ]] || continue
        name=$(basename "$file")
        for variant in "$libdir"/glibc-hwcaps/*/"$name"; do
            [[ -e $variant && -e $libdir/$name ]] || continue
            cp -L --remove-destination "$libdir/$name" "$file"
            break
        done
    done
}

# What Kite runs on with a system too old for it. Beside Kite's other libraries it would be
# found on every system, so it has a folder of its own, only ever named by the loader.
# The loader is then what the system sees as running, and Qt looks for qt.conf beside that.
# It isn't inherited: programs Kite starts use the system's libraries, as they should.
add_own_glibc() {
    local own=$APPDIR/usr/glibc lib libdir
    libdir=$(dirname "$(ldd "$BIN" | awk '$1 == "libc.so.6" {print $3}')")
    mkdir -p "$own"
    cp -L "$libdir/$LOADER" "$own/"
    # The system names a process after the file it runs, which is this loader: Kite was
    # "ld-linux-x86-64" in system monitors. So it is there under the programs' names too.
    # (Not as links: QtWebEngine looks up what the file it runs from is really called. The
    # AppImage holds the same content once.)
    cp -L "$libdir/$LOADER" "$own/kite"
    cp -L "$libdir/$LOADER" "$own/QtWebEngineProcess"
    for lib in "${OWN_GLIBC_LIBS[@]}"; do
        [[ -e $libdir/$lib ]] && cp -L "$libdir/$lib" "$own/"
    done
    # An old system's versions of these are also too old for what's bundled. What's tied
    # to its hardware and session stays the system's, with what those depend on.
    local path name
    for lib in "${OWN_SYSTEM_LIBS[@]}"; do
        [[ -e $libdir/$lib ]] || continue
        cp -L "$libdir/$lib" "$own/"
        while read -r name _ path _; do
            [[ $path == /* && -e $path ]] || continue
            [[ -e $APPDIR/usr/lib/$name || -e $own/$name ]] && continue
            [[ -e $libdir/$name ]] && path=$libdir/$name
            [[ $name =~ ^lib(GL|EGL|GLX|OpenGL|gbm|drm|xcb|X11|Xau|Xdmcp|asound|ffi|bsd|md) ]] && continue
            cp -L "$path" "$own/"
        done < <(ldd "$libdir/$lib")
    done
    cp "$APPDIR/usr/bin/qt.conf" "$own/"
    through_loader QtWebEngineProcess QtWebEngineProcess
    [[ ! -e $APPDIR/usr/libexec/qwebengine_convert_dict ]] || through_loader qwebengine_convert_dict "$LOADER"
}
# A program in usr/libexec that Kite or QtWebEngine starts: on that glibc too, if Kite is.
through_loader() { # program, the loader's name in usr/glibc
    local program=$APPDIR/usr/libexec/$1
    mv "$program" "$program.bin"
    cat > "$program" <<EOF
#!/bin/sh
HERE="\$(dirname "\$(readlink -f "\$0")")"
if [ "\$KITE_OWN_GLIBC" = 1 ]; then
    exec "\$HERE/../glibc/$2" --library-path "\$HERE/../glibc:\$HERE/../lib" --argv0 "\$0" "\$HERE/$1.bin" "\$@"
fi
exec "\$HERE/$1.bin" "\$@"
EOF
    chmod +x "$program"
}
OWN_GLIBC_LIBS=(libc.so.6 libm.so.6 libmvec.so.1 libdl.so.2 libpthread.so.0 librt.so.1 libutil.so.1 libresolv.so.2 libanl.so.1 libnss_compat.so.2 libgcc_s.so.1 libstdc++.so.6)
OWN_SYSTEM_LIBS=(libharfbuzz.so.0 libfreetype.so.6 libfontconfig.so.1 libfribidi.so.0 libexpat.so.1 libz.so.1 libgmp.so.10 libcom_err.so.2 libICE.so.6 libSM.so.6 libwayland-client.so.0 libwayland-cursor.so.0 libwayland-egl.so.1)

# ---- bundle -------------------------------------------------------------------------
say "Bundling with linuxdeploy"
export QMAKE
export QML_SOURCES_PATHS="$ROOT/crates/kite/qml:$EXTRA_QML"
export EXTRA_PLATFORM_PLUGINS="libqwayland.so"
OUTPUT=$WORK/Kite-$VERSION-$ARCH.AppImage
# Where AppImageUpdate and the like find a newer Kite: the newest release on GitHub that is
# not a pre-release. ("latest-all" has those too, but not every such program knows it:
# AppManager takes it for a release's name.) They fetch it through the .zsync file made here,
# so that has to be published beside the AppImage.
: "${LDAI_UPDATE_INFORMATION=gh-releases-zsync|n4n0GH|Kite|latest|Kite-*-$ARCH.AppImage.zsync}"
# What NSS loads at runtime from beside itself, which the scan can't see. Without it, a
# system that doesn't happen to have them ends Kite at the first HTTPS connection.
nss_modules=()
libdir=$(dirname "$(ldd "$BIN" | awk '$1 == "libnss3.so" {print $3}')")
for lib in libsoftokn3.so libfreebl3.so libfreeblpriv3.so libnssdbm3.so libnssckbi.so; do
    [[ -e $libdir/$lib ]] && nss_modules+=(--library "$libdir/$lib")
done
deps_only=()
for d in "$APPDIR"/usr/plugins/kf6/kirigami/platform "$APPDIR"/usr/plugins/kf6/purpose "$APPDIR"/usr/plugins/kf6/kio "$APPDIR"/usr/plugins/kf6/kwindowsystem "$APPDIR"/usr/plugins/platformthemes "$APPDIR"/usr/plugins/styles "$APPDIR"/usr/plugins/wayland-* "$APPDIR"/usr/lib/gstreamer-1.0; do
    [[ -d $d ]] && deps_only+=(--deploy-deps-only "$d")
done
[[ ! -e $APPDIR/usr/libexec/qwebengine_convert_dict ]] || deps_only+=(--deploy-deps-only "$APPDIR/usr/libexec/qwebengine_convert_dict")
(cd "$WORK" && "$LINUXDEPLOY" --appdir "$APPDIR" \
    --executable "$APPDIR/usr/bin/kite" \
    --custom-apprun "$APPRUN" \
    --desktop-file "$APPDIR/usr/share/applications/io.github.n4n0gh.kite.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/scalable/apps/io.github.n4n0gh.kite.svg" \
    "${deps_only[@]}" "${nss_modules[@]}" \
    --plugin qt)
use_plain_cpu_builds
add_own_glibc
(cd "$WORK" && "$LINUXDEPLOY" --appdir "$APPDIR")

# As tight as zstd goes, in blocks of 1 MiB: a twelfth less to download than with appimagetool's
# own choice (level 15, 128 KiB), for 0.3 s more at the start (1.1.16: 312 MB for 341, 2.5 s for
# 2.1). Any change here makes the update to that release a whole download once, as no block is
# as it was. It is linuxdeploy's appimagetool, started here because linuxdeploy hands on no options.
say "Packing"
if [[ -z ${APPIMAGETOOL:-} ]]; then
    rm -rf "$WORK/squashfs-root"
    (cd "$WORK" && "$LINUXDEPLOY" --appimage-extract > /dev/null)
    APPIMAGETOOL=$WORK/squashfs-root/plugins/linuxdeploy-plugin-appimage/usr/bin/appimagetool
fi
[[ -x $APPIMAGETOOL ]] || { echo "no appimagetool in $LINUXDEPLOY: name one with APPIMAGETOOL" >&2; exit 1; }
packing=(--comp zstd --runtime-file "$LDAI_RUNTIME_FILE")
for option in -Xcompression-level 22 -b 1M; do packing+=(--mksquashfs-opt "$option"); done
[[ -z $LDAI_UPDATE_INFORMATION ]] || packing+=(--updateinformation "$LDAI_UPDATE_INFORMATION")
rm -f "$OUTPUT" "$OUTPUT.zsync" "$DIST/$(basename "$OUTPUT").zsync"
(cd "$WORK" && ARCH=$ARCH "$APPIMAGETOOL" "${packing[@]}" "$APPDIR" "$OUTPUT")
rm -rf "$WORK/squashfs-root"
# (The AppImage says of itself that it is updated through that file.)
if [[ -n $LDAI_UPDATE_INFORMATION && ! -f $OUTPUT.zsync ]]; then
    echo "no $(basename "$OUTPUT").zsync was made (is zsyncmake there?): updates to this AppImage would find nothing" >&2
    exit 1
fi

mkdir -p "$DIST"
mv -f "$OUTPUT" "$DIST/"
say "Done: $DIST/$(basename "$OUTPUT")"
if [[ -f $OUTPUT.zsync ]]; then
    mv -f "$OUTPUT.zsync" "$DIST/"
    say "With $(basename "$OUTPUT").zsync, to publish beside it"
fi
[[ -z $NO_DIR_ICON ]] || say "$NO_DIR_ICON"

if [[ $ACTION == install ]]; then
    say "Installing"
    install_kite "$DIST/$(basename "$OUTPUT")"
fi
