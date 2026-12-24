//! What sites keep on disk (their private file systems, their caches, what a CDM keeps for
//! them), by functions that are called as those of `std::fs`. A page process cannot open such a
//! file: Kite's process does it, if the file is one of the site whose pages the process has
//! ([`set_check`]), and hands it over open.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use kweb_bridge::{Handed, Known, Question, Whose};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct How {
    pub read: bool,
    pub write: bool,
    pub create: bool,
    pub truncate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    is_folder: bool,
    length: u64,
    modified: Option<SystemTime>,
}

impl About {
    pub fn is_dir(&self) -> bool {
        self.is_folder
    }
    pub fn is_file(&self) -> bool {
        !self.is_folder
    }
    pub fn length(&self) -> u64 {
        self.length
    }
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Do {
    Tell,
    List,
    Open(How),
    MakeFolder { all: bool },
    RemoveFile,
    RemoveFolder,
    Rename(PathBuf),
    Copy(PathBuf),
}

#[derive(Serialize, Deserialize)]
enum Done {
    Nothing,
    About(About),
    Names(Vec<String>),
    Open(Handed),
}

type Answer = std::result::Result<Done, i32>;
static FILES: Question<(PathBuf, Do), Answer> = Question::with_slow("a file of a site's", |(path, what)| {
    let other = match &what {
        Do::Rename(to) | Do::Copy(to) => Some(to),
        _ => None,
    };
    // (Nobody else than a page process has to be asked about: Kite itself may.)
    if let Some((_, whose)) = kweb_bridge::caller() {
        if ![Some(&path), other].into_iter().flatten().all(|path| is_of(path, &whose)) {
            log(&whose);
            return Err(libc::EACCES);
        }
    }
    carry_out(&path, what).map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))
});

pub fn known(known: &mut Known) {
    known.heard.push(&FILES);
}

type Check = fn(&Path, &Whose) -> bool;
static CHECK: OnceLock<Check> = OnceLock::new();

/// In Kite's process: says whether a path is of something the pages of a process may have. The
/// path is absolute, and there is no `..` in it.
pub fn set_check(check: Check) {
    let _ = CHECK.set(check);
}

fn is_of(path: &Path, whose: &Whose) -> bool {
    let is_plain = path.is_absolute() && path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    is_plain && CHECK.get().is_some_and(|check| check(path, whose))
}

fn log(whose: &Whose) {
    // (Without the path: it is the page process that chose its words.)
    eprintln!("kweb: a process with pages of {:?} asked for a file that is not theirs", whose.site);
}

fn carry_out(path: &Path, what: Do) -> Result<Done> {
    // (No link is followed at the end. None can be made by this way, either.)
    let is_link = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|about| about.is_symlink());
    match what {
        Do::Tell => {
            let about = std::fs::symlink_metadata(path)?;
            Ok(Done::About(About { is_folder: about.is_dir(), length: about.len(), modified: about.modified().ok() }))
        }
        Do::List => Ok(Done::Names(std::fs::read_dir(path)?.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect())),
        Do::Open(how) => {
            let mut options = std::fs::OpenOptions::new();
            options.read(how.read).write(how.write).create(how.create).truncate(how.truncate).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            let file = options.open(path)?;
            if !file.metadata()?.is_file() {
                return Err(Error::from_raw_os_error(libc::EISDIR));
            }
            Ok(Done::Open(Handed(file.into())))
        }
        Do::MakeFolder { all: true } => std::fs::create_dir_all(path).map(|()| Done::Nothing),
        Do::MakeFolder { all: false } => std::fs::create_dir(path).map(|()| Done::Nothing),
        Do::RemoveFile => std::fs::remove_file(path).map(|()| Done::Nothing),
        Do::RemoveFolder => std::fs::remove_dir_all(path).map(|()| Done::Nothing),
        Do::Rename(to) => std::fs::rename(path, to).map(|()| Done::Nothing),
        Do::Copy(to) if is_link(path) || is_link(&to) => Err(ErrorKind::InvalidInput.into()),
        Do::Copy(to) => std::fs::copy(path, to).map(|_| Done::Nothing),
    }
}

fn ask(path: &Path, what: Do) -> Result<Done> {
    FILES.ask((path.to_owned(), what)).ok_or(ErrorKind::NotConnected)?.map_err(Error::from_raw_os_error)
}

fn unexpected() -> Error {
    ErrorKind::InvalidData.into()
}

pub fn metadata(path: &Path) -> Result<About> {
    match ask(path, Do::Tell)? {
        Done::About(about) => Ok(about),
        _ => Err(unexpected()),
    }
}

pub fn is_dir(path: &Path) -> bool {
    metadata(path).is_ok_and(|about| about.is_dir())
}

pub fn is_file(path: &Path) -> bool {
    metadata(path).is_ok_and(|about| about.is_file())
}

/// The names in a folder (those that are text).
pub fn names(path: &Path) -> Result<Vec<String>> {
    match ask(path, Do::List)? {
        Done::Names(names) => Ok(names),
        _ => Err(unexpected()),
    }
}

pub fn open(path: &Path, how: How) -> Result<File> {
    match ask(path, Do::Open(how))? {
        Done::Open(file) => Ok(file.0.into()),
        _ => Err(unexpected()),
    }
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path, How { read: true, ..How::default() })?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    open(path, How { write: true, create: true, truncate: true, ..How::default() })?.write_all(bytes.as_ref())
}

pub fn create_dir(path: &Path) -> Result<()> {
    ask(path, Do::MakeFolder { all: false }).map(drop)
}

pub fn create_dir_all(path: &Path) -> Result<()> {
    ask(path, Do::MakeFolder { all: true }).map(drop)
}

pub fn remove_file(path: &Path) -> Result<()> {
    ask(path, Do::RemoveFile).map(drop)
}

pub fn remove_dir_all(path: &Path) -> Result<()> {
    ask(path, Do::RemoveFolder).map(drop)
}

pub fn rename(path: &Path, to: &Path) -> Result<()> {
    ask(path, Do::Rename(to.to_owned())).map(drop)
}

pub fn copy(path: &Path, to: &Path) -> Result<()> {
    ask(path, Do::Copy(to.to_owned())).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_std_does_it() {
        let folder = std::env::temp_dir().join(format!("kweb-files-{}", std::process::id()));
        let (a, b, inside) = (folder.join("a"), folder.join("b"), folder.join("c/d"));
        assert_eq!(metadata(&folder).unwrap_err().kind(), ErrorKind::NotFound);
        create_dir_all(&inside).unwrap();
        assert_eq!(create_dir(&inside).unwrap_err().kind(), ErrorKind::AlreadyExists);
        write(&a, "much more").unwrap();
        write(&a, "text").unwrap();
        assert_eq!((read(&a).unwrap(), metadata(&a).unwrap().length(), is_file(&a), is_dir(&a)), (b"text".to_vec(), 4, true, false));
        copy(&a, &b).unwrap();
        rename(&b, &inside.join("b")).unwrap();
        let mut found = names(&folder).unwrap();
        found.sort();
        assert_eq!(found, ["a", "c"]);
        // Not through a link, wherever it goes.
        std::os::unix::fs::symlink("/etc/hostname", folder.join("link")).unwrap();
        assert!(read(&folder.join("link")).is_err() && copy(&folder.join("link"), &b).is_err());
        assert!(open(&folder, How { read: true, ..How::default() }).is_err());
        remove_file(&a).unwrap();
        assert!(read(&a).is_err());
        remove_dir_all(&folder).unwrap();
        assert!(!is_dir(&folder));
    }

    #[test]
    fn only_plain_paths_of_the_site() {
        set_check(|path, whose| path.starts_with(Path::new("/kept").join(&whose.site)));
        let whose = Whose { site: "example.org".into(), ..Whose::default() };
        assert!(is_of(Path::new("/kept/example.org/file"), &whose));
        for wrong in ["/kept/other.org/file", "/kept/example.org/../other.org/file", "kept/example.org/file", "/etc/passwd", ""] {
            assert!(!is_of(Path::new(wrong), &whose), "{wrong}");
        }
    }
}
