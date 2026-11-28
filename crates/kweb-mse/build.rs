//! Compiles the Media Source library in gst-mse/ (see vendor.sh) into this crate.

fn main() {
    println!("cargo:rerun-if-changed=gst-mse");
    let mut build = cc::Build::new();
    build
        .include("gst-mse")
        .include("gst-mse/kweb/mse")
        .define("BUILDING_KWEB_MSE", None)
        .define("GST_USE_UNSTABLE_API", None)
        .warnings(false);
    // The library needs GStreamer's headers (the development files of gstreamer and
    // gstreamer-plugins-base), and its parts for streams and for application sources.
    for package in ["gstreamer-1.0", "gstreamer-base-1.0", "gstreamer-app-1.0"] {
        let library = pkg_config::Config::new()
            .atleast_version("1.24")
            .probe(package)
            .unwrap_or_else(|error| panic!("kweb-mse needs GStreamer's development files ({package}): {error}"));
        for path in library.include_paths {
            build.include(path);
        }
    }
    for entry in std::fs::read_dir("gst-mse/kweb/mse").expect("gst-mse/ (see vendor.sh)") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "c") {
            build.file(path);
        }
    }
    build.compile("kwebmse");
}
