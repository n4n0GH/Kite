//! Compiles parakeet.cpp and ggml (third_party/parakeet, made by parakeet/prepare.sh) into this
//! crate: the engine that turns speech into text. Without that folder, or on another kind of
//! processor than the two that ggml is fast on, kweb is built without speech recognition
//! (`cfg(engine)` is not set).
//!
//! On x86-64 it is compiled for processors with AVX2 (as Firefox's is): ggml's kernels are
//! chosen as it is compiled, and what is left without AVX2 is too slow to follow anybody who
//! speaks. `supported()` in src/lib.rs looks before any of it runs. On 64-bit ARM it runs on
//! every processor.

use std::path::{Path, PathBuf};
use std::process::Command;

/// What src/engine.rs calls. Everything else in there is made local: see `closed`.
const CALLED: &[&str] = &[
    "parakeet_capi_load_fd",
    "parakeet_capi_free",
    "parakeet_capi_free_string",
    "parakeet_capi_stream_begin_lang",
    "parakeet_capi_stream_chunk_samples",
    "parakeet_capi_stream_has_eou",
    "parakeet_capi_stream_feed",
    "parakeet_capi_stream_drain_words",
    "parakeet_capi_free_words",
    "parakeet_capi_stream_blank_seconds",
    "parakeet_capi_stream_end_utterance",
    "parakeet_capi_stream_finalize",
    "parakeet_capi_stream_free",
    "kweb_dictation_prepare",
    "kweb_dictation_threads",
];

/// For parakeet.cpp's own functions that none of those needs: compiled, and not linked.
const FLAGS: &[&str] = &["-ffunction-sections", "-fdata-sections", "-fvisibility=hidden"];

fn main() {
    println!("cargo:rustc-check-cfg=cfg(engine)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/glue.cpp");
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../third_party/parakeet");
    println!("cargo:rerun-if-changed={}", root.join("VERSION").display());
    let architecture = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let (folder, processor): (&str, &[&str]) = match architecture.as_str() {
        "x86_64" => ("x86", &["-mavx", "-mavx2", "-mbmi2", "-mf16c", "-mfma", "-msse4.2"]),
        "aarch64" => ("arm", &[]),
        _ => return,
    };
    if !root.join("VERSION").is_file() {
        println!("cargo:warning=no third_party/parakeet (crates/kweb-dictation/parakeet/prepare.sh makes it): built without speech recognition");
        return;
    }
    let (ggml, parakeet) = (root.join("ggml/src"), root.join("parakeet.cpp/src"));
    let of_ggml = |file: &str| ggml.join(file);
    let mut c: Vec<PathBuf> = ["ggml.c", "ggml-alloc.c", "ggml-quants.c", "ggml-cpu/ggml-cpu.c", "ggml-cpu/quants.c"].map(of_ggml).into();
    c.push(ggml.join(format!("ggml-cpu/arch/{folder}/quants.c")));
    let mut cpp: Vec<PathBuf> = [
        "ggml.cpp",
        "ggml-backend.cpp",
        "ggml-backend-meta.cpp",
        "ggml-backend-reg.cpp",
        "ggml-backend-dl.cpp",
        "ggml-opt.cpp",
        "ggml-threading.cpp",
        "gguf.cpp",
        "ggml-cpu/ggml-cpu.cpp",
        "ggml-cpu/binary-ops.cpp",
        "ggml-cpu/unary-ops.cpp",
        "ggml-cpu/hbm.cpp",
        "ggml-cpu/ops.cpp",
        "ggml-cpu/repack.cpp",
        "ggml-cpu/traits.cpp",
        "ggml-cpu/vec.cpp",
        "ggml-cpu/amx/amx.cpp",
        "ggml-cpu/amx/mmq.cpp",
    ]
    .map(of_ggml)
    .into();
    cpp.push(ggml.join(format!("ggml-cpu/arch/{folder}/repack.cpp")));
    let mut own: Vec<PathBuf> = std::fs::read_dir(&parakeet).unwrap().map(|entry| entry.unwrap().path()).collect();
    own.sort();
    // (parakeet.cpp: a wrapper for its command line program; the other reads WAV files.)
    cpp.extend(own.into_iter().filter(|path| {
        let name = path.file_name().unwrap_or_default();
        path.extension().is_some_and(|extension| extension == "cpp") && name != "parakeet.cpp" && name != "dr_wav_impl.cpp"
    }));
    cpp.push("src/glue.cpp".into());

    let commits = std::fs::read_to_string(root.join("VERSION")).unwrap_or_default();
    let ggml_commit = commits.lines().find_map(|line| line.strip_prefix("ggml ")).unwrap_or("?").to_owned();
    let compiler = |cpp: bool| {
        let mut build = cc::Build::new();
        // (As fast as it can be in a debug build of Kite too: with none it doesn't keep up.)
        build.cpp(cpp).std(if cpp { "c++17" } else { "c11" }).opt_level(3).debug(false).warnings(false).pic(true);
        for path in ["ggml/include", "ggml/src", "ggml/src/ggml-cpu", "parakeet.cpp/include", "parakeet.cpp/src"] {
            build.include(root.join(path));
        }
        for (name, value) in [
            ("_GNU_SOURCE", None),
            ("NDEBUG", None),
            ("GGML_USE_CPU", None),
            ("GGML_USE_CPU_REPACK", None),
            ("GGML_VERSION", Some("\"kweb\"")),
            ("GGML_COMMIT", Some(format!("\"{ggml_commit}\"").as_str())),
        ] {
            build.define(name, value);
        }
        for flag in FLAGS.iter().chain(processor) {
            build.flag(flag);
        }
        build
    };
    let mut objects = compiler(false).files(&c).compile_intermediates();
    objects.extend(compiler(true).files(&cpp).compile_intermediates());
    let engine = closed(&compiler(true), &objects);
    cc::Build::new().cpp(true).object(engine).compile("kwebdictation");
    println!("cargo:rustc-cfg=engine");
}

/// Where what C++ has run before `main` goes, between two names for src/glue.cpp. All else stays
/// as it is.
const TOGETHER: &str = "SECTIONS {
  kweb_dictation_begin : {
    kweb_dictation_first = .;
    KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
    KEEP(*(.init_array))
    kweb_dictation_last = .;
  }
}
";

/// One object of them all, with nothing to be seen of it from outside but what is `CALLED`.
///
/// What C++ makes of templates and inline functions (those of the standard library) has a copy
/// in every file that uses it, of which the linker keeps any one, for the whole program. Those
/// in here are compiled for AVX2: Qt's side of Kite could be given one, and end on a processor
/// without. Made local, they stay with whom they are for.
///
/// And what C++ has run before `main` (values of its own that have to be made: with AVX2 too) is
/// not to run whenever Kite starts: `TOGETHER` puts it where src/glue.cpp finds it.
fn closed(compiler: &cc::Build, objects: &[PathBuf]) -> PathBuf {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (together, engine) = (out.join("together.o"), out.join("engine.o"));
    let script = out.join("together.ld");
    std::fs::write(&script, TOGETHER).unwrap();
    let mut link = compiler.get_compiler().to_command();
    // (GNU's linker by name: it is the one with objcopy, and the script is for it.)
    link.args(["-r", "-nostdlib", "-fuse-ld=bfd", "-Wl,--force-group-allocation", "-Wl,-T"]).arg(&script);
    link.arg("-o").arg(&together).args(objects);
    run(&mut link, "the parts of the speech engine could not be put together");
    let mut close = Command::new(std::env::var("OBJCOPY").unwrap_or_else(|_| "objcopy".into()));
    for name in CALLED {
        close.arg(format!("--keep-global-symbol={name}"));
    }
    close.arg(&together).arg(&engine);
    run(&mut close, "objcopy (binutils) is needed to build the speech engine");
    let _ = std::fs::remove_file(Path::new(&together));
    ordinary(&engine, "kweb_dictation_begin");
    engine
}

/// Marks that section of an object file as ordinary data. It is of the kind of what was put in
/// it, a table of what is to run before `main`. LLVM's linker takes one section of this kind for
/// the program's, whatever it is called, and which one goes by the order of the files: Kite's own
/// table was passed over in the Flatpak, and it started without its windows (2026-12-27).
/// (GNU's objcopy can't change the kind.)
fn ordinary(object: &Path, name: &str) {
    const DATA: u32 = 1; // SHT_PROGBITS
    let mut file = std::fs::read(object).unwrap();
    let number = |at: usize, size: usize| file[at..at + size].iter().rev().fold(0, |sum, byte| sum << 8 | *byte as usize);
    // (The sections' headers: where, how large each, how many, and which one has the names. If
    // there are too many for that, the first one has the last two.)
    let (table, each) = (number(0x28, 8), number(0x3a, 2));
    let (mut count, mut names) = (number(0x3c, 2), number(0x3e, 2));
    if count == 0 {
        count = number(table + 0x20, 8);
    }
    if names == 0xffff {
        names = number(table + 0x28, 4);
    }
    let names = number(table + names * each + 0x18, 8);
    let wanted = [name.as_bytes(), &[0]].concat();
    let header = (0..count).map(|index| table + index * each).find(|header| file[names + number(*header, 4)..].starts_with(&wanted));
    let kind = header.unwrap_or_else(|| panic!("{object:?} has no {name}")) + 4;
    file[kind..kind + 4].copy_from_slice(&DATA.to_le_bytes());
    std::fs::write(object, file).unwrap();
}

fn run(command: &mut Command, what: &str) {
    match command.status() {
        Ok(status) if status.success() => {}
        other => panic!("{what}: {command:?}: {other:?}"),
    }
}
