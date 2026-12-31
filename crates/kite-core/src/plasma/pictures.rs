//! The picture of what plays (a film's still, a record's cover), for the desktop to show.
//!
//! A page names it by its address. Handed on as it was, the desktop fetched it from there:
//! Plasma's shell went online with what the user watches, past Kite's proxy and whatever a
//! firewall lets Kite alone do (GitHub issue #16, 2026-12-30). So Kite fetches it, on the way
//! its other requests take, without cookies and without saying what page it is for, and the
//! desktop gets a file.

use std::path::PathBuf;
use std::time::Duration;

/// A larger one is no cover.
const MOST_BYTES: u64 = 8 * 1024 * 1024;
/// How many are kept: the desktop may still be reading the one before, and a player that
/// goes back and forth needn't fetch them again.
const KEPT: usize = 4;

pub struct Picture {
    bytes: Vec<u8>,
    ending: &'static str,
}

/// What kind of picture this is, by how it begins. Only these: the desktop opens it, and a
/// server says what it likes of what it sends.
fn ending(bytes: &[u8]) -> Option<&'static str> {
    let at = |from: usize, what: &[u8]| bytes.get(from..from + what.len()) == Some(what);
    if at(0, b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if at(0, b"\xff\xd8\xff") {
        Some("jpg")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("webp")
    } else if at(0, b"GIF8") {
        Some("gif")
    } else if at(4, b"ftypavif") {
        Some("avif")
    } else {
        None
    }
}

/// Waits for the network: on a thread of its own.
pub fn fetch(address: &str) -> Option<Picture> {
    let quick = crate::net::config().timeout_connect(Some(Duration::from_secs(10))).timeout_global(Some(Duration::from_secs(20)));
    fetch_with(&quick.build().into(), address)
}

fn fetch_with(agent: &ureq::Agent, address: &str) -> Option<Picture> {
    let request =
        agent.get(address).header("User-Agent", crate::util::firefox_user_agent_now()).header("Accept", "image/png,image/jpeg,image/webp,image/*;q=0.8");
    let bytes = match request.call().and_then(|mut answer| answer.body_mut().with_config().limit(MOST_BYTES).read_to_vec()) {
        Ok(bytes) => bytes,
        Err(e) => {
            // (Without the address, which says what is watched.)
            log::debug!("media controls: no picture: {e}");
            return None;
        }
    };
    ending(&bytes).map(|ending| Picture { bytes, ending })
}

#[derive(Default)]
pub struct Pictures {
    /// By address, the oldest first. Without a file: there is none to be had there.
    kept: Vec<(String, Option<PathBuf>)>,
    /// One at a time, however often a page names another.
    fetching: bool,
    count: u32,
}

impl Pictures {
    /// The file with the picture of this address, as an address.
    pub fn file(&self, address: &str) -> Option<String> {
        let (_, file) = self.kept.iter().find(|(a, _)| a == address)?;
        Some(url::Url::from_file_path(file.as_ref()?).ok()?.into())
    }

    /// Is it to be fetched now? Whoever asks then does, and says what `came`.
    pub fn want(&mut self, address: &str) -> bool {
        if address.is_empty() || self.fetching || self.kept.iter().any(|(a, _)| a == address) {
            return false;
        }
        self.fetching = true;
        true
    }

    /// Whether there is a file of it now.
    pub fn came(&mut self, address: String, picture: Option<Picture>) -> bool {
        self.fetching = false;
        let file = picture.and_then(|picture| {
            self.count += 1;
            // (A name of its own: the desktop keeps what it has read by the name.)
            let file = crate::util::desktop_temp_dir().ok()?.join(format!("picture-{}.{}", self.count, picture.ending));
            std::fs::write(&file, picture.bytes).ok()?;
            Some(file)
        });
        let there = file.is_some();
        self.kept.push((address, file));
        while self.kept.len() > KEPT {
            remove(self.kept.remove(0).1);
        }
        there
    }

    /// Nothing plays any more: nothing is kept of it.
    pub fn forget(&mut self) {
        self.kept.drain(..).for_each(|(_, file)| remove(file));
    }
}

fn remove(file: Option<PathBuf>) {
    if let Some(file) = file {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nand so on";

    fn path(pictures: &Pictures, address: &str) -> PathBuf {
        url::Url::parse(&pictures.file(address).unwrap()).unwrap().to_file_path().unwrap()
    }

    #[test]
    fn a_picture_is_known_by_how_it_begins() {
        for (bytes, kind) in
            [(PNG, "png"), (b"\xff\xd8\xff\xe0", "jpg"), (b"RIFF\0\0\0\0WEBPVP8 ", "webp"), (b"GIF89a", "gif"), (b"\0\0\0\x20ftypavif", "avif")]
        {
            assert_eq!(ending(bytes), Some(kind));
        }
        for bytes in [&b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..], b"<!doctype html>", b"", b"RIFF", b"[Desktop Entry]", b"\0\0\0\x20ftypisom"] {
            assert_eq!(ending(bytes), None);
        }
    }

    #[test]
    fn each_is_fetched_once_and_one_at_a_time() {
        let mut p = Pictures::default();
        assert!(!p.want(""));
        assert!(p.want("a") && !p.want("a") && !p.want("b"));
        assert!(p.came("a".into(), Some(Picture { bytes: PNG.into(), ending: "png" })));
        assert_eq!(std::fs::read(path(&p, "a")).unwrap(), PNG);
        assert!(!p.want("a") && p.want("b"));
        // None there: not asked for again with every report of the page.
        assert!(!p.came("b".into(), None));
        assert!(!p.want("b") && p.file("b").is_none());
    }

    #[test]
    fn only_the_last_ones_are_kept_and_none_once_nothing_plays() {
        let mut p = Pictures::default();
        let mut files = Vec::new();
        for address in ["1", "2", "3", "4", "5"] {
            assert!(p.want(address) && p.came(address.into(), Some(Picture { bytes: PNG.into(), ending: "png" })));
            files.push(path(&p, address));
        }
        assert!(p.file("1").is_none() && !files[0].exists() && files[1..].iter().all(|f| f.exists()));
        p.forget();
        assert!(p.file("5").is_none() && files.iter().all(|f| !f.exists()));
    }

    #[test]
    fn what_a_server_sends_is_a_picture_of_some_size_or_nothing() {
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        let from = |status: &'static str, body: Vec<u8>| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}/cover", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let (mut asked, mut some) = (Vec::new(), [0; 1024]);
                while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut some).unwrap();
                    asked.extend_from_slice(&some[..n]);
                }
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
                String::from_utf8(asked).unwrap().to_lowercase()
            });
            let got = fetch_with(&agent, &address);
            (got, server.join().unwrap())
        };
        let (got, asked) = from("200 OK", PNG.into());
        assert_eq!(got.unwrap().bytes, PNG);
        assert!(!asked.contains("cookie:") && !asked.contains("referer:"));
        assert!(from("200 OK", b"<!doctype html>".into()).0.is_none());
        assert!(from("404 Not Found", PNG.into()).0.is_none());
        let mut large = PNG.to_vec();
        large.resize(MOST_BYTES as usize + 1, 0);
        assert!(from("200 OK", large).0.is_none());
    }
}
