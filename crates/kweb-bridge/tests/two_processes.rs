//! Kite and a page process, both this test: it starts itself again for the other side.

use std::io::Read;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use kweb_bridge::{Handed, Known, Order, Question, Setting, SharedSet, SharedSetOfKite, Whose, Word};

static TOLD: Word<(u64, String)> = Word::new("told");
static LONG: Word<Vec<u8>> = Word::new("long");
static FILE: Word<(Handed, u8, Handed)> = Word::new("file");
static SUM: Question<Vec<u32>, u32> = Question::new("sum");
static TWICE: Question<u32, u32> = Question::with("twice", |number| number * 2);
static SET: Setting<SharedSet> = Setting::new("set");
static SET_OF_KITE: SharedSetOfKite = SharedSetOfKite::new(&SET);
static CAUGHT_UP: Order<u64> = Order::new("caught up", |mark| {
    // (Another thread than the one that hears Kite, as pages' are.)
    std::thread::spawn(move || {
        kweb_bridge::wait_until_told(mark);
        TOLD.tell((0, format!("set {}, {:?}", SET.read(|set| set.is_some_and(|set| set.contains("a") && !set.contains("b"))), LATER.get())));
    });
});
static NOBODY: Question<(), ()> = Question::new("nobody");
static BEFORE: Setting<String> = Setting::new("before");
static NEVER: Setting<String> = Setting::new("never");
static LATER: Setting<u32> = Setting::with("later", |value| {
    if *value > 1 {
        TOLD.tell((kweb_bridge::next_id(), format!("later {value}")));
    }
});
static SAY: Order<String> = Order::new("say", |what| TOLD.tell((kweb_bridge::next_id(), format!("said {what}"))));
static LEAVE: Order<()> = Order::new("leave", |()| {
    TOLD.tell((0, "leaving".into()));
    kweb_bridge::flush();
    std::process::exit(7);
});

fn known() -> Known {
    Known { settings: vec![&BEFORE, &NEVER, &LATER, &SET], orders: vec![&SAY, &LEAVE, &CAUGHT_UP], heard: vec![&TWICE] }
}

fn memory(text: &str) -> OwnedFd {
    use std::io::{Seek, Write};
    let mut file: std::fs::File = rustix::fs::memfd_create("test", rustix::fs::MemfdFlags::CLOEXEC).unwrap().into();
    file.write_all(text.as_bytes()).unwrap();
    file.rewind().unwrap();
    file.into()
}

/// The page process: only does anything when the other test starts it.
#[test]
fn page_side() {
    if std::env::var_os("KWEB_BRIDGE_TEST").is_none() {
        return;
    }
    let door = kweb_bridge::door_given(&std::env::args().next_back().unwrap()).unwrap();
    kweb_bridge::enter(door, &known(), || std::process::exit(9)).unwrap();
    assert_eq!(kweb_bridge::role(), kweb_bridge::Role::Page);
    TOLD.tell((kweb_bridge::next_id(), format!("{:?} {:?} {:?}", BEFORE.get(), NEVER.get(), LATER.get())));
    LONG.tell((0..3_000_000u32).map(|n| (n % 251) as u8).collect());
    FILE.tell((Handed(memory("first")), 5, Handed(memory("second"))));
    let sums: Vec<_> = (0..4).map(|n| std::thread::spawn(move || (0..200).all(|m| SUM.ask(vec![n, m, 1]) == Some(n + m + 1)))).collect();
    let right = sums.into_iter().all(|sum| sum.join().unwrap());
    TOLD.tell((1, format!("sums {right}, nobody {:?}, twice {:?}", NOBODY.ask(()), TWICE.ask(21))));
    std::thread::sleep(Duration::from_secs(20));
    std::process::exit(8);
}

#[test]
fn both_ways() {
    if std::env::var_os("KWEB_BRIDGE_TEST").is_some() {
        return;
    }
    static HEARD: OnceLock<Mutex<Sender<String>>> = OnceLock::new();
    let (tell, heard) = channel();
    HEARD.set(Mutex::new(tell)).unwrap();
    let hear = |what: String| HEARD.get().unwrap().lock().unwrap().send(what).unwrap();
    TOLD.hear(move |(id, what)| {
        let (number, whose) = kweb_bridge::caller().unwrap();
        assert!(id < 2 || kweb_bridge::process_of(id) == number);
        hear(format!("{} {what}", whose.site));
    });
    LONG.hear(move |bytes| hear(format!("{} bytes, right {}", bytes.len(), bytes.iter().enumerate().all(|(n, byte)| (n % 251) as u8 == *byte))));
    FILE.hear(move |(first, five, second)| {
        let read = |handed: Handed| {
            let mut text = String::new();
            std::fs::File::from(handed.0).read_to_string(&mut text).unwrap();
            text
        };
        hear(format!("{} {five} {}", read(first), read(second)));
    });
    SUM.answer(|numbers| numbers.iter().sum());
    kweb_bridge::on_gone(move |number| hear(format!("gone {number}")));
    kweb_bridge::pages_elsewhere(&known());
    BEFORE.set("early".into());
    LATER.set(1);

    let door = kweb_bridge::open(Whose { site: "example.org".into(), ..Default::default() }, || {}).unwrap();
    let number = door.number;
    let mut page = std::process::Command::new(std::env::current_exe().unwrap());
    // (The test program takes the last argument for one more name to look for.)
    page.args(["--exact", "page_side", "--nocapture"]).env("KWEB_BRIDGE_TEST", "1");
    door.hand_to(&mut page);
    let mut page = page.spawn().unwrap();
    drop(door);
    let next = || heard.recv_timeout(Duration::from_secs(15)).unwrap();
    assert_eq!(next(), "example.org Some(\"early\") None Some(1)");
    assert_eq!(next(), "3000000 bytes, right true");
    assert_eq!(next(), "first 5 second");
    assert_eq!(next(), "example.org sums true, nobody None, twice Some(42)");
    SAY.give("hello".into());
    assert_eq!(next(), "example.org said hello");
    SAY.give_to_owner_of(5, "not you".into());
    LATER.set(2);
    assert_eq!(next(), "example.org later 2");
    SET_OF_KITE.insert("a");
    CAUGHT_UP.give(kweb_bridge::told_so_far(number) + 2);
    LATER.set(0);
    assert_eq!(next(), "example.org set true, Some(0)");
    assert_eq!(kweb_bridge::pages().len(), 1);
    LEAVE.give_where((), |of, whose| of == number && whose.site == "example.org");
    assert_eq!(next(), "example.org leaving");
    assert_eq!(next(), format!("gone {number}"));
    assert_eq!(kweb_bridge::fault_of(page.wait().unwrap()).as_deref(), Some("ended with 7"));
    assert!(kweb_bridge::pages().is_empty());
}
