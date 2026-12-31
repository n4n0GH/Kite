//! What the start-up screen of a crashed tab or a failed page load asks of Rust
//! (PostScreen.qml, postscreen.js): what Kite and the machine are, for its head, and
//! the game behind its prompt, Zork I on Kite's own Z-machine
//! (`kite_core::zmachine`).

use crate::state::app;
use kite_core::zmachine::{InFile, Machine, State, Storage};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// The games under way, by the screen that plays them (a tab's).
/// The number is higher the later a game was last played.
static GAMES: Mutex<Option<HashMap<String, (u64, Machine)>>> = Mutex::new(None);
/// More screens than this do not play at once: the oldest gives way.
const MOST_GAMES: usize = 16;
/// A private window's saved game: kept while Kite runs, and nowhere else.
static PRIVATE_SAVE: Mutex<Option<Vec<u8>>> = Mutex::new(None);

struct PrivateSave;

impl Storage for PrivateSave {
    fn save(&mut self, game: &[u8]) -> bool {
        *PRIVATE_SAVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(game.to_vec());
        true
    }
    fn load(&mut self) -> Option<Vec<u8>> {
        PRIVATE_SAVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn first_line_of(file: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().to_owned())
    })
}

fn kilobytes(value: Option<String>) -> u64 {
    value.and_then(|v| v.split_whitespace().next().and_then(|n| n.parse().ok())).unwrap_or(0)
}

/// The processor as a BIOS names it: "AMD Ryzen 7 5800X 8-Core Processor at 3800MHz".
pub(crate) fn cpu_line() -> String {
    let Some(model) = first_line_of("/proc/cpuinfo", "model name") else { return String::new() };
    let model = model.split_whitespace().collect::<Vec<_>>().join(" ");
    // (Intel's names say the speed themselves: "… CPU @ 3.60GHz".)
    if model.contains("Hz") {
        return model.replace(" @ ", " at ");
    }
    match first_line_of("/proc/cpuinfo", "cpu MHz").and_then(|mhz| mhz.parse::<f64>().ok()) {
        Some(mhz) if mhz > 0.0 => format!("{model} at {}MHz", mhz.round() as u64),
        _ => model,
    }
}

/// For the screen's head and rows: Kite's version, the engine that showed the page (`kweb`
/// or QtWebEngine), the processor, the machine's memory and Kite's own, and where the
/// crash report is, if there is one; and the licence of the game's story.
pub fn info(kweb: bool) -> Value {
    let (engine, engine_version) = engine_line(kweb);
    let report = crate::crash::dir().map(|dir| dir.join(kite_core::crashlog::CRASH)).filter(|path| path.exists());
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "engine": engine,
        "engineVersion": engine_version,
        "cpu": cpu_line(),
        "memoryKb": kilobytes(first_line_of("/proc/meminfo", "MemTotal")),
        "kiteKb": kilobytes(first_line_of("/proc/self/status", "VmRSS")),
        "report": report.map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
        "storyLicense": kite_core::zmachine::ZORK1_LICENSE,
    })
}

fn engine_line(kweb: bool) -> (String, String) {
    if kweb {
        let (servo, spidermonkey, _) = kweb::engine_versions();
        return (format!("kweb engine on Servo {servo}, SpiderMonkey {spidermonkey}"), servo.to_owned());
    }
    let _ = kweb;
    let line = crate::ffi::engine_version();
    let version = line.split_whitespace().nth(1).unwrap_or("0").to_owned();
    (line, version)
}

fn answer(machine: &mut Machine) -> Value {
    let status = machine.status();
    json!({
        "text": machine.take_output(),
        "over": machine.state() == State::Ended,
        "status": status.map(|s| json!({"place": s.place, "first": s.first, "second": s.second, "time": s.time})),
    })
}

/// The game of the screen `session`: started if it has none (`line` is then not looked
/// at; one under way answers with no text), or given the line the player typed. What
/// the story printed, its status line, and whether it has ended. A game saved from a
/// window that is not private is the profile's (`games/zork1.sav`), a private window's
/// lasts as long as Kite runs.
pub fn game(session: &str, line: &str, start: bool) -> Value {
    let mut games = GAMES.lock().unwrap_or_else(|e| e.into_inner());
    let games = games.get_or_insert_with(HashMap::new);
    let now = games.values().map(|(played, _)| played + 1).max().unwrap_or(0);
    if start {
        if let Some((played, machine)) = games.get_mut(session) {
            if machine.state() != State::Ended {
                *played = now;
                return answer(machine);
            }
        }
        if games.len() >= MOST_GAMES {
            if let Some(oldest) = games.iter().min_by_key(|(_, (played, _))| played).map(|(session, _)| session.clone()) {
                games.remove(&oldest);
            }
        }
        let storage: Box<dyn Storage + Send> = if app().private || session.starts_with("private") {
            Box::new(PrivateSave)
        } else {
            Box::new(InFile(app().shared.profile.path("games/zork1.sav")))
        };
        let mut machine = Machine::zork1(storage);
        machine.run();
        let said = answer(&mut machine);
        games.insert(session.to_owned(), (now, machine));
        return said;
    }
    match games.get_mut(session) {
        Some((played, machine)) => {
            *played = now;
            machine.input(line);
            let said = answer(machine);
            if machine.state() == State::Ended {
                games.remove(session);
            }
            said
        }
        None => json!({"text": "", "over": true, "status": null}),
    }
}

/// The screen is gone: so is its game (what was saved stays).
pub fn end_game(session: &str) {
    if let Some(games) = GAMES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        games.remove(session);
    }
}
