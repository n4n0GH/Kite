//! Widevine, Google's decryption module (CDM) for protected video. Kite may not bring it along:
//! where no other browser has left one, the user can have it downloaded from Google, as
//! Firefox and Chromium do for themselves. Never without being asked (`crates/kite/src/
//! widevine.rs`, the bar over a page that wants it, and Settings → Web Engine).
//!
//! Which file it is, is fixed here (`widevine.json`): the release that Firefox ships its own
//! list for, with Google's addresses, its size and its SHA-512, which the file has to have or it
//! is thrown away. `packaging/update-widevine.py` takes over a newer one from Firefox's source.
//!
//! It is kept in Kite's data folder, for all its profiles (`widevine/<version>/`), where
//! both engines are told to look.

use anyhow::{anyhow, bail, Context};
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

/// The file of the module itself, in its folder.
pub const LIBRARY: &str = "libwidevinecdm.so";
/// What Google says with it: shown before it is downloaded (the same text is in the file).
pub const LICENSE: &str = include_str!("widevine-license.txt");
const USER_AGENT: &str = concat!("Kite/", env!("CARGO_PKG_VERSION"));

/// What can be downloaded: a component of Chrome's, for one kind of processor.
#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    #[serde(skip)]
    pub version: String,
    /// Where Google has it; the first that answers is taken.
    pub urls: Vec<String>,
    pub size: u64,
    pub sha512: String,
}

/// The release for this computer; none for a processor Google has none for (or that Firefox
/// lists none for).
pub fn offered() -> Option<&'static Release> {
    static OFFERED: LazyLock<Option<Release>> = LazyLock::new(|| {
        let list: serde_json::Value = serde_json::from_str(include_str!("widevine.json")).ok()?;
        let mut release: Release = serde_json::from_value(list.get(std::env::consts::ARCH)?.clone()).ok()?;
        release.version = list["version"].as_str()?.to_owned();
        Some(release)
    });
    OFFERED.as_ref().filter(|_| cfg!(target_os = "linux"))
}

/// The folder of Kite's own copies, one folder a version.
pub fn folder() -> anyhow::Result<PathBuf> {
    Ok(crate::paths::base_dir()?.join("widevine"))
}

/// Kite's own copy, the newest: its version and its library.
pub fn installed() -> Option<(String, PathBuf)> {
    installed_in(&folder().ok()?)
}

fn installed_in(folder: &Path) -> Option<(String, PathBuf)> {
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let version = entry.file_name().into_string().ok().filter(|name| is_version(name))?;
            let library = entry.path().join(LIBRARY);
            library.is_file().then_some((version, library))
        })
        .max_by_key(|(version, _)| numbers(version))
}

/// `4.10.3112.0`.
fn is_version(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(|part| part.parse::<u32>().is_ok() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map_while(|part| part.parse().ok()).collect()
}

/// Whether `version` is older than what can be downloaded now.
pub fn is_old(version: &str) -> bool {
    offered().is_some_and(|release| numbers(version) < numbers(&release.version))
}

/// Downloads what is [`offered`] and puts it in its folder, in place of an older one.
/// `progress(done, total)` in bytes as it goes; `stop` ends it.
pub fn download(progress: &mut dyn FnMut(u64, u64), stop: &AtomicBool) -> anyhow::Result<()> {
    let release = offered().ok_or_else(|| anyhow!("there is no Widevine for this computer's processor"))?;
    // (Through the proxy that is set, if one is.)
    let agent: ureq::Agent = crate::net::config().https_only(true).build().into();
    fetch(&agent, release, &folder()?, progress, stop)
}

fn fetch(agent: &ureq::Agent, release: &Release, folder: &Path, progress: &mut dyn FnMut(u64, u64), stop: &AtomicBool) -> anyhow::Result<()> {
    crate::util::private_dir(folder).with_context(|| format!("{} can't be made", folder.display()))?;
    // (On the same file system as where it goes to; gone by itself, whatever happens.)
    let work = tempfile::Builder::new().prefix(".download-").tempdir_in(folder)?;
    let mut failed = anyhow!("no address to download it from");
    for url in &release.urls {
        let mut file = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(work.path().join("component.crx3"))?;
        match fetch_file(agent, url, release, &mut file, progress, stop) {
            Ok(()) => return install(file, release, work.path(), folder),
            Err(e) if stop.load(Ordering::Relaxed) => return Err(e),
            Err(e) => {
                log::warn!("Widevine, from {url}: {e:#}");
                failed = e;
            }
        }
    }
    Err(failed)
}

/// The file at `url`, into `file`: only as long as it is said to be, and with that hash.
fn fetch_file(
    agent: &ureq::Agent,
    url: &str,
    release: &Release,
    file: &mut std::fs::File,
    progress: &mut dyn FnMut(u64, u64),
    stop: &AtomicBool,
) -> anyhow::Result<()> {
    progress(0, release.size);
    let mut response = agent.get(url).header("User-Agent", USER_AGENT).call()?;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader().take(release.size + 1);
    let mut hash = Sha512::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut done = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
        done += n as u64;
        progress(done.min(release.size), release.size);
    }
    if done != release.size {
        bail!("what came is not the file expected: {done} bytes, not {}", release.size);
    }
    let is: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if !is.eq_ignore_ascii_case(&release.sha512) {
        bail!("what came is not the file expected: its SHA-512 is another");
    }
    Ok(())
}

/// Takes the library, its manifest and its licence out of the component (a ZIP archive behind
/// a header of Chrome's), and puts the folder with them in its place in one step.
fn install(component: std::fs::File, release: &Release, work: &Path, folder: &Path) -> anyhow::Result<()> {
    if !is_version(&release.version) {
        bail!("not a version: {}", release.version);
    }
    let mut component = component;
    component.rewind()?;
    let mut archive = zip::ZipArchive::new(component).context("the component can't be read")?;
    let new = work.join("new");
    crate::util::private_dir(&new)?;
    let platform = match std::env::consts::ARCH {
        "aarch64" => "_platform_specific/linux_arm64/",
        _ => "_platform_specific/linux_x64/",
    };
    for (inside, name) in [(format!("{platform}{LIBRARY}"), LIBRARY), ("manifest.json".to_owned(), "manifest.json"), ("LICENSE".to_owned(), "LICENSE")] {
        let mut from = match archive.by_name(&inside) {
            Ok(entry) => entry,
            Err(_) if name != LIBRARY => continue,
            Err(e) => return Err(anyhow!("the component has no {inside}: {e}")),
        };
        let mut to = std::fs::File::create(new.join(name))?;
        std::io::copy(&mut from, &mut to)?;
        to.sync_all()?;
    }
    let place = folder.join(&release.version);
    if place.exists() {
        std::fs::remove_dir_all(&place)?;
    }
    std::fs::rename(&new, &place).with_context(|| format!("{} can't be made", place.display()))?;
    // (The older ones: a Kite that has one loaded keeps it until it ends.)
    for entry in std::fs::read_dir(folder)?.flatten() {
        if entry.file_name().to_str().is_some_and(|name| is_version(name) && name != release.version) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

/// Removes Kite's own copies.
pub fn remove() -> anyhow::Result<()> {
    remove_in(&folder()?)
}

fn remove_in(folder: &Path) -> anyhow::Result<()> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(is_version) {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    let _ = std::fs::remove_dir(folder);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;

    /// A component as Chrome's are: a header, then a ZIP archive.
    fn component(library: Option<&[u8]>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        let mut put = |name: &str, bytes: &[u8]| {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        };
        put("LICENSE", b"Google's");
        put("manifest.json", b"{}");
        put("../../escaped", b"no");
        if let Some(library) = library {
            for platform in ["linux_x64", "linux_arm64"] {
                put(&format!("_platform_specific/{platform}/{LIBRARY}"), library);
            }
        }
        let mut file = b"Cr24\x03\0\0\0\x10\0\0\0sixteen bytes...".to_vec();
        file.extend(zip.finish().unwrap().into_inner());
        file
    }

    fn release(file: &[u8], urls: Vec<String>) -> Release {
        let sha512 = Sha512::digest(file).iter().map(|byte| format!("{byte:02x}")).collect();
        Release { version: "4.10.3112.0".into(), urls, size: file.len() as u64, sha512 }
    }

    /// Serves `answers` in turn, one a connection (none: 404).
    fn serve(answers: Vec<Option<Vec<u8>>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/component.crx3", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let (status, body) = answer.map_or(("404 Not Found", Vec::new()), |body| ("200 OK", body));
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        address
    }

    fn take(release: &Release, folder: &Path) -> anyhow::Result<(u64, u64)> {
        let mut last = (0, 0);
        fetch(&ureq::Agent::new_with_defaults(), release, folder, &mut |done, total| last = (done, total), &AtomicBool::new(false))?;
        Ok(last)
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn what_is_offered_is_whole() {
        let Some(release) = offered() else { return };
        assert!(is_version(&release.version));
        assert_eq!(release.sha512.len(), 128);
        assert!(release.size > 1_000_000 && !release.urls.is_empty());
        assert!(release.urls.iter().all(|url| url.starts_with("https://") && url.contains(&release.version)));
        assert!(LICENSE.contains("Google LLC"));
        assert!(is_old("4.10.1.0") && !is_old(&release.version) && !is_old("99.0"));
    }

    #[test]
    fn downloads_checks_and_installs() {
        let base = tempfile::tempdir().unwrap();
        let folder = base.path().join("widevine");
        let file = component(Some(b"the module"));
        // An older one there, and the first address without the file.
        std::fs::create_dir_all(folder.join("4.9.9.0")).unwrap();
        std::fs::write(folder.join("4.9.9.0").join(LIBRARY), "old").unwrap();
        assert_eq!(installed_in(&folder).unwrap().0, "4.9.9.0");
        let (missing, good) = (serve(vec![None]), serve(vec![Some(file.clone())]));
        let last = take(&release(&file, vec![missing, good]), &folder).unwrap();
        assert_eq!(last, (file.len() as u64, file.len() as u64));
        assert_eq!(names(&folder), ["4.10.3112.0"]);
        assert_eq!(names(&folder.join("4.10.3112.0")), ["LICENSE", LIBRARY, "manifest.json"]);
        assert_eq!(names(base.path()), ["widevine"]);
        let (version, library) = installed_in(&folder).unwrap();
        assert_eq!((version.as_str(), std::fs::read(library).unwrap().as_slice()), ("4.10.3112.0", b"the module".as_slice()));
        // Once more, in its own place; then gone.
        take(&release(&file, vec![serve(vec![Some(file.clone())])]), &folder).unwrap();
        assert_eq!(names(&folder), ["4.10.3112.0"]);
        remove_in(&folder).unwrap();
        assert!(!folder.exists());
        remove_in(&folder).unwrap();
    }

    #[test]
    fn another_file_is_thrown_away() {
        let base = tempfile::tempdir().unwrap();
        let folder = base.path().join("widevine");
        let file = component(Some(b"the module"));
        let mut damaged = file.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let longer = [file.clone(), vec![0; 100_000]].concat();
        for (what, words) in [(damaged, "SHA-512"), (longer, "bytes"), (file[..file.len() - 1].to_vec(), "bytes")] {
            let e = take(&release(&file, vec![serve(vec![Some(what)])]), &folder).unwrap_err();
            assert!(e.to_string().contains(words), "{e}");
            assert!(names(&folder).is_empty());
        }
        // The right hash, and nothing in it to use.
        let empty = component(None);
        assert!(take(&release(&empty, vec![serve(vec![Some(empty.clone())])]), &folder).is_err());
        assert!(names(&folder).is_empty() && installed_in(&folder).is_none());
        // Stopped.
        let stopped =
            fetch(&ureq::Agent::new_with_defaults(), &release(&file, vec![serve(vec![Some(file.clone())])]), &folder, &mut |_, _| {}, &AtomicBool::new(true));
        assert!(stopped.is_err() && names(&folder).is_empty());
    }
}
