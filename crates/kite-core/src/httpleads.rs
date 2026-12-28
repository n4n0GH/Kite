//! Where the http address of a site without https leads.
//!
//! With HTTPS-only the user is asked before a page is loaded over http. Many a short name has
//! no https and only sends on to the site's real address, which has it (a bank's, say): there
//! is little to ask then, but where that is. So the server is asked first, without anything of
//! the user's: no cookies, and only for a name alone, never for a path they typed.
//!
//! The answer comes over a connection that isn't secure, and anybody on the way may have written
//! it. An https address of the same site is safe for all that: its certificate says whether it is
//! that site. One of another site would have a good certificate as well if it were a deceiver's,
//! so the user is shown its name and decides.

use crate::privacy::is_local_host;
use std::time::{Duration, Instant};
use url::{Host, Url};

/// How long all of it may take: the user waits.
const WAIT: Duration = Duration::from_secs(4);
/// How often it may be sent on (`http://a.example`, `http://www.a.example`, `https://www.a.example`).
const HOPS: usize = 5;

#[derive(Debug, PartialEq)]
pub enum Leads {
    /// To an https address of the same site.
    Home(Url),
    /// To an https address of another site.
    Elsewhere(Url),
    /// To none that is secure, or it can't be told.
    Nowhere,
}

/// The site a host is of: the part of its name that somebody registered. (`a.github.io` and
/// `b.github.io` are two.) None for a number address.
fn site(url: &Url) -> Option<&str> {
    match url.host()? {
        Host::Domain(name) => psl::domain_str(name.trim_end_matches('.')),
        _ => None,
    }
}

/// A host's name in two: what comes before the part that says whose it is, and that part
/// (`("www.", "a.example")`), for a page to set apart.
pub fn name_in_two(url: &Url) -> (&str, &str) {
    let host = url.host_str().unwrap_or("");
    host.split_at(site(url).and_then(|site| host.trim_end_matches('.').len().checked_sub(site.len())).unwrap_or(0))
}

/// Whether to look where `http` leads: a public name alone.
pub fn can_be_asked(http: &Url) -> bool {
    http.scheme() == "http"
        && http.path() == "/"
        && http.query().is_none()
        && http.fragment().is_none()
        && names_nobody(http)
        && site(http).is_some()
        && !http.host_str().is_some_and(is_local_host)
}

/// No user name or password in it.
fn names_nobody(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none()
}

/// Asks the server of `http`, an address of [`can_be_asked`]. `config`: the way Kite's requests
/// take ([`crate::net::config`]); `headers`: what a page's request would say.
pub fn look(http: &Url, config: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>, headers: &[(&str, String)]) -> Leads {
    let agent: ureq::Agent = config.max_redirects(0).http_status_as_error(false).build().into();
    let until = Instant::now() + WAIT;
    follow(http, |at| ask(at, &agent, headers, until.checked_duration_since(Instant::now())?))
}

/// Where the server of `at` sends on to, if it does. Of its answer nothing else is read.
fn ask(at: &Url, agent: &ureq::Agent, headers: &[(&str, String)], wait: Duration) -> Option<Url> {
    let mut request = agent.get(at.as_str()).config().timeout_global(Some(wait)).build();
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let answer = request.call().inspect_err(|e| log::debug!("where http leads: {e}")).ok()?;
    if !matches!(answer.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    at.join(&String::from_utf8_lossy(answer.headers().get("location")?.as_bytes())).ok()
}

/// [`look`], with `sent_on` for what the server of an address answers: where it sends on to.
fn follow(http: &Url, mut sent_on: impl FnMut(&Url) -> Option<Url>) -> Leads {
    if !can_be_asked(http) {
        return Leads::Nowhere;
    }
    let mut at = http.clone();
    for _ in 0..HOPS {
        let Some(to) = sent_on(&at).filter(names_nobody) else { break };
        let same_site = site(&to).is_some() && site(&to) == site(http);
        match to.scheme() {
            // (Back to where nobody answered.)
            "https" if to.host() == http.host() && to.port() == http.port() => break,
            "https" if same_site => return Leads::Home(to),
            "https" if site(&to).is_some() && !to.host_str().is_some_and(is_local_host) => return Leads::Elsewhere(to),
            // (Not on to others over http, whom this answer could name as it likes: a device
            // in the user's network, say.)
            "http" if same_site => at = to,
            _ => break,
        }
    }
    Leads::Nowhere
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// Where it leads, with servers that send on so; and which of them were asked.
    fn led(from: &str, servers: &[(&str, &str)]) -> (Leads, Vec<String>) {
        let mut asked = vec![];
        let leads = follow(&url(from), |at| {
            asked.push(at.to_string());
            servers.iter().find(|(a, _)| *a == at.as_str()).and_then(|(_, to)| at.join(to).ok())
        });
        (leads, asked)
    }

    #[test]
    fn a_name_alone_is_asked_about_and_nothing_else() {
        for yes in ["http://spk.example/", "http://www.spk.example", "http://spk.example:8080/", "http://spk.co.uk/"] {
            assert!(can_be_asked(&url(yes)), "{yes}");
        }
        for no in [
            "https://spk.example/",
            "http://spk.example/account",
            "http://spk.example/?q=a",
            "http://spk.example/#a",
            "http://me@spk.example/",
            "http://co.uk/",
            "http://203.0.113.7/",
            "http://192.168.1.1/",
            "http://fritz.box/",
            "http://router/",
            "http://[2001:db8::1]/",
        ] {
            assert!(!can_be_asked(&url(no)), "{no}");
            assert_eq!(led(no, &[(no, "https://www.spk.example/")]), (Leads::Nowhere, vec![]), "{no}");
        }
    }

    #[test]
    fn where_an_address_leads() {
        let to = |target: &str| led("http://a.example/", &[("http://a.example/", target)]).0;
        assert_eq!(to("https://www.a.example/de/"), Leads::Home(url("https://www.a.example/de/")));
        assert_eq!(to("https://a.example:8443/"), Leads::Home(url("https://a.example:8443/")));
        assert_eq!(to("https://www.b.example/"), Leads::Elsewhere(url("https://www.b.example/")));
        // Names that only look like it.
        assert_eq!(to("https://a.example.b.example/"), Leads::Elsewhere(url("https://a.example.b.example/")));
        assert_eq!(to("https://xa.example/"), Leads::Elsewhere(url("https://xa.example/")));
        for nowhere in [
            "https://a.example/",
            "https://a.example/index.html",
            "https://www.a.example@b.example/",
            "https://203.0.113.7/",
            "https://192.168.1.1/",
            "https://fritz.box/",
            "ftp://www.a.example/",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "kite:config",
        ] {
            assert_eq!(to(nowhere), Leads::Nowhere, "{nowhere}");
        }
        // Two of a provider's customers.
        assert_eq!(led("http://a.github.io/", &[("http://a.github.io/", "https://b.github.io/")]).0, Leads::Elsewhere(url("https://b.github.io/")));
    }

    #[test]
    fn it_is_followed_on_its_own_site_only() {
        let a = "http://a.example/";
        let (leads, asked) = led(a, &[(a, "http://www.a.example/x"), ("http://www.a.example/x", "https://www.b.example/")]);
        assert_eq!((leads, asked.len()), (Leads::Elsewhere(url("https://www.b.example/")), 2));
        for other in ["http://b.example/", "http://192.168.1.1/reboot", "http://localhost:631/"] {
            assert_eq!(led(a, &[(a, other), (other, "https://www.a.example/")]), (Leads::Nowhere, vec![a.to_owned()]), "{other}");
        }
        let (leads, asked) = led(a, &[(a, "/")]);
        assert_eq!((leads, asked.len()), (Leads::Nowhere, HOPS));
    }

    #[test]
    fn whose_name_it_is() {
        assert_eq!(name_in_two(&url("https://www.spk.example/a")), ("www.", "spk.example"));
        assert_eq!(name_in_two(&url("https://spk.example.login.evil.example/")), ("spk.example.login.", "evil.example"));
        assert_eq!(name_in_two(&url("https://spk.example/")), ("", "spk.example"));
        assert_eq!(name_in_two(&url("https://203.0.113.7/")), ("", "203.0.113.7"));
    }

    #[test]
    fn the_server_is_asked_without_anything_of_the_users() {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = url(&format!("http://{}/", server.local_addr().unwrap()));
        let answers = [
            "301 Moved\r\nLocation: https://www.a.example/\r\nSet-Cookie: a=b",
            "302 Found\r\nLocation: /x",
            "200 OK\r\nLocation: https://www.a.example/",
            "301 Moved",
        ];
        let heard = std::thread::spawn(move || {
            answers.map(|answer| {
                let (mut stream, _) = server.accept().unwrap();
                let lines: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                write!(stream, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                lines
            })
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).http_status_as_error(false).build().into();
        let led = answers.map(|_| ask(&at, &agent, &[("User-Agent", "Test".into())], WAIT).map(String::from));
        assert_eq!(led, [Some("https://www.a.example/".into()), Some(format!("{at}x")), None, None]);
        for heard in heard.join().unwrap() {
            assert_eq!(heard[0], "GET / HTTP/1.1");
            assert!(heard.iter().any(|l| l.eq_ignore_ascii_case("user-agent: Test")), "{heard:?}");
            assert!(!heard.iter().any(|l| ["cookie", "referer"].iter().any(|h| l.to_ascii_lowercase().starts_with(h))), "{heard:?}");
        }
    }

    #[test]
    fn a_server_that_says_nothing_is_not_waited_for() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = url(&format!("http://{}/", server.local_addr().unwrap()));
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        let began = Instant::now();
        assert_eq!(ask(&at, &agent, &[], Duration::from_millis(300)), None);
        assert!(began.elapsed() < Duration::from_secs(3));
    }
}
