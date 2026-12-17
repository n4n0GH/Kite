//! Compiles the Media Source library and kweb's copy of the AV1 parser in gst-mse/ (see
//! vendor.sh) into this crate.

fn main() {
    println!("cargo:rerun-if-changed=gst-mse");
    let mut build = cc::Build::new();
    build
        .include("gst-mse")
        .include("gst-mse/kweb/mse")
        .include("gst-mse/kweb/av1parse")
        .define("BUILDING_KWEB_MSE", None)
        .define("GST_USE_UNSTABLE_API", None)
        .warnings(false);
    // The library needs GStreamer's headers (the development files of gstreamer and
    // gstreamer-plugins-base), and its parts for streams and for application sources; the
    // AV1 parser, GStreamer's AV1 bitstream library (gstreamer-plugins-bad's codecparsers),
    // and its video and codec helpers.
    for package in ["gstreamer-1.0", "gstreamer-base-1.0", "gstreamer-app-1.0", "gstreamer-codecparsers-1.0", "gstreamer-video-1.0", "gstreamer-pbutils-1.0"] {
        let library = pkg_config::Config::new()
            .atleast_version("1.24")
            .probe(package)
            .unwrap_or_else(|error| panic!("kweb-mse needs GStreamer's development files ({package}): {error}"));
        for path in library.include_paths {
            build.include(path);
        }
    }
    for folder in ["gst-mse/kweb/mse", "gst-mse/kweb/av1parse"] {
        for entry in std::fs::read_dir(folder).expect("gst-mse/ (see vendor.sh)") {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|extension| extension == "c") {
                build.file(path);
            }
        }
    }
    build.compile("kwebmse");
}
