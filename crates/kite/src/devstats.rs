//! The figures behind the performance part of kweb's developer tools
//! (qml/KwebDevPerformance.qml): the processor time of a tab's script thread, whose id the
//! page's tools script reports, and the processor time and memory of Kite in all: its own
//! process and those its pages run in (one for each site; or none, and the script thread is
//! one of Kite's own).

/// Processor time in milliseconds from the 14th and 15th fields (user and system time,
/// in clock ticks) of a `stat` file of /proc. The name in the 2nd field may hold spaces
/// and brackets: the fields are counted from the last `)`.
fn cpu_ms_of_stat(text: &str) -> Option<f64> {
    let rest = &text[text.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // (After the name: state is field 3, so utime, field 14, is the 12th here.)
    let user: f64 = fields.get(11)?.parse().ok()?;
    let system: f64 = fields.get(12)?.parse().ok()?;
    // SAFETY: asks a number of the system; nothing else.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    (ticks > 0.0).then(|| (user + system) * 1000.0 / ticks)
}

/// The first number of a line of a `status` file of /proc, in KB.
fn kb_of_status(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).and_then(|value| value.split_whitespace().next()?.parse().ok())
}

fn read(path: String) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The memory a process has to itself or shares with Kite's, without the program and the
/// libraries, which all of them have in common: counted with each they would count many times.
fn own_kb(process: u32) -> Option<u64> {
    let status = read(format!("/proc/{process}/status"))?;
    Some(kb_of_status(&status, "RssAnon")? + kb_of_status(&status, "RssShmem")?)
}

/// The processes kweb's pages run in, if they have their own.
fn page_processes() -> Vec<u32> {
    #[cfg(feature = "kweb")]
    return kweb::page_process::in_system();
    #[cfg(not(feature = "kweb"))]
    Vec::new()
}

/// As JSON: `thread` (that thread's processor time in ms, or null where `thread` is no
/// thread of Kite's or of a process its pages run in), `kite` (all of theirs), `rssKb` (their
/// memory in use), `siteKb` (that of the page process the thread is in, or null where it is in
/// Kite's), `processes` (how many of those there are), `cores`, `at` (a monotonic clock in ms,
/// to divide by).
pub fn stats(thread: i32) -> serde_json::Value {
    let of_thread = |process: &str| (thread > 0).then(|| read(format!("/proc/{process}/task/{thread}/stat"))).flatten().and_then(|text| cpu_ms_of_stat(&text));
    let of_all = |process: &str| read(format!("/proc/{process}/stat")).and_then(|text| cpu_ms_of_stat(&text));
    let pages = page_processes();
    let mut thread_ms = of_thread("self");
    let mut kite_ms = of_all("self");
    let mut rss_kb = read("/proc/self/status".into()).and_then(|text| kb_of_status(&text, "VmRSS"));
    let mut site_kb = None;
    for page in &pages {
        let (name, memory) = (page.to_string(), own_kb(*page));
        if let (Some(all), Some(more)) = (&mut kite_ms, of_all(&name)) {
            *all += more;
        }
        if let (Some(all), Some(more)) = (&mut rss_kb, memory) {
            *all += more;
        }
        if thread_ms.is_none() {
            thread_ms = of_thread(&name);
            site_kb = thread_ms.and(memory);
        }
    }
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: writes the clock into `now`, a `timespec` of this frame.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    serde_json::json!({
        "thread": thread_ms,
        "kite": kite_ms,
        "rssKb": rss_kb,
        "siteKb": site_kb,
        "processes": pages.len(),
        "cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        "at": now.tv_sec as f64 * 1000.0 + now.tv_nsec as f64 / 1e6,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stat_line_with_an_awkward_name() {
        // SAFETY: asks a number of the system; nothing else.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let line = "1234 (Script#1 (x) y) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20 0 1 0";
        assert_eq!(cpu_ms_of_stat(line), Some(300.0 * 1000.0 / ticks));
    }

    #[test]
    fn reads_a_status_file() {
        let text = "Name:\tkite-page\nVmRSS:\t  123456 kB\nRssAnon:\t   70000 kB\nRssShmem:\t    5000 kB\n";
        assert_eq!(kb_of_status(text, "VmRSS"), Some(123_456));
        assert_eq!(kb_of_status(text, "RssShmem"), Some(5000));
        assert_eq!(kb_of_status(text, "Rss"), None);
        assert!(own_kb(std::process::id()).unwrap() > 0);
    }

    #[test]
    fn its_own_thread_counts_and_a_stranger_does_not() {
        // SAFETY: asks this thread's id; nothing else.
        let own = unsafe { libc::gettid() };
        let s = stats(own);
        assert!(s["thread"].as_f64().is_some());
        assert!(s["kite"].as_f64().unwrap() >= s["thread"].as_f64().unwrap());
        assert!(s["rssKb"].as_u64().unwrap() > 0);
        assert!(s["siteKb"].is_null());
        assert_eq!(s["processes"], 0);
        assert!(stats(1)["thread"].is_null());
    }
}
