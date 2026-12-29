//! Certificates that were withdrawn ("privacy.revokedCertificates"; kweb's pages).
//!
//! A certificate whose key was stolen, or that was given to the wrong person, is taken back by
//! who issued it long before it runs out. It still looks in order: that it was withdrawn has to
//! be known. Asking the issuer about each certificate would tell them who visits what, so
//! browsers have a list of all of them. This is Mozilla's, CRLite, as Firefox has it, from the
//! mirror that the project behind rustls runs for other programs (upki). Everything is looked
//! up on this computer, and nothing about the sites visited leaves it.
//!
//! The list is a set of files: a large one, made anew about once a month, and two small ones a
//! day with what came since. Each is a "clubcard", which answers "is this serial number of that
//! issuer among those withdrawn?" from a few words at places the question's hash names
//! (<https://c2sp.org/upki-revocation>; the arithmetic: <https://doi.org/10.1109/SP61157.2025.00128>).
//! Only the table of the issuers is held in memory, some hundred KiB. The words are read from
//! the files as they are asked for: they are 10 to 20 MB together, and one question needs a few KiB.

use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, ensure, Context};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Where the lists are: `manifest.json`, which names the files, and the files beside it.
const MIRROR: &str = "https://upki.rustls.dev/revocation/";
const USER_AGENT: &str = concat!("Kite/", env!("CARGO_PKG_VERSION"));
const MANIFEST: &str = "manifest.json";
/// How old what is known may be before it is asked whether there is more. (There is twice a day.)
const FRESH: Duration = Duration::from_secs(4 * 3600);
/// The updater looks this often whether it is time: a computer that slept has not waited.
const LOOK: Duration = Duration::from_secs(15 * 60);
/// The first pages of a session have the line to themselves.
const AT_FIRST: Duration = Duration::from_secs(10);
/// How long a certificate waits for lists that are still being opened, as Kite starts.
const PATIENCE: Duration = Duration::from_secs(1);
/// More than these is no list of theirs.
const MOST_FILES: usize = 1000;
const MOST_BYTES: u64 = 64 * 1024 * 1024;

/// What is asked about a certificate.
pub struct Asked<'a> {
    /// The SHA-256 of the public key (its SubjectPublicKeyInfo) of who issued it. More than one
    /// where a server sends several certificates of that name: it may have made some up, to
    /// have the wrong one asked about.
    pub issuers: &'a [[u8; 32]],
    /// The bytes of its serial number, as they are in it.
    pub serial: &'a [u8],
    /// The public logs it is in: each one's id, and since when (in milliseconds since 1970). A
    /// file of the list says up to when it has read which log.
    pub logged: &'a [([u8; 32], u64)],
}

// ---- one file -------------------------------------------------------------------

/// The certificates of one issuer, in one file.
struct Block {
    /// The rows (bits) that are theirs, and where they begin: in each of the first `rank`
    /// columns of the first filter, and in the second.
    rows: u32,
    rank: u8,
    offset: u32,
    exact_rows: u32,
    exact_offset: u32,
    /// The file lists those that were *not* withdrawn (an issuer who withdrew nearly all).
    inverted: bool,
    /// Serial numbers the filters say the wrong thing about.
    exceptions: Box<[Box<[u8]>]>,
}

/// A row of bits in the file.
struct Column {
    at: u64,
    words: u32,
}

struct Filter {
    file: File,
    /// The logs it has read: from when, up to when. Sorted by their ids.
    logs: Vec<([u8; 32], u64, u64)>,
    /// Issuers with withdrawn certificates in it. (Most of the thousand have none: about those
    /// there is nothing to keep.) Sorted by their keys' hashes.
    issuers: Vec<([u8; 32], Block)>,
    columns: Vec<Column>,
    exact: Column,
}

/// Reads a file from its beginning, never past what is left of it.
struct Reader {
    file: BufReader<File>,
    at: u64,
    size: u64,
}

impl Reader {
    fn bytes<const N: usize>(&mut self) -> anyhow::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.file.read_exact(&mut bytes)?;
        self.at += N as u64;
        Ok(bytes)
    }
    fn u8(&mut self) -> anyhow::Result<u8> {
        Ok(self.bytes::<1>()?[0])
    }
    fn u16(&mut self) -> anyhow::Result<u16> {
        Ok(u16::from_be_bytes(self.bytes()?))
    }
    fn u32(&mut self) -> anyhow::Result<u32> {
        Ok(u32::from_be_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> anyhow::Result<u64> {
        Ok(u64::from_be_bytes(self.bytes()?))
    }
    fn left(&self) -> u64 {
        self.size.saturating_sub(self.at)
    }
    fn column(&mut self) -> anyhow::Result<Column> {
        let words = self.u32()?;
        let column = Column { at: self.at, words };
        let bytes = u64::from(words) * 8;
        ensure!(bytes <= self.left(), "a column goes past the end");
        self.file.seek_relative(bytes as i64)?;
        self.at += bytes;
        Ok(column)
    }
}

impl Filter {
    fn open(path: &Path) -> anyhow::Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut from = Reader { file: BufReader::with_capacity(64 * 1024, file), at: 0, size };
        let version = from.bytes::<2>()?;
        ensure!(version == [4, 0], "version {}.{} of the format, which this Kite doesn't know", version[0], version[1]);

        let count = from.u16()?;
        ensure!(u64::from(count) * 48 <= from.left(), "more logs than it has room for");
        let mut logs = Vec::with_capacity(count.into());
        for _ in 0..count {
            logs.push((from.bytes()?, from.u64()?, from.u64()?));
        }
        logs.sort_unstable();

        let count = from.u32()?;
        ensure!(u64::from(count) * 52 <= from.left(), "more issuers than it has room for");
        let (mut issuers, mut highest_rank) = (vec![], 0);
        for _ in 0..count {
            let issuer = from.bytes::<32>()?;
            let mut block = Block {
                rows: from.u32()?,
                rank: from.u8()?,
                offset: from.u32()?,
                exact_rows: from.u32()?,
                exact_offset: from.u32()?,
                inverted: match from.u8()? {
                    0 => false,
                    1 => true,
                    _ => bail!("an issuer that is neither inverted nor not"),
                },
                exceptions: Box::default(),
            };
            let mut exceptions = vec![];
            for _ in 0..from.u16()? {
                let mut serial = vec![0; from.u8()?.into()];
                from.file.read_exact(&mut serial)?;
                from.at += serial.len() as u64;
                exceptions.push(serial.into());
            }
            block.exceptions = exceptions.into();
            if block.rows > 0 || block.inverted {
                highest_rank = highest_rank.max(block.rank);
                issuers.push((issuer, block));
            }
        }
        issuers.sort_unstable_by_key(|(issuer, _)| *issuer);
        issuers.shrink_to_fit();

        let count = from.u8()?;
        ensure!(highest_rank <= count, "an issuer in more columns than there are");
        let columns = (0..count).map(|_| from.column()).collect::<anyhow::Result<Vec<_>>>()?;
        let exact = from.column()?;
        ensure!(from.left() == 0, "more in it than there should be");
        Ok(Self { file: from.file.into_inner(), logs, issuers, columns, exact })
    }

    /// Whether what the file says holds for a certificate in these logs.
    fn covers(&self, logged: &[([u8; 32], u64)]) -> bool {
        logged.iter().any(|(log, at)| {
            self.logs.binary_search_by(|(id, ..)| id.cmp(log)).is_ok_and(|i| {
                let (_, from, to) = self.logs[i];
                (from..=to).contains(at)
            })
        })
    }

    /// Whether the certificate is among those withdrawn. `hash` is of `issuer` and `serial`.
    fn has(&self, issuer: &[u8; 32], hash: &[u8; 32], serial: &[u8]) -> std::io::Result<bool> {
        let Ok(i) = self.issuers.binary_search_by(|(id, _)| id.cmp(issuer)) else { return Ok(false) };
        let block = &self.issuers[i].1;
        Ok(self.listed(block, hash, serial)? != block.inverted)
    }

    fn listed(&self, block: &Block, hash: &[u8; 32], serial: &[u8]) -> std::io::Result<bool> {
        if block.rows == 0 {
            return Ok(false);
        }
        // The hash says which bits of 256 to add up, and (its last quarter) from which row on.
        // For one that is listed the sum is even, in every column. For any other one it is a
        // coin's toss, in each column anew: after two of them, on average, that is that.
        let mut mask: [u64; 4] = std::array::from_fn(|i| u64::from_le_bytes(hash[i * 8..][..8].try_into().expect("eight bytes")));
        mask[0] |= 1;
        let row = |offset: u32, rows: u32| u64::from(offset) + mask[3] % u64::from(rows.max(1));
        let first = row(block.offset, block.rows);
        for column in &self.columns[..block.rank.into()] {
            if self.odd(column, first, &mask)? {
                return Ok(false);
            }
        }
        // The few that got through all the same are told apart by the second filter.
        Ok(!self.odd(&self.exact, row(block.exact_offset, block.exact_rows), &mask)? && !block.exceptions.iter().any(|not| **not == *serial))
    }

    /// Whether the bits of `column` that `mask` picks, from `row` on, are odd in number.
    fn odd(&self, column: &Column, row: u64, mask: &[u64; 4]) -> std::io::Result<bool> {
        // (Five words hold any 256 bits. What is past the column's end counts as zero.)
        let (word, shift) = (row / 64, (row % 64) as u32);
        let there = u64::from(column.words).saturating_sub(word).min(5) as usize;
        let mut bytes = [0; 40];
        self.file.read_exact_at(&mut bytes[..there * 8], column.at + word * 8)?;
        let words: [u64; 5] = std::array::from_fn(|i| u64::from_be_bytes(bytes[i * 8..][..8].try_into().expect("eight bytes")));
        let mut sum = 0;
        for (i, mask) in mask.iter().enumerate() {
            let above = if shift == 0 { 0 } else { words[i + 1] << (64 - shift) };
            sum ^= (words[i] >> shift | above) & mask;
        }
        Ok(sum.count_ones() % 2 == 1)
    }
}

// ---- all of them ----------------------------------------------------------------

#[derive(Deserialize)]
struct Manifest {
    /// Seconds since 1970.
    generated_at: u64,
    #[serde(alias = "filters")]
    files: Vec<Named>,
}

#[derive(Deserialize)]
struct Named {
    filename: String,
    size: u64,
    /// SHA-256, in hex.
    hash: String,
}

impl Manifest {
    fn read(text: &str) -> anyhow::Result<Self> {
        let manifest: Self = serde_json::from_str(text)?;
        ensure!(!manifest.files.is_empty(), "it names no files");
        ensure!(manifest.files.len() <= MOST_FILES, "it names {} files", manifest.files.len());
        for file in &manifest.files {
            // (Never out of the folder, nor over the manifest or a hidden file there.)
            let name = &file.filename;
            let fine = name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && is_a_lists(name);
            ensure!(fine && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)), "a file of the name {name:?}");
            ensure!(file.size <= MOST_BYTES, "{name} would be {} bytes", file.size);
        }
        Ok(manifest)
    }
}

/// Whether a file of this name is one of the list's, by its ending.
fn is_a_lists(name: &str) -> bool {
    name.ends_with(".filter") || name.ends_with(".delta")
}

/// The lists as they are used.
struct Held {
    filters: Vec<Filter>,
    generated_at: u64,
    /// The manifest they were opened by.
    manifest: String,
}

impl Held {
    fn open(folder: &Path, text: String) -> anyhow::Result<Self> {
        let manifest = Manifest::read(&text)?;
        let open = |file: &Named| Filter::open(&folder.join(&file.filename)).with_context(|| file.filename.clone());
        let mut filters = manifest.files.iter().map(open).collect::<anyhow::Result<Vec<_>>>()?;
        // (The newest first: most of what is withdrawn is so soon after it was issued.)
        filters.reverse();
        Ok(Self { filters, generated_at: manifest.generated_at, manifest: text })
    }

    fn has(&self, asked: &Asked) -> std::io::Result<bool> {
        for issuer in asked.issuers {
            let hash: [u8; 32] = Sha256::new().chain_update(issuer).chain_update(asked.serial).finalize().into();
            for filter in self.filters.iter().filter(|filter| filter.covers(asked.logged)) {
                if filter.has(issuer, &hash, asked.serial)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

#[derive(Default)]
struct Updater {
    started: bool,
    /// Something changed: look now.
    woken: bool,
    /// Nothing is asked for before this, after it failed.
    not_before: Option<Instant>,
    failed_in_a_row: u32,
    trouble: String,
}

/// The lists of withdrawn certificates: one folder for all profiles, and for every Kite that
/// runs.
pub struct Revocations {
    folder: PathBuf,
    on: AtomicBool,
    held: RwLock<Option<Arc<Held>>>,
    /// Whether what is on the disk has been opened, or found not to be there.
    opened: (Mutex<bool>, Condvar),
    updater: (Mutex<Updater>, Condvar),
}

impl Revocations {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, on: AtomicBool::new(false), held: RwLock::default(), opened: Default::default(), updater: Default::default() }
    }

    /// Kite's: in its data folder, beside the profiles.
    pub fn of_kite() -> anyhow::Result<Self> {
        Ok(Self::new(crate::paths::base_dir()?.join("revoked-certificates")))
    }

    /// Whether certificates are looked up, and the lists kept up to date (once `start`ed).
    pub fn set_on(&self, on: bool) {
        if self.on.swap(on, Relaxed) != on {
            lock(&self.updater.0).woken = true;
            self.updater.1.notify_all();
        }
    }

    /// Opens the lists there are and keeps them up to date, on a thread of its own. To be
    /// called when they are needed: without an engine that asks, nothing is downloaded.
    pub fn start(self: &Arc<Self>) {
        // (A Kite under test, which has no wallet either, doesn't download them each time: only
        // from a stand-in on this computer, or if it is to be the `real` ones.)
        let mirror = match std::env::var("KITE_TEST_REVOCATIONS") {
            Ok(mirror) if mirror.starts_with("http://127.0.0.1:") => mirror,
            Ok(real) if real == "real" => MIRROR.to_owned(),
            _ if std::env::var_os("KITE_TEST_WALLET").is_some() => return,
            _ => MIRROR.to_owned(),
        };
        if std::mem::replace(&mut lock(&self.updater.0).started, true) {
            return;
        }
        let this = self.clone();
        let _ = std::thread::Builder::new().name("revocations".into()).spawn(move || this.keep_up_to_date(&mirror));
    }

    fn keep_up_to_date(&self, mirror: &str) {
        self.open_new();
        *lock(&self.opened.0) = true;
        self.opened.1.notify_all();
        let mut wait = if mirror == MIRROR { AT_FIRST } else { Duration::ZERO };
        loop {
            {
                let updater = lock(&self.updater.0);
                let (mut updater, _) = self.updater.1.wait_timeout_while(updater, wait, |updater| !updater.woken).unwrap_or_else(|e| e.into_inner());
                updater.woken = false;
            }
            wait = LOOK;
            if !self.on.load(Relaxed) {
                *self.held.write().unwrap_or_else(|e| e.into_inner()) = None;
                continue;
            }
            // (Another Kite may have brought new ones.)
            self.open_new();
            let too_soon = lock(&self.updater.0).not_before.is_some_and(|at| at > Instant::now());
            if too_soon || (self.held().is_some() && self.checked().is_some_and(|age| age < FRESH)) {
                continue;
            }
            // (The proxy that is set, if one is.)
            let agent = crate::net::config().https_only(mirror == MIRROR).build().into();
            let outcome = self.update(&agent, mirror);
            let mut updater = lock(&self.updater.0);
            match outcome {
                Ok(()) => (updater.failed_in_a_row, updater.not_before, updater.trouble) = (0, None, String::new()),
                Err(e) => {
                    log::warn!("the lists of withdrawn certificates couldn't be updated: {e:#}");
                    updater.trouble = format!("{e:#}");
                    // (After a quarter of an hour, then half, up to four hours.)
                    updater.not_before = Some(Instant::now() + (LOOK * (1 << updater.failed_in_a_row.min(4))).saturating_sub(Duration::from_secs(1)));
                    updater.failed_in_a_row += 1;
                }
            }
        }
    }

    fn held(&self) -> Option<Arc<Held>> {
        self.held.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How long ago it was last asked whether there is something new: the time of the manifest.
    /// None for one from the future (the clock was wrong, then or now), and without one.
    fn checked(&self) -> Option<Duration> {
        std::fs::metadata(self.folder.join(MANIFEST)).ok()?.modified().ok()?.elapsed().ok()
    }

    /// Opens what is on the disk, unless it is what is open.
    fn open_new(&self) {
        // (Twice: another Kite may take files away that the manifest just read still names.)
        for again in [true, false] {
            let Ok(text) = std::fs::read_to_string(self.folder.join(MANIFEST)) else { return };
            if self.held().is_some_and(|held| held.manifest == text) {
                return;
            }
            match Held::open(&self.folder, text) {
                Ok(held) => return self.hold(held),
                Err(e) if again => log::debug!("the lists of withdrawn certificates: {e:#}"),
                Err(e) => log::warn!("the lists of withdrawn certificates can't be read, and will be downloaded again: {e:#}"),
            }
        }
    }

    fn hold(&self, held: Held) {
        log::debug!("{} lists of withdrawn certificates", held.filters.len());
        *self.held.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(held));
    }

    /// Asks what files there are, downloads those that are not here, and uses them. As it was
    /// if that fails.
    fn update(&self, agent: &ureq::Agent, mirror: &str) -> anyhow::Result<()> {
        crate::util::private_dir(&self.folder).with_context(|| format!("{} can't be made", self.folder.display()))?;
        let alone = File::options().write(true).create(true).truncate(false).open(self.folder.join(".lock"))?;
        if alone.try_lock().is_err() {
            bail!("another Kite is downloading them just now");
        }
        let get = |name: &str, most: u64| -> anyhow::Result<Vec<u8>> {
            let mut response = agent.get(format!("{mirror}{name}")).header("User-Agent", USER_AGENT).call().with_context(|| name.to_owned())?;
            response.body_mut().with_config().limit(most).read_to_vec().with_context(|| name.to_owned())
        };
        let text = String::from_utf8(get(MANIFEST, 1024 * 1024)?)?;
        let place = self.folder.join(MANIFEST);
        if self.held().is_some_and(|held| held.manifest == text) && std::fs::read_to_string(&place).is_ok_and(|here| here == text) {
            // (Nothing new. That it was asked is what the manifest's time says.)
            File::options().write(true).open(&place)?.set_modified(SystemTime::now())?;
            return Ok(());
        }
        let manifest = Manifest::read(&text).context(MANIFEST)?;
        let (mut new, mut bytes) = (0, 0);
        for file in &manifest.files {
            let path = self.folder.join(&file.filename);
            let right = |data: &[u8]| data.len() as u64 == file.size && format!("{:x}", Sha256::digest(data)).eq_ignore_ascii_case(&file.hash);
            if std::fs::metadata(&path).is_ok_and(|data| data.len() == file.size) && std::fs::read(&path).is_ok_and(|data| right(&data)) {
                continue;
            }
            // (Turned off meanwhile.)
            if !self.on.load(Relaxed) {
                return Ok(());
            }
            let data = get(&file.filename, file.size + 1)?;
            ensure!(right(&data), "{} is not what it should be", file.filename);
            crate::util::write_atomic(&path, &data)?;
            (new, bytes) = (new + 1, bytes + data.len());
        }
        // (Opened before anybody is told of them: an older set that can be read is better than
        // a newer one that can't.)
        let held = Held::open(&self.folder, text)?;
        crate::util::write_atomic(&place, held.manifest.as_bytes())?;
        log::info!("the lists of withdrawn certificates are up to date: {new} new files, {bytes} bytes");
        self.hold(held);
        for entry in std::fs::read_dir(&self.folder)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // (Of the list's files, those it no longer has. Kites that have them open can still
            // read them.)
            if is_a_lists(&name) && !manifest.files.iter().any(|file| file.filename == name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// Whether the certificate was withdrawn, as far as is known. Where nothing is (no lists
    /// yet, an issuer who is not in them, a certificate newer than they are) it was not:
    /// pages are only kept back for what is known.
    pub fn is_revoked(&self, asked: &Asked) -> bool {
        if !self.on.load(Relaxed) || !lock(&self.updater.0).started {
            return false;
        }
        let held = self.held().or_else(|| {
            let opened = lock(&self.opened.0);
            drop(self.opened.1.wait_timeout_while(opened, PATIENCE, |opened| !*opened));
            self.held()
        });
        held.is_some_and(|held| {
            held.has(asked).unwrap_or_else(|e| {
                log::warn!("a list of withdrawn certificates can't be read: {e}");
                false
            })
        })
    }

    /// How up to date the lists are, for Settings.
    pub fn status(&self) -> String {
        let trouble = lock(&self.updater.0).trouble.clone();
        let of = self.held().map(|held| crate::util::local_time_fmt(SystemTime::UNIX_EPOCH + Duration::from_secs(held.generated_at), true, false));
        match (of, trouble.is_empty()) {
            (Some(of), true) => format!("Of {of}"),
            (Some(of), false) => format!("Of {of}. The last update failed: {trouble}"),
            (None, true) => String::new(),
            (None, false) => format!("Not there yet. The download failed: {trouble}"),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use clubcard::builder::{ApproximateRibbon, ClubcardBuilder, ExactRibbon};
    use clubcard_crlite::builder::CRLiteBuilderItem;
    use clubcard_crlite::{CRLiteClubcard, CRLiteCoverage, CRLiteQuery, Encoding, IssuerSpkiHash};
    use std::io::Write;
    use std::net::TcpListener;

    const LOG: [u8; 32] = [7; 32];
    const ISSUED: usize = 4096;

    fn serial(n: usize) -> [u8; 8] {
        n.to_be_bytes()
    }

    /// A file as Mozilla's own library writes it. Of each issuer's certificates (0 to `ISSUED`)
    /// the first so many are withdrawn; it has read `LOG` up to `to`.
    fn made(issuers: &[([u8; 32], usize)], to: u64) -> Vec<u8> {
        let item = |issuer: [u8; 32], withdrawn: usize, n: usize| match n < withdrawn {
            true => CRLiteBuilderItem::revoked(IssuerSpkiHash(issuer), serial(n).to_vec()),
            false => CRLiteBuilderItem::not_revoked(IssuerSpkiHash(issuer), serial(n).to_vec()),
        };
        let mut builder = ClubcardBuilder::new();
        let approximate = issuers.iter().map(|&(issuer, withdrawn)| {
            let mut ribbon = builder.new_approx_builder(&issuer);
            let inverted = withdrawn > ISSUED / 2;
            ribbon.set_universe_size(ISSUED);
            ribbon.set_inverted(inverted);
            (0..ISSUED).filter(|n| (*n < withdrawn) != inverted).for_each(|n| ribbon.insert(item(issuer, withdrawn, n)));
            ApproximateRibbon::from(ribbon)
        });
        let approximate = approximate.collect();
        builder.collect_approx_ribbons(approximate);
        let exact = issuers.iter().map(|&(issuer, withdrawn)| {
            let mut ribbon = builder.new_exact_builder(&issuer);
            (0..ISSUED).for_each(|n| ribbon.insert(item(issuer, withdrawn, n)));
            ExactRibbon::from(ribbon)
        });
        let exact = exact.collect();
        builder.collect_exact_ribbons(exact);
        let log = base64::engine::general_purpose::STANDARD.encode(LOG);
        let logs = format!(r#"[{{"LogID":"{log}","MinTimestamp":100,"MaxTimestamp":{to},"MMD":0,"MinEntry":0}}]"#);
        let logs = CRLiteCoverage::from_mozilla_ct_logs_json(logs.as_bytes());
        CRLiteClubcard::from(builder.build::<CRLiteQuery>(logs, ())).to_bytes(Encoding::V4).unwrap()
    }

    fn opened(folder: &Path, data: &[u8]) -> anyhow::Result<Filter> {
        std::fs::write(folder.join("one.filter"), data).unwrap();
        Filter::open(&folder.join("one.filter"))
    }

    fn has(filter: &Filter, issuer: [u8; 32], n: usize) -> bool {
        let hash = Sha256::new().chain_update(issuer).chain_update(serial(n)).finalize().into();
        filter.has(&issuer, &hash, &serial(n)).unwrap()
    }

    #[test]
    fn says_what_mozillas_library_put_in() {
        let folder = tempfile::tempdir().unwrap();
        // (A few, about a third, none, nearly all, all.)
        let issuers = [([1; 32], 13), ([2; 32], 1500), ([3; 32], 0), ([4; 32], 4000), ([5; 32], ISSUED)];
        let filter = opened(folder.path(), &made(&issuers, 1000)).unwrap();
        assert!(filter.issuers.iter().any(|(_, block)| block.inverted) && filter.issuers.iter().any(|(_, block)| !block.inverted));
        for (issuer, withdrawn) in issuers {
            for n in 0..ISSUED {
                assert_eq!(has(&filter, issuer, n), n < withdrawn, "{} of {issuer:?}", n);
            }
        }
        assert!(!has(&filter, [6; 32], 0), "an issuer it doesn't know");
    }

    #[test]
    fn what_is_cut_short_or_damaged_is_no_list_and_no_panic() {
        let folder = tempfile::tempdir().unwrap();
        let data = made(&[([1; 32], 13), ([4; 32], 4000)], 1000);
        for end in (0..data.len()).step_by(7) {
            assert!(opened(folder.path(), &data[..end]).is_err(), "cut at {end} of {}", data.len());
        }
        assert!(opened(folder.path(), &[&data[..], &[0]].concat()).is_err(), "something after its end");
        for at in 0..300.min(data.len()) {
            for bits in [0x01, 0x80, 0xff] {
                let mut damaged = data.clone();
                damaged[at] ^= bits;
                if let Ok(filter) = opened(folder.path(), &damaged) {
                    (0..20).for_each(|n| _ = (has(&filter, [1; 32], n), has(&filter, [4; 32], n)));
                }
            }
        }
    }

    /// Answers with the files of a folder, and notes what was asked for.
    fn serve(folder: PathBuf) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let notes = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let name = String::from_utf8_lossy(&request[..n]).split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_owned();
                let (status, body) = std::fs::read(folder.join(&name)).map_or(("404 Not Found", vec![]), |body| ("200 OK", body));
                notes.lock().unwrap().push(name);
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        (address, asked)
    }

    fn publish(folder: &Path, at: u64, files: &[(&str, &[u8])]) {
        let named = files.iter().map(|(name, data)| {
            std::fs::write(folder.join(name), data).unwrap();
            serde_json::json!({"filename": name, "size": data.len(), "hash": format!("{:x}", Sha256::digest(data))})
        });
        let manifest = serde_json::json!({"generated_at": at, "comment": "a test", "files": named.collect::<Vec<_>>()});
        std::fs::write(folder.join(MANIFEST), manifest.to_string()).unwrap();
    }

    #[test]
    fn brings_the_lists_and_only_what_is_new_of_them() {
        let (there, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mirror, asked) = serve(there.path().to_owned());
        let asked = || std::mem::take(&mut *asked.lock().unwrap());
        let agent = ureq::Agent::new_with_defaults();
        let lists = Revocations::new(here.path().join("lists"));
        lists.set_on(true);
        lock(&lists.updater.0).started = true;
        *lock(&lists.opened.0) = true;
        let revoked = |lists: &Revocations, issuers: &[[u8; 32]], n: usize, at: u64| {
            lists.is_revoked(&Asked { issuers, serial: &serial(n), logged: &[([9; 32], at), (LOG, at)] })
        };
        assert!(!revoked(&lists, &[[1; 32]], 5, 500), "without a list nothing is known");

        let (first, second) = (made(&[([1; 32], 10)], 1000), made(&[([1; 32], 20)], 2000));
        publish(there.path(), 1, &[("1.filter", &first)]);
        lists.update(&agent, &mirror).unwrap();
        assert_eq!(asked(), [MANIFEST, "1.filter"]);
        assert!(revoked(&lists, &[[1; 32]], 5, 500) && !revoked(&lists, &[[1; 32]], 15, 500));
        assert!(revoked(&lists, &[[8; 32], [1; 32]], 5, 500), "a made-up certificate of the issuer's name hides nothing");
        assert!(!revoked(&lists, &[[1; 32]], 5, 1001), "nor does the list speak of what came after it");
        assert!(!lists.is_revoked(&Asked { issuers: &[[1; 32]], serial: &serial(5), logged: &[] }), "nor of what is in no log");

        lists.update(&agent, &mirror).unwrap();
        assert_eq!(asked(), [MANIFEST], "nothing new");

        publish(there.path(), 2, &[("1.filter", &first), ("1-1.filter.delta", &second)]);
        lists.update(&agent, &mirror).unwrap();
        assert_eq!(asked(), [MANIFEST, "1-1.filter.delta"]);
        assert!(revoked(&lists, &[[1; 32]], 15, 500) && revoked(&lists, &[[1; 32]], 15, 1500) && revoked(&lists, &[[1; 32]], 5, 500));

        // Another file than was announced: what there was stays in use.
        publish(there.path(), 3, &[("1.filter", &first), ("1-1.filter.delta", &second), ("1-2.filter.delta", &first)]);
        std::fs::write(there.path().join("1-2.filter.delta"), &second).unwrap();
        assert!(lists.update(&agent, &mirror).unwrap_err().to_string().contains("is not what it should be"));
        // Nor is one put in use that can't be read, though it is what was announced.
        publish(there.path(), 3, &[("1.filter", &first), ("1-2.filter.delta", b"\x05\0something new")]);
        assert!(format!("{:#}", lists.update(&agent, &mirror).unwrap_err()).contains("version 5.0"));
        assert!(revoked(&lists, &[[1; 32]], 15, 500));
        assert!(Manifest::read(&std::fs::read_to_string(here.path().join("lists").join(MANIFEST)).unwrap()).unwrap().generated_at == 2);

        // The next Kite opens them from the disk; a damaged one is brought again, and those that
        // are over are gone.
        asked();
        std::fs::write(here.path().join("lists/1.filter"), &first[..first.len() - 1]).unwrap();
        let next = Revocations::new(here.path().join("lists"));
        next.set_on(true);
        next.open_new();
        assert!(next.held().is_none(), "a damaged set is not used");
        publish(there.path(), 4, &[("1.filter", &first)]);
        next.update(&agent, &mirror).unwrap();
        assert_eq!(asked(), [MANIFEST, "1.filter"]);
        assert!(next.held().is_some_and(|held| held.filters.len() == 1 && held.generated_at == 4));
        let mut names: Vec<_> = std::fs::read_dir(here.path().join("lists")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, [".lock", "1.filter", MANIFEST]);
        // The one before still has open what is gone, and takes the new one when it looks.
        assert!(revoked(&lists, &[[1; 32]], 15, 500));
        lists.open_new();
        assert!(!revoked(&lists, &[[1; 32]], 15, 500) && revoked(&lists, &[[1; 32]], 5, 500));
        lists.set_on(false);
        assert!(!revoked(&lists, &[[1; 32]], 5, 500), "turned off");
    }

    #[test]
    fn takes_no_file_of_a_strange_name() {
        let named = |name: &str| serde_json::json!({"generated_at": 1, "files": [{"filename": name, "size": 1, "hash": ""}]}).to_string();
        assert!(Manifest::read(&named("20261229-0-default.filter.delta")).is_ok());
        for name in ["../a.filter", "/a.filter", ".a.filter", "manifest.json", "", "a/b.filter", "a b.filter", ".lock"] {
            assert!(Manifest::read(&named(name)).is_err(), "{name}");
        }
        assert!(Manifest::read(r#"{"generated_at": 1, "files": []}"#).is_err());
    }
}
