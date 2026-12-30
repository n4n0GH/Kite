//! kweb's cookies sealed with a key outlive a run without it: the wallet that has the key was
//! switched off, or didn't answer in time.

use net::cookie::ServoCookie;
use net::cookie_storage::CookieStorage;
use net::sealed;
use net_traits::{CookiePlace, CookieSource};
use servo::ServoUrl;

const JAR: &str = "cookie_jar.json";
const KEY: [u8; 32] = [7; 32];

fn set(jar: &mut CookieStorage, address: &str, cookie: &str) {
    let url = ServoUrl::parse(address).unwrap();
    let cookie = ServoCookie::from_cookie_string(&format!("{cookie}; Max-Age=86400"), &url, CookieSource::HTTP).unwrap();
    jar.push(cookie, &url, &CookiePlace::at_the_top(&url, CookieSource::HTTP));
}

fn read(dir: &std::path::Path) -> CookieStorage {
    let mut jar = CookieStorage::new(150);
    sealed::read_json(&mut jar, dir, JAR, CookieStorage::take_in);
    jar
}

fn list(jar: &CookieStorage) -> Vec<String> {
    let mut all: Vec<String> = jar.listing().iter().map(|c| format!("{} {}={}", c.domain, c.name, c.value)).collect();
    all.sort();
    all
}

/// (One test: the key is the process's.)
#[test]
fn a_run_without_the_key_loses_nothing() {
    let folder = std::env::temp_dir().join(format!("kweb-sealed-jar-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let there = |name: &str| folder.join(name).exists();
    let moment = || std::thread::sleep(std::time::Duration::from_millis(30));

    // With the key.
    sealed::set(Some(KEY), true);
    let mut jar = CookieStorage::new(150);
    set(&mut jar, "https://one.example/", "login=old");
    set(&mut jar, "https://one.example/", "theme=dark");
    sealed::write_json(&jar, &folder, JAR);
    assert!(there("cookie_jar.json.sealed") && !there(JAR));

    // Without it nothing of that is known, and an engine that ends writes what it has.
    moment();
    sealed::set(None, false);
    assert!(list(&read(&folder)).is_empty());
    sealed::write_json(&CookieStorage::new(150), &folder, JAR);
    assert!(there("cookie_jar.json.sealed") && there(JAR));
    sealed::set(Some(KEY), true);
    assert_eq!(list(&read(&folder)), ["one.example login=old", "one.example theme=dark"]);

    // What was set meanwhile is there too, in the place of what it replaces.
    sealed::set(None, false);
    let mut jar = CookieStorage::new(150);
    set(&mut jar, "https://one.example/", "login=new");
    set(&mut jar, "https://two.example/", "login=other");
    sealed::write_json(&jar, &folder, JAR);
    sealed::set(Some(KEY), true);
    let jar = read(&folder);
    assert_eq!(list(&jar), ["one.example login=new", "one.example theme=dark", "two.example login=other"]);

    // Sealed again, one file has it all.
    moment();
    sealed::write_json(&jar, &folder, JAR);
    assert!(there("cookie_jar.json.sealed") && !there(JAR));
    assert_eq!(list(&read(&folder)).len(), 3);

    // All forgotten with the key: the file is written anew, not taken away. Without it, it goes.
    sealed::forget(&folder, JAR);
    assert!(there("cookie_jar.json.sealed"));
    sealed::set(None, false);
    sealed::forget(&folder, JAR);
    assert!(!there("cookie_jar.json.sealed"));

    // A site keeps no more than it may: those go that weren't used for longest.
    let (mut before, mut after) = (CookieStorage::new(150), CookieStorage::new(150));
    for n in 0..150 {
        set(&mut before, "https://one.example/", &format!("a{n}=1"));
    }
    for n in 0..100 {
        set(&mut after, "https://one.example/", &format!("b{n}=1"));
    }
    before.take_in(after);
    let kept = list(&before);
    assert_eq!((kept.len(), kept.iter().filter(|c| c.starts_with("one.example b")).count()), (150, 100));
    std::fs::remove_dir_all(&folder).unwrap();
}
