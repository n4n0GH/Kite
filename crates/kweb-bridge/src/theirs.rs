//! What is whose: Kite's own list of the pages each page process has. What a process says of a
//! page, a tab or anything else with a number goes by this and never by what it claims, since a
//! page that has got hold of its process can have it say whatever it likes.
//!
//! The numbers are Servo's: a page's (`PipelineId`) and a tab's (`WebViewId`, by its browsing
//! context) as [`packed`]. Each has the *space* it was made in above; Kite gives every space to
//! one process, so a page that a process has made itself, and tells of a moment later, is known
//! for its own.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// How long a process may still speak for a page that has gone: what it says last, on ways of
/// its own, may be heard after Kite has seen the page go.
const LAST_WORDS: Duration = Duration::from_secs(3);

/// A page, as Kite has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub process: u64,
    /// The tab.
    pub view: u64,
    /// Not in a frame.
    pub top: bool,
}

#[derive(Default)]
struct Known {
    pages: HashMap<u64, Page>,
    gone: Vec<(Instant, u64, Page)>,
    /// The process of each page that has ended. No number is given twice.
    ended: HashMap<u64, u64>,
    spaces: HashMap<u32, u64>,
}

impl Known {
    /// The pages there are, and those that were until just now.
    fn with_those_gone(&self) -> impl Iterator<Item = (u64, &Page)> {
        let gone = self.gone.iter().filter(|(when, ..)| when.elapsed() < LAST_WORDS);
        self.pages.iter().map(|(id, page)| (*id, page)).chain(gone.map(|(_, id, page)| (*id, page)))
    }

    fn went(&mut self, id: u64, page: Page) {
        self.gone.retain(|(when, ..)| when.elapsed() < LAST_WORDS);
        self.gone.push((Instant::now(), id, page));
    }
}

static KNOWN: LazyLock<RwLock<Known>> = LazyLock::new(Default::default);

fn read() -> RwLockReadGuard<'static, Known> {
    KNOWN.read().unwrap_or_else(|e| e.into_inner())
}

fn write() -> RwLockWriteGuard<'static, Known> {
    KNOWN.write().unwrap_or_else(|e| e.into_inner())
}

/// A number of Servo's as one.
pub fn packed(space: u32, index: u32) -> u64 {
    (u64::from(space) << 32) | u64::from(index)
}

/// The numbers made in this space are of this process.
pub fn space_is(space: u32, process: u64) {
    let mut known = write();
    // (Those of processes that have ended: now and then, since what these said last may still
    // be on its way, and there are few.)
    if known.spaces.len() % 1024 == 1023 {
        let there: Vec<u64> = crate::pages().iter().map(|(number, _)| *number).collect();
        known.spaces.retain(|_, of| there.contains(of));
    }
    known.spaces.insert(space, process);
}

/// Before the process hears of the page.
pub fn page_is(id: u64, page: Page) {
    let mut known = write();
    let before = known.pages.insert(id, page);
    if let Some(before) = before.filter(|before| before.process != page.process) {
        known.went(id, before);
    }
}

pub fn page_gone(id: u64) {
    let mut known = write();
    if let Some(page) = known.pages.remove(&id) {
        known.went(id, page);
        // (Those of processes that have ended: as in `space_is`.)
        if known.ended.len() % 1024 == 1023 {
            let there: Vec<u64> = crate::pages().iter().map(|(number, _)| *number).collect();
            known.ended.retain(|_, of| there.contains(of));
        }
        known.ended.insert(id, page.process);
    }
}

// ---- frames, and pages the user has used ----

/// The page each frame's page is in; and the pages at the top of a tab that the user has clicked
/// or typed in, or in a frame of theirs. (Also where all pages are in Kite's own process.)
#[derive(Default)]
struct Frames {
    within: HashMap<u64, u64>,
    used: HashSet<u64>,
}

impl Frames {
    fn top_over(&self, page: u64) -> u64 {
        let mut at = page;
        // (No page is in itself; but this must end whatever is told.)
        for _ in 0..64 {
            match self.within.get(&at) {
                Some(around) => at = *around,
                None => break,
            }
        }
        at
    }
}

static FRAMES: LazyLock<RwLock<Frames>> = LazyLock::new(Default::default);

/// The page is in a frame of the other: before it is heard of.
pub fn page_is_within(id: u64, around: u64) {
    FRAMES.write().unwrap_or_else(|e| e.into_inner()).within.insert(id, around);
}

pub fn frame_gone(id: u64) {
    let mut frames = FRAMES.write().unwrap_or_else(|e| e.into_inner());
    frames.within.remove(&id);
    frames.used.remove(&id);
}

/// The user has clicked or typed in the page: the one at the top of its tab counts as used.
pub fn use_page(id: u64) {
    let mut frames = FRAMES.write().unwrap_or_else(|e| e.into_inner());
    let top = frames.top_over(id);
    frames.used.insert(top);
}

/// Whether the user has clicked or typed anywhere in the page at the top of this one's tab.
pub fn is_used(id: u64) -> bool {
    let frames = FRAMES.read().unwrap_or_else(|e| e.into_inner());
    frames.used.contains(&frames.top_over(id))
}

/// Whether the process made this number.
pub fn made(process: u64, space: u32) -> bool {
    read().spaces.get(&space) == Some(&process)
}

/// Whether the page is the process's.
pub fn has_page(process: u64, id: u64) -> bool {
    let known = read();
    known.pages.get(&id).is_some_and(|page| page.process == process)
        // (One it has made, and Kite has not heard of yet; or no more. And one that ended: a
        // shared worker speaks in the name of the page that began it, and may outlive that. It
        // answered no other page any more once the first one's tab was closed.)
        || !known.pages.contains_key(&id)
            && (known.spaces.get(&((id >> 32) as u32)) == Some(&process) || known.ended.get(&id) == Some(&process))
        || known.with_those_gone().any(|(of, page)| of == id && page.process == process)
}

/// The process that has the page, if it is there.
pub fn process_of_page(id: u64) -> Option<u64> {
    read().pages.get(&id).map(|page| page.process)
}

/// Whether the process may say that the page is no more: its own, or one nobody has any more (a
/// process with much to do says so late).
pub fn may_say_gone(process: u64, id: u64) -> bool {
    read().pages.get(&id).is_none_or(|page| page.process == process)
}

/// What Kite knows of a page of this process's, also of one that was there until just now.
pub fn page_of(process: u64, id: u64) -> Option<Page> {
    let known = read();
    let page = known.with_those_gone().find(|(of, page)| *of == id && page.process == process);
    page.map(|(_, page)| *page)
}

/// Whether this tab has pages, and none of them is the process's.
pub fn is_anothers_view(process: u64, view: u64) -> bool {
    let known = read();
    let mut there = known.with_those_gone().filter(|(_, page)| page.view == view).peekable();
    let has_any = there.peek().is_some();
    has_any && there.all(|(_, page)| page.process != process)
}

/// Whether what the process asks for may be this tab's own page, and not only something in it:
/// `page` is the one it asks for it with, if Kite knows that. (What is no tab, a service worker's,
/// has no such page.)
pub fn may_be_top_of(process: u64, page: Option<Page>, view: u64) -> bool {
    let known = read();
    let mut tops = known.with_those_gone().map(|(_, page)| page).filter(|page| page.view == view && page.top).peekable();
    let has_none = tops.peek().is_none();
    has_none || page.map_or_else(|| tops.any(|page| page.process == process), |page| page.top)
}

/// Whether the page is one of another tab.
pub fn is_elsewhere(id: u64, view: u64) -> bool {
    read().pages.get(&id).is_some_and(|page| page.view != view)
}

/// Whether the process has a page in this tab, be it in a frame.
pub fn has_view(process: u64, view: u64) -> bool {
    read().with_those_gone().any(|(_, page)| page.process == process && page.view == view)
}

/// [`has_view`], and not only until just now.
pub fn has_view_now(process: u64, view: u64) -> bool {
    read().pages.values().any(|page| page.process == process && page.view == view)
}

/// Whether the process has a page that is this tab's, not only one in a frame of it.
pub fn is_top_of(process: u64, view: u64) -> bool {
    read().with_those_gone().any(|(_, page)| page.process == process && page.view == view && page.top)
}

/// [`has_view`] for whoever is being answered ([`crate::caller`]).
pub fn caller_has_view(view: u64) -> bool {
    crate::caller().is_none_or(|(process, _)| has_view(process, view))
}

/// [`has_page`] for whoever is being answered.
pub fn caller_has_page(id: u64) -> bool {
    crate::caller().is_none_or(|(process, _)| has_page(process, id))
}

/// [`has_view_now`] for whoever is being answered.
pub fn caller_has_view_now(view: u64) -> bool {
    crate::caller().is_none_or(|(process, _)| has_view_now(process, view))
}

/// [`is_top_of`] for whoever is being answered.
pub fn caller_is_top_of(view: u64) -> bool {
    crate::caller().is_none_or(|(process, _)| is_top_of(process, view))
}

// ---- things of theirs in Kite ----

/// What Kite's process keeps for pages by numbers that count up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Image,
    Font,
    FontInstance,
    Canvas,
    WebGl,
}

static THINGS: LazyLock<RwLock<HashMap<(Thing, u64), u64>>> = LazyLock::new(Default::default);

fn things() -> RwLockWriteGuard<'static, HashMap<(Thing, u64), u64>> {
    THINGS.write().unwrap_or_else(|e| e.into_inner())
}

/// These were made for the process.
pub fn things_are(process: u64, thing: Thing, ids: impl IntoIterator<Item = u64>) {
    things().extend(ids.into_iter().map(|id| ((thing, id), process)));
}

pub fn has_thing(process: u64, thing: Thing, id: u64) -> bool {
    THINGS.read().unwrap_or_else(|e| e.into_inner()).get(&(thing, id)) == Some(&process)
}

pub fn thing_gone(thing: Thing, id: u64) {
    things().remove(&(thing, id));
}

/// All of a kind that a process had which has ended: they are its no more.
pub fn things_left_by(process: u64, thing: Thing) -> Vec<u64> {
    things().extract_if(|(of, _), whose| *of == thing && *whose == process).map(|((_, id), _)| id).collect()
}

// ---- what the user does ----

/// What the user did in a process's pages, or let them do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// Pressed a key or a button of the mouse, or chose something from a page's menu.
    Pressed,
    /// Pasted.
    Pasted,
    /// Said that the page may read the clipboard.
    LetItRead,
}

static ACTS: LazyLock<RwLock<HashMap<(u64, Act), Instant>>> = LazyLock::new(Default::default);

pub fn acted(process: u64, act: Act) {
    let mut acts = ACTS.write().unwrap_or_else(|e| e.into_inner());
    if acts.len() > 256 {
        acts.retain(|_, when| when.elapsed() < Duration::from_secs(60));
    }
    acts.insert((process, act), Instant::now());
}

/// Whether the user did so lately. (Long enough for a page that was busy.)
pub fn acted_lately(process: u64, act: Act) -> bool {
    let acts = ACTS.read().unwrap_or_else(|e| e.into_inner());
    acts.get(&(process, act)).is_some_and(|when| when.elapsed() < Duration::from_secs(10))
}

/// How often each process has said that a page of its asks to read the clipboard, for which
/// Kite has not been asked for it yet.
static ASKED_TO_READ: LazyLock<RwLock<HashMap<u64, u32>>> = LazyLock::new(Default::default);

pub fn asks_to_read(process: u64) {
    *ASKED_TO_READ.write().unwrap_or_else(|e| e.into_inner()).entry(process).or_default() += 1;
}

/// Whether what the process asks of the clipboard now is what it said it would: once each.
/// (The user is asked about these.)
pub fn said_it_asks_to_read(process: u64) -> bool {
    let mut asked = ASKED_TO_READ.write().unwrap_or_else(|e| e.into_inner());
    let Some(times) = asked.get_mut(&process) else { return false };
    *times -= 1;
    if *times == 0 {
        asked.remove(&process);
    }
    true
}

// ---- what is refused ----

/// What is done with what a page process may not ask for, for tests: `KWEB_GATE=log` only tells
/// of it, and lets it through (to find what a page needs). With a file, `log:<path>` or
/// `refuse:<path>`, it is written there too. Without it all is refused.
struct Told {
    only: bool,
    file: Option<std::path::PathBuf>,
}

static TOLD: LazyLock<Told> = LazyLock::new(|| {
    let how = std::env::var("KWEB_GATE").unwrap_or_default();
    let (how, file) = how.split_once(':').unwrap_or((&how, ""));
    Told { only: how == "log", file: (!file.is_empty()).then(|| file.into()) }
});

/// A page process has asked for what is not its to ask for. Whether it is refused.
pub fn refused(process: u64, what: impl std::fmt::Display) -> bool {
    let Some(whose) = crate::whose(process) else {
        // It has ended, and this is what was still on its way.
        return true;
    };
    let site = &whose.site;
    log::error!("kweb: page process {process} ({site}) may not {what}");
    if let Some(file) = &TOLD.file {
        use std::io::Write;
        let file = std::fs::OpenOptions::new().append(true).create(true).open(file);
        let _ = file.and_then(|mut file| file.write_all(format!("{site} may not {what}\n").as_bytes()));
    }
    !TOLD.only
}

/// For a handler of a [`crate::Word`] or a [`crate::Question`]: whether to do as asked. `may`
/// is what the checks came to.
pub fn caller_may(may: bool, what: impl std::fmt::Display) -> bool {
    may || crate::caller().is_none_or(|(process, _)| !refused(process, what))
}

// ---- files the user drops ----

/// A drag that was let go over a tab, with its files if it came from another program.
struct Dropped {
    view: u64,
    /// Whose page they fell on, once the release has gone to it.
    process: Option<u64>,
    files: Vec<PathBuf>,
    when: Instant,
}

/// How long a page may take to ask for what was dropped on it. (It is asked for in `drop`'s
/// listeners, and a page may be busy.)
const DROP_LASTS: Duration = Duration::from_secs(60);

static DROPPED: RwLock<Vec<Dropped>> = RwLock::new(Vec::new());

/// The user lets go of these over the tab: before the view is told of the release.
pub fn dropping(view: u64, files: Vec<PathBuf>) {
    let mut dropped = DROPPED.write().unwrap_or_else(|e| e.into_inner());
    dropped.retain(|drop| drop.view != view && drop.when.elapsed() < DROP_LASTS);
    dropped.push(Dropped { view, process: None, files, when: Instant::now() });
}

/// The release of the button goes to a page of this process: before it does. (The first only: a
/// later one is no drop.)
pub fn released_on(view: u64, process: u64) {
    let mut dropped = DROPPED.write().unwrap_or_else(|e| e.into_inner());
    if let Some(drop) = dropped.iter_mut().find(|drop| drop.view == view) {
        drop.process.get_or_insert(process);
    }
}

/// Whether what was dropped on the tab fell on a page of the process: it is told where the files
/// are, which others in the tab, and pages they are only dragged over, are not.
pub fn has_drop(process: u64, view: u64) -> bool {
    let dropped = DROPPED.read().unwrap_or_else(|e| e.into_inner());
    dropped.iter().any(|drop| drop.view == view && drop.process == Some(process) && drop.when.elapsed() < DROP_LASTS)
}

/// Whether the user has dropped each of these files on a page of the process, lately.
pub fn were_dropped_on(process: u64, files: &[PathBuf]) -> bool {
    let dropped = DROPPED.read().unwrap_or_else(|e| e.into_inner());
    let theirs = |drop: &&Dropped| drop.process == Some(process) && drop.when.elapsed() < DROP_LASTS;
    files.iter().all(|file| dropped.iter().filter(theirs).any(|drop| drop.files.contains(file)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_dropped_on_a_page() {
        let (tab, other_tab) = (packed(0, 501), packed(0, 502));
        let (file, secret) = (PathBuf::from("/home/me/picture.png"), PathBuf::from("/etc/passwd"));
        // Let go, and not told to a page yet: nobody's.
        dropping(tab, vec![file.clone()]);
        assert!(!has_drop(51, tab) && !were_dropped_on(51, &[file.clone()]));
        // It fell on a page of 51. The next release is no drop.
        released_on(other_tab, 53);
        released_on(tab, 51);
        released_on(tab, 52);
        assert!(has_drop(51, tab) && !has_drop(52, tab) && !has_drop(51, other_tab) && !has_drop(53, tab));
        assert!(were_dropped_on(51, &[file.clone()]) && !were_dropped_on(52, &[file.clone()]));
        // Not what was not dropped, alone or beside what was; nor by another way of writing it.
        assert!(!were_dropped_on(51, &[secret.clone()]) && !were_dropped_on(51, &[file.clone(), secret]));
        assert!(!were_dropped_on(51, &[PathBuf::from("/home/me/../me/picture.png")]));
        // The next drag over the tab is another, also one of text.
        dropping(tab, vec![]);
        assert!(!were_dropped_on(51, &[file]));
    }

    #[test]
    fn a_click_in_a_frame_counts_for_the_page_around_it() {
        let (top, frame, inner, other) = (packed(911, 1), packed(912, 1), packed(913, 1), packed(911, 2));
        page_is_within(frame, top);
        page_is_within(inner, frame);
        assert!(!is_used(top) && !is_used(inner));
        use_page(inner);
        assert!(is_used(top) && is_used(frame) && is_used(inner) && !is_used(other));
        // Another page in the frame is in the same page still.
        let next = packed(914, 1);
        frame_gone(frame);
        page_is_within(next, top);
        assert!(is_used(next));
        // The page that comes next in the tab has not been used.
        frame_gone(top);
        assert!(!is_used(top) && !is_used(other));
    }

    #[test]
    fn pages_and_what_they_make() {
        let (mine, other) = (packed(901, 1), packed(902, 1));
        let tab = packed(0, 77);
        space_is(901, 41);
        space_is(902, 42);
        page_is(mine, Page { process: 41, view: tab, top: true });
        page_is(other, Page { process: 42, view: tab, top: false });
        assert!(has_page(41, mine) && !has_page(41, other) && has_page(42, other));
        // Not told of yet, but made by it.
        assert!(has_page(41, packed(901, 2)) && !has_page(42, packed(901, 2)));
        assert!(has_view(41, tab) && has_view(42, tab) && !has_view(42, packed(0, 78)));
        assert!(is_top_of(41, tab) && !is_top_of(42, tab));
        // What Kite knows of a page goes before what its process says of it.
        assert!(page_of(41, mine).is_some_and(|page| page.view == tab) && page_of(41, other).is_none());
        assert!(!is_anothers_view(41, tab) && is_anothers_view(43, tab) && !is_anothers_view(43, packed(0, 78)));
        assert!(may_be_top_of(41, page_of(41, mine), tab) && !may_be_top_of(42, page_of(42, other), tab));
        assert!(may_be_top_of(41, None, tab) && !may_be_top_of(42, None, tab));
        // (A service worker's: no tab.)
        let worker = Page { process: 42, view: packed(0, 79), top: false };
        assert!(may_be_top_of(42, Some(worker), packed(0, 79)));
        // Made by Kite (space 1), given to one process and moved to another.
        let moved = packed(1, 5);
        assert!(!has_page(41, moved));
        page_is(moved, Page { process: 41, view: tab, top: true });
        page_is(moved, Page { process: 42, view: tab, top: true });
        assert!(has_page(42, moved));
        page_gone(mine);
        assert!(!has_view_now(41, tab) && has_view_now(42, tab));
        // Its last words are heard, for a while.
        assert!(has_view(41, tab) && has_page(41, moved));
        std::thread::sleep(LAST_WORDS);
        assert!(!has_view(41, tab) && !has_page(41, moved) && !is_top_of(41, tab));
        // One that ended is still its process's, and nobody else's.
        assert!(has_page(42, moved));
        page_gone(moved);
        std::thread::sleep(LAST_WORDS);
        assert!(has_page(42, moved) && !has_page(41, moved) && !has_page(43, moved) && page_of(42, moved).is_none());
        // Nobody asks here.
        assert!(caller_has_view(1) && caller_may(true, "x"));
    }
}
