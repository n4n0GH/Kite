//! What Kite does with `kweb-push`, without the browser: for `target/kite-test/kwebt/pushservice.py`.
//! `pushcheck <base> <profile>` takes orders from its input, a line each, and prints what it
//! has to say as lines of JSON; `pushcheck --keep-push-messages <base>` is the keeper.

use std::collections::HashSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kweb_push::base64url::{decode, encode};
use kweb_push::{Browser, Service, Told, Who, Word};
use serde_json::{json, Value};

/// What the orders make of the user: where notifications are off, are to be seen, and which
/// sites are open.
#[derive(Default)]
struct User {
    denied: HashSet<String>,
    showing: HashSet<String>,
    open: HashSet<String>,
    /// Those whose registration is no more.
    gone: HashSet<String>,
}

struct Stand(Arc<Mutex<User>>);

fn told(told: &Told) -> Value {
    json!({"endpoint": told.endpoint, "keys": {"p256dh": encode(&told.public), "auth": encode(&told.auth)}, "key": told.server_key.as_deref().map(encode)})
}

fn who(who: &Who) -> String {
    match (who.private, who.container.as_str()) {
        (true, _) => format!("{} in private", who.scope),
        (_, "") => who.scope.clone(),
        (_, container) => format!("{} in {container}", who.scope),
    }
}

impl Browser for Stand {
    fn may_notify(&self, who: &Who) -> bool {
        !self.0.lock().unwrap().denied.contains(&who.origin())
    }
    fn shows_notification(&self, who: &Who) -> bool {
        self.0.lock().unwrap().showing.contains(&who.origin())
    }
    fn is_open(&self, who: &Who) -> bool {
        self.0.lock().unwrap().open.contains(&who.origin())
    }
    fn is_there(&self, who: &Who) -> bool {
        !self.0.lock().unwrap().gone.contains(&who.origin())
    }
    fn is_waited_for(&self) {
        println!("{}", json!({"waited for": true}));
    }
    fn tell(&self, word: Word) {
        match word {
            Word::Push { who: whose, text } => {
                println!("{}", json!({"push": who(&whose), "text": text.map(|text| String::from_utf8_lossy(&text).into_owned())}))
            }
            Word::Changed { who: whose, old, new } => println!("{}", json!({"changed": who(&whose), "old": told(&old), "new": new.as_ref().map(told)})),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == kweb_push::keeper::ARGUMENT {
        std::process::exit(if kweb_push::keeper::keep(Path::new(&args[1])) { 0 } else { 1 });
    }
    let base = PathBuf::from(&args[0]);
    let profile = base.join("profiles").join(&args[1]);
    std::fs::create_dir_all(&profile).unwrap();
    let user = Arc::new(Mutex::new(User::default()));
    let service = Service::open(&base, &profile, &std::env::current_exe().unwrap(), Box::new(Stand(user.clone()))).expect("a service");
    println!("{}", json!({"started": args[1]}));
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let words: Vec<&str> = line.split(' ').collect();
        // (A container called "private" is private windows. The registration's number is made of the two.)
        let whose = |at: usize| {
            let (scope, container) = (words[at].to_owned(), words.get(at + 1).unwrap_or(&"").to_string());
            let registration = scope.bytes().chain(container.bytes()).fold(7, |number: u64, byte| number.wrapping_mul(31).wrapping_add(byte.into()));
            let private = container == "private";
            Who { registration, scope, container: if private { String::new() } else { container }, private }
        };
        let set = |which: fn(&mut User) -> &mut HashSet<String>, on: bool| {
            let mut user = user.lock().unwrap();
            if on {
                which(&mut user).insert(words[1].to_owned())
            } else {
                which(&mut user).remove(words[1])
            }
        };
        let answer = match words[0] {
            "ready" => json!(service.ready()),
            // subscribe <key or -> <scope> [container]
            "subscribe" => {
                let key = (words[1] != "-").then(|| decode(words[1]).unwrap_or_default());
                match service.subscribe(&whose(2), key) {
                    Ok(there) => told(&there),
                    Err(why) => json!(format!("{why:?}")),
                }
            }
            "get" => service.subscription(&whose(1)).as_ref().map_or(Value::Null, told),
            "unsubscribe" => json!(service.unsubscribe(&whose(1))),
            "clear" => json!(service.clear(|who| who.origin() == words[1])),
            "visited" => json!(service.visited(words[1], words.get(2).unwrap_or(&""), false)),
            "unregistered" | "registered" => json!(set(|user| &mut user.gone, words[0] == "unregistered")),
            "deny" | "allow" => {
                set(|user| &mut user.denied, words[0] == "deny");
                json!(service.permissions_changed())
            }
            "shows" | "hides" => json!(set(|user| &mut user.showing, words[0] == "shows")),
            "opens" | "closes" => json!(set(|user| &mut user.open, words[0] == "opens")),
            "list" => json!(service.list().iter().map(|one| json!([who(&one.who), one.pushes])).collect::<Vec<_>>()),
            "trouble" => json!(service.trouble().map(|trouble| trouble.to_string())),
            "desktop" => json!(format!("{:?}", kweb_push::desktop())),
            _ => json!("?"),
        };
        println!("{}", json!({"answer": answer}));
    }
}
