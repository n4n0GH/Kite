//! What assistive technology is told of pages: the documents each view has, as they send
//! them (Servo's `script::dom::document::reader`), put together (`kweb-access`).
//!
//! Nothing is made of this until [`set_wanted`]. The user interface answers the desktop's
//! accessibility bus with [`answer`], and sends what [`take_events`] gives there.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use kweb_access::answer::answer as answer_from;
pub use kweb_access::answer::{Arg, Rule, View as Place};
pub use kweb_access::{Event, Ref, Val};
use kweb_access::{Tree, Update};
use script::screen_reader::{DONE, GONE, TOLD, WANTED};
use servo::WebViewId;
use servo_base::id::PipelineId;

/// Where a document is.
struct Page {
    view: u64,
    id: PipelineId,
    /// The process it is in; none where pages are in Kite's own.
    process: Option<u64>,
}

#[derive(Default)]
struct Known {
    wanted: bool,
    trees: HashMap<u64, Tree>,
    pages: HashMap<u64, Page>,
    /// Which views have the focus.
    active: HashMap<u64, bool>,
    events: Vec<(u64, Event)>,
}

type News = Box<dyn Fn() + Send + Sync>;

fn known() -> MutexGuard<'static, Known> {
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

static NEWS: Mutex<Option<News>> = Mutex::new(None);

fn tell_news() {
    if let Some(news) = &*NEWS.lock().unwrap_or_else(|e| e.into_inner()) {
        news();
    }
}

impl Known {
    fn put(&mut self, view: u64, events: Vec<Event>) -> bool {
        let is_new = self.events.is_empty() && !events.is_empty();
        // (Nobody takes them any more, it seems.)
        if self.events.len() > 100_000 {
            self.events.clear();
        }
        self.events.extend(events.into_iter().map(|event| (view, event)));
        is_new
    }

    fn forget(&mut self, number: u64) -> bool {
        let Some(page) = self.pages.remove(&number) else { return false };
        let events = self.trees.get_mut(&page.view).map(|tree| tree.forget(number)).unwrap_or_default();
        self.put(page.view, events)
    }
}

fn told(view: WebViewId, id: PipelineId, update: Update) {
    let Some(view) = crate::downloads::view(view).map(|shared| shared.id) else { return };
    let number = net_traits::theirs::packed_page(id);
    let is_new = {
        let mut known = known();
        if !known.wanted {
            return;
        }
        known.pages.insert(number, Page { view, id, process: kweb_bridge::caller().map(|(process, _)| process) });
        let active = known.active.get(&view).copied().unwrap_or(false);
        let tree = known.trees.entry(view).or_insert_with(|| {
            let mut tree = Tree::default();
            tree.set_active(active);
            tree
        });
        let events = tree.take(number, update);
        known.put(view, events)
    };
    if is_new {
        tell_news();
    }
}

/// `news` is called, from any thread, when there are events to take and there were none.
pub fn set_news(news: News) {
    *NEWS.lock().unwrap_or_else(|e| e.into_inner()) = Some(news);
    static HEARS: std::sync::Once = std::sync::Once::new();
    HEARS.call_once(|| {
        TOLD.hear(|(view, page, update)| told(view, page, update));
        GONE.hear(|page| {
            let is_new = known().forget(net_traits::theirs::packed_page(page));
            if is_new {
                tell_news();
            }
        });
        kweb_bridge::on_gone(|process| {
            let is_new = {
                let mut known = known();
                let pages: Vec<u64> = known.pages.iter().filter(|(_, page)| page.process == Some(process)).map(|(number, _)| *number).collect();
                // (All of them, whatever the first says.)
                pages.into_iter().fold(false, |is_new, page| known.forget(page) || is_new)
            };
            if is_new {
                tell_news();
            }
        });
    });
}

/// Whether anything asks what is in pages.
pub fn set_wanted(wanted: bool) {
    {
        let mut known = known();
        if known.wanted == wanted {
            return;
        }
        known.wanted = wanted;
        if !wanted {
            known.trees.clear();
            known.pages.clear();
            known.events.clear();
        }
    }
    WANTED.set(wanted);
}

/// A view has the focus of the keyboard, or no longer.
pub fn set_active(view: u64, active: bool) {
    let is_new = {
        let mut known = known();
        known.active.insert(view, active);
        let events = known.trees.get_mut(&view).map(|tree| tree.set_active(active)).unwrap_or_default();
        known.put(view, events)
    };
    if is_new {
        tell_news();
    }
}

/// A view is gone.
pub(crate) fn forget_view(view: u64) {
    let mut known = known();
    known.trees.remove(&view);
    known.active.remove(&view);
    known.pages.retain(|_, page| page.view != view);
    known.events.retain(|(of, _)| *of != view);
}

/// What has happened since the last call, with the views it was in.
pub fn take_events() -> Vec<(u64, Event)> {
    std::mem::take(&mut known().events)
}

/// The document in a view: what is under it on the bus.
pub fn top(view: u64) -> Option<Ref> {
    known().trees.get(&view)?.top()
}

/// The answer to a call on the bus; `None`: there is no such thing. What the call asks to
/// have done in a page is on its way then.
pub fn answer(view: u64, at: Ref, interface: &str, member: &str, args: &[Arg], place: &Place) -> Option<Vec<Val>> {
    let known = known();
    let answer = answer_from(known.trees.get(&view)?, at, interface, member, args, place)?;
    if let Some((number, what)) = answer.doing {
        let page = known.pages.get(&number)?;
        let (id, process) = (page.id, page.process);
        drop(known);
        // (As a click there.)
        kweb_bridge::theirs::use_page(net_traits::theirs::packed_page(id));
        match process {
            Some(process) => DONE.give_to(process, (id, what)),
            None => DONE.give((id, what)),
        }
    }
    Some(answer.values)
}
