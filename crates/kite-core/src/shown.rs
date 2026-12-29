//! How addresses are shown to the user, who decides by them whose page this is: in the address
//! bar, for a link the pointer is on, in what a site asks to be allowed.
//!
//! A site's name may be in any script ("bücher.example", "правительство.рф"), and in truth is
//! ASCII ("xn--bcher-kva.example"). Many letters look like others: "аррӏе.com", in Cyrillic, is a
//! name of its own that reads as another's. Such a name is shown as it is in truth. The rules are
//! those of Unicode's security report (UTS 39) and much like Chromium's, for each part of a name:
//! letters in use today, of one script (or of those Japanese, Korean and Chinese are written in),
//! no accents piled on, nothing that reads as "/" or ".", and not one that could all be Latin.
//! What is a Latin letter with an accent stays readable, as in Firefox: "bücher" must.

use unicode_normalization::char::is_combining_mark;
use unicode_script::{Script, UnicodeScript};
use unicode_security::{skeleton, GeneralSecurityProfile, RestrictionLevel, RestrictionLevelDetection};

/// An address (as text of any form) as it is shown: its host's name by [`shown_host`], without a
/// name and password before it ("https://bank.example@evil.example/" reads as the bank's, and is
/// the other's), and with what can't be seen, or turns the reading direction around, as "%…".
pub fn shown_url(url: &str) -> String {
    for before in ["view-source:", "blob:"] {
        if let Some(inner) = url.strip_prefix(before) {
            return format!("{before}{}", shown_url(inner));
        }
    }
    let start = match url.find("://") {
        Some(i) if is_scheme(&url[..i]) => i + 3,
        _ => return visible(url),
    };
    let end = url[start..].find(['/', '?', '#', '\\']).map_or(url.len(), |i| start + i);
    let authority = &url[start..end];
    let place = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = match place.rfind(':') {
        Some(i) if !place.ends_with(']') && place[i + 1..].bytes().all(|b| b.is_ascii_digit()) => place.split_at(i),
        _ => (place, ""),
    };
    format!("{}{}{port}{}", &url[..start], shown_host(host), visible(&url[end..]))
}

/// A host's name as it is shown: readable where that can't be mistaken, else as it is in truth
/// ("xn--…"), part by part.
pub fn shown_host(host: &str) -> String {
    if host.is_ascii() && !host.to_ascii_lowercase().contains("xn--") {
        return host.to_owned();
    }
    // (Each part by itself: one that is no valid name mustn't have the others shown unchecked.)
    let name = host.split('.').map(in_truth).collect::<Vec<_>>().join(".");
    let last = name.trim_end_matches('.').rsplit('.').next().unwrap_or("");
    let ending = script(&readable(last).unwrap_or_default());
    let part = |part: &str| match readable(part) {
        Some(text) if plain_to_read(&text, ending) => text,
        _ => part.to_owned(),
    };
    name.split('.').map(part).collect::<Vec<_>>().join(".")
}

/// A part of a name in ASCII; one that can't be a name, by its bytes ("%D0%B0").
fn in_truth(part: &str) -> String {
    match idna::domain_to_ascii(part) {
        Ok(name) => name,
        Err(_) if part.is_ascii() => part.to_owned(),
        Err(_) => percent_encoding::utf8_percent_encode(part, percent_encoding::NON_ALPHANUMERIC).to_string(),
    }
}

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
}

/// What an "xn--" part of a name stands for; None if it is none, or a wrong one.
fn readable(part: &str) -> Option<String> {
    if !part.starts_with("xn--") {
        return None;
    }
    let (text, result) = idna::domain_to_unicode(part);
    (result.is_ok() && !text.is_ascii()).then_some(text)
}

/// The script a word is written in, by its first letter that has one.
fn script(text: &str) -> Option<Script> {
    text.chars().map(|c| c.script()).find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown))
}

/// `ending`: the script of the name's last part, None for "com" and the like.
fn plain_to_read(part: &str, ending: Option<Script>) -> bool {
    if part.chars().any(|c| is_hidden(c) || !GeneralSecurityProfile::identifier_allowed(c))
        || !part.check_restriction_level(RestrictionLevel::HighlyRestrictive)
    {
        return false;
    }
    let letters: Vec<char> = part.chars().collect();
    // An accent that makes no letter of its own with the one before it.
    if letters.windows(2).any(|two| is_combining_mark(two[1]) && matches!(two[0].script(), Script::Latin | Script::Greek | Script::Cyrillic)) {
        return false;
    }
    // Katakana's "ノ" reads as a slash, and Arabic's zero as a dot; not beside another letter of
    // their own kind of writing, though, as in "モノ".
    let reads_as_sign = |c: char| skeleton(c.encode_utf8(&mut [0; 4])).any(|c| "/.:?#@%&=\\".contains(c));
    let own_kind = |c: Option<&char>| c.is_some_and(|c| !c.is_ascii() && !reads_as_sign(*c));
    if (0..letters.len()).any(|i| reads_as_sign(letters[i]) && !(i > 0 && own_kind(letters.get(i - 1)) || own_kind(letters.get(i + 1)))) {
        return false;
    }
    // All of it reads as Latin letters: "сор" does, in Cyrillic. (Not so where the name's ending is
    // in the same script: nobody takes "сор.рф" for a Latin name.)
    !skeleton(part).all(|c| c.is_ascii()) || (ending.is_some() && ending == script(part))
}

/// What nobody sees, or what makes others be read in another order.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_hidden(c) {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shown the same whether the name comes readable (Qt's addresses) or not.
    fn host(name: &str) -> String {
        let truth = idna::domain_to_ascii(name).unwrap();
        assert_eq!(shown_host(name), shown_host(&truth), "{name}");
        shown_host(name)
    }

    #[test]
    fn names_people_have_are_readable() {
        for name in [
            "kde.org",
            "bücher.example",
            "www.müller-straße.de",
            "café.fr",
            "señor.es",
            "żółć.pl",
            "đường.vn",
            "правительство.рф",
            "пример.com",
            "почта.рф",
            "сор.рф",
            "ελλάδα.gr",
            "παράδειγμα.ελ",
            "例え.jp",
            "ドメイン名例.jp",
            "モノ.jp",
            "日本語abc.jp",
            "한국어.kr",
            "中文网.中国",
            "ישראל.co.il",
            "مثال.إختبار",
            "ไทย.ไทย",
            "भारत.भारत",
        ] {
            assert_eq!(host(name), name);
        }
    }

    #[test]
    fn names_that_read_as_others_are_shown_as_they_are() {
        for name in [
            "аррӏе.com",
            "раураӏ.com",
            "сор.com",
            "gооgle.com",
            "аpple.com",
            "ехаmple.com",
            "googlе.com",
            "ѕсоре.org",
            "ɡoogle.com",
            "goog\u{142}e\u{325}.com",
            "ο.com",
            "kapı.com",
        ] {
            let truth = idna::domain_to_ascii(name).unwrap();
            assert!(truth.starts_with("xn--"));
            assert_eq!(host(name), truth, "{name}");
        }
        assert_eq!(host("www.аррӏе.com"), "www.xn--80ak6aa92e.com", "part by part");
        assert!(host("bank.comノlogin.evil.example").starts_with("bank.xn--"), "a letter that reads as a slash");
        assert_eq!(host("bank.com.ノ.example"), "bank.com.xn--ldk.example");
        // Beside a part that is no valid name (QtWebEngine opens such).
        assert_eq!(shown_host("xn--a.аррӏе.com"), "xn--a.xn--80ak6aa92e.com");
        assert_eq!(shown_host("xn--a.bücher.example"), "xn--a.bücher.example");
        assert!(shown_host("а\u{200d}б.аррӏе.com").is_ascii());
        assert_eq!(shown_host("аррӏе。com"), "xn--80ak6aa92e.com", "another full stop");
        assert_eq!(shown_host("аррӏе.com."), "xn--80ak6aa92e.com.");
    }

    #[test]
    fn what_is_no_such_name_stays() {
        for name in ["", "localhost", "127.0.0.1", "[::1]", "a_b.example", "KDE.org", "xn--a.example", "r3---sn-4g5e.googlevideo.com"] {
            assert_eq!(shown_host(name), name);
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(shown_url("https://www.аррӏе.com/a?b#c"), "https://www.xn--80ak6aa92e.com/a?b#c");
        assert_eq!(shown_url("http://xn--bcher-kva.example:8080/ü"), "http://bücher.example:8080/ü");
        assert_eq!(shown_url("https://bank.example@evil.example/"), "https://evil.example/");
        assert_eq!(shown_url("view-source:https://аррӏе.com/"), "view-source:https://xn--80ak6aa92e.com/");
        assert_eq!(shown_url("blob:https://a@аррӏе.com/1-2"), "blob:https://xn--80ak6aa92e.com/1-2");
        assert_eq!(shown_url("https://bank.example:443@evil.example:8443"), "https://evil.example:8443");
        assert_eq!(shown_url("https://a.example/@user/x?y=http://b@c/"), "https://a.example/@user/x?y=http://b@c/");
        assert_eq!(shown_url("http://[::1]:80/x"), "http://[::1]:80/x");
        assert_eq!(shown_url("http://[::1]/x"), "http://[::1]/x");
        assert_eq!(shown_url("https://a.example/\u{202e}moc.knab\u{200b} b"), "https://a.example/%E2%80%AEmoc.knab%E2%80%8B b");
        for same in [
            "",
            "about:blank",
            "kite:config",
            "mailto:a@b.example",
            "file:///home/me/ä b.html",
            "data:text/html,a://b@c",
            "javascript:x('http://a@b/')",
            "moz-extension://1-2/p.html",
        ] {
            assert_eq!(shown_url(same), same);
        }
    }
}
