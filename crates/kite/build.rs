use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    fn files(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).expect("resource dir").filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                files(&p, out)
            } else {
                out.push(p.to_string_lossy().into_owned())
            }
        }
    }
    let mut qml: Vec<String> = std::fs::read_dir("qml")
        .expect("qml dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "qml"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    // Plugins' QML files are part of the module too, under plugins/<id>/ (so
    // their names must differ from all others).
    let plugin_files = {
        let mut out = Vec::new();
        files(std::path::Path::new("plugins"), &mut out);
        out
    };
    qml.extend(plugin_files.iter().filter(|f| f.ends_with(".qml")).cloned());
    // kweb's page view (cpp/kwebview.h) is only there when Kite is built with kweb,
    // and with it what is made for its pages alone: their developer tools (KwebDev….qml).
    let kweb = std::env::var_os("CARGO_FEATURE_KWEB").is_some();
    if !kweb {
        qml.retain(|f| {
            !f.ends_with("/KwebPage.qml")
                && !f.ends_with("/KwebDownload.qml")
                && !f.ends_with("/KwebPageSave.qml")
                && !f.ends_with("/KwebVideoView.qml")
                && !f.contains("/KwebDev")
        });
    }
    qml.sort();
    for f in &qml {
        println!("cargo::rerun-if-changed={f}");
    }
    println!("cargo::rerun-if-changed=qml");
    println!("cargo::rerun-if-changed=plugins");
    // Icons Kite ships itself (qrc:/qt/qml/org/kde/kite/icons/…), including
    // its fallback icon theme (icons/kite/, see bootstrap.cpp).
    let mut icons = Vec::new();
    files(std::path::Path::new("icons"), &mut icons);
    icons.sort();
    // Plain JavaScript the QML files import (tested with node, not QML types).
    for js in [
        "qml/tabtree.js",
        "qml/fuzzy.js",
        "qml/palette.js",
        "qml/contextmenu.js",
        "qml/nodelinks.js",
        "qml/mediafile.js",
        "qml/extcall.js",
        "qml/plaintext.js",
        "qml/sourcepretty.js",
        "qml/consolecomplete.js",
        "qml/designgrid.js",
        "qml/devicesizes.js",
        "qml/postscreen.js",
        "qml/postlogo.js",
        "qml/devperf.js",
        "qml/sourcemap.js",
        "qml/rowink.js",
    ] {
        icons.push(js.to_owned());
    }
    icons.extend(plugin_files.iter().filter(|f| f.ends_with(".js") && !f.ends_with(".test.js")).cloned());
    println!("cargo::rerun-if-changed=icons");
    // (icons/io.github.n4n0gh.kite.svg is a link to the application's icon.)
    println!("cargo::rerun-if-changed=../../data/io.github.n4n0gh.kite.svg");

    // Wayland's client headers (cpp/pointerlock.cpp, cpp/activation.cpp), wherever pkg-config says.
    let wayland_includes: Vec<String> = std::process::Command::new("pkg-config")
        .args(["--cflags-only-I", "wayland-client"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|f| f.strip_prefix("-I")).map(str::to_owned).collect())
        .unwrap_or_else(|| vec!["/usr/include/wayland".to_owned()]);
    println!("cargo::rerun-if-changed=cpp/wayland");
    // (Included by cpp/bootstrap.cpp.)
    println!("cargo::rerun-if-changed=cpp/imeguard.h");
    println!("cargo::rerun-if-changed=cpp/popupfocus.h");

    let builder = CxxQtBuilder::new_qml_module(QmlModule::new("org.kde.kite").qml_files(qml));
    // SAFETY: only adds include directories.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            for dir in &wayland_includes {
                cc.include(dir);
            }
        })
    };
    let builder = if kweb {
        // (The header has the QML type KwebView, for moc.)
        // (And the QML type PixelEdges, for the developer tools' measuring.)
        builder.cpp_file("cpp/kwebview.h").cpp_file("cpp/kwebview.cpp").cpp_file("cpp/pixeledges.h").cpp_file("cpp/pixeledges.cpp").cpp_file("cpp/access.cpp")
    } else {
        builder
    };
    builder
        .qrc_resources(icons)
        .qt_module("DBus")
        .qt_module("Network")
        .qt_module("Widgets")
        .qt_module("PrintSupport")
        .qt_module("WebEngineCore")
        .qt_module("Quick")
        .cpp_file("cpp/bootstrap.cpp")
        .cpp_file("cpp/glue.cpp")
        .cpp_file("cpp/print.cpp")
        .cpp_file("cpp/profiles.cpp")
        // (The header has the QML singleton PointerLock, for moc.)
        .cpp_file("cpp/pointerlock.h")
        .cpp_file("cpp/pointerlock.cpp")
        // (As above: the QML singleton WindowActivation.)
        .cpp_file("cpp/activation.h")
        .cpp_file("cpp/activation.cpp")
        // (As above: the QML singleton DesktopStyle.)
        .cpp_file("cpp/desktopstyle.h")
        .cpp_file("cpp/desktopstyle.cpp")
        // (As above: the QML singleton WebLinks, which is all in its header.)
        .cpp_file("cpp/weblinks.h")
        .files(["src/browser.rs", "src/extensions.rs", "src/passwords.rs", "src/formfill.rs", "src/ytdlp.rs", "src/translator.rs"])
        .build();

    // QtWebEngineQuick::initialize() and QQuickWebEngineProfile — link the
    // runtime library directly since a -devel package may be absent.
    println!("cargo::rustc-link-arg=-l:libQt6WebEngineQuick.so.6");
    // Pointer lock and activation tokens talk to the Wayland compositor themselves
    // (cpp/pointerlock.cpp, cpp/activation.cpp).
    println!("cargo::rustc-link-arg=-l:libwayland-client.so.0");

    // What is built into the program of libraries that the system has too is kept to
    // itself: rav1d, under dav1d's names. The system's libraries that Kite loads look
    // their functions up by name, and one the program has under the same name is found
    // first. So they would make something with the program's library and hand it to the
    // system's, which is another version and takes it for something else. Servo had a
    // HarfBuzz and a FreeType of its own once, and a video with captions took Kite down
    // in `hb_ot_color_has_png` (Pango, in GStreamer's subtitle plugin). Kite uses the
    // system's now; their names stay here should a Servo bring its own again.
    if kweb {
        let script = std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("keep-bundled-libraries.ld");
        std::fs::write(&script, "{\n  local:\n    hb_*;\n    FT_*;\n    TT_*;\n    dav1d_*;\n};\n").expect("writing the linker's version script");
        println!("cargo::rustc-link-arg=-Wl,--version-script={}", script.display());
    }
}
