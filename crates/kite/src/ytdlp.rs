//! `YtDownloader` — the only thing the Video Download plugin can run, and all
//! it can run is yt-dlp. Narrowed on purpose: plugins are fully trusted
//! (docs/plugins.md), so a general "run a program" door would hand a malicious
//! plugin a shell. Here Rust picks the program (yt-dlp on PATH, or in the home
//! folder beside the AppImage, never a path a plugin chose), validates the URL to
//! a YouTube video or a post on X (Twitter) that it rebuilds itself, and builds
//! every argument, so the worst a plugin can do is save a video from there.
//!
//! The program runs in a process group of its own, so stopping it stops what it
//! started (yt-dlp's ffmpeg); dropping the object stops everything.

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type YtDownloader = super::YtDownloaderRust;

        /// Looks for yt-dlp, ffmpeg and a JavaScript runtime; `tools` follows.
        #[qinvokable]
        #[cxx_name = "checkTools"]
        fn check_tools(self: Pin<&mut YtDownloader>);

        /// The folder yt-dlp can be put into to have it along with the AppImage: the home
        /// folder beside it, or "" if there is none.
        #[qinvokable]
        #[cxx_name = "ownFolder"]
        fn own_folder(self: &YtDownloader) -> QString;

        /// Starts saving the YouTube video, or the videos of the post on X, at `url`
        /// in `quality` (one of best|1080|720|480|audio) to `folder`. False when
        /// yt-dlp is missing, the URL is neither, or one is already running for it.
        #[qinvokable]
        fn start(self: Pin<&mut YtDownloader>, url: &QString, quality: &QString, folder: &QString) -> bool;
        /// Stops the download of `url` (and what it started). What it has so far stays:
        /// start() goes on from there.
        #[qinvokable]
        fn stop(self: Pin<&mut YtDownloader>, url: &QString);
        /// Stops it, if it runs, and takes away what it has so far of an unfinished file.
        #[qinvokable]
        fn discard(self: Pin<&mut YtDownloader>, url: &QString);

        /// yt-dlp (its path, or "" when missing), its version (or ""), and
        /// whether ffmpeg is installed.
        #[qsignal]
        fn tools(self: Pin<&mut YtDownloader>, found: QString, version: QString, ffmpeg: bool);
        /// A video of `url` is about to be saved as `path` (a post on X can have several,
        /// one after the other; audio may get another ending). `there`: such a file is
        /// there already, which yt-dlp leaves as it is.
        #[qsignal]
        fn begun(self: Pin<&mut YtDownloader>, url: QString, path: QString, there: bool);
        /// Bytes so far and in total (0 when not yet known) of that video, its picture and
        /// sound taken together. `exact`: the total is more than an estimate.
        #[qsignal]
        fn progress(self: Pin<&mut YtDownloader>, url: QString, done: f64, total: f64, exact: bool);
        /// It is saved, with this many bytes. `already`: it was there before.
        #[qsignal]
        fn saved(self: Pin<&mut YtDownloader>, url: QString, path: QString, size: f64, already: bool);
        /// Something yt-dlp reported going wrong for `url`.
        #[qsignal]
        fn failed(self: Pin<&mut YtDownloader>, url: QString, message: QString);
        /// The download of `url` ended: yt-dlp's exit code, or -1 when it was
        /// stopped or crashed.
        #[qsignal]
        fn finished(self: Pin<&mut YtDownloader>, url: QString, code: i32);
    }

    impl cxx_qt::Threading for YtDownloader {}
}

#[derive(Default)]
pub struct YtDownloaderRust {
    // url (canonical) -> the process group leader's pid, while it runs.
    active: HashMap<String, u32>,
    // url -> where the video it was at was to go: begun, not saved.
    unfinished: HashMap<String, PathBuf>,
    // Those running that are to leave nothing behind (discard()).
    discarded: HashSet<String>,
}

impl Drop for YtDownloaderRust {
    fn drop(&mut self) {
        for pid in self.active.values() {
            stop_group(*pid);
        }
    }
}

fn stop_group(pid: u32) {
    // SAFETY: a signal to the process group the child leads (made in start()).
    unsafe {
        libc::kill(-(pid as i32), libc::SIGTERM);
    }
}

/// Where yt-dlp and what it uses (ffmpeg, a JavaScript runtime) are looked for: PATH, and
/// before that the home folder beside the AppImage, if there is one (portable.rs).
fn search_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // (Without empty entries, which would be the folder it is started in.)
    let folders = kite_core::portable::programs().into_iter().chain(std::env::split_paths(&path)).filter(|folder| !folder.as_os_str().is_empty());
    std::env::join_paths(folders).unwrap_or(path)
}

/// The first `name` there, by name only: a plugin never chooses a path here.
fn on_path(name: &str) -> Option<PathBuf> {
    kite_core::external::find_on_path(&search_path(), name)
}

/// The canonical address of the one video a YouTube URL shows (its id is 11 of
/// `A-Za-z0-9_-`), or of a post on X (its id a number), rebuilt by us so only ever
/// `https://www.youtube.com/watch?v=<id>` or `https://x.com/i/status/<id>` (with
/// `/video/<n>`, if one of its videos is open) reaches yt-dlp — never whatever a page or
/// plugin passed. None for anything else. (ytdl.js has the same rules, for the button.)
pub fn canonical_video(url: &str) -> Option<String> {
    canonical_youtube(url).or_else(|| canonical_post(url))
}

const X_POST: &str = "https://x.com/i/status/";

fn canonical_post(url: &str) -> Option<String> {
    // A number as X writes them: digits, not more than a 64-bit one has, no zero first.
    fn number(s: &str, longest: usize) -> Option<&str> {
        ((1..=longest).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0')).then_some(s)
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let host = ["www.", "mobile.", "m."].iter().find_map(|sub| host.strip_prefix(sub)).unwrap_or(&host);
    if !matches!(host, "x.com" | "twitter.com") {
        return None;
    }
    let mut parts = path.split(['?', '#']).next()?.split('/');
    // <user>/status/<id>, i/status/<id> or i/web/status/<id>
    let user = parts.next().filter(|user| !user.is_empty())?;
    let mut next = parts.next()?;
    if user == "i" && next == "web" {
        next = parts.next()?;
    }
    let id = number(parts.next().filter(|_| next == "status")?, 19)?;
    let which = match (parts.next(), parts.next()) {
        (Some("video"), Some(n)) => number(n, 1),
        _ => None,
    };
    Some(which.map_or(format!("{X_POST}{id}"), |n| format!("{X_POST}{id}/video/{n}")))
}

/// Whether a child's profile may save the video at `url` (a canonical address): yt-dlp
/// fetches from the site itself, past the site filter and past the address that keeps
/// YouTube to its restricted mode. So not where the site is blocked, and not from YouTube
/// with safe search on. (X has no such mode.)
fn fine_for_a_child(url: &str, safe_search: bool, blocked: impl Fn(&str) -> bool) -> bool {
    if url.starts_with(X_POST) {
        !blocked("x.com")
    } else {
        !safe_search && !blocked("www.youtube.com")
    }
}

fn canonical_youtube(url: &str) -> Option<String> {
    fn id_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    }
    // The 11 characters after a marker, if exactly 11 id characters are there.
    fn take_id(s: &str) -> Option<&str> {
        let end = s.char_indices().take_while(|(_, c)| id_char(*c)).map(|(i, c)| i + c.len_utf8()).last().unwrap_or(0);
        let id = &s[..end];
        (id.len() == 11).then_some(id)
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    // host/...
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).or_else(|| host.strip_prefix("music.")).unwrap_or(&host);

    let id = if host == "youtube.com" {
        if let Some(q) = path.strip_prefix("watch?") {
            // v=<id> among &-separated pairs.
            q.split('&').find_map(|kv| kv.strip_prefix("v=")).and_then(take_id)
        } else if let Some(r) = path.strip_prefix("shorts/").or_else(|| path.strip_prefix("live/")) {
            take_id(r)
        } else {
            None
        }
    } else if host == "youtu.be" {
        take_id(path)
    } else {
        None
    }?;
    Some(format!("https://www.youtube.com/watch?v={id}"))
}

const PROGRESS: &str = "kite-progress";
const PARTS: &str = "kite-parts";
const BEGUN: &str = "kite-begun";
const SAVED: &str = "kite-saved";

/// yt-dlp's arguments for `url` (already canonical) to `folder` in `quality`.
/// Without ffmpeg, video and audio can't be joined (or audio converted), so it
/// takes the best single file. `js_runtime` is a runtime other than deno for it
/// to use on YouTube ("node"), or "". Every argument is built here.
fn build_args(url: &str, folder: &str, quality: &str, ffmpeg: bool, js_runtime: &str, route: &kite_core::net::Route) -> Vec<String> {
    let s = |x: &str| x.to_owned();
    let mut a = vec![
        // No configuration file: yt-dlp reads `yt-dlp.conf` from the folder it saves to
        // (and from the user's own), and such a file can name a program to run. That
        // folder is where downloads land, under the name the site gave them.
        s("--ignore-config"),
        s("--newline"),
        s("--no-playlist"),
        s("--progress"),
        s("--progress-template"),
        format!("download:{PROGRESS} %(info.format_id)s %(progress.status)s %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s"),
        s("--progress-delta"),
        s("0.25"),
        s("--print"),
        format!("before_dl:{PARTS} %(requested_formats.:.{{format_id,filesize,filesize_approx}})j"),
        s("--print"),
        format!("before_dl:{BEGUN} %(filesize)s %(filesize_approx)s %(filename)s"),
        s("--print"),
        format!("after_move:{SAVED} %(filepath)s"),
        s("-P"),
        s(folder),
        s("-o"),
        // (180 bytes of the title at most: a file's name can have 255, and a hundred
        // Japanese characters are 300.)
        s("%(title).180B [%(id)s].%(ext)s"),
    ];
    // A post on X without a video of its own, but with a link, would send yt-dlp to that
    // link: any address the post's author likes, this computer's own network included, and
    // past a child's site filter. So only its parts for X itself.
    if url.starts_with(X_POST) {
        a.extend([s("--use-extractors"), s("twitter,twitter:broadcast,twitter:spaces")]);
    }
    if !js_runtime.is_empty() {
        a.push(s("--js-runtimes"));
        a.push(s(js_runtime));
    }
    // The way out that is set for pages: through that proxy, or with none ("" tells
    // yt-dlp so, whatever the environment says). Otherwise as it finds it.
    match (route, route.proxy_address()) {
        (_, Some(proxy)) => a.extend([s("--proxy"), proxy]),
        (kite_core::net::Route::Direct, _) => a.extend([s("--proxy"), s("")]),
        _ => {}
    }
    let height = matches!(quality, "1080" | "720" | "480").then_some(quality);
    if quality == "audio" {
        a.extend(if ffmpeg { ["-f", "ba/b", "-x"].iter() } else { ["-f", "ba[ext=m4a]/ba/b"].iter() }.map(|x| s(x)));
    } else if !ffmpeg {
        a.push(s("-f"));
        a.push(s("b"));
    }
    if let Some(h) = height {
        // The best up to that, else the next above. ("res" is the shorter side: an upright
        // video of 720 x 1280 is a 720p one, too.)
        a.push(s("-S"));
        a.push(format!("res:{h}"));
    }
    // The URL is positional and built by us, but keep it past `--` all the same.
    a.push(s("--"));
    a.push(s(url));
    a
}

/// What a line yt-dlp printed means, for the queued readers below.
#[derive(Debug, PartialEq)]
enum Event {
    Begun { path: String },
    Progress { done: f64, total: f64, exact: bool },
    Saved { path: String },
    Error(String),
}

/// One of the files a video comes in (its picture, its sound), joined in the end.
#[derive(Default)]
struct Part {
    format: String,
    done: f64,
    total: f64,
    exact: bool,
}

/// Follows what yt-dlp prints, video after video.
#[derive(Default)]
struct Reader {
    parts: Vec<Part>,
    // Something of this video was fetched, in this run.
    fetched: bool,
}

impl Reader {
    fn read(&mut self, line: &str) -> Option<Event> {
        let (what, rest) = line.split_once(' ')?;
        // ("NA" where yt-dlp doesn't know.)
        let number = |n: Option<&str>| n.and_then(|n| n.parse::<f64>().ok()).filter(|n| *n > 0.0);
        match what {
            PARTS => {
                let known: Vec<serde_json::Value> = serde_json::from_str(rest).unwrap_or_default();
                self.fetched = false;
                self.parts = known
                    .iter()
                    .map(|p| {
                        let size = p["filesize"].as_f64();
                        Part {
                            format: p["format_id"].as_str().unwrap_or_default().to_owned(),
                            done: 0.0,
                            total: size.or(p["filesize_approx"].as_f64()).unwrap_or(0.0),
                            exact: size.is_some(),
                        }
                    })
                    .collect();
                None
            }
            BEGUN => {
                let mut it = rest.splitn(3, ' ');
                let (size, about) = (number(it.next()), number(it.next()));
                let path = it.next()?.to_owned();
                // (One file with everything: what comes is all of it.)
                if self.parts.is_empty() {
                    self.parts.push(Part { total: size.or(about).unwrap_or(0.0), exact: size.is_some(), ..Part::default() });
                }
                Some(Event::Begun { path })
            }
            PROGRESS => {
                let mut it = rest.split(' ');
                let (format, status) = (it.next()?, it.next()?);
                let (done, total, about) = (number(it.next()), number(it.next()), number(it.next()));
                let at = self.parts.iter().position(|p| p.format == format).or_else(|| self.parts.iter().position(|p| p.format.is_empty()));
                let at = at.unwrap_or_else(|| {
                    self.parts.push(Part::default());
                    self.parts.len() - 1
                });
                let part = &mut self.parts[at];
                part.format = format.to_owned();
                if let Some(total) = total {
                    (part.total, part.exact) = (total, true);
                } else if let Some(about) = about.filter(|_| !part.exact) {
                    part.total = about;
                }
                self.fetched |= done.is_some();
                // (One that is there from before is "finished" without a number.)
                part.done = done.unwrap_or(if status == "finished" { part.total } else { part.done });
                if status == "finished" {
                    (part.total, part.exact) = (part.done, true);
                }
                part.total = part.total.max(if part.total > 0.0 { part.done } else { 0.0 });
                // (A total that leaves one out would be one to run past.)
                let sum = |of: fn(&Part) -> f64| self.parts.iter().map(of).sum::<f64>();
                Some(Event::Progress { done: sum(|p| p.done), total: sum(|p| p.total), exact: self.parts.iter().all(|p| p.exact) })
            }
            SAVED => Some(Event::Saved { path: rest.to_owned() }),
            "ERROR:" => {
                // Drop yt-dlp's "[youtube] <id>: " lead-in.
                let msg = rest.splitn(2, ": ").last().unwrap_or(rest);
                Some(Event::Error(in_plain_words(msg)))
            }
            _ => None,
        }
    }
}

/// What yt-dlp says went wrong, without its advice for the command line.
fn in_plain_words(msg: &str) -> String {
    if msg.starts_with("No video could be found in this tweet") {
        return "There's no video in this post.".to_owned();
    }
    if msg.starts_with("NSFW tweet") || msg.starts_with("You are not authorized to view this protected tweet") {
        return "X shows this post only to people who are signed in, which yt-dlp isn't.".to_owned();
    }
    if let Some((_, address)) = msg.split_once("No suitable extractor").and_then(|(_, rest)| rest.split_once("found for URL ")) {
        let host = address.split("://").nth(1).and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or(address);
        return format!("The post leads to another site ({host}). Only X's own videos are saved.");
    }
    msg.split(" Use --").next().unwrap_or(msg).to_owned()
}

/// Reads lines (ended by \n or by \r, as progress lines are) until the end.
fn each_line(from: impl Read, mut each: impl FnMut(&str)) {
    let mut r = BufReader::new(from);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                for part in String::from_utf8_lossy(&buf).split(['\n', '\r']) {
                    if !part.is_empty() {
                        each(part);
                    }
                }
            }
        }
    }
}

impl qobject::YtDownloader {
    fn check_tools(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let yt = on_path("yt-dlp");
            let ffmpeg = on_path("ffmpeg").is_some();
            let version = yt
                .as_ref()
                .and_then(|p| {
                    kite_core::external::command(p).env("PATH", search_path()).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
                })
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            let found = yt.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = thread.queue(move |o| o.tools(QString::from(&found), QString::from(&version), ffmpeg));
        });
    }

    fn own_folder(&self) -> QString {
        kite_core::portable::home().map(|home| QString::from(&*home.to_string_lossy())).unwrap_or_default()
    }

    fn start(mut self: Pin<&mut Self>, url: &QString, quality: &QString, folder: &QString) -> bool {
        let Some(url) = canonical_video(&url.to_string()) else {
            log::warn!("YtDownloader.start: neither a YouTube video nor a post on X");
            return false;
        };
        if self.active.contains_key(&url) {
            return false;
        }
        let parental = &crate::state::app().parental;
        let safe_search = parental.restrictions().is_some_and(|r| r.safe_search);
        if !fine_for_a_child(&url, safe_search, |host| parental.filter.is_on() && parental.filter.check(host).is_some()) {
            log::warn!("YtDownloader.start: not in this profile (parental controls)");
            return false;
        }
        // (A folder, named in full: with none yt-dlp saves to where Kite was started,
        // and looks there for more to read.)
        if !Path::new(&folder.to_string()).is_absolute() {
            log::warn!("YtDownloader.start: the folder to save to has to be a full path");
            return false;
        }
        let Some(yt_dlp) = on_path("yt-dlp") else {
            log::warn!("YtDownloader.start: yt-dlp isn't installed");
            return false;
        };
        let quality = quality.to_string();
        if !matches!(quality.as_str(), "best" | "1080" | "720" | "480" | "audio") {
            log::warn!("YtDownloader.start: unknown quality {quality}");
            return false;
        }
        let ffmpeg = on_path("ffmpeg").is_some();
        // yt-dlp finds deno itself; node it has to be told of.
        let js_runtime = if on_path("deno").is_none() && on_path("node").is_some() { "node" } else { "" };
        let args = build_args(&url, &folder.to_string(), &quality, ffmpeg, js_runtime, &kite_core::net::route());

        // (Started as Kite's other outside programs are: without Kite's own environment
        // and open files, external.rs. It runs ffmpeg and a JavaScript runtime in turn.)
        let mut child = match kite_core::external::command(&yt_dlp)
            .env("PATH", search_path())
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                log::warn!("YtDownloader.start: yt-dlp didn't start: {e}");
                return false;
            }
        };
        let pid = child.id();
        self.as_mut().rust_mut().active.insert(url.clone(), pid);

        let mut readers = Vec::new();
        for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
            .into_iter()
            .flatten()
        {
            let thread = self.qt_thread();
            let url = url.clone();
            readers.push(std::thread::spawn(move || {
                // (Errors come on the one stream, all else on the other, in order.)
                let mut reader = Reader::default();
                let mut there = false;
                each_line(stream, |line| {
                    let Some(event) = reader.read(line) else { return };
                    let url = url.clone();
                    let _ = match event {
                        Event::Begun { path } => {
                            there = Path::new(&path).exists();
                            thread.queue(move |mut o| {
                                if !there {
                                    o.as_mut().rust_mut().unfinished.insert(url.clone(), PathBuf::from(&path));
                                }
                                o.begun(QString::from(&url), QString::from(&path), there)
                            })
                        }
                        Event::Progress { done, total, exact } => thread.queue(move |o| o.progress(QString::from(&url), done, total, exact)),
                        Event::Saved { path } => {
                            let size = std::fs::metadata(&path).map_or(0, |m| m.len()) as f64;
                            let already = there && !reader.fetched;
                            thread.queue(move |mut o| {
                                o.as_mut().rust_mut().unfinished.remove(&url);
                                o.saved(QString::from(&url), QString::from(&path), size, already)
                            })
                        }
                        Event::Error(msg) => thread.queue(move |o| o.failed(QString::from(&url), QString::from(&msg))),
                    };
                })
            }));
        }
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            for r in readers {
                let _ = r.join();
            }
            let _ = thread.queue(move |mut o| {
                o.as_mut().rust_mut().active.remove(&url);
                if o.as_mut().rust_mut().discarded.remove(&url) {
                    o.as_mut().remove_unfinished(&url);
                }
                o.finished(QString::from(&url), code);
            });
        });
        true
    }

    fn stop(self: Pin<&mut Self>, url: &QString) {
        if let Some(url) = canonical_video(&url.to_string()) {
            if let Some(pid) = self.active.get(&url) {
                stop_group(*pid);
            }
        }
    }

    fn discard(mut self: Pin<&mut Self>, url: &QString) {
        let Some(url) = canonical_video(&url.to_string()) else { return };
        if let Some(pid) = self.active.get(&url).copied() {
            // (Once it has ended: it could still write.)
            self.as_mut().rust_mut().discarded.insert(url);
            stop_group(pid);
        } else {
            self.remove_unfinished(&url);
        }
    }

    fn remove_unfinished(self: Pin<&mut Self>, url: &str) {
        if let Some(path) = self.rust_mut().unfinished.remove(url) {
            std::thread::spawn(move || kite_core::downloads::remove_video_parts(&path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_youtube_video_urls_survive() {
        let v = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        assert_eq!(canonical_video("https://www.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(), Some(v));
        assert_eq!(canonical_video("https://www.youtube.com/watch?list=PL1&v=dQw4w9WgXcQ&t=2").as_deref(), Some(v));
        assert_eq!(canonical_video("https://m.youtube.com/watch?v=dQw4w9WgXcQ&t=42s").as_deref(), Some(v));
        assert_eq!(canonical_video("https://music.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(), Some(v));
        assert_eq!(canonical_video("https://youtube.com/shorts/dQw4w9WgXcQ").as_deref(), Some(v));
        assert_eq!(canonical_video("https://www.youtube.com/live/dQw4w9WgXcQ?si=x").as_deref(), Some(v));
        assert_eq!(canonical_video("https://youtu.be/dQw4w9WgXcQ?t=1").as_deref(), Some(v));
        for no in [
            "https://www.youtube.com/",
            "https://www.youtube.com/@someone",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQx",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com.evil.example/watch?v=dQw4w9WgXcQ",
            // No shell could ever reach these: they don't survive at all.
            "https://youtu.be/a;rm -rf ~",
            "https://www.youtube.com/watch?v=$(id)",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(canonical_video(no), None, "{no}");
        }
    }

    #[test]
    fn posts_on_x_and_only_those() {
        let v = "https://x.com/i/status/1790637656616943991";
        for yes in [
            "https://x.com/historyinmemes/status/1790637656616943991",
            "https://twitter.com/historyinmemes/status/1790637656616943991?s=20",
            "https://mobile.twitter.com/historyinmemes/status/1790637656616943991/",
            "https://www.x.com/i/status/1790637656616943991#top",
            "https://x.com/i/web/status/1790637656616943991",
            "https://x.com/historyinmemes/status/1790637656616943991/photo/1",
        ] {
            assert_eq!(canonical_video(yes).as_deref(), Some(v), "{yes}");
        }
        assert_eq!(canonical_video("https://x.com/a/status/20/video/2").as_deref(), Some("https://x.com/i/status/20/video/2"));
        for no in [
            "https://x.com/",
            "https://x.com/home",
            "https://x.com/historyinmemes",
            "https://x.com/a/status/",
            "https://x.com/a/status/12ab",
            "https://x.com/a/status/020",
            "https://x.com/a/status/12345678901234567890",
            "https://x.com//status/20",
            "https://x.com/a/likes/20",
            "https://notx.com/a/status/20",
            "https://x.com.evil.example/a/status/20",
            "https://evil.example/?u=https://x.com/a/status/20",
            "https://x.com@evil.example/a/status/20",
            "https://x.com:8443/a/status/20",
            "https://x.com/a/status/$(id)",
        ] {
            assert_eq!(canonical_video(no), None, "{no}");
        }
    }

    #[test]
    fn a_child_saves_only_from_sites_open_to_it() {
        let (video, post) = ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://x.com/i/status/20");
        let none = |_: &str| false;
        assert!(fine_for_a_child(video, false, none) && fine_for_a_child(post, false, none));
        assert!(!fine_for_a_child(video, true, none) && fine_for_a_child(post, true, none));
        assert!(!fine_for_a_child(post, false, |host| host == "x.com") && fine_for_a_child(video, false, |host| host == "x.com"));
        assert!(!fine_for_a_child(video, false, |host| host == "www.youtube.com"));
        // A profile open to the parent's list alone, with x.com on it.
        assert!(fine_for_a_child(post, true, |host| host != "x.com"));
    }

    #[test]
    fn a_post_cannot_send_yt_dlp_to_another_site() {
        let args = |url: &str| build_args(url, "d", "best", true, "", &kite_core::net::Route::System);
        let a = args(&canonical_video("https://x.com/a/status/20").unwrap());
        assert_eq!(a[a.iter().position(|x| x == "--use-extractors").unwrap() + 1], "twitter,twitter:broadcast,twitter:spaces");
        assert!(!args("https://www.youtube.com/watch?v=dQw4w9WgXcQ").iter().any(|x| x == "--use-extractors"));
    }

    #[test]
    fn built_args_put_the_url_last_and_pick_formats() {
        let a = build_args("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "/home/u/Downloads", "best", true, "", &kite_core::net::Route::System);
        assert_eq!(&a[a.len() - 2..], &["--".to_owned(), "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_owned()]);
        assert!(a.iter().any(|x| x == "--no-playlist"));
        // Before anything else: no configuration file is read, the save folder's least of all.
        assert_eq!(a[0], "--ignore-config");
        // The proxy pages go through, or none, is yt-dlp's way out too.
        assert!(!a.iter().any(|x| x == "--proxy"), "the system's: as yt-dlp finds it");
        let proxied = build_args("u", "d", "best", true, "", &kite_core::net::Route::from_settings("manual", "socks5", "127.0.0.1", 9050));
        assert_eq!(proxied[proxied.iter().position(|x| x == "--proxy").unwrap() + 1], "socks5h://127.0.0.1:9050");
        let direct = build_args("u", "d", "best", true, "", &kite_core::net::Route::Direct);
        assert_eq!(direct[direct.iter().position(|x| x == "--proxy").unwrap() + 1], "");
        assert_eq!(&direct[direct.len() - 2..], &["--".to_owned(), "u".to_owned()]);
        assert_eq!(a[a.iter().position(|x| x == "-P").unwrap() + 1], "/home/u/Downloads");
        assert!(!a.iter().any(|x| x == "-f"));
        let fmt = |q, ff| {
            let a = build_args("u", "d", q, ff, "", &kite_core::net::Route::System);
            a.iter().position(|x| x == "-f").map(|i| a[i + 1].clone())
        };
        assert_eq!(fmt("best", false).as_deref(), Some("b"));
        assert_eq!((fmt("720", true), fmt("720", false).as_deref()), (None, Some("b")));
        let sort = |q| {
            let a = build_args("u", "d", q, true, "", &kite_core::net::Route::System);
            a.iter().position(|x| x == "-S").map(|i| a[i + 1].clone())
        };
        assert_eq!((sort("720").as_deref(), sort("best"), sort("audio")), (Some("res:720"), None, None));
        assert!(build_args("u", "d", "audio", true, "", &kite_core::net::Route::System).iter().any(|x| x == "-x"));
        assert!(!build_args("u", "d", "audio", false, "", &kite_core::net::Route::System).iter().any(|x| x == "-x"));
        assert_eq!(
            build_args("u", "d", "best", true, "node", &kite_core::net::Route::System)
                [build_args("u", "d", "best", true, "node", &kite_core::net::Route::System).iter().position(|x| x == "--js-runtimes").unwrap() + 1],
            "node"
        );
    }

    // As yt-dlp 2026.12.12 printed them.
    fn told(reader: &mut Reader, line: &str) -> Event {
        reader.read(line).unwrap_or_else(|| panic!("{line}"))
    }
    fn at(done: f64, total: f64, exact: bool) -> Event {
        Event::Progress { done, total, exact }
    }

    #[test]
    fn picture_and_sound_count_as_one() {
        let mut r = Reader::default();
        assert_eq!(
            r.read(
                r#"kite-parts [{"format_id": "398", "filesize": 700, "filesize_approx": 690}, {"format_id": "258", "filesize": 300, "filesize_approx": 299}]"#
            ),
            None
        );
        assert_eq!(told(&mut r, "kite-begun NA 1000 /v/A film [aqz].mp4"), Event::Begun { path: "/v/A film [aqz].mp4".into() });
        assert_eq!(told(&mut r, "kite-progress 398 downloading 70 700 NA"), at(70.0, 1000.0, true));
        assert_eq!(told(&mut r, "kite-progress 398 finished 700 700 NA"), at(700.0, 1000.0, true));
        assert_eq!(told(&mut r, "kite-progress 258 downloading 30 300 NA"), at(730.0, 1000.0, true));
        assert!(r.fetched);
        assert_eq!(told(&mut r, "kite-saved /v/A film [aqz].mp4"), Event::Saved { path: "/v/A film [aqz].mp4".into() });
        // Gone on with, the picture being there from before.
        r.read(r#"kite-parts [{"format_id": "398", "filesize": 700}, {"format_id": "258", "filesize": 300}]"#);
        r.read("kite-begun NA 1000 /v/A film [aqz].mp4");
        assert_eq!(told(&mut r, "kite-progress 398 finished NA 700 NA"), at(700.0, 1000.0, true));
        assert!(!r.fetched);
        assert_eq!(told(&mut r, "kite-progress 258 downloading 200 300 NA"), at(900.0, 1000.0, true));
        assert!(r.fetched);
    }

    #[test]
    fn sizes_that_are_estimates_say_so() {
        // A playlist (X): the size is guessed from the pieces so far, the sound's not known yet.
        let mut r = Reader::default();
        r.read(r#"kite-parts [{"format_id": "hls-3352"}, {"format_id": "hls-audio-128000-Audio"}]"#);
        r.read("kite-begun NA NA /v/B [2].mp4");
        assert_eq!(told(&mut r, "kite-progress hls-3352 downloading 848 NA 2000.5"), at(848.0, 2000.5, false));
        assert_eq!(told(&mut r, "kite-progress hls-3352 downloading 2500 NA 2400"), at(2500.0, 2500.0, false));
        assert_eq!(told(&mut r, "kite-progress hls-3352 finished 2600 2600 NA"), at(2600.0, 2600.0, false));
        assert_eq!(told(&mut r, "kite-progress hls-audio-128000-Audio finished 100 100 NA"), at(2700.0, 2700.0, true));
        // One file with everything, its size guessed at first; then the next video of the post.
        r.read("kite-parts NA");
        r.read("kite-begun NA 443664 /v/C #1 [3].mp4");
        assert_eq!(told(&mut r, "kite-progress http-832 downloading 1024 164190 NA"), at(1024.0, 164190.0, true));
        r.read("kite-parts NA");
        r.read("kite-begun NA 218400 /v/C #2 [4].mp4");
        assert_eq!(told(&mut r, "kite-progress http-832 downloading 0 NA NA"), at(0.0, 218400.0, false));
        assert!(!r.fetched);
        assert_eq!(told(&mut r, "kite-progress http-832 finished NA 54522 NA"), at(54522.0, 54522.0, true));
        assert!(!r.fetched);
        // Nothing known.
        r.read("kite-parts NA");
        r.read("kite-begun NA NA /v/D [5].mp4");
        assert_eq!(told(&mut r, "kite-progress 0 downloading 10 NA NA"), at(10.0, 0.0, false));
    }

    #[test]
    fn reads_what_yt_dlp_prints() {
        let error = |line: &str| match Reader::default().read(line) {
            Some(Event::Error(m)) => m,
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(error("ERROR: [youtube] dQw4w9WgXcQ: Video unavailable"), "Video unavailable");
        assert_eq!(error("ERROR: [twitter] 20: No video could be found in this tweet"), "There's no video in this post.");
        assert_eq!(
            error("ERROR: No suitable extractor found for URL https://player.vimeo.com/video/551578322?h=b9"),
            "The post leads to another site (player.vimeo.com). Only X's own videos are saved."
        );
        assert!(error("ERROR: [twitter] 20: NSFW tweet requires authentication. Use --cookies, --cookies-from-browser").contains("signed in"));
        assert_eq!(
            error("ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm your age. Use --cookies-from-browser or --cookies for the authentication. See x"),
            "Sign in to confirm your age."
        );
        for other in ["[download] Destination: x", "", "kite", "kite-saved", "kite-progress x", "WARNING: x"] {
            assert_eq!(Reader::default().read(other), None, "{other}");
        }
        let mut lines = Vec::new();
        each_line(&b"one\ntwo\r50%\r60%\n\nend"[..], |l| lines.push(l.to_owned()));
        assert_eq!(lines, ["one", "two", "50%", "60%", "end"]);
    }
}
