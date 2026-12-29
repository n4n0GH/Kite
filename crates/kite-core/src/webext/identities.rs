//! Kite's containers (Settings → Privacy, "Container Tabs") as extensions see them:
//! Firefox's `contextualIdentities`.
//!
//! There is one list, `privacy.containerList`: what an extension makes, renames or
//! removes is made, renamed or removed in Settings and in Kite's menus, and the other
//! way round. An entry is `{"id", "name", "color"}` and, once an extension has chosen
//! one, `"icon"`.
//!
//! What Firefox has otherwise is worked out from that, and never kept:
//!
//! * A container's `cookieStoreId` is `firefox-container-<number>`. Kite's own ids are
//!   words, and extensions take what follows the last dash for a number
//!   ([`number`]).
//! * A colour is one of Firefox's names. Each stands for the colour Kite has for it
//!   ([`COLORS`]), so that a container has one colour in the extension and in the tab
//!   bar.
//! * The icons are Firefox's (`container_icons`, MPL-2.0).

use base64::Engine as _;
use serde_json::{json, Value};

/// The setting with the list.
pub const LIST: &str = "privacy.containerList";
/// The setting that turns containers on.
pub const ENABLED: &str = "privacy.containers";
/// The permission an extension needs for them.
pub const PERMISSION: &str = "contextualIdentities";

pub const DEFAULT_STORE: &str = "firefox-default";
pub const PRIVATE_STORE: &str = "firefox-private";
const STORE_PREFIX: &str = "firefox-container-";

/// Firefox's names for the colours, in its order, and Kite's colours for them (those of
/// Settings' list: `PreferencesWindow.qml`, `swatches`).
pub const COLORS: [(&str, &str); 10] = [
    ("gray", "#7f8c8d"),
    ("yellow", "#fdbc4b"),
    ("orange", "#f67400"),
    ("red", "#da4453"),
    ("pink", "#e93a9a"),
    ("purple", "#9b59b6"),
    ("violet", "#6c5ce7"),
    ("blue", "#3daee9"),
    ("cyan", "#1abc9c"),
    ("green", "#27ae60"),
];

macro_rules! icons {
    ($($name:literal),*) => { [$(($name, include_str!(concat!("container_icons/", $name, ".svg")))),*] };
}
/// Firefox's icons, in its order.
const ICONS: [(&str, &str); 14] =
    icons!["fingerprint", "briefcase", "dollar", "cart", "vacation", "gift", "food", "fruit", "pet", "tree", "chill", "circle", "fence", "robot"];

/// The icon of a container that has none of its own: those Kite comes with have Firefox's
/// for the same ones.
fn icon_of(id: &str) -> &'static str {
    match id {
        "personal" => "fingerprint",
        "work" => "briefcase",
        "banking" => "dollar",
        "shopping" => "cart",
        _ => "circle",
    }
}

/// The number a container goes by. Those Kite comes with have Firefox's for the same
/// ones. Any other has one made from its id: the same at every start, and never given
/// to another container later, as an extension keeps things under it (which sites open
/// in it).
pub fn number(id: &str) -> u32 {
    match id {
        "personal" => 1,
        "work" => 2,
        "banking" => 3,
        "shopping" => 4,
        _ => {
            let h = id.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193));
            1000 + h % (i32::MAX as u32 - 1000)
        }
    }
}

/// A container's `cookieStoreId`; without a container, that of ordinary tabs.
pub fn store_id(id: &str) -> String {
    if id.is_empty() {
        DEFAULT_STORE.into()
    } else {
        format!("{STORE_PREFIX}{}", number(id))
    }
}

/// Whether this has the form of a container's `cookieStoreId`.
pub fn is_container_store(store: &str) -> bool {
    store.strip_prefix(STORE_PREFIX).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Where in the list the container of a `cookieStoreId` is.
pub fn position(list: &[Value], store: &str) -> Option<usize> {
    let n: u32 = store.strip_prefix(STORE_PREFIX)?.parse().ok()?;
    list.iter().position(|c| c["id"].as_str().is_some_and(|id| !id.is_empty() && number(id) == n))
}

/// The id of the container of a `cookieStoreId`.
pub fn container_of(list: &[Value], store: &str) -> Option<String> {
    position(list, store).and_then(|i| list[i]["id"].as_str()).map(str::to_owned)
}

fn rgb(hex: &str) -> Option<[i32; 3]> {
    let h = hex.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let part = |i: usize| i32::from_str_radix(&h[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// The name of a colour: its own, or for one Kite has no name for (typed into the
/// settings file, say) that of the nearest.
fn color_name(hex: &str) -> &'static str {
    let Some(c) = rgb(hex) else { return COLORS[0].0 };
    let far = |of: &str| rgb(of).map_or(i32::MAX, |o| c.iter().zip(o).map(|(a, b)| (a - b).pow(2)).sum());
    COLORS.iter().min_by_key(|(_, of)| far(of)).map_or(COLORS[0].0, |(name, _)| name)
}

fn color_of(name: &str) -> Option<&'static str> {
    COLORS.iter().find(|(n, _)| *n == name).map(|(_, hex)| *hex)
}

/// An icon in a colour, as an address. (Firefox's files take the colour of the element that
/// shows them, `context-fill`, which no other engine knows.)
fn icon_url(name: &str, color: &str) -> String {
    let svg = ICONS.iter().find(|(n, _)| *n == name).map_or("", |(_, svg)| svg);
    let svg = svg.replace("context-fill", color);
    format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg))
}

/// A container as `contextualIdentities` tells of it.
pub fn identity(entry: &Value) -> Value {
    let hex = entry["color"].as_str().filter(|c| rgb(c).is_some()).unwrap_or(COLORS[0].1);
    let icon = entry["icon"].as_str().filter(|i| ICONS.iter().any(|(n, _)| n == i)).unwrap_or_else(|| icon_of(entry["id"].as_str().unwrap_or_default()));
    json!({
        "name": entry["name"], "icon": icon, "iconUrl": icon_url(icon, hex), "color": color_name(hex), "colorCode": hex,
        "cookieStoreId": store_id(entry["id"].as_str().unwrap_or_default()),
    })
}

pub fn supported_colors() -> Value {
    COLORS.iter().map(|(name, hex)| json!({"color": name, "colorCode": hex})).collect()
}

pub fn supported_icons() -> Value {
    ICONS.iter().map(|(name, _)| json!({"icon": name, "iconUrl": icon_url(name, COLORS[0].1)})).collect()
}

/// Puts what `details` says (`name`, `color`, `icon`; what isn't there stays) into an
/// entry. Firefox's words for what it refuses.
fn put(entry: &mut Value, details: &Value) -> Result<(), String> {
    if !details["name"].is_null() {
        let name = details["name"].as_str().unwrap_or_default().trim();
        if name.is_empty() {
            return Err("Contextual identity name cannot be empty".into());
        }
        entry["name"] = name.into();
    }
    if !details["color"].is_null() {
        let color = details["color"].as_str().unwrap_or_default();
        entry["color"] = color_of(color).ok_or_else(|| format!("Invalid color name {color} for container"))?.into();
    }
    if !details["icon"].is_null() {
        let icon = details["icon"].as_str().unwrap_or_default();
        if !ICONS.iter().any(|(n, _)| *n == icon) {
            return Err(format!("Invalid icon {icon} for container"));
        }
        entry["icon"] = icon.into();
    }
    Ok(())
}

/// `create`: the new container, at the end of the list. `ids`: ids to choose from, the
/// first that is no one's, and whose number is no one's, is taken.
pub fn create(list: &mut Vec<Value>, details: &Value, ids: impl IntoIterator<Item = String>) -> Result<Value, String> {
    if let Some(missing) = ["name", "color", "icon"].iter().find(|k| !details[**k].is_string()) {
        return Err(format!("Type error for parameter details (Property \"{missing}\" is required) for contextualIdentities.create."));
    }
    let free = |id: &String| !list.iter().any(|c| c["id"] == id.as_str()) && position(list, &store_id(id)).is_none();
    let id = ids.into_iter().find(free).ok_or("No container could be made")?;
    let mut entry = json!({"id": id});
    put(&mut entry, details)?;
    list.push(entry.clone());
    Ok(identity(&entry))
}

fn unknown(store: &str) -> String {
    format!("Invalid contextual identity: {store}")
}

pub fn get(list: &[Value], store: &str) -> Result<Value, String> {
    position(list, store).map(|i| identity(&list[i])).ok_or_else(|| unknown(store))
}

pub fn update(list: &mut [Value], store: &str, details: &Value) -> Result<Value, String> {
    let i = position(list, store).ok_or_else(|| unknown(store))?;
    let mut entry = list[i].clone();
    put(&mut entry, details)?;
    list[i] = entry;
    Ok(identity(&list[i]))
}

/// `remove`: what it was, and its id, for getting rid of what it kept.
pub fn remove(list: &mut Vec<Value>, store: &str) -> Result<(Value, String), String> {
    let i = position(list, store).ok_or_else(|| unknown(store))?;
    let entry = list.remove(i);
    Ok((identity(&entry), entry["id"].as_str().unwrap_or_default().to_owned()))
}

/// `move`: these containers, in this order, to this place (-1: the end).
pub fn reorder(list: &mut Vec<Value>, stores: &[String], to: i64) -> Result<(), String> {
    let mut moved = vec![];
    for (n, store) in stores.iter().enumerate() {
        if stores[..n].contains(store) {
            return Err(format!("Duplicate contextual identity: {store}"));
        }
        moved.push(list[position(list, store).ok_or_else(|| unknown(store))?].clone());
    }
    let mut rest: Vec<Value> = list.iter().filter(|c| !moved.contains(c)).cloned().collect();
    let at = match to {
        -1 => rest.len(),
        n if n >= 0 && n as usize <= rest.len() => n as usize,
        n => return Err(format!("Moving to invalid position {n}")),
    };
    rest.splice(at..at, moved);
    *list = rest;
    Ok(())
}

/// What happened between two states of the list, for the events: (`onRemoved` …, what it
/// is about). A container only moved is no event, as in Firefox.
pub fn changes(before: &[Value], after: &[Value]) -> Vec<(&'static str, Value)> {
    let of = |list: &[Value], id: &Value| list.iter().find(|c| c["id"] == *id).map(identity);
    let mut out = vec![];
    for c in before {
        match of(after, &c["id"]) {
            None => out.push(("onRemoved", identity(c))),
            Some(now) if now != identity(c) => out.push(("onUpdated", now)),
            Some(_) => {}
        }
    }
    out.extend(after.iter().filter(|c| of(before, &c["id"]).is_none()).map(|c| ("onCreated", identity(c))));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Value> {
        crate::settings::defaults()[LIST].as_array().unwrap().clone()
    }
    fn names(list: &[Value]) -> Vec<&str> {
        list.iter().map(|c| c["name"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_container_has_a_number_that_stays() {
        assert_eq!(["personal", "work", "banking", "shopping"].map(number), [1, 2, 3, 4]);
        // (Written down: an extension keeps what it knows of a container under it.)
        assert_eq!(number("cmjr3k2f1"), 1_172_474_435);
        assert!(["a", "", "c1", "c2", "work2"].iter().all(|id| number(id) >= 1000 && number(id) <= i32::MAX as u32));
        assert_eq!(store_id(""), "firefox-default");
        assert_eq!(container_of(&list(), "firefox-container-2").as_deref(), Some("work"));
        for none in
            ["firefox-container-99", "firefox-container-", "firefox-container-x", "firefox-container-work", "firefox-default", "firefox-private", "", "2"]
        {
            assert_eq!(container_of(&list(), none), None, "{none}");
        }
        assert!(is_container_store("firefox-container-99") && !is_container_store("firefox-default") && !is_container_store("firefox-container-"));
    }

    #[test]
    fn kites_containers_as_identities() {
        let work = get(&list(), "firefox-container-2").unwrap();
        assert_eq!(
            (&work["name"], &work["color"], &work["colorCode"], &work["icon"]),
            (&json!("Work"), &json!("orange"), &json!("#f67400"), &json!("briefcase"))
        );
        assert!(work["iconUrl"].as_str().unwrap().starts_with("data:image/svg+xml;base64,"));
        assert_eq!(get(&list(), "firefox-default").unwrap_err(), "Invalid contextual identity: firefox-default");
        // Every icon can be had in a colour, and none asks for Firefox's `context-fill`.
        for (name, svg) in ICONS {
            assert_eq!(svg.matches("context-fill").count(), 1, "{name}");
        }
        assert_eq!(supported_icons().as_array().unwrap().len(), 14);
        // A colour of one's own: shown as it is, named by the nearest.
        let own = identity(&json!({"id": "x", "name": "X", "color": "#e00000"}));
        assert_eq!((&own["color"], &own["colorCode"]), (&json!("red"), &json!("#e00000")));
        for (name, hex) in COLORS {
            assert_eq!(color_name(hex), name);
        }
        assert_eq!(identity(&json!({"id": "x", "name": "X", "color": "red\"><script>"}))["colorCode"], COLORS[0].1);
    }

    #[test]
    fn made_changed_moved_and_removed() {
        let mut l = list();
        let made = create(&mut l, &json!({"name": " Travel ", "color": "pink", "icon": "vacation"}), ["work".into(), "c1".into()]).unwrap();
        assert_eq!((&made["name"], &made["color"], &made["icon"]), (&json!("Travel"), &json!("pink"), &json!("vacation")));
        assert_eq!(l[4], json!({"id": "c1", "name": "Travel", "color": "#e93a9a", "icon": "vacation"}));
        for (bad, why) in [
            (json!({"name": "A", "color": "nocolour", "icon": "circle"}), "Invalid color name nocolour for container"),
            (json!({"name": "A", "color": "blue", "icon": "noicon"}), "Invalid icon noicon for container"),
            (json!({"name": " ", "color": "blue", "icon": "circle"}), "Contextual identity name cannot be empty"),
            (json!({"name": "A", "color": "blue"}), "Type error for parameter details (Property \"icon\" is required) for contextualIdentities.create."),
        ] {
            assert_eq!(create(&mut l, &bad, ["c2".into()]).unwrap_err(), why);
        }
        assert_eq!(l.len(), 5);
        assert_eq!(update(&mut l, "firefox-container-2", &json!({"name": "Job"})).unwrap()["color"], "orange");
        assert_eq!(update(&mut l, "firefox-container-2", &json!({"name": "Other", "color": "x"})).unwrap_err(), "Invalid color name x for container");
        assert_eq!(names(&l), ["Personal", "Job", "Banking", "Shopping", "Travel"]);
        let store = |id: &str| store_id(id);
        reorder(&mut l, &[store("banking")], 0).unwrap();
        assert_eq!(names(&l), ["Banking", "Personal", "Job", "Shopping", "Travel"]);
        reorder(&mut l, &[store("c1"), store("banking")], -1).unwrap();
        assert_eq!(names(&l), ["Personal", "Job", "Shopping", "Travel", "Banking"]);
        assert_eq!(reorder(&mut l, &[store("work")], 50).unwrap_err(), "Moving to invalid position 50");
        assert_eq!(reorder(&mut l, &[store("work"), store("work")], 1).unwrap_err(), "Duplicate contextual identity: firefox-container-2");
        assert_eq!(remove(&mut l, "firefox-container-4").unwrap().1, "shopping");
        assert_eq!(remove(&mut l, "firefox-container-4").unwrap_err(), "Invalid contextual identity: firefox-container-4");
    }

    #[test]
    fn what_changed_between_two_lists() {
        let before = list();
        let mut after = before.clone();
        after.swap(0, 1);
        assert!(changes(&before, &after).is_empty());
        after[0]["name"] = "Job".into();
        after.remove(2);
        after.push(json!({"id": "c1", "name": "New", "color": "#3daee9"}));
        let told: Vec<(&str, String)> = changes(&before, &after).into_iter().map(|(e, i)| (e, i["name"].as_str().unwrap().to_owned())).collect();
        assert_eq!(told, [("onUpdated", "Job".to_owned()), ("onRemoved", "Banking".to_owned()), ("onCreated", "New".to_owned())]);
    }
}
