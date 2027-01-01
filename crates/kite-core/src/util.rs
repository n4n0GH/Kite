use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch (Falkon stores history dates this way).
pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Writes `data` to `path` atomically: readers see the old file or the new one, never a
/// part, and a crash leaves one of them. The file replaced keeps its permissions (a new
/// one gets the usual, by the umask); see `write_private` for a file the user's alone.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    write_replacing(path, data, None)
}

/// As `write_atomic`, for a file only the user may read (0600), whatever the file it
/// replaces allowed.
pub fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    write_replacing(path, data, Some(0o600))
}

/// The data goes to a new file of a random name beside `path`, made with `create_new`
/// (so no link there is followed and no file left by someone else is written into), is
/// synced, and is renamed over `path`; then the folder is synced, so the rename itself
/// lasts. A link at `path` is replaced, not written through. On a failure the new file
/// is removed and `path` is as it was.
fn write_replacing(path: &std::path::Path, data: &[u8], mode: Option<u32>) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => std::path::Path::new("."),
    };
    let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name to write"))?;
    std::fs::create_dir_all(parent)?;
    // (Kept: the permissions of the regular file replaced, unless told.)
    let mode = mode.or_else(|| std::fs::symlink_metadata(path).ok().filter(|m| m.file_type().is_file()).map(|m| m.permissions().mode() & 0o7777));
    let tmp = parent.join(format!(".{}.{}.tmp", name.to_string_lossy(), uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut file =
            std::fs::OpenOptions::new().write(true).create_new(true).mode(mode.unwrap_or(0o666)).custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW).open(&tmp)?;
        if let Some(mode) = mode {
            // (Exactly so: the umask may have taken bits of a mode kept.)
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(data)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // (Not every file system lets a folder be synced; the file is in place either way.)
    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// For fields left out of what is saved when they are 0.
pub(crate) fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// Files of the user's that couldn't be read and were kept under another name
/// (`load_json`), for the notice at the start.
static SET_ASIDE: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Those since the last call.
pub fn take_set_aside() -> Vec<std::path::PathBuf> {
    std::mem::take(&mut *SET_ASIDE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Renames a file that can't be read to "<name>.damaged" (or "….damaged-2" and so on), so
/// what is saved next doesn't replace the only copy. False if that didn't work.
pub fn set_aside(path: &std::path::Path, why: &str) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let free = (1..1000).map(|n| path.with_file_name(if n == 1 { format!("{name}.damaged") } else { format!("{name}.damaged-{n}") })).find(|p| !p.exists());
    let Some(kept) = free else { return false };
    match std::fs::rename(path, &kept) {
        Ok(()) => {
            log::error!("{} can't be read ({why}): kept as {}", path.display(), kept.display());
            SET_ASIDE.lock().unwrap_or_else(|e| e.into_inner()).push(kept);
            true
        }
        Err(e) => {
            log::error!("{} can't be read ({why}), nor kept under another name: {e}", path.display());
            false
        }
    }
}

/// What a JSON file of the user's holds; None if there is none. One that is there and
/// can't be read is set aside: taken for an empty one, the next thing saved would be the
/// end of everything in it.
pub fn load_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    let why = match std::fs::read(path) {
        Ok(data) => match serde_json::from_slice(&data) {
            Ok(value) => return Some(value),
            Err(e) => e.to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => e.to_string(),
    };
    set_aside(path, &why);
    None
}

/// Makes `dir` a folder only the user can enter (0700), creating it (with the folders
/// above it, as usual) if needed. An error when it can't be made so, and is open to
/// others: the caller decides whether to go on (warning) or refuse.
pub fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {}
        Err(e) => return Err(e),
    }
    let changed = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let mode = std::fs::metadata(dir)?.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(changed
            .err()
            .unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("still open to others (mode {:o})", mode & 0o777))));
    }
    Ok(())
}

/// The files in a folder and its subfolders, without following links, up to `limit`.
/// More than that gives `limit + 1`: it stops there, so a huge folder doesn't take long.
pub fn count_files(folder: &std::path::Path, limit: usize) -> usize {
    let (mut files, mut seen) = (0, 0);
    let mut folders = vec![folder.to_owned()];
    while let Some(dir) = folders.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            // (Counted too: a tree of nothing but folders can be huge as well.)
            seen += 1;
            if files > limit || seen > limit.saturating_mul(10) {
                return limit + 1;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => folders.push(entry.path()),
                Ok(_) => files += 1,
                Err(_) => {}
            }
        }
    }
    files.min(limit + 1)
}

/// Host part of a URL string, or empty.
pub fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

/// The name a file gets that somebody else named (a site, for a download; an extension):
/// a name, and one the user can see for what it is. Not a path (what comes after the
/// last slash), not hidden (no dots in front), without the characters that are no
/// letters of a name, and without those that turn the reading direction around, by
/// which "evil\u{202e}fdp.exe" reads as "evilexe.pdf". "download" if nothing is left.
pub fn download_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let invisible = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200d}' | '\u{feff}')
    };
    let clean: String = base.chars().filter(|c| !invisible(*c)).collect();
    let clean = clean.trim().trim_start_matches(['.', ' ']).trim_end();
    if clean.is_empty() {
        return "download".into();
    }
    // (As long as file systems take: 255 bytes, with room for " (12)" before the ending.)
    if clean.len() <= 200 {
        return clean.to_owned();
    }
    let ending = clean.rfind('.').filter(|dot| *dot > 0 && clean.len() - dot <= 12).map(|dot| &clean[dot..]).unwrap_or("");
    let keep = clean.floor_char_boundary(200 - ending.len());
    format!("{}{ending}", &clean[..keep])
}

/// A web page's origin as the page itself has it in `location.origin`
/// ("https://kde.org", "http://localhost:8080"); "" for anything else.
pub fn origin_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => u.origin().ascii_serialization(),
        _ => String::new(),
    }
}

/// An address as lists show it: without https:// (http:// stays, it's worth knowing)
/// and without the slash of a main page; its site's name as [`crate::shown`] has it.
pub fn display_url(url: &str) -> String {
    let url = crate::shown::shown_url(url);
    let url = url.as_str();
    let shown = url.strip_prefix("https://").unwrap_or(url);
    let scheme = shown.find("://").map_or(0, |i| i + 3);
    match shown.strip_suffix('/') {
        Some(main) if !main[scheme..].contains('/') => main.to_owned(),
        _ => shown.to_owned(),
    }
}

/// A local path from what a file dialog gives: a `file:` URL (with its %20s) or a path.
pub fn local_path(text: &str) -> std::path::PathBuf {
    url::Url::parse(text).ok().filter(|u| u.scheme() == "file").and_then(|u| u.to_file_path().ok()).unwrap_or_else(|| text.into())
}

/// A time as local date and time ("2026-11-09 08:51:02"), `with_ms` adding milliseconds.
pub fn local_time_fmt(t: std::time::SystemTime, with_date: bool, with_ms: bool) -> String {
    let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as libc::time_t;
    // SAFETY: `tm` is plain numbers and a pointer, for which all zeroes is a value (null).
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: reads `secs` and writes `tm`, both of this frame (the reentrant version).
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    let mut s = String::new();
    if with_date {
        s += &format!("{:04}-{:02}-{:02} ", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday);
    }
    s += &format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
    if with_ms {
        s += &format!(".{:03}", d.subsec_millis());
    }
    s
}

/// A time as local date and time ("2026-11-09 08:51:02").
pub fn local_time(t: std::time::SystemTime) -> String {
    local_time_fmt(t, true, false)
}

/// Where QtWebEngine finds spelling dictionaries (`.bdic` files): the folder
/// QTWEBENGINE_DICTIONARIES_PATH names, else one of the usual system ones (as packaged
/// by distributions, also for an AppImage's Qt): the first that has any.
pub fn spell_dictionary_dir() -> Option<std::path::PathBuf> {
    let named = std::env::var_os("QTWEBENGINE_DICTIONARIES_PATH").filter(|d| !d.is_empty());
    let usual = [
        // (In a Flatpak: the QtWebEngine base app's.)
        "/app/qtwebengine_dictionaries",
        "/usr/share/qt6/qtwebengine_dictionaries",
        "/usr/lib/qt6/qtwebengine_dictionaries",
        "/usr/lib64/qt6/qtwebengine_dictionaries",
        "/usr/lib/x86_64-linux-gnu/qt6/qtwebengine_dictionaries",
        "/usr/lib/aarch64-linux-gnu/qt6/qtwebengine_dictionaries",
        "/usr/share/qt/qtwebengine_dictionaries",
        "/usr/share/qt5/qtwebengine_dictionaries",
        "/usr/lib/x86_64-linux-gnu/qt5/qtwebengine_dictionaries",
        // (Debian's own place, since Debian 13: its Hunspell packages bring both kinds.)
        "/usr/share/hunspell-bdic",
    ];
    let mut folders = named.map(std::path::PathBuf::from).into_iter().chain(usual.map(std::path::PathBuf::from));
    folders.find(|folder| !spell_dictionaries(folder).is_empty())
}

/// The languages a dictionary folder has (its `.bdic` files' names), sorted. (Not links that
/// lead nowhere: a Flatpak has one for each language there is, and the files only of those
/// that the system installs languages for.)
pub fn spell_dictionaries(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".bdic")).map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// Spelling languages as QtWebEngine needs them: the dictionary's own name.
/// It looks dictionaries up by file name, and distributions write "en_US"
/// where people write "en-US". Ones with no dictionary
/// are left out, as they'd do nothing.
pub fn resolve_spell_languages(wanted: &[String], available: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for lang in wanted {
        let lang = lang.trim();
        let found = [lang.to_owned(), lang.replace('-', "_"), lang.replace('_', "-")].into_iter().find(|n| available.contains(n));
        if let Some(n) = found {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// One language as pages are asked for it ("de", "en-US", "zh-Hant-TW"), from what a
/// person or the system writes ("en_US.UTF-8", "EN-us"). None if it isn't one.
fn language_tag(written: &str) -> Option<String> {
    let name = written.trim().split(['.', '@']).next().unwrap_or("").replace('_', "-");
    let parts: Vec<&str> = name.split('-').collect();
    let language = parts[0];
    if !(2..=3).contains(&language.len()) || !language.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if parts[1..].iter().any(|p| p.is_empty() || p.len() > 8 || !p.chars().all(|c| c.is_ascii_alphanumeric())) {
        return None;
    }
    let mut out = language.to_ascii_lowercase();
    for part in &parts[1..] {
        out.push('-');
        match part.len() {
            // A region ("US"), a script ("Hant"), anything else as it is.
            2 => out.push_str(&part.to_ascii_uppercase()),
            4 if part.chars().all(|c| c.is_ascii_alphabetic()) => {
                out.push_str(&part[..1].to_ascii_uppercase());
                out.push_str(&part[1..].to_ascii_lowercase());
            }
            _ => out.push_str(&part.to_ascii_lowercase()),
        }
    }
    Some(out)
}

/// The languages chosen in Settings ("web.languages": "de, en-US, en"), most wanted
/// first. What isn't a language is left out, and so is one that's there twice.
pub fn chosen_languages(chosen: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in chosen.split([',', ';', ' ', '\n', '\t']).filter_map(language_tag) {
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// The languages to ask pages for when none are chosen, as Chrome makes them up from
/// the system's: each language as it's spoken there and on its own, then English, which
/// most pages have. `language` is the `LANGUAGE` variable ("de:en", for people who want
/// more than one), `locale` the system's ("de_DE.UTF-8").
pub fn languages_from_system(language: Option<&str>, locale: &str) -> Vec<String> {
    let wanted = languages_set_in_system(language, locale);
    let mut out: Vec<String> = Vec::new();
    let mut add = |tag: String| {
        if !out.contains(&tag) {
            out.push(tag);
        }
    };
    for tag in wanted {
        let alone = tag.split('-').next().unwrap_or("").to_owned();
        add(tag);
        // (English alone comes last, after the English of the United States: "en-GB, en-US, en".)
        if alone != "en" {
            add(alone);
        }
    }
    add("en-US".into());
    add("en".into());
    out
}

/// Those languages as they are set, with nothing added.
fn languages_set_in_system(language: Option<&str>, locale: &str) -> Vec<String> {
    let mut set: Vec<String> = language.unwrap_or("").split(':').filter_map(language_tag).collect();
    if set.is_empty() {
        set.extend(language_tag(locale));
    }
    set
}

/// What the system says of its languages: `LANGUAGE`, and the locale of its texts.
fn system_language_variables() -> (Option<String>, String) {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let locale = var("LC_ALL").or_else(|| var("LC_MESSAGES")).or_else(|| var("LANG")).unwrap_or_default();
    (var("LANGUAGE"), locale)
}

/// The system's languages (see `languages_from_system`).
pub fn system_languages() -> Vec<String> {
    let (language, locale) = system_language_variables();
    languages_from_system(language.as_deref(), &locale)
}

/// The spelling dictionaries to use, as they are named, for the setting
/// "web.spellcheckLanguages": the languages in it, where "system" (its default) is those that
/// the system is set to.
pub fn spell_languages(chosen: &[String], available: &[String]) -> Vec<String> {
    let (language, locale) = system_language_variables();
    let system = || spell_languages_from_system(language.as_deref(), &locale, available);
    let wanted: Vec<String> = chosen.iter().flat_map(|language| if language == "system" { system() } else { vec![language.clone()] }).collect();
    resolve_spell_languages(&wanted, available)
}

/// The dictionaries for the languages that the system is set to, one for each: that of its
/// region, else of the region where most speak it ("en_DK": en_US), else any. None where there
/// is none, and not another language's: all that is typed would be marked.
fn spell_languages_from_system(language: Option<&str>, locale: &str, available: &[String]) -> Vec<String> {
    /// Where that is not the region of the language's own name (as "de_DE").
    const REGIONS: [(&str, &str); 26] = [
        ("ar", "EG"),
        ("be", "BY"),
        ("bn", "BD"),
        ("ca", "ES"),
        ("cs", "CZ"),
        ("cy", "GB"),
        ("da", "DK"),
        ("el", "GR"),
        ("en", "US"),
        ("et", "EE"),
        ("fa", "IR"),
        ("gd", "GB"),
        ("gl", "ES"),
        ("he", "IL"),
        ("hi", "IN"),
        ("ko", "KR"),
        ("nb", "NO"),
        ("nn", "NO"),
        ("no", "NO"),
        ("pt", "BR"),
        ("sl", "SI"),
        ("sq", "AL"),
        ("sr", "RS"),
        ("sv", "SE"),
        ("uk", "UA"),
        ("vi", "VN"),
    ];
    let mut out: Vec<String> = Vec::new();
    for tag in languages_set_in_system(language, locale) {
        let alone = tag.split('-').next().unwrap_or("").to_owned();
        let region = REGIONS.iter().find(|(of, _)| *of == alone).map_or(alone.to_ascii_uppercase(), |(_, region)| (*region).to_owned());
        // ("no" is what Bokmål's dictionary is not called.)
        let name = if alone == "no" { "nb".to_owned() } else { alone };
        let known = resolve_spell_languages(&[tag, format!("{name}-{region}"), name.clone()], available).into_iter().next();
        let any = || available.iter().find(|a| a.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with(['_', '-']))).cloned();
        if let Some(found) = known.or_else(any).filter(|found| !out.contains(found)) {
            out.push(found);
        }
    }
    out
}

/// The languages pages are asked for: those chosen, or the system's.
pub fn page_languages(chosen: &str) -> Vec<String> {
    let own = chosen_languages(chosen);
    if own.is_empty() {
        system_languages()
    } else {
        own
    }
}

/// The `Accept-Language` header for these languages, written as Chrome writes it: the
/// first as it is, each after it a tenth less wanted ("de-DE,de;q=0.9,en-US;q=0.8,en;q=0.7").
/// QtWebEngine sends none unless it's given one, and a request without it reads as a
/// program's, not a browser's: sites behind a bot check then never let Kite in.
pub fn accept_language_header(languages: &[String]) -> String {
    languages
        .iter()
        .enumerate()
        .map(|(i, tag)| if i == 0 { tag.clone() } else { format!("{tag};q=0.{}", 10usize.saturating_sub(i).max(1)) })
        .collect::<Vec<_>>()
        .join(",")
}

/// A current Firefox's user agent on this kind of computer, for kweb, which runs
/// Firefox's JavaScript engine and so is most like Firefox to a site's checks (Servo's own,
/// "Servo/0.9.0 Firefox/153.0", named a browser no check knows and a Firefox that did not
/// exist yet). The version is that of the Firefox released last by `today` (days since
/// 1970): 162 since 19 December 2026, and one more every four weeks after, the cadence Firefox
/// keeps; an old Kite names an older Firefox, never one that does not exist yet. (Also for the sites
/// that only work for known browsers, in either engine.)
pub fn firefox_user_agent_for(today_days: i64) -> String {
    let version = firefox_version_for(today_days);
    let system = if cfg!(target_os = "windows") {
        "Windows NT 10.0; Win64; x64".to_owned()
    } else if cfg!(target_os = "macos") {
        "Macintosh; Intel Mac OS X 10.15".to_owned()
    } else {
        format!("X11; Linux {}", std::env::consts::ARCH)
    };
    format!("Mozilla/5.0 ({system}; rv:{version}.0) Gecko/20100101 Firefox/{version}.0")
}

fn firefox_version_for(today_days: i64) -> i64 {
    // 2026-12-19, by when Firefox 162 was out (and what kweb's requests are like, see
    // `headers_as_firefox_sends_them` in servo-net).
    const ANCHOR_DAYS: i64 = 20_806;
    162 + (today_days - ANCHOR_DAYS).max(0) / 28
}

/// The Chrome of a day, as `devicesizes.js` reckons it too: 140 came on 2 September 2025.
fn chrome_version_for(today_days: i64) -> i64 {
    const ANCHOR_DAYS: i64 = 20_333;
    140 + (today_days - ANCHOR_DAYS).max(0) / 28
}

/// Days since 1970.
fn today() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_secs() / 86_400) as i64).unwrap_or(0)
}

/// [`firefox_user_agent_for`] today.
pub fn firefox_user_agent_now() -> String {
    firefox_user_agent_for(today())
}

/// A site's user agent (Site Settings) meaning Kite's own, naming
/// "QtWebEngine/x.y" (which Kite's default leaves out, so it reads like Chrome). Some sites
/// refuse anything that claims to be Chrome but isn't, like invent.kde.org.
pub const QTWEBENGINE_USER_AGENT: &str = "kite:qtwebengine";

/// The user agent choice meaning kweb's engine by its own name, Servo's ("… Servo/0.9.0
/// Firefox/…"), in place of the Firefox identity. QtWebEngine takes it for Kite's own.
pub const SERVO_USER_AGENT: &str = "kite:servo";

/// Common browsers' user agents, offered for a site (name, user agent). What a choice keeps
/// is the text here: "{firefox}" and "{chrome}" stand for the version of the day it is used
/// ([`current_user_agent`]).
pub const USER_AGENT_PRESETS: &[(&str, &str)] = &[
    ("Firefox on Linux", "Mozilla/5.0 (X11; Linux x86_64; rv:{firefox}.0) Gecko/20100101 Firefox/{firefox}.0"),
    ("Firefox on Windows", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:{firefox}.0) Gecko/20100101 Firefox/{firefox}.0"),
    ("Firefox on macOS", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:{firefox}.0) Gecko/20100101 Firefox/{firefox}.0"),
    ("Chrome on Linux", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{chrome}.0.0.0 Safari/537.36"),
    ("Chrome on Windows", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{chrome}.0.0.0 Safari/537.36"),
    (
        "Edge on Windows",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{chrome}.0.0.0 Safari/537.36 Edg/{chrome}.0.0.0",
    ),
    ("Safari on macOS", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"),
    ("Chrome on Android", "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{chrome}.0.0.0 Mobile Safari/537.36"),
    (
        "Safari on iPhone",
        "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1",
    ),
];

/// A choice as it is kept today: until 1.1.17 the choices offered had the versions of the
/// day they were written, Firefox 140 and Chrome 142, for good.
pub fn kept_user_agent(chosen: &str) -> String {
    let as_then = |preset: &str| preset.replace("{firefox}", "140").replace("{chrome}", "142");
    USER_AGENT_PRESETS.iter().find(|(_, preset)| preset.contains('{') && as_then(preset) == chosen).map_or(chosen, |(_, preset)| preset).to_owned()
}

/// A chosen user agent as it is sent: with today's versions in one of the [`USER_AGENT_PRESETS`].
pub fn current_user_agent(chosen: &str) -> String {
    let days = today();
    kept_user_agent(chosen.trim()).replace("{firefox}", &firefox_version_for(days).to_string()).replace("{chrome}", &chrome_version_for(days).to_string())
}

/// What a site's chosen user agent stands for in QtWebEngine, given its own: nothing
/// (Kite's own) for kweb's Servo choice.
pub fn resolve_user_agent(chosen: &str, qtwebengine: &str) -> String {
    match chosen {
        QTWEBENGINE_USER_AGENT => qtwebengine.to_owned(),
        SERVO_USER_AGENT => String::new(),
        _ => current_user_agent(chosen),
    }
}

/// What a user agent choice stands for in kweb: Kite's own (the first choice, "", and
/// "Kite, naming QtWebEngine", which is QtWebEngine's) is kweb's Firefox identity; the
/// Servo choice, Servo's own (`servo`); any other, itself.
pub fn resolve_kweb_user_agent(chosen: &str, servo: &str) -> String {
    match chosen.trim() {
        "" | QTWEBENGINE_USER_AGENT => firefox_user_agent_now(),
        SERVO_USER_AGENT => servo.to_owned(),
        other => current_user_agent(other),
    }
}

/// Is this one of YouTube's hosts, its players for other sites (`youtube-nocookie.com`)
/// among them? YouTube refuses a browser that says it is another and isn't quite: as Firefox
/// kweb got no subtitles there, and signed-out visitors' videos ended after some 45 seconds,
/// in QtWebEngine too, when its name left "QtWebEngine" out. One that goes by a name of its
/// own it takes as it is. (Not `accounts.youtube.com`, a step
/// of Google's sign-in, which should see the browser the steps before it saw.)
pub fn is_youtube(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    host != "accounts.youtube.com"
        && ["youtube.com", "youtube-nocookie.com", "youtu.be"]
            .iter()
            .any(|site| host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
}

/// Is this host one of google.com's?
pub fn is_google(host: &str) -> bool {
    host.strip_suffix("google.com").is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// Is this where Google signs people in? It refuses browsers it doesn't know.
pub fn is_google_sign_in(url: &str) -> bool {
    url.starts_with("https://") && host_of(url) == "accounts.google.com"
}

/// This process's own folder for temporary files: a fresh, randomly named one
/// (mode 0700) in the user's runtime directory, or the temp directory without
/// one. A predictable name in a shared /tmp could be made in advance by another
/// user, who would then see or swap what Kite puts there.
static TEMP_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn runtime_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir)
}

/// A folder in the computer's memory, for what must leave no trace on a disk. The one for
/// shared memory first: there is room for more than in the runtime directory, which the
/// whole session needs. None where there is none.
pub fn memory_dir() -> Option<std::path::PathBuf> {
    let places = [std::path::PathBuf::from("/dev/shm"), runtime_dir(), std::env::temp_dir()];
    places.into_iter().find(|place| is_in_memory(place))
}

/// Whether what is written there stays in memory, and can be written at all.
fn is_in_memory(folder: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return false };
    // SAFETY: a name that ends in a zero, and a struct of plain numbers that the system fills in.
    let (told, about, open) = unsafe {
        let mut about: libc::statfs = std::mem::zeroed();
        let told = libc::statfs(name.as_ptr(), &mut about);
        (told, about, libc::access(name.as_ptr(), libc::W_OK | libc::X_OK))
    };
    told == 0 && open == 0 && about.f_type == libc::TMPFS_MAGIC
}

fn temp_dir_once(once: &'static std::sync::OnceLock<std::path::PathBuf>, base: std::path::PathBuf) -> std::io::Result<&'static std::path::Path> {
    if let Some(d) = once.get() {
        return Ok(d);
    }
    // (Said so here: by itself it is as open as the user's other new folders, 0755 mostly.)
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    let made = tempfile::Builder::new().prefix("kite-").permissions(mode).tempdir_in(base)?.keep();
    Ok(once.get_or_init(|| made))
}

pub fn private_temp_dir() -> std::io::Result<&'static std::path::Path> {
    temp_dir_once(&TEMP_DIR, runtime_dir())
}

/// Another such folder, for files that the desktop is to open: at a place that is the same
/// outside a Flatpak's sandbox, whose runtime directory is its own but for the part with
/// its name.
static DESKTOP_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn desktop_temp_dir() -> std::io::Result<&'static std::path::Path> {
    let base = runtime_dir();
    let base = match std::env::var_os("FLATPAK_ID") {
        Some(id) if std::path::Path::new("/.flatpak-info").exists() => base.join("app").join(id),
        _ => base,
    };
    temp_dir_once(&DESKTOP_DIR, base)
}

/// Remove this process's temporary folders (on quitting).
pub fn remove_private_temp_dir() {
    for d in [&TEMP_DIR, &DESKTOP_DIR].into_iter().filter_map(|d| d.get()) {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[cfg(test)]
mod temp_dir_tests {
    #[test]
    fn they_are_this_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let (own, desktops) = (super::private_temp_dir().unwrap(), super::desktop_temp_dir().unwrap());
        assert_ne!(own, desktops);
        for dir in [own, desktops] {
            assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700, "{dir:?}");
        }
    }
}

#[cfg(test)]
mod display_url_tests {
    use super::display_url;
    #[test]
    fn leaves_out_what_says_nothing() {
        assert_eq!(display_url("https://www.youtube.com/"), "www.youtube.com");
        assert_eq!(display_url("https://www.youtube.com/watch?v=abc"), "www.youtube.com/watch?v=abc");
        assert_eq!(display_url("https://kde.org/news/"), "kde.org/news/");
        assert_eq!(display_url("http://kde.org/"), "http://kde.org");
        assert_eq!(display_url("file:///home/me/a.html"), "file:///home/me/a.html");
    }
}

#[cfg(test)]
mod youtube_tests {
    #[test]
    fn googles_hosts_by_their_ends() {
        for host in ["google.com", "accounts.google.com", "mail.google.com"] {
            assert!(super::is_google(host), "{host}");
        }
        for host in ["", "notgoogle.com", "google.com.example", "google.example", "youtube.com"] {
            assert!(!super::is_google(host), "{host}");
        }
    }

    #[test]
    fn its_hosts_and_players() {
        for host in ["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "www.youtube-nocookie.com", "youtu.be"] {
            assert!(super::is_youtube(host), "{host}");
        }
        for host in ["", "accounts.youtube.com", "accounts.google.com", "notyoutube.com", "youtube.com.example.org", "googlevideo.com"] {
            assert!(!super::is_youtube(host), "{host}");
        }
    }
}

#[cfg(test)]
mod firefox_user_agent_tests {
    #[test]
    fn a_firefox_that_exists_on_the_day() {
        let ua = super::firefox_user_agent_for(20_806);
        assert!(ua.contains("; rv:162.0) Gecko/20100101 Firefox/162.0"), "{ua}");
        assert!(ua.starts_with("Mozilla/5.0 ("), "{ua}");
        // One more every four weeks, none before the anchor's.
        assert!(super::firefox_user_agent_for(20_806 + 27).contains("Firefox/162.0"));
        assert!(super::firefox_user_agent_for(20_806 + 28).contains("Firefox/163.0"));
        assert!(super::firefox_user_agent_for(20_000).contains("Firefox/162.0"));
        #[cfg(target_os = "linux")]
        assert!(ua.contains(&format!("(X11; Linux {}; rv:", std::env::consts::ARCH)), "{ua}");
    }
}

#[cfg(test)]
mod google_tests {
    #[test]
    fn a_chosen_browser_is_the_one_of_today() {
        let old = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
        let kept = super::kept_user_agent(old);
        assert_eq!(kept, super::USER_AGENT_PRESETS[0].1);
        let now = super::current_user_agent(old);
        assert_eq!(now, super::current_user_agent(&kept));
        assert!(!now.contains('{') && !now.contains("/140.0"), "{now}");
        // (One the user typed stays as it is, whatever its version.)
        for own in ["Test/1.0", "Mozilla/5.0 (X11; Linux x86_64; rv:115.0) Gecko/20100101 Firefox/115.0", ""] {
            assert_eq!((super::kept_user_agent(own).as_str(), super::current_user_agent(own).as_str()), (own, own));
        }
        assert_eq!((super::chrome_version_for(20_333), super::chrome_version_for(20_333 + 28)), (140, 141));
        for (name, preset) in super::USER_AGENT_PRESETS {
            assert!(!super::resolve_kweb_user_agent(preset, "Servo").contains('{'), "{name}");
        }
    }

    #[test]
    fn only_google_s_own_sign_in() {
        assert!(super::is_google_sign_in("https://accounts.google.com/signin?x=1"));
        for other in [
            "http://accounts.google.com/",
            "https://accounts.google.com.evil.org/",
            "https://evil.org/accounts.google.com/",
            "https://mail.google.com/",
            "https://evil.org/?https://accounts.google.com/",
        ] {
            assert!(!super::is_google_sign_in(other), "{other}");
        }
    }
}

#[cfg(test)]
mod spell_tests {
    use super::*;

    #[test]
    fn languages_find_their_dictionaries_whatever_the_dash() {
        let available = vec!["de_DE".to_owned(), "en_US".to_owned(), "pt-BR".to_owned()];
        let wanted = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(resolve_spell_languages(&wanted(&["en-US"]), &available), ["en_US"], "Kite's default finds openSUSE's en_US.bdic");
        assert_eq!(resolve_spell_languages(&wanted(&["pt_BR", "de_DE", "en-US", "en_US"]), &available), ["pt-BR", "de_DE", "en_US"]);
        assert!(resolve_spell_languages(&wanted(&["fr-FR"]), &available).is_empty(), "none without a dictionary");
    }

    #[test]
    fn the_systems_languages_unless_others_were_chosen() {
        let available: Vec<String> = ["de_AT", "de_DE", "en_GB", "en_US", "fr", "nb_NO", "pt_PT", "sr_RS"].map(str::to_owned).into();
        let system = |language: Option<&str>, locale: &str| spell_languages_from_system(language, locale, &available);
        assert_eq!(system(None, "de_DE.UTF-8"), ["de_DE"], "and no English, which was not asked for");
        assert_eq!(system(None, "de_AT.UTF-8"), ["de_AT"]);
        assert_eq!(system(None, "de_LU.UTF-8"), ["de_DE"]);
        assert_eq!(system(None, "en_DK.UTF-8"), ["en_US"]);
        assert_eq!(system(Some("de:en_GB:de_DE"), "en_US.UTF-8"), ["de_DE", "en_GB"], "all that are set, each dictionary once");
        assert_eq!(system(None, "fr_CH.UTF-8"), ["fr"]);
        assert_eq!(system(None, "pt_BR.UTF-8"), ["pt_PT"]);
        assert_eq!(system(None, "no_NO.UTF-8"), ["nb_NO"]);
        assert_eq!(system(None, "sr_RS@latin"), ["sr_RS"]);
        assert!(system(None, "fi_FI.UTF-8").is_empty(), "none, not another language's");
        assert!(system(None, "C.UTF-8").is_empty());
        // Chosen ones are as they are, none included.
        assert_eq!(spell_languages(&["en-GB".to_owned()], &available), ["en_GB"]);
        assert!(spell_languages(&[], &available).is_empty());
        let (language, locale) = system_language_variables();
        assert_eq!(spell_languages(&["system".to_owned()], &available), system(language.as_deref(), &locale));
    }

    #[test]
    fn a_folder_lists_its_dictionaries() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["en_US.bdic", "de_DE.bdic", "README", "en_US.aff"] {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        std::os::unix::fs::symlink("../share/locale/fr/fr_FR.bdic", dir.path().join("fr_FR.bdic")).unwrap();
        std::os::unix::fs::symlink("de_DE.bdic", dir.path().join("de_AT.bdic")).unwrap();
        assert_eq!(spell_dictionaries(dir.path()), ["de_AT", "de_DE", "en_US"]);
        assert!(spell_dictionaries(&dir.path().join("missing")).is_empty());
    }
}

#[cfg(test)]
mod language_tests {
    use super::*;

    #[test]
    fn the_systems_languages_are_asked_for_as_chrome_does() {
        assert_eq!(languages_from_system(None, "en_US.UTF-8"), ["en-US", "en"]);
        assert_eq!(languages_from_system(None, "de_DE.UTF-8"), ["de-DE", "de", "en-US", "en"]);
        assert_eq!(languages_from_system(None, "en_GB.UTF-8"), ["en-GB", "en-US", "en"]);
        assert_eq!(languages_from_system(None, "sr_RS@latin"), ["sr-RS", "sr", "en-US", "en"]);
        assert_eq!(languages_from_system(Some("de:fr_CH"), "en_US.UTF-8"), ["de", "fr-CH", "fr", "en-US", "en"], "LANGUAGE comes first");
        for none in ["", "C", "POSIX", "C.UTF-8"] {
            assert_eq!(languages_from_system(None, none), ["en-US", "en"], "{none:?}");
            assert_eq!(languages_from_system(Some(none), none), ["en-US", "en"], "{none:?}");
        }
    }

    #[test]
    fn chosen_languages_are_taken_as_written_but_only_languages() {
        assert_eq!(chosen_languages("de, en-US, en"), ["de", "en-US", "en"]);
        assert_eq!(chosen_languages(" DE_de;en-us  zh-hant-tw,de-DE "), ["de-DE", "en-US", "zh-Hant-TW"], "however they're written, each once");
        assert_eq!(chosen_languages("es-419"), ["es-419"]);
        assert!(chosen_languages("").is_empty());
        assert!(
            chosen_languages("english, x, de\r\nX-Evil: 1, q=0.5, *").iter().eq(["de"].iter()),
            "{:?}",
            chosen_languages("english, x, de\r\nX-Evil: 1, q=0.5, *")
        );
    }

    #[test]
    fn the_header_is_written_as_chrome_writes_it() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(accept_language_header(&list(&["en-US", "en"])), "en-US,en;q=0.9");
        assert_eq!(accept_language_header(&list(&["de-DE", "de", "en-US", "en"])), "de-DE,de;q=0.9,en-US;q=0.8,en;q=0.7");
        let many: Vec<String> = (0..12).map(|i| format!("l{}", (b'a' + i) as char)).collect();
        assert!(accept_language_header(&many).ends_with("li;q=0.2,lj;q=0.1,lk;q=0.1,ll;q=0.1"), "never less than a tenth");
        assert_eq!(accept_language_header(&[]), "");
    }
}

#[cfg(test)]
mod count_files_tests {
    use super::count_files;

    #[test]
    fn counts_files_in_subfolders_without_following_links() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("sub/deeper")).unwrap();
        for f in ["a", "sub/b", "sub/deeper/.hidden"] {
            std::fs::write(dir.path().join(f), "x").unwrap();
        }
        assert_eq!(count_files(dir.path(), 100), 3);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("c"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        assert_eq!(count_files(dir.path(), 100), 4, "the link itself, not what's behind it");
        assert_eq!(count_files(&dir.path().join("missing"), 100), 0);
    }

    #[test]
    fn counting_files_stops_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..20 {
            std::fs::write(dir.path().join(i.to_string()), "x").unwrap();
        }
        assert_eq!(count_files(dir.path(), 20), 20);
        assert_eq!(count_files(dir.path(), 5), 6);
    }
}

#[cfg(test)]
mod download_name_tests {
    use super::download_file_name;

    #[test]
    fn a_downloads_name_is_a_name_and_can_be_seen() {
        for (given, kept) in [
            ("report.pdf", "report.pdf"),
            ("What? A \"report\": final.pdf", "What? A \"report\": final.pdf"),
            ("../../.bashrc", "bashrc"),
            ("/etc/passwd", "passwd"),
            ("a\\b\\c.txt", "c.txt"),
            (".hidden", "hidden"),
            (" .. .config", "config"),
            ("evil\u{202e}fdp.exe", "evilfdp.exe"),
            ("two\nlines\t.txt", "twolines.txt"),
            ("zero\u{200b}width.txt", "zerowidth.txt"),
            ("", "download"),
            ("...", "download"),
            ("dir/", "download"),
            ("-rf", "-rf"),
        ] {
            assert_eq!(download_file_name(given), kept, "{given:?}");
        }
        let long = format!("{}.tar.gz", "ä".repeat(300));
        let name = download_file_name(&long);
        assert!(name.len() <= 200 && name.ends_with(".gz") && name.starts_with('ä'), "{name}");
    }
}

#[cfg(test)]
mod origin_tests {
    use super::origin_of;

    #[test]
    fn an_origin_as_the_page_has_it() {
        assert_eq!(origin_of("https://kde.org/a/b?c#d"), "https://kde.org");
        assert_eq!(origin_of("https://KDE.org:443/"), "https://kde.org");
        assert_eq!(origin_of("http://localhost:8080/x"), "http://localhost:8080");
        assert_eq!(origin_of("https://user:pw@kde.org:8443/"), "https://kde.org:8443");
        assert_eq!(origin_of("https://bücher.example/"), "https://xn--bcher-kva.example");
        for none in ["", "kite:start", "file:///etc/passwd", "about:blank", "javascript:0", "blob:https://kde.org/x"] {
            assert_eq!(origin_of(none), "", "{none}");
        }
    }
}

#[cfg(test)]
mod write_tests {
    use super::{private_dir, write_atomic, write_private};

    #[test]
    fn atomic_writes_replace_safely() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let leftovers = |d: &std::path::Path| std::fs::read_dir(d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        // A new file, and its content.
        let file = dir.path().join("sub/settings.json");
        write_atomic(&file, b"one").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        assert_eq!(leftovers(file.parent().unwrap()), 0);

        // The permissions of the file replaced are kept.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!((std::fs::read(&file).unwrap(), mode(&file)), (b"two".to_vec(), 0o640));

        // A private file is 0600, even over one others could read.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&file, b"secret").unwrap();
        assert_eq!(mode(&file), 0o600);

        // A link at the place is replaced, not written through.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, b"untouched").unwrap();
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        write_private(&link, b"new").unwrap();
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"untouched");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_file());
        assert_eq!(std::fs::read(&link).unwrap(), b"new");

        // A failure (a folder where the file would go) leaves no new file behind.
        let taken = dir.path().join("taken");
        std::fs::create_dir(&taken).unwrap();
        std::fs::write(taken.join("inside"), b"x").unwrap();
        assert!(write_atomic(&taken, b"data").is_err());
        assert!(taken.join("inside").exists());
        assert_eq!(leftovers(dir.path()), 0);
    }

    #[test]
    fn private_dirs_are_made_and_mended() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let new = dir.path().join("a/b/profile");
        private_dir(&new).unwrap();
        assert_eq!(mode(&new), 0o700);
        let open = dir.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(&open).unwrap();
        assert_eq!(mode(&open), 0o700);
        // (A file in the way is an error, not a folder.)
        let file = dir.path().join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(private_dir(&file).is_err());
    }
}
