//! Where what the distributor says waits for the Kite whose profile it is for.
//!
//! The distributor knows one name on the bus for all of Kite, and starts what belongs to it
//! if nobody has the name. So whoever has it (a running Kite, of whatever profile, or
//! [`crate::keeper`] while none runs) takes everything, and puts each word into the folder
//! of the profile that its token belongs to, as a file. The Kite of that profile watches the
//! folder, or finds the files there when it is started. Messages lie there as they came,
//! encrypted for the subscription.
//!
//! In a profile's `push` folder: `tokens/<token>`, an empty file for each token that is the
//! profile's, and `mail/<time>-<number>` for each word.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// In a profile.
pub const FOLDER: &str = "push";
const TOKENS: &str = "tokens";
const MAIL: &str = "mail";
/// A word that is being written.
const UNFINISHED: &str = ".part";
/// The specification has 4,096 bytes for a message.
pub const LONGEST_MESSAGE: usize = 64 * 1024;
/// The specification has 1,000 for an address.
const LONGEST_ENDPOINT: usize = 2000;
/// How many messages are kept for a token while Kite is closed: the newest.
const MOST_WAITING: usize = 20;
/// With more than this many for each token somebody sends faster than they are taken: it is
/// tidied up at once, not only when nothing has come for a while. (Whoever knows a
/// subscription's address can send without end, and they lie on the disk.)
const MOST_AT_ONCE: usize = 5 * MOST_WAITING;
/// And for how long. (Push services keep them for as long as the site said, four weeks and
/// a bit at most; the distributor doesn't say for how long that was.)
const LONGEST_WAIT: u64 = 28 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    /// It came for the subscription; `name` tells it from others, if the distributor has one.
    Message { name: String },
    /// Where the site's server is to send to from now on.
    Endpoint(String),
    /// The subscription is no more.
    Over,
}

/// Something the distributor said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    pub token: String,
    pub what: What,
    /// Of a message, as it was sent.
    pub body: Vec<u8>,
    /// Since 1970, in milliseconds.
    pub when: u64,
}

/// The first line of a letter's file; the rest is the body.
#[derive(Serialize, Deserialize)]
struct Head {
    token: String,
    when: u64,
    what: What,
}

/// Whether this can be a token of ours. (It becomes a file's name.)
fn is_token(token: &str) -> bool {
    (1..=100).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// Whether a site's server could send to this address.
fn is_endpoint(address: &str) -> bool {
    address.len() <= LONGEST_ENDPOINT && url::Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.has_host())
}

/// The `push` folder of one profile.
#[derive(Clone, Debug)]
pub struct Mailbox {
    folder: PathBuf,
}

fn make_private(folder: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

impl Mailbox {
    pub fn at(folder: &Path) -> Self {
        Self { folder: folder.to_owned() }
    }

    /// Where [`Self::take`] finds letters: the folder to be watched, which is there then.
    pub fn mail(&self) -> std::io::Result<PathBuf> {
        let mail = self.folder.join(MAIL);
        make_private(&mail)?;
        Ok(mail)
    }

    // ---- tokens ----

    /// What is said of this token is for this profile from now on.
    pub fn expect(&self, token: &str) -> std::io::Result<()> {
        make_private(&self.folder.join(TOKENS))?;
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(self.folder.join(TOKENS).join(token)).map(|_| ())
    }

    pub fn expect_no_more(&self, token: &str) {
        let _ = std::fs::remove_file(self.folder.join(TOKENS).join(token));
    }

    pub fn expects(&self, token: &str) -> bool {
        is_token(token) && self.folder.join(TOKENS).join(token).exists()
    }

    pub fn expected(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.folder.join(TOKENS)).into_iter().flatten().flatten();
        entries.filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| is_token(name)).collect()
    }

    // ---- letters ----

    fn is_too_full(&self) -> bool {
        let there = std::fs::read_dir(self.folder.join(MAIL)).into_iter().flatten().count();
        there > MOST_AT_ONCE && there > MOST_AT_ONCE * self.expected().len()
    }

    /// Puts a letter in.
    pub fn post(&self, letter: &Letter) -> std::io::Result<()> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let mail = self.mail()?;
        let head = Head { token: letter.token.clone(), when: letter.when, what: letter.what.clone() };
        let mut bytes = serde_json::to_vec(&head)?;
        bytes.push(b'\n');
        bytes.extend_from_slice(&letter.body);
        // (In the order they came, by their names; and two programs may write at once.)
        let name = format!("{:015}-{:06}-{}", letter.when, NUMBER.fetch_add(1, Ordering::Relaxed), std::process::id());
        let part = mail.join(format!("{name}{UNFINISHED}"));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
        // (The push service is told that it arrived: from then on this is the only copy.)
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(&part, mail.join(name))
    }

    /// The letters that are there, the oldest first, with their files: to be [`Self::done`]
    /// with each.
    pub fn letters(&self) -> Vec<(PathBuf, Letter)> {
        let entries = std::fs::read_dir(self.folder.join(MAIL)).into_iter().flatten().flatten();
        let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).filter(|path| !path.to_string_lossy().ends_with(UNFINISHED)).collect();
        files.sort();
        let read = |path: PathBuf| match read(&path) {
            Some(letter) => Some((path, letter)),
            None => {
                log::warn!("push: something in {} is no message", self.folder.display());
                self.done(&path);
                None
            }
        };
        files.into_iter().filter_map(read).collect()
    }

    pub fn done(&self, letter: &Path) {
        let _ = std::fs::remove_file(letter);
    }

    /// While nobody takes the letters: throws away the messages that are too many or too old,
    /// and what was never finished.
    pub fn tidy(&self, now: u64) {
        let mut waiting = std::collections::HashMap::<String, usize>::new();
        for (path, letter) in self.letters().into_iter().rev() {
            if matches!(letter.what, What::Message { .. }) {
                let so_far = waiting.entry(letter.token).or_default();
                *so_far += 1;
                if *so_far > MOST_WAITING || now.saturating_sub(letter.when) > LONGEST_WAIT {
                    self.done(&path);
                }
            }
        }
        for entry in std::fs::read_dir(self.folder.join(MAIL)).into_iter().flatten().flatten() {
            let old = || entry.metadata().and_then(|m| m.modified()).is_ok_and(|then| then.elapsed().is_ok_and(|ago| ago.as_secs() > 60));
            if entry.file_name().to_string_lossy().ends_with(UNFINISHED) && old() {
                self.done(&entry.path());
            }
        }
    }

    /// Throws away all that waits for this token.
    pub fn forget(&self, token: &str) {
        for (path, letter) in self.letters() {
            if letter.token == token {
                self.done(&path);
            }
        }
    }
}

fn read(path: &Path) -> Option<Letter> {
    let bytes = std::fs::read(path).ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    let head: Head = serde_json::from_slice(&bytes[..end]).ok()?;
    Some(Letter { token: head.token, what: head.what, body: bytes[end + 1..].to_vec(), when: head.when })
}

/// All profiles' mailboxes: `base` holds the folder `profiles`.
#[derive(Clone, Debug)]
pub struct PostOffice {
    base: PathBuf,
}

/// What became of something the distributor said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivered {
    Yes,
    /// It is something nobody can be told of.
    Nonsense,
    /// No profile knows the token.
    Unknown,
    /// It could not be written.
    Failed,
}

impl PostOffice {
    pub fn at(base: &Path) -> Self {
        Self { base: base.to_owned() }
    }

    fn mailboxes(&self) -> Vec<Mailbox> {
        let profiles = std::fs::read_dir(self.base.join("profiles")).into_iter().flatten().flatten();
        profiles.map(|profile| profile.path().join(FOLDER)).filter(|folder| folder.is_dir()).map(|folder| Mailbox { folder }).collect()
    }

    /// Whether any profile has a token.
    pub fn expects_anything(&self) -> bool {
        self.mailboxes().iter().any(|mailbox| !mailbox.expected().is_empty())
    }

    pub fn deliver(&self, letter: &Letter) -> Delivered {
        let sound = is_token(&letter.token)
            && match &letter.what {
                What::Message { name } => letter.body.len() <= LONGEST_MESSAGE && name.len() <= 1000,
                What::Endpoint(address) => is_endpoint(address),
                What::Over => true,
            };
        if !sound {
            return Delivered::Nonsense;
        }
        let Some(mailbox) = self.mailboxes().into_iter().find(|mailbox| mailbox.expects(&letter.token)) else { return Delivered::Unknown };
        match mailbox.post(letter) {
            Ok(()) => {
                if mailbox.is_too_full() {
                    mailbox.tidy(letter.when);
                }
                Delivered::Yes
            }
            Err(error) => {
                log::error!("push: a message could not be kept: {error}");
                Delivered::Failed
            }
        }
    }

    pub fn tidy(&self, now: u64) {
        for mailbox in self.mailboxes() {
            mailbox.tidy(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter(token: &str, when: u64, body: &[u8]) -> Letter {
        Letter { token: token.into(), what: What::Message { name: "n".into() }, body: body.to_vec(), when }
    }

    #[test]
    fn goes_to_the_profile_that_expects_it() {
        let base = tempfile::tempdir().unwrap();
        let [one, two] = ["one", "two words"].map(|name| Mailbox::at(&base.path().join("profiles").join(name).join(FOLDER)));
        one.expect("aa").unwrap();
        two.expect("bb").unwrap();
        let office = PostOffice::at(base.path());
        let message = letter("bb", 7, b"\n\0body\nwith lines");
        assert_eq!(office.deliver(&message), Delivered::Yes);
        assert_eq!(one.letters(), vec![]);
        let there = two.letters();
        assert_eq!(there.iter().map(|(_, letter)| letter).collect::<Vec<_>>(), [&message]);
        two.done(&there[0].0);
        assert_eq!(two.letters(), vec![]);
        two.expect_no_more("bb");
        assert_eq!(office.deliver(&message), Delivered::Unknown);
        assert_eq!(one.expected(), ["aa"]);
    }

    #[test]
    fn nothing_else_gets_in() {
        let base = tempfile::tempdir().unwrap();
        let mailbox = Mailbox::at(&base.path().join("profiles/one").join(FOLDER));
        mailbox.expect("aa").unwrap();
        let office = PostOffice::at(base.path());
        for token in ["", ".", "..", "../tokens/aa", "a/a", "a a", &"a".repeat(101)] {
            assert_eq!(office.deliver(&letter(token, 1, b"")), Delivered::Nonsense, "{token}");
        }
        assert_eq!(office.deliver(&letter("aa", 1, &vec![0; LONGEST_MESSAGE + 1])), Delivered::Nonsense);
        for address in ["", "not an address", "file:///etc/passwd", "javascript:1", &format!("https://a.example/{}", "x".repeat(3000))] {
            let word = Letter { what: What::Endpoint(address.into()), ..letter("aa", 1, b"") };
            assert_eq!(office.deliver(&word), Delivered::Nonsense, "{address}");
        }
        assert_eq!(mailbox.letters(), vec![]);
    }

    #[test]
    fn in_the_order_they_came() {
        let folder = tempfile::tempdir().unwrap();
        let mailbox = Mailbox::at(folder.path());
        for n in [5, 5, 5, 9, 10, 11] {
            mailbox.post(&letter("aa", n, n.to_string().as_bytes())).unwrap();
        }
        let when: Vec<u64> = mailbox.letters().iter().map(|(_, letter)| letter.when).collect();
        assert_eq!(when, [5, 5, 5, 9, 10, 11]);
    }

    #[test]
    fn many_at_once_are_no_more_than_that() {
        let base = tempfile::tempdir().unwrap();
        let mailbox = Mailbox::at(&base.path().join("profiles/one").join(FOLDER));
        mailbox.expect("aa").unwrap();
        mailbox.expect("bb").unwrap();
        let office = PostOffice::at(base.path());
        assert_eq!(office.deliver(&letter("bb", 1, b"")), Delivered::Yes);
        let mut most = 0;
        for n in 0..320 {
            assert_eq!(office.deliver(&letter("aa", 10 + n, b"")), Delivered::Yes);
            most = most.max(mailbox.letters().len());
        }
        assert!(most <= 2 * MOST_AT_ONCE, "{most}");
        let left = mailbox.letters();
        assert_eq!(left.last().unwrap().1.when, 329);
        assert!(left.iter().any(|(_, letter)| letter.token == "bb"), "the other's is still there");
    }

    #[test]
    fn the_newest_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let mailbox = Mailbox::at(folder.path());
        for n in 0..30 {
            mailbox.post(&letter("aa", 1000 + n, b"")).unwrap();
        }
        mailbox.post(&letter("bb", 1000, b"")).unwrap();
        mailbox.post(&Letter { what: What::Over, ..letter("aa", 1, b"") }).unwrap();
        std::fs::write(mailbox.mail().unwrap().join("nonsense"), "x").unwrap();
        mailbox.tidy(2000);
        let left = mailbox.letters();
        assert_eq!(
            left.iter().filter(|(_, letter)| letter.token == "aa" && letter.what != What::Over).map(|(_, letter)| letter.when).collect::<Vec<_>>(),
            (1010..1030).collect::<Vec<_>>()
        );
        assert_eq!(left.iter().filter(|(_, letter)| letter.token == "bb").count(), 1);
        assert_eq!(left.iter().filter(|(_, letter)| letter.what == What::Over).count(), 1);
        mailbox.tidy(2000 + LONGEST_WAIT);
        assert_eq!(mailbox.letters().len(), 1, "only the word that it is over");
        mailbox.forget("aa");
        assert_eq!(mailbox.letters(), vec![]);
    }
}
