//! Embeds pdf.js (third_party/pdfjs, made by pdfjs/prepare.sh) for kweb's PDF documents
//! (`src/pdf.rs`): each file compressed, the viewer patched (see `patch_viewer`), and the
//! viewer's page made a template. Without third_party/pdfjs, kweb is built without the
//! viewer (`pdf::available()` is false) and a PDF shows as it did before.

use std::io::Write;
use std::path::{Path, PathBuf};

fn main() {
    engine_versions();
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../third_party/pdfjs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-changed=build.rs");
    let mut table = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    let mut template = String::new();
    let mut version = String::new();
    if root.join("web/viewer.mjs").is_file() {
        version = std::fs::read_to_string(root.join("VERSION")).unwrap_or_default().trim().to_owned();
        let packed = out.join("pdfjs");
        let _ = std::fs::remove_dir_all(&packed);
        std::fs::create_dir_all(&packed).unwrap();
        let mut files = vec![];
        walk(&root, &root, &mut files);
        files.sort();
        for (index, relative) in files.iter().enumerate() {
            let mut data = std::fs::read(root.join(relative)).unwrap();
            if relative == "web/viewer.mjs" {
                data = patch_viewer(String::from_utf8(data).unwrap()).into_bytes();
            }
            if relative == "web/viewer.html" {
                template = make_template(String::from_utf8(data.clone()).unwrap());
            }
            let name = format!("{index}.gz");
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            encoder.write_all(&data).unwrap();
            std::fs::write(packed.join(&name), encoder.finish().unwrap()).unwrap();
            table.push_str(&format!(
                "    ({relative:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/pdfjs/{name}\"))),\n"
            ));
        }
    }
    table.push_str("];\n");
    table.push_str(&format!("pub static VIEWER_TEMPLATE: &str = {template:?};\n"));
    table.push_str(&format!("pub static VERSION: &str = {version:?};\n"));
    std::fs::write(out.join("pdfjs.rs"), table).unwrap();
}

fn walk(root: &Path, dir: &Path, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(root, &path, files);
        } else if path.file_name().is_some_and(|name| name != "VERSION" && name != "LICENSE") {
            files.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Changes to pdf.js's viewer, each checked to apply (a pdf.js of another version that
/// no longer has the text fails the build, rather than lose one quietly):
fn patch_viewer(mut viewer: String) -> String {
    let mut replace = |old: &str, new: &str, all: bool| {
        let count = viewer.matches(old).count();
        assert!(count > 0 && (all || count == 1), "pdf.js's viewer.mjs has {count} of {old:?}: update kweb's build.rs");
        viewer = viewer.replace(old, new);
    };
    // The viewer runs in the PDF's own origin, so its storage is the site's: preferences,
    // the place last read in each document and saved signatures went into the site's
    // localStorage. They are kept in memory instead, for as long as the page is open.
    replace("localStorage.setItem(", "kwebPdfStorage.setItem(", true);
    replace("localStorage.getItem(", "kwebPdfStorage.getItem(", true);
    // The document shown is the one the page is: a `file` parameter in the PDF's own
    // address does not send the viewer elsewhere.
    replace(
        "params.get(\"file\") ?? AppOptions.get(\"defaultUrl\")",
        "AppOptions.get(\"defaultUrl\")",
        false,
    );
    // The document's own bytes, given by the engine (Servo's `give_pdf_to_viewer`) as a
    // `blob:` address when they have all come, with the PDF's address for its title and
    // name; not fetched again from there.
    replace(
        "if (file) {\n      this.open({\n        url: file\n      });",
        "if (globalThis.__kwebPdfData) {\n      globalThis.__kwebPdfData.then(url => this.open({ url, originalUrl: location.href }));\n    } else if (file) {\n      this.open({\n        url: file\n      });",
        false,
    );
    // kweb's options (where its files are, which document, what is off), set by the page
    // kweb makes for a PDF (`VIEWER_TEMPLATE`), before the viewer starts.
    replace(
        "document.blockUnblockOnload?.(true);",
        "document.blockUnblockOnload?.(true);\nif (globalThis.__kwebPdfOptions) AppOptions.setAll(globalThis.__kwebPdfOptions);",
        false,
    );
    format!(
        "const kwebPdfStorage = {{ map: new Map(), getItem(key) {{ return this.map.has(key) ? this.map.get(key) : null; }}, setItem(key, value) {{ this.map.set(key, String(value)); }} }};\n{viewer}"
    )
}

/// The viewer's page, with its files at kweb's own addresses (`{{BASE}}`, filled in by
/// `pdf.rs`) and kweb's options set before its scripts run.
fn make_template(page: String) -> String {
    let mut page = page;
    for (old, new) in [
        ("href=\"locale/locale.json\"", "href=\"{{BASE}}web/locale/locale.json\""),
        ("src=\"../build/pdf.mjs\"", "src=\"{{BASE}}build/pdf.mjs\""),
        ("href=\"viewer.css\"", "href=\"{{BASE}}web/viewer.css\""),
        ("src=\"viewer.mjs\"", "src=\"{{BASE}}web/viewer.mjs\""),
    ] {
        assert_eq!(page.matches(old).count(), 1, "pdf.js's viewer.html has no single {old:?}: update kweb's build.rs");
        page = page.replace(old, new);
    }
    let options = "<script>window.__kwebPdfData = new Promise(resolve => {\
        const given = () => document.documentElement.getAttribute(\"data-kweb-pdf\");\
        if (given()) resolve(given());\
        else document.addEventListener(\"kweb-pdf-data\", () => resolve(given()), { once: true });\
    });\
    window.__kwebPdfOptions = {\
        defaultUrl: location.href,\
        cMapUrl: \"{{BASE}}web/cmaps/\",\
        iccUrl: \"{{BASE}}web/iccs/\",\
        standardFontDataUrl: \"{{BASE}}web/standard_fonts/\",\
        wasmUrl: \"{{BASE}}web/wasm/\",\
        imageResourcesPath: \"{{BASE}}web/images/\",\
        workerSrc: \"{{BASE}}build/pdf.worker.mjs\",\
        rendererSrc: \"{{BASE}}build/pdf.renderer.mjs\",\
        sandboxBundleSrc: \"{{BASE}}build/pdf.sandbox.mjs\",\
        disablePreferences: true,\
        enableScripting: false,\
        enableAltTextModelDownload: false,\
        supportsPrinting: false\
    };</script>";
    // pdf.js's own Content-Security-Policy, for a viewer served from its own origin, allows
    // its files from 'self'; here 'self' is the PDF's origin, and the files come from
    // kweb's address for them (`{{ORIGIN}}`), which is allowed beside it.
    let policy_start = page.find("content=\"default-src").expect("pdf.js's viewer.html has its Content-Security-Policy");
    let policy_end = policy_start + page[policy_start..].find("\"\n").expect("the policy ends");
    let policy = page[policy_start..policy_end]
        .replace("'self'", "'self' {{ORIGIN}}")
        .replace("connect-src *", "connect-src * {{ORIGIN}}");
    assert!(policy.contains("script-src 'self' {{ORIGIN}}"), "pdf.js's viewer.html policy changed: update kweb's build.rs");
    page.replace_range(policy_start..policy_end, &policy);
    let head = page.find("<head>").expect("pdf.js's viewer.html has a <head>") + "<head>".len();
    page.insert_str(head, options);
    page
}

/// The versions of Servo and of SpiderMonkey (mozjs_sys) kweb is built with, from the
/// workspace's Cargo.lock, for `kweb::engine_versions` (Kite's About dialog). Unknown
/// ("?") without the lock file.
fn engine_versions() {
    let lock = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    let text = std::fs::read_to_string(&lock).unwrap_or_default();
    let version = |name: &str| {
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line == format!("name = \"{name}\"") {
                if let Some(v) = lines.next().and_then(|l| l.strip_prefix("version = \"")) {
                    return v.trim_end_matches('"').to_owned();
                }
            }
        }
        "?".to_owned()
    };
    println!("cargo:rustc-env=KWEB_SERVO_VERSION={}", version("servo"));
    // (mozjs_sys 153.6.0-1 is SpiderMonkey 153.6.)
    let mozjs = version("mozjs_sys");
    let spidermonkey = mozjs.split('.').take(2).collect::<Vec<_>>().join(".");
    println!("cargo:rustc-env=KWEB_SPIDERMONKEY_VERSION={spidermonkey}");
}
