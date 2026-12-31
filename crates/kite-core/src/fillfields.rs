//! Which saved value goes into which field of a page, for the pages kweb shows.
//!
//! In QtWebEngine a script of Kite's, walled off from the page, is given a login or an
//! address and fills in the form (webext/js/forms.js). kweb's pages are not walled off from
//! Kite's script. There the script describes the fields only (`__kiteLoginPlan`,
//! `__kiteAddressPlan`, `__kitePasswordPlan`), what goes where is decided here by the same
//! rules, and the engine writes it (`kweb::View::fill_fields`).
//!
//! A plan is the page's word at best. What it can come to by a false one is what a page can
//! have by its form as well: its own site's login, and as much of an address as there are
//! fields to be seen, once the user has picked it (the engine sees to both).

use crate::formfill::Address;
use crate::passwords::Entry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A field as the script describes it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Planned {
    /// Its place among the document's fields.
    at: usize,
    name: String,
    id: String,
    /// What it is for: "named", "username" or "password" of a login, or an address's kind.
    #[serde(rename = "use")]
    purpose: String,
    empty: bool,
    /// Takes more than one line.
    lines: bool,
    /// The most characters it takes; 0 for any number.
    max: usize,
    /// The form has a field for the address's second line.
    second: bool,
    /// And one for its third.
    third: bool,
}

/// What the engine is given (servo-script's fill.rs).
#[derive(Serialize)]
struct Filled {
    at: usize,
    name: String,
    id: String,
    value: String,
    /// Only if it can be seen.
    seen: bool,
}

/// (Far more than a form has: a page must not have Kite work through a plan without end.)
const MOST: usize = 400;

fn planned(plan: &str) -> Vec<Planned> {
    let mut plan: Vec<Planned> = serde_json::from_str(plan).unwrap_or_default();
    plan.truncate(MOST);
    plan
}

fn text(filled: Vec<Filled>) -> String {
    serde_json::to_string(&filled).unwrap_or_else(|_| "[]".into())
}

/// The fields for a login: those the form had when it was saved, by their names; the
/// username, unless one of them was it; the password.
pub fn login(entry: &Entry, plan: &str) -> String {
    let saved: BTreeMap<String, String> = entry
        .data
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, value)| (decoded(name), decoded(value)))
        .collect();
    let plan = planned(plan);
    let mut values: BTreeMap<usize, String> = BTreeMap::new();
    for field in plan.iter().filter(|f| f.purpose == "named") {
        if let Some(value) = saved.get(&field.name) {
            values.insert(field.at, value.clone());
        }
    }
    let any = !values.is_empty();
    if let Some(user) = plan.iter().find(|f| f.purpose == "username").filter(|_| !entry.username.is_empty()) {
        let is_empty = values.get(&user.at).map_or(user.empty, |value| value.is_empty());
        if !any || is_empty {
            values.insert(user.at, entry.username.clone());
        }
    }
    if let Some(field) = plan.iter().find(|f| f.purpose == "password") {
        values.insert(field.at, entry.password.clone());
    }
    let mut filled = vec![];
    for field in plan {
        if let Some(value) = values.remove(&field.at) {
            filled.push(Filled { at: field.at, name: field.name, id: field.id, value, seen: false });
        }
    }
    text(filled)
}

/// The fields for an address the user picked.
pub fn address(address: &Address, plan: &str) -> String {
    let filled = planned(plan)
        .into_iter()
        .filter_map(|field| {
            let one_line = |value: String| value.replace('\n', ", ");
            let value = match field.purpose.as_str() {
                // (Forms without a second address line get the whole street on line 1.)
                "address-line1" if !field.second => one_line(address.value("street-address")),
                // (And those without a third all that is after the first line on line 2.)
                "address-line2" if !field.third => address.rest_of_street(),
                "street-address" if !field.lines => one_line(address.value("street-address")),
                // (Those that have the country code beside them.)
                "tel" if field.max > 0 && address.value("tel").chars().count() > field.max => address.value("tel-national"),
                kind => address.value(kind),
            };
            (!value.is_empty()).then_some(Filled { at: field.at, name: field.name, id: field.id, value, seen: true })
        })
        .collect();
    text(filled)
}

/// The fields for a new password and its repetition.
pub fn new_password(password: &str, plan: &str) -> String {
    let filled = planned(plan).into_iter().map(|f| Filled { at: f.at, name: f.name, id: f.id, value: password.to_owned(), seen: true }).collect();
    text(filled)
}

/// What `encodeURIComponent` made, as it was; as it is where it is none.
fn decoded(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8().map_or_else(|_| text.to_owned(), |text| text.into_owned())
}

/// As `encodeURIComponent`.
fn encoded(text: &str) -> String {
    const KEPT: percent_encoding::AsciiSet = percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(text, &KEPT).to_string()
}

/// A login's saved fields (`Entry::data`) for another user name: they are what is filled
/// in first, so those that held the old one hold the new one now.
pub(crate) fn with_username(data: &str, old: &str, new: &str) -> String {
    if old.is_empty() {
        return data.to_owned();
    }
    let new = encoded(new);
    let pair = |pair: &str| match pair.split_once('=') {
        Some((name, value)) if decoded(value) == old => format!("{name}={new}"),
        _ => pair.to_owned(),
    };
    data.split('&').map(pair).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn values(filled: String) -> Vec<(u64, String)> {
        let list: Vec<Value> = serde_json::from_str(&filled).unwrap();
        list.iter().map(|f| (f["at"].as_u64().unwrap(), f["value"].as_str().unwrap().to_owned())).collect()
    }
    fn entry(data: &str) -> Entry {
        Entry { username: "ann".into(), password: "s3cret".into(), data: data.into(), ..Default::default() }
    }
    fn ann() -> Address {
        Address {
            given_name: "Ann".into(),
            family_name: "Example".into(),
            street: "High Street 1\nFlat 2".into(),
            city: "Town".into(),
            country: "Germany".into(),
            tel: "+49 30 1234567".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_login_goes_into_its_two_fields() {
        let plan = json!([{"use": "username", "at": 0, "name": "u", "empty": true}, {"use": "password", "at": 1, "name": "p", "empty": true}]).to_string();
        assert_eq!(values(login(&entry(""), &plan)), [(0, "ann".to_owned()), (1, "s3cret".to_owned())]);
    }

    #[test]
    fn what_the_form_had_goes_back_by_its_names() {
        let plan =
            json!([{"use": "named", "at": 0, "name": "shop"}, {"use": "named", "at": 1, "name": "u"}, {"use": "username", "at": 1, "name": "u", "empty": true},
                          {"use": "named", "at": 2, "name": "other"}, {"use": "password", "at": 3, "name": "p"}])
            .to_string();
        assert_eq!(
            values(login(&entry("shop=No.%201%20%26%20Co&u=ann%40example.org&p=old&"), &plan)),
            [(0, "No. 1 & Co".to_owned()), (1, "ann@example.org".to_owned()), (3, "s3cret".to_owned())]
        );
        // (A username field that none of them was, and that is empty, has the username.)
        let plan = json!([{"use": "named", "at": 0, "name": "shop"}, {"use": "username", "at": 1, "empty": true}, {"use": "password", "at": 2}]).to_string();
        assert_eq!(values(login(&entry("shop=1"), &plan)), [(0, "1".to_owned()), (1, "ann".to_owned()), (2, "s3cret".to_owned())]);
        let plan = json!([{"use": "named", "at": 0, "name": "shop"}, {"use": "username", "at": 1, "empty": false}, {"use": "password", "at": 2}]).to_string();
        assert_eq!(values(login(&entry("shop=1"), &plan)), [(0, "1".to_owned()), (2, "s3cret".to_owned())]);
    }

    #[test]
    fn an_address_by_the_form_it_is_for() {
        let plan = json!([{"use": "name", "at": 0}, {"use": "address-line1", "at": 1, "second": false}, {"use": "tel", "at": 2, "max": 11}, {"use": "country", "at": 3},
                          {"use": "organization", "at": 4}])
        .to_string();
        assert_eq!(
            values(address(&ann(), &plan)),
            [(0, "Ann Example".to_owned()), (1, "High Street 1, Flat 2".to_owned()), (2, "30 1234567".to_owned()), (3, "Germany".to_owned())]
        );
        let plan = json!([{"use": "address-line1", "at": 1, "second": true}, {"use": "address-line2", "at": 2, "second": true}, {"use": "street-address", "at": 3, "lines": true},
                          {"use": "tel", "at": 4}])
        .to_string();
        assert_eq!(
            values(address(&ann(), &plan)),
            [(1, "High Street 1".to_owned()), (2, "Flat 2".to_owned()), (3, "High Street 1\nFlat 2".to_owned()), (4, "+49 30 1234567".to_owned())]
        );
        // Three lines, in forms with two fields for them and with three.
        let three = Address { street: "Haus Eins\nHigh Street 1\nFlat 2".into(), ..ann() };
        let two = json!([{"use": "address-line1", "at": 1, "second": true}, {"use": "address-line2", "at": 2, "second": true}]).to_string();
        assert_eq!(values(address(&three, &two)), [(1, "Haus Eins".to_owned()), (2, "High Street 1, Flat 2".to_owned())]);
        let all = json!([{"use": "address-line2", "at": 2, "second": true, "third": true}, {"use": "address-line3", "at": 3, "second": true, "third": true}])
            .to_string();
        assert_eq!(values(address(&three, &all)), [(2, "High Street 1".to_owned()), (3, "Flat 2".to_owned())]);
        // All of an address only where it can be seen.
        assert!(address(&ann(), &plan).matches("\"seen\":true").count() == 4);
    }

    #[test]
    fn plans_that_are_none() {
        for plan in ["", "null", "{}", "[1]", "[{\"at\": -1}]", "[{\"use\": \"iban\", \"at\": 0}]"] {
            assert_eq!(address(&ann(), plan), "[]", "{plan}");
            assert_eq!(login(&entry("a=b"), plan), "[]", "{plan}");
        }
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%zz%C3%A4"), "%zzä");
        assert_eq!(decoded("%ä"), "%ä");
    }
}
