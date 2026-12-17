//! The figures behind the performance part of kweb's developer tools
//! (qml/KwebDevPerformance.qml): the processor time of one of Kite's threads (a tab's
//! script thread, whose id the page's tools script reports), and Kite's own processor
//! time and memory. kweb runs every page in Kite's process, so a tab's share is its
//! script thread's.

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

/// As JSON: `thread` (that thread's processor time in ms, or null where `thread` is no
/// thread of Kite's), `kite` (Kite's in all), `rssKb` (Kite's memory in use), `cores`,
/// `at` (a monotonic clock in ms, to divide by).
pub fn stats(thread: i32) -> serde_json::Value {
    let thread_ms =
        (thread > 0).then(|| std::fs::read_to_string(format!("/proc/self/task/{thread}/stat")).ok()).flatten().and_then(|text| cpu_ms_of_stat(&text));
    let kite_ms = std::fs::read_to_string("/proc/self/stat").ok().and_then(|text| cpu_ms_of_stat(&text));
    let rss_kb = std::fs::read_to_string("/proc/self/status").ok().and_then(|text| {
        text.lines().find_map(|line| line.strip_prefix("VmRSS:")).and_then(|value| value.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()))
    });
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: writes the clock into `now`, a `timespec` of this frame.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    serde_json::json!({
        "thread": thread_ms,
        "kite": kite_ms,
        "rssKb": rss_kb,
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
    fn its_own_thread_counts_and_a_stranger_does_not() {
        // SAFETY: asks this thread's id; nothing else.
        let own = unsafe { libc::gettid() };
        let s = stats(own);
        assert!(s["thread"].as_f64().is_some());
        assert!(s["kite"].as_f64().unwrap() >= s["thread"].as_f64().unwrap());
        assert!(s["rssKb"].as_u64().unwrap() > 0);
        assert!(stats(1)["thread"].is_null());
    }
}
