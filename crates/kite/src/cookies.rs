//! Cookies as extensions have them (`cookies.*`), and what an extension downloads is asked for
//! with. QtWebEngine and kweb keep theirs apart, and an extension knows nothing of two engines:
//! it sees those of both, what it removes goes in both, and what it sets is set in each that
//! shows pages. Those of private windows are not among them.
//!
//! Of QtWebEngine's, the ones it has are Kite's to know without asking it (`shared.cookies`,
//! `containers::cookies`); while it isn't running, they are in its files (`sealed.rs`). Those of
//! kweb are asked of the engine, or read from the jar it keeps.
//!
//! On the user interface's thread, but for `sent_to`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use kite_core::shared::Cookie;
use serde_json::{json, Value};

use crate::state::app;

/// Whether pages open in kweb, unless a tab or site says otherwise.
fn kweb_is_first() -> bool {
    app().shared.settings().get_bool("engine.kweb")
}

/// QtWebEngine's cookies, of a container or ("") outside them.
pub(crate) fn of_webengine(container: &str) -> Vec<Cookie> {
    if !container.is_empty() {
        return crate::containers::cookies(container);
    }
    if crate::sealed::is_open("") {
        return app().shared.cookies().clone();
    }
    crate::sealed::cookies("").into_iter().filter_map(|c| serde_json::from_value(c).ok()).collect()
}

fn of_kweb(container: &str) -> Vec<Cookie> {
    crate::kwebview::cookies((!container.is_empty()).then_some(container))
}

/// The cookies of both, of a container or ("") outside them. Of one that both have, that of the
/// engine pages open in.
pub(crate) fn of(container: &str) -> Vec<Cookie> {
    let (webengine, kweb) = (of_webengine(container), of_kweb(container));
    if kweb_is_first() {
        together(kweb, webengine)
    } else {
        together(webengine, kweb)
    }
}

fn together(mut first: Vec<Cookie>, second: Vec<Cookie>) -> Vec<Cookie> {
    let id = |c: &Cookie| (c.domain.clone(), c.path.clone(), c.name.clone(), c.partition.clone());
    let there: std::collections::HashSet<_> = first.iter().map(id).collect();
    first.extend(second.into_iter().filter(|c| !there.contains(&id(c))));
    first
}

/// The `Cookie` header for a request to this address, outside containers: what the user is
/// signed in to. On any thread.
pub(crate) fn sent_to(url: &str) -> String {
    let mut list = of("");
    list.retain(|c| c.partition.is_none() && c.matches_url(url));
    list.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    list.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; ")
}

/// `cookies.get` and `getAll` (`args`: from `Runtime`).
pub(crate) fn answer(args: &Value) -> Value {
    let hosts = kite_core::webext::matchpattern::MatchSet::parse(args["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str));
    let jar = of(args["container"].as_str().unwrap_or_default());
    let (name, store) = (args["name"].as_str().unwrap_or_default(), args["store"].as_str().unwrap_or_default());
    kite_core::webext::runtime::cookies_answer(name, &args["details"], &hosts, &jar, store)
}

/// `cookies.set`: the cookie as it is kept, null if it is one that ends at once (which is how
/// one is deleted), or why it can't be set.
pub(crate) fn set(details: &Value) -> Result<Value, String> {
    let refused = || {
        let name = details["name"].as_str().unwrap_or_default();
        format!("Cookie \"{name}\" can't be set for {}", details["url"].as_str().unwrap_or_default())
    };
    let container = details["container"].as_str().unwrap_or_default();
    let cookie = new_cookie(details).ok_or_else(refused)?;
    // (The same rules for both engines; QtWebEngine doesn't say when it refuses one.)
    let mut kept = kweb::cookie_set_by(&cookie).ok_or_else(refused)?;
    let in_kweb = kweb_is_first() || crate::kwebview::is_started();
    if cookie.partition.is_some() && !in_kweb {
        return Err("Kite sets cookies with a partitionKey in kweb only".into());
    }
    let ended = !kept.session && kept.expires <= kite_core::util::now_ms() as f64 / 1000.0;
    let partitioned = cookie.partition.is_some();
    if in_kweb {
        match crate::kwebview::keep_cookie((!container.is_empty()).then_some(container), cookie) {
            Ok(Some(c)) => kept = c,
            Ok(None) if ended => {}
            _ => return Err(refused()),
        }
    }
    if !partitioned {
        if in_kweb {
            tell_once(container, &crate::kwebview::cookie(kept.clone()));
        }
        if ended {
            remove_from_webengine(container, &crate::kwebview::cookie(kept.clone()));
        } else {
            set_in_webengine(container, &kept, details["url"].as_str().unwrap_or_default());
        }
    }
    Ok(if ended { Value::Null } else { told(&crate::kwebview::cookie(kept), container) })
}

/// `cookies.remove`: in both engines. What was removed, or null.
pub(crate) fn remove(details: &Value) -> Value {
    let (url, name) = (details["url"].as_str().unwrap_or_default(), details["name"].as_str().unwrap_or_default());
    let container = details["container"].as_str().unwrap_or_default();
    let wanted = |c: &Cookie| c.name == name && c.matches_url(url) && c.is_of_partition(&details["partitionKey"]);
    let (webengine, kweb) = (of_webengine(container), of_kweb(container));
    let mut key = None;
    for c in kweb.iter().filter(|c| wanted(c)) {
        key.get_or_insert_with(|| c.partition_key());
        tell_once(container, c);
        crate::kwebview::forget_cookie((!container.is_empty()).then_some(container), &c.domain, &c.path, &c.name, Some(c.partition.clone()));
    }
    for c in webengine.iter().filter(|c| wanted(c)) {
        key.get_or_insert(Value::Null);
        remove_from_webengine(container, c);
    }
    key.map_or(Value::Null, |key| json!({"url": url, "name": name, "storeId": store(container), "firstPartyDomain": "", "partitionKey": key}))
}

/// Cookies an extension just changed in both engines, and when: extensions are told of that by
/// kweb's word, not once more by QtWebEngine's. (Which tells of none in containers.)
static TOLD: Mutex<Vec<(Instant, [String; 3])>> = Mutex::new(Vec::new());

fn tell_once(container: &str, c: &Cookie) {
    if !container.is_empty() {
        return;
    }
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    told.retain(|(when, _)| when.elapsed() < TOLD_FOR);
    told.push((Instant::now(), [c.domain.clone(), c.path.clone(), c.name.clone()]));
}
const TOLD_FOR: Duration = Duration::from_secs(2);

/// Whether what QtWebEngine tells of this cookie is what an extension did in both engines.
pub(crate) fn is_told_already(cookie: &Value) -> bool {
    let told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let is = |key: &str, id: &str| cookie[key].as_str() == Some(id);
    told.iter().any(|(when, [domain, path, name])| when.elapsed() < TOLD_FOR && is("domain", domain) && is("path", path) && is("name", name))
}

/// One of QtWebEngine's cookies goes, whether it is running or not.
pub(crate) fn remove_from_webengine(container: &str, c: &Cookie) {
    let mut v = serde_json::to_value(c).unwrap_or_default();
    v["container"] = container.into();
    if webengine_has(container) {
        crate::ffi::delete_cookie(&v.to_string());
    } else {
        crate::sealed::remove_one(container, &c.domain, &c.path, &c.name);
    }
}

/// Whether QtWebEngine is to be asked, and not its files. A container it hasn't opened it opens
/// for that (glue.cpp `profileOfCookie`), which takes a process of its own: not where pages
/// open in kweb.
fn webengine_has(container: &str) -> bool {
    crate::sealed::is_open(container) || (crate::sealed::is_open("") && !kweb_is_first())
}

/// (Without that: as it opens the container.)
fn set_in_webengine(container: &str, c: &kweb::Cookie, url: &str) {
    let mut v = json!({"name": c.name, "value": c.value, "path": c.path, "secure": c.secure, "httpOnly": c.http_only, "sameSite": c.same_site,
                       "url": url, "container": container});
    // (A host's own goes without a domain, which would widen it to the names under it.)
    if c.domain.starts_with('.') {
        v["domain"] = c.domain.clone().into();
    }
    if !c.session {
        v["expirationDate"] = c.expires.into();
    }
    if webengine_has(container) {
        crate::ffi::set_cookie(&v.to_string());
    } else {
        crate::sealed::give_later(container, &c.domain, v);
    }
}

fn store(container: &str) -> String {
    kite_core::webext::identities::store_id(container)
}

fn told(c: &Cookie, container: &str) -> Value {
    let mut v = c.to_api();
    v["storeId"] = store(container).into();
    v
}

/// What `cookies.set` asks for, as a server's `Set-Cookie` from that address.
fn new_cookie(d: &Value) -> Option<kweb::NewCookie> {
    let url = url::Url::parse(d["url"].as_str()?).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let text = |key: &str| d[key].as_str().unwrap_or_default();
    let (name, value) = (text("name"), text("value"));
    let has = |text: &str, bad: &[char]| text.contains(bad) || text.chars().any(|c| c.is_control());
    if has(name, &[';', '='])
        || has(value, &[';'])
        || name.trim() != name
        || value.trim() != value
        || has(text("path"), &[';'])
        || has(text("domain"), &[';', ' ', '/'])
    {
        return None;
    }
    // (Without one, the folder of the address, as for a server's.)
    let path = Some(text("path")).filter(|p| p.starts_with('/')).map_or_else(|| url.path()[..=url.path().rfind('/').unwrap_or(0)].to_owned(), str::to_owned);
    let mut line = format!("{name}={value}; Path={path}");
    if !text("domain").is_empty() {
        line.push_str(&format!("; Domain={}", text("domain").trim_start_matches('.')));
    }
    if d["secure"] == true {
        line.push_str("; Secure");
    }
    if d["httpOnly"] == true {
        line.push_str("; HttpOnly");
    }
    line.push_str(match text("sameSite") {
        "strict" => "; SameSite=Strict",
        "lax" => "; SameSite=Lax",
        "no_restriction" => "; SameSite=None",
        _ => "",
    });
    if let Some(at) = d["expirationDate"].as_f64() {
        // (A time long past or far off says the same as one that can be written.)
        let at = at.clamp(1.0, 32_503_680_000.0) as u64;
        line.push_str(&format!("; Expires={}", httpdate::fmt_http_date(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))));
    }
    let top = d["partitionKey"]["topLevelSite"].as_str().filter(|s| !s.is_empty());
    let partition = match top {
        None => None,
        Some(top) => {
            line.push_str("; Partitioned");
            let own = d["partitionKey"]["hasCrossSiteAncestor"] == true && kweb::partition_of(top) == kweb::partition_of(url.as_str());
            Some(kweb::partition_of(top)? + if own { "^" } else { "" })
        }
    };
    Some(kweb::NewCookie { url: url.into(), line, partition })
}

/// Tells the extensions of kweb's cookies as they come and go (`cookies.onChanged`): given to
/// the engine as it starts. (QtWebEngine tells of its own: `kite_cookie_event`.)
pub(crate) fn watch_kweb() -> Box<dyn Fn(kweb::CookieNews) + Send + Sync> {
    let (tx, rx) = std::sync::mpsc::channel::<kweb::CookieNews>();
    // (On a thread of its own: kweb tells with its jar locked, and the runtime may be busy.)
    let hearing = std::thread::Builder::new().name("kweb-cookie-news".into()).spawn(move || {
        while let Ok(news) = rx.recv() {
            let cookie = crate::kwebview::cookie(news.cookie);
            let event = json!({"cookie": cookie, "removed": news.removed, "cause": news.cause, "engine": "kweb", "store": store(&news.container)});
            let fx = app().runtime().browser_event("cookieChanged", &event);
            crate::extensions::apply_effects_async(fx);
        }
    });
    if let Err(e) = hearing {
        log::warn!("extensions won't hear of kweb's cookies: {e}");
    }
    Box::new(move |news| {
        let _ = tx.send(news);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(details: Value) -> Option<String> {
        new_cookie(&details).map(|c| c.line)
    }

    #[test]
    fn what_an_extension_sets_is_what_a_server_would() {
        let set = |more: Value| {
            let mut d = json!({"url": "https://www.a.example/x/y?z", "name": "n", "value": "v"});
            d.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            d
        };
        assert_eq!(line(set(json!({}))).unwrap(), "n=v; Path=/x/");
        assert_eq!(
            line(set(json!({"path": "/", "domain": ".a.example", "secure": true, "httpOnly": true, "sameSite": "strict", "expirationDate": 1_798_759_800.5})))
                .unwrap(),
            "n=v; Path=/; Domain=a.example; Secure; HttpOnly; SameSite=Strict; Expires=Thu, 31 Dec 2026 23:30:00 GMT"
        );
        for bad in [
            json!({"name": "a;b"}),
            json!({"name": "a=b"}),
            json!({"value": "a;b"}),
            json!({"value": "a\nb"}),
            json!({"domain": "a/b"}),
            json!({"url": "file:///x"}),
        ] {
            assert!(line(set(bad.clone())).is_none(), "{bad}");
        }
        // Its host's only, unless it names a domain, which has to be one the address is under.
        let kept = |more: Value| kweb::cookie_set_by(&new_cookie(&set(more)).unwrap());
        assert_eq!(kept(json!({})).unwrap().domain, "www.a.example");
        assert_eq!(kept(json!({"domain": "a.example"})).unwrap().domain, ".a.example");
        assert!(kept(json!({"domain": "b.example"})).is_none());
        assert!(kept(json!({"domain": "example"})).is_none());
        assert!(kept(json!({"url": "http://www.a.example/", "secure": true})).is_none());
        // Not everywhere without being secure, as in Firefox.
        assert!(kept(json!({"sameSite": "no_restriction"})).is_none());
        assert_eq!(kept(json!({"sameSite": "no_restriction", "secure": true})).unwrap().same_site, "no_restriction");
        assert!(kept(json!({"partitionKey": {"topLevelSite": "https://top.example"}})).is_none());
        // Partitioned: under the page at the top.
        let cookie = new_cookie(&set(json!({"secure": true, "partitionKey": {"topLevelSite": "https://www.top.example"}}))).unwrap();
        assert!(cookie.line.ends_with("; Partitioned") && cookie.partition.as_deref() == Some("top.example"));
        assert!(new_cookie(&set(json!({"partitionKey": {}}))).unwrap().partition.is_none());
    }

    #[test]
    fn of_two_with_one_name_the_first_engine_s_counts() {
        let cookie = |value: &str, partition: Option<&str>| Cookie {
            name: "n".into(),
            value: value.into(),
            domain: ".a.example".into(),
            path: "/".into(),
            secure: true,
            http_only: false,
            session: true,
            expiration_date: 0.0,
            same_site: "lax".into(),
            partition: partition.map(str::to_owned),
        };
        let all = together(vec![cookie("one", None)], vec![cookie("two", None), cookie("three", Some("top.example"))]);
        assert_eq!(all.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["one", "three"]);
    }
}
