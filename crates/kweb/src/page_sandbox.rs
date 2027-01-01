//! The sandbox around a page process (`kweb-sandbox`): which files it can open. Kite's process
//! knows them and says them on the command line, since a page process goes into the sandbox
//! before anything else.
//!
//! `KWEB_SANDBOX` (a test hook): `0`: none; `log`: nothing is refused, and what would be is
//! said on the standard error.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};
use std::time::Duration;

use kweb_sandbox::{Fence, Mode, Rules};

/// What the libraries read that the engine is made of, on any system.
const READ: &[&str] = &[
    // Programs, libraries and what belongs to them; a Flatpak's runtime and application, NixOS.
    "/usr",
    "/lib",
    "/lib64",
    "/app",
    "/nix/store",
    "/etc/ld.so.cache",
    "/etc/localtime",
    // This process, and what the computer is.
    "/proc/self",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/sys/vm/overcommit_memory",
    "/proc/sys/crypto/fips_enabled",
    "/sys/devices/system/node",
    "/sys/devices/system/cpu",
    "/dev/urandom",
];

fn mode() -> &'static str {
    match std::env::var("KWEB_SANDBOX").as_deref() {
        Ok("log") => "log",
        Ok("0") => "off",
        _ => "on",
    }
}

fn all_of_the_card() -> impl Iterator<Item = OsString> {
    static CARD: OnceLock<Vec<OsString>> = OnceLock::new();
    CARD.get_or_init(|| graphics_card().map(said).collect()).iter().cloned()
}

/// In Kite's process: what a page process's graphics process (`webgpu::process`) is told of its
/// sandbox. It has no folder of its own, and the graphics card whatever is set for videos.
pub(crate) fn graphics_arguments() -> Vec<OsString> {
    let mode = mode();
    let mut all = vec![OsString::from(mode)];
    if mode != "off" {
        // (Which drivers for Vulkan there are; and where whoever starts Kite says they are.)
        let mut drivers = vec![PathBuf::from("/etc/vulkan"), PathBuf::from("/etc/glvnd"), PathBuf::from("/run/opengl-driver")];
        for name in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"] {
            let named = named(name).map(|value| std::env::split_paths(&value).collect::<Vec<_>>());
            drivers.extend(named.into_iter().flatten().filter(|path| path.is_absolute()));
        }
        all.extend(system_rules().map(said));
        all.extend(drivers.into_iter().map(|path| said((b'r', path))));
        all.extend(all_of_the_card());
    }
    all
}

/// In Kite's process: what the process that recognises speech is told of its sandbox. There is
/// no file it can open.
pub(crate) fn speech_arguments() -> Vec<OsString> {
    vec![OsString::from(mode())]
}

/// In Kite's process: what a process that opens one picture or font (`pictures`) is told of its
/// sandbox. It can read the system's fonts, for drawings with text, and no other file.
pub(crate) fn picture_arguments() -> Vec<OsString> {
    static RULES: OnceLock<Vec<OsString>> = OnceLock::new();
    let rules = RULES.get_or_init(|| servo::system_font_folders().into_iter().map(|path| said((b'r', path))).collect());
    std::iter::once(OsString::from(mode())).chain(rules.iter().cloned()).collect()
}

/// In Kite's process: what a page process is told of its sandbox.
pub(crate) fn arguments(number: u64) -> Vec<OsString> {
    let mode = mode();
    let mut all = vec![OsString::from(mode)];
    if mode != "off" {
        static RULES: OnceLock<Vec<OsString>> = OnceLock::new();
        all.extend(RULES.get_or_init(rules).iter().cloned());
        all.extend(own_folder(number).map(|folder| said((b'w', folder))));
        if crate::page_process::WIDEVINE.get().unwrap_or(true) {
            all.extend(kweb_eme::widevine::folders().into_iter().map(|folder| said((b'r', folder))));
        }
        // (The user's to say, and to change: for the processes that begin from then on.)
        if crate::page_process::HARDWARE_VIDEO.get().unwrap_or(true) {
            all.extend(all_of_the_card());
        }
    }
    all
}

/// A page process's own folder, for the parts of videos that are there already, which can be
/// more than belongs in memory. It goes when the process does. One with private pages has it in
/// memory all the same (how much may be there: [`room_for_copies`]), or none.
fn own_folder(number: u64) -> Option<PathBuf> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        kweb_bridge::on_gone(|number| {
            for all in [OWN.get().cloned().flatten(), private_folders()].into_iter().flatten() {
                let _ = std::fs::remove_dir_all(all.join(number.to_string()));
            }
        });
    });
    let all = if kweb_bridge::is_private(number) {
        private_folders()?
    } else {
        OWN.get_or_init(|| folder_of_this_kite(&cache_folder()?.join("kite-pages"))).clone()?
    };
    let folder = all.join(number.to_string());
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder).ok()?;
    Some(folder)
}

fn private_folders() -> Option<PathBuf> {
    crate::private_storage::in_memory("pages")
}

/// In a page process: how much of a file may be kept in its folder, if that is in memory (as
/// that of private pages is): a quarter of what is free there, and no more than 1 GB. Of a
/// larger file there is only the part around what plays. `KWEB_COPY_ROOM` (a test hook): so many bytes.
#[cfg(feature = "media")]
fn room_for_copies() -> u64 {
    static ASKED: OnceLock<Option<u64>> = OnceLock::new();
    if let Some(asked) = ASKED.get_or_init(|| std::env::var("KWEB_COPY_ROOM").ok()?.parse().ok()) {
        return *asked;
    }
    let Some(folder) = cache_folder().and_then(|folder| std::ffi::CString::new(folder.into_os_string().into_vec()).ok()) else {
        return u64::MAX;
    };
    // SAFETY: a name that ends in a zero, and a struct of plain numbers that the system fills in.
    let (told, about) = unsafe {
        let mut about: libc::statfs = std::mem::zeroed();
        (libc::statfs(folder.as_ptr(), &mut about), about)
    };
    if told != 0 || about.f_type != libc::TMPFS_MAGIC {
        return u64::MAX;
    }
    (about.f_bavail.saturating_mul(about.f_bsize as u64) / 4).min(1 << 30)
}

/// The folder all of those are in.
static OWN: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The engine has ended, and its processes with it.
pub(crate) fn clear() {
    if let Some(Some(all)) = OWN.get() {
        let _ = std::fs::remove_dir_all(all);
    }
}

/// One folder for each Kite that runs, with a file that it keeps locked: one that is not is of
/// a Kite that has ended, and is removed. (Process numbers would not do: each Flatpak counts
/// its own from the beginning.)
fn folder_of_this_kite(all: &Path) -> Option<PathBuf> {
    let is_old = |path: &Path| {
        let old = |about: std::fs::Metadata| about.modified().ok()?.elapsed().ok();
        std::fs::metadata(path).ok().and_then(old).is_some_and(|age| age > Duration::from_secs(60))
    };
    for left in std::fs::read_dir(all).into_iter().flatten().flatten() {
        // (One that has begun just now may not have locked it yet.)
        let ended = File::open(left.path().join("lock")).map_or(true, |lock| lock.try_lock().is_ok());
        if ended && is_old(&left.path()) {
            let _ = std::fs::remove_dir_all(left.path());
        }
    }
    static LOCK: OnceLock<File> = OnceLock::new();
    let own = all.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&own).ok()?;
    let lock = File::create(own.join("lock")).ok()?;
    lock.try_lock().ok()?;
    let _ = LOCK.set(lock);
    Some(own)
}

fn named(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn cache_folder() -> Option<PathBuf> {
    named("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(named("HOME")?).join(".cache"))).filter(|folder| folder.is_absolute())
}

/// (`w`: a folder of its own; `r`: to read; `l`: only what is in it; `d`: a device to use.)
fn said((kind, path): (u8, PathBuf)) -> OsString {
    OsString::from_vec([&[kind, b':'], path.as_os_str().as_bytes()].concat())
}

/// What decoding video on the graphics card takes, and WebGPU: the card's render node, by which programs
/// use it that show nothing; not the one that has the screens. And what the kernel and udev say
/// of it, by which it is found.
fn graphics_card() -> impl Iterator<Item = (u8, PathBuf)> {
    let inside = |folder: &str| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let begins = |path: &PathBuf, with: &str| path.file_name().is_some_and(|name| name.as_bytes().starts_with(with.as_bytes()));
    let nodes = inside("/dev/dri").filter(move |path| begins(path, "renderD")).chain(inside("/dev").filter(move |path| begins(path, "nvidia")));
    let cards = inside("/sys/class/drm").filter_map(|card| std::fs::canonicalize(card.join("device")).ok());
    let told = inside("/run/udev/data").filter(move |path| begins(path, "c226:") || begins(path, "+drm:"));
    let read = ["/dev/dri", "/sys/class/drm", "/sys/dev/char", "/sys/module/nvidia", "/proc/driver/nvidia"].into_iter().map(PathBuf::from);
    // (udev looks through these for the card's.)
    let list = ["/sys/class", "/sys/bus"].into_iter().map(|path| (b'l', PathBuf::from(path)));
    nodes.map(|path| (b'd', path)).chain(cards.chain(told).chain(read).map(|path| (b'r', path))).chain(list)
}

/// What any program needs to run.
fn system_rules() -> impl Iterator<Item = (u8, PathBuf)> {
    let mut read: Vec<PathBuf> = READ.iter().map(PathBuf::from).collect();
    // The program itself, and what is beside it (an AppImage's own libraries).
    if let Some(folder) = std::env::var_os("APPDIR") {
        read.push(folder.into());
    }
    if let Ok(program) = std::env::current_exe() {
        read.push(program);
    }
    let devices = [(b'd', PathBuf::from("/dev/null"))];
    read.into_iter().map(|path| (b'r', path)).chain(devices)
}

fn rules() -> Vec<OsString> {
    let more = servo::system_font_folders().into_iter().chain(gstreamers()).map(|path| (b'r', path));
    system_rules().chain(more).map(said).collect()
}

/// The folder with GStreamer's list of its plugins, which Kite's process writes; and folders of
/// plugins that are not the system's.
fn gstreamers() -> Vec<PathBuf> {
    let list = plugin_list().and_then(|list| list.parent().map(Path::to_owned));
    if let Some(folder) = &list {
        let _ = std::fs::create_dir_all(folder);
    }
    let folders = ["GST_PLUGIN_PATH_1_0", "GST_PLUGIN_PATH", "GST_PLUGIN_SYSTEM_PATH_1_0", "GST_PLUGIN_SYSTEM_PATH"];
    let folders = folders.into_iter().filter_map(named).flat_map(|value| std::env::split_paths(&value).collect::<Vec<_>>());
    list.into_iter().chain(folders).filter(|path| path.is_absolute()).collect()
}

fn plugin_list() -> Option<PathBuf> {
    let list = named("GST_REGISTRY_1_0").or_else(|| named("GST_REGISTRY")).map(PathBuf::from);
    list.or_else(|| Some(cache_folder()?.join(format!("gstreamer-1.0/registry.{}.bin", std::env::consts::ARCH))))
}

/// The environment of a page process, for the libraries that keep files: GStreamer's list of
/// plugins is Kite's to look after, and what would go to the user's folders goes to the
/// process's own.
fn set_environment(own: Option<&PathBuf>) {
    let set = |name: &str, value: &OsStr| {
        // SAFETY: no other thread is there yet that could read the environment.
        unsafe { std::env::set_var(name, value) };
    };
    if let Some(list) = plugin_list() {
        set("GST_REGISTRY_1_0", list.as_os_str());
    }
    set("GST_REGISTRY_UPDATE", OsStr::new("no"));
    set("MESA_SHADER_CACHE_DISABLE", OsStr::new("true"));
    // (Overlays that games are started with, and the like: nothing for a page.)
    set("VK_LOADER_LAYERS_DISABLE", OsStr::new("~implicit~"));
    let nowhere = PathBuf::from("/nonexistent");
    let own = own.unwrap_or(&nowhere);
    for name in ["HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"] {
        set(name, own.as_os_str());
    }
}

/// In a page process, or one that does something for them, at its beginning: goes into the sandbox Kite's process asks for.
pub(crate) fn enter(arguments: impl Iterator<Item = OsString>) -> std::io::Result<Fence> {
    let mut arguments = arguments;
    let mode = match arguments.next().as_deref().and_then(OsStr::to_str) {
        Some("log") => Mode::Watch,
        Some("on") => Mode::On,
        _ => Mode::Off,
    };
    let mut rules = Rules::default();
    for argument in arguments {
        let argument = argument.as_bytes();
        let path = || PathBuf::from(OsStr::from_bytes(&argument[2..]));
        if argument.starts_with(b"r:") {
            rules.read.push(path());
        } else if argument.starts_with(b"w:") {
            rules.own.push(path());
        } else if argument.starts_with(b"l:") {
            rules.list.push(path());
        } else if argument.starts_with(b"d:") {
            rules.devices.push(path());
        }
    }
    if mode != Mode::Off {
        set_environment(rules.own.first());
    }
    #[cfg(feature = "media")]
    servo_media_gstreamer::set_room_for_copies(room_for_copies);
    if mode == Mode::On && kweb_sandbox::threads() > 1 {
        return Err(std::io::Error::other("there are threads already"));
    }
    kweb_sandbox::enter(mode, &rules)
}

/// Says what has become of it, once that can be said.
pub(crate) fn say(fence: std::io::Result<Fence>) {
    match fence {
        Ok(Fence { files: 0, calls: true }) => log::warn!("This system has no Landlock: this process can read files"),
        Ok(fence) => log::debug!("The sandbox: {fence:?}"),
        Err(error) => log::error!("This process has no sandbox: {error}"),
    }
}
