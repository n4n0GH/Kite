//! The log file and crash handling (kite_core::crashlog has the files).
//!
//! * Log lines go to stderr as before and to the profile's `kite.log`; lines
//!   logged before the profile is known are kept until it is.
//! * A Rust panic writes `crash.txt` with a backtrace.
//! * A native crash (SIGSEGV, SIGABRT, … in Kite's own process, so Qt or
//!   QtWebEngine's browser side too) writes what it can from the signal
//!   handler: only async-signal-safe calls there. The signal then goes on to
//!   whoever handled it before (in the end the system's core dump).
//! * At the next start that becomes `last-crash.txt` (with the system's view
//!   of a native crash from coredumpctl, where there is one), shown in a dialog.

use kite_core::crashlog::{self, LogFile};
use std::ffi::CString;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Page and extension console lines per second written to the file; more are counted.
const CONSOLE_LINES_PER_SECOND: u32 = 50;
/// Lines kept from before the profile is known.
const EARLY_LINES: usize = 500;

static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
/// `crash.txt`, ready for the signal handler (no allocating there).
static CRASH_PATH: OnceLock<CString> = OnceLock::new();
/// In a process for a site's pages (kweb): where a crash is written instead, for Kite's own
/// process to add to its `crash.txt`. (-1: this is Kite's own.)
static REPORT_FD: AtomicI32 = AtomicI32::new(-1);
/// The last run left a report not yet shown.
static NEW_REPORT: AtomicBool = AtomicBool::new(false);
/// A `--private` Kite: every address in the log is scrambled.
static PRIVATE: AtomicBool = AtomicBool::new(false);
/// A private window was opened in this run: from then on every address in the log,
/// and in a crash report, is scrambled too. What the engines log (kweb runs all views
/// in one process, and most of what it logs can't be told to be of one window) names
/// pages of private windows as well as others, so all lines are, to the end of the run.
static PRIVATE_SEEN: AtomicBool = AtomicBool::new(false);

/// A private window opened (QML, and kweb for a private view: see `scrambling`).
pub fn note_private_window() {
    if !PRIVATE_SEEN.swap(true, Relaxed) {
        log::warn!("a private window opened: addresses in this log are scrambled from here on");
    }
}

/// Whether addresses in what is logged now are scrambled.
fn scrambling() -> bool {
    #[cfg(feature = "kweb")]
    if kweb::private_view_opened() {
        return true;
    }
    PRIVATE.load(Relaxed) || PRIVATE_SEEN.load(Relaxed)
}

struct Sink {
    file: Option<LogFile>,
    early: Vec<String>,
    window: Instant,
    console_lines: u32,
    dropped: u32,
}

struct Logger {
    inner: env_logger::Logger,
    sink: Mutex<Sink>,
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        self.inner.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if !self.inner.matches(record) {
            return;
        }
        let message = record.args().to_string();
        let message = if scrambling() { crashlog::scramble_urls(&message) } else { message };
        self.inner.log(
            &log::Record::builder()
                .args(format_args!("{message}"))
                .level(record.level())
                .target(record.target())
                .module_path(record.module_path())
                .file(record.file())
                .line(record.line())
                .build(),
        );
        let line =
            format!("{} {:<5} {}: {message}", kite_core::util::local_time_fmt(std::time::SystemTime::now(), false, true), record.level(), record.target());
        let mut sink = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        if record.target().starts_with("console::") {
            if sink.window.elapsed().as_secs() >= 1 {
                if sink.dropped > 0 {
                    let note = format!("({} page console lines left out)", sink.dropped);
                    sink.write(&note);
                }
                sink.window = Instant::now();
                sink.console_lines = 0;
                sink.dropped = 0;
            }
            sink.console_lines += 1;
            if sink.console_lines > CONSOLE_LINES_PER_SECOND {
                sink.dropped += 1;
                return;
            }
        }
        sink.write(&line);
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

impl Sink {
    fn write(&mut self, line: &str) {
        match &mut self.file {
            Some(f) => f.write_line(line),
            None if self.early.len() < EARLY_LINES => self.early.push(line.to_owned()),
            None => {}
        }
    }
}

static LOGGER: OnceLock<&'static Logger> = OnceLock::new();

/// Logging to stderr from the start (RUST_LOG, as before); the file follows
/// once `start` knows the profile.
pub fn init_logging() {
    let inner = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,console::page=error")).build();
    let filter = inner.filter();
    let logger: &'static Logger =
        Box::leak(Box::new(Logger { inner, sink: Mutex::new(Sink { file: None, early: Vec::new(), window: Instant::now(), console_lines: 0, dropped: 0 }) }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(filter);
        let _ = LOGGER.set(logger);
    }
}

/// The profile is known: open its log (turning a crash of the last run into its
/// report) and catch crashes from here on.
pub fn start(profile: &str, private: bool) {
    PRIVATE.store(private, Relaxed);
    let Ok(dir) = crashlog::dir(profile, private) else { return };
    let opened = match LogFile::open(&dir) {
        Ok(o) => o,
        Err(e) => {
            log::warn!("no log file in {}: {e}", dir.display());
            return;
        }
    };
    if let Some(logger) = LOGGER.get() {
        let mut sink = logger.sink.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = opened.log;
        file.write_line(&format!(
            "Kite {} with {}, started {}",
            env!("CARGO_PKG_VERSION"),
            crate::ffi::engine_version(),
            kite_core::util::local_time(std::time::SystemTime::now())
        ));
        for line in sink.early.drain(..) {
            file.write_line(&line);
        }
        sink.file = Some(file);
    }
    let _ = CRASH_PATH.set(CString::new(dir.join(crashlog::CRASH).into_os_string().into_encoded_bytes()).unwrap_or_default());
    NEW_REPORT.store(opened.new_report, Relaxed);
    if opened.new_report {
        add_system_view(&dir);
    }
    let _ = DIR.set(dir);
    #[cfg(feature = "kweb")]
    kweb::page_process::on_report(add_page_report);
    install_panic_hook();
    install_signal_handlers();
}

/// The beginning of a process for a site's pages, which has no profile to write to.
#[cfg(feature = "kweb")]
pub fn start_in_page_process(report: std::os::fd::RawFd) {
    REPORT_FD.store(report, Relaxed);
    install_panic_hook();
    install_signal_handlers();
}

/// What such a process wrote of a crash.
#[cfg(feature = "kweb")]
fn add_page_report(text: String) {
    let Some(dir) = DIR.get() else { return };
    let text = if scrambling() { crashlog::scramble_urls(&text) } else { text };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(crashlog::CRASH)) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// For a native crash, what systemd-coredump made of it (a backtrace with
/// names, where the core was kept), in the background: it can take a moment.
fn add_system_view(dir: &std::path::Path) {
    let Some(report) = crashlog::report(dir) else { return };
    let Some(pid) = crashlog::crashed_pid(&report).filter(|_| crashlog::is_native(&report)) else { return };
    let dir = dir.to_owned();
    std::thread::spawn(move || {
        let out = std::process::Command::new("coredumpctl")
            .args(["info", "--no-pager", &pid.to_string()])
            .env("SYSTEMD_COLORS", "0")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        let text = match out {
            Ok(o) if o.status.success() && !o.stdout.is_empty() => {
                let t = String::from_utf8_lossy(&o.stdout);
                t.lines().take(400).collect::<Vec<_>>().join("\n")
            }
            Ok(_) => "No core dump of it was found.".to_owned(),
            Err(_) => "coredumpctl isn't available on this system.".to_owned(),
        };
        // (It has the command line: an address a private Kite was started with is
        // scrambled here as it is in that Kite's log.)
        let text = if scrambling() { crashlog::scramble_urls(&text) } else { text };
        let _ = crashlog::append_to_report(&dir, &format!("coredumpctl info {pid}"), &text);
    });
}

/// Whether the last run's crash report is new (to show it once).
pub fn take_new_report() -> bool {
    NEW_REPORT.swap(false, Relaxed)
}

pub fn report() -> Option<String> {
    DIR.get().and_then(|d| crashlog::report(d))
}

pub fn dir() -> Option<&'static std::path::Path> {
    DIR.get().map(|d| d.as_path())
}

/// Kite closed normally: a panic it survived (one of its threads) stays reported, saying so.
pub fn clean_exit() {
    let Some(path) = DIR.get().map(|d| d.join(crashlog::CRASH)) else { return };
    if path.exists() {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&path) {
            // (The file's time is the crash's in the report, not that of closing.)
            let when = f.metadata().and_then(|m| m.modified());
            let _ = f.write_all(b"\n(Kite went on running after this and was closed normally.)\n");
            if let Ok(when) = when {
                let _ = f.set_modified(when);
            }
        }
    }
}

// ---- Rust panics ---------------------------------------------------------------

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message =
            info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let page_process = REPORT_FD.load(Relaxed);
        if DIR.get().is_some() || page_process >= 0 {
            let thread = std::thread::current();
            // (The `backtrace` crate's, not std's: naming the frames reads the program's
            // debug information and keeps it for the next time, a quarter of a gigabyte
            // and more in a build that has any, and std's cannot be told to let go of it.
            // Kite goes on after a panic of a page's thread, so it is let go of below.)
            let text = format!(
                "Kite {} panicked{}\nthread: {}\nat: {}\npid: {}\nmessage: {message}\n\nBacktrace:\n{:?}\n",
                env!("CARGO_PKG_VERSION"),
                if page_process >= 0 { " (a process for pages)" } else { "" },
                thread.name().unwrap_or("unnamed"),
                info.location().map(|l| l.to_string()).unwrap_or_default(),
                std::process::id(),
                backtrace::Backtrace::new()
            );
            backtrace::clear_symbol_cache();
            // (A panic's message may name a page, as may what follows it in the report.)
            let text = if scrambling() { crashlog::scramble_urls(&text) } else { text };
            // SAFETY: only hands free memory back to the system.
            unsafe { libc::malloc_trim(0) };
            // (Appended: a panic across the C++ boundary aborts, and the signal adds to it.)
            if page_process >= 0 {
                write_fd(page_process, text.as_bytes());
                write_addresses(page_process);
            } else if let Some(mut f) = DIR.get().and_then(|dir| std::fs::OpenOptions::new().create(true).append(true).open(dir.join(crashlog::CRASH)).ok()) {
                let _ = f.write_all(text.as_bytes());
                write_addresses(std::os::fd::AsRawFd::as_raw_fd(&f));
            }
        }
        // A thread of kweb that runs pages: their tabs say that they crashed, and can be
        // reloaded. (Unheard of, such a tab stood still without a word: Reddit's, on a
        // video upload, 2026-12-10.)
        #[cfg(feature = "kweb")]
        kweb::report_panic(&format!("{message} ({})", info.location().map(|l| l.to_string()).unwrap_or_default()));
        previous(info);
    }));
}

/// The calling thread's frames as places in the files they are from (`kite(+0x…)`), as in
/// a native crash's report. A released Kite has no names for its own functions, and the
/// backtrace above this is a column of `<unknown>` there; a build that has them can
/// name these places (YouTube's crashed tab, 2026-12-19, could not be traced).
fn write_addresses(file: libc::c_int) {
    let mut frames = [std::ptr::null_mut(); 128];
    write_fd(file, b"\nAddresses:\n");
    // SAFETY: fills `frames`, at most its length, and writes the `n` frames filled to the
    // open file.
    unsafe {
        let n = backtrace(frames.as_mut_ptr(), frames.len() as libc::c_int);
        backtrace_symbols_fd(frames.as_ptr(), n, file);
    }
}

// ---- native crashes --------------------------------------------------------------

const SIGNALS: [(libc::c_int, &str); 5] =
    [(libc::SIGSEGV, "SIGSEGV"), (libc::SIGBUS, "SIGBUS"), (libc::SIGILL, "SIGILL"), (libc::SIGFPE, "SIGFPE"), (libc::SIGABRT, "SIGABRT")];
/// What handled each signal before Kite (std's stack overflow check, the default…).
static mut PREVIOUS: [Option<libc::sigaction>; 32] = [None; 32];
static IN_HANDLER: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Whether this thread is in the handler from before Kite's, called by Kite's. That
    /// one may hand the signal on to the handler from before *it*, and where Kite's has
    /// taken first place again that is Kite's: the two would call each other until the
    /// stack is used up (SpiderMonkey's handler for WebAssembly traps did, with kweb).
    static IN_PREVIOUS_HANDLER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

extern "C" {
    // glibc's <execinfo.h>.
    fn backtrace(buffer: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
    fn backtrace_symbols_fd(buffer: *const *mut libc::c_void, size: libc::c_int, fd: libc::c_int);
}

/// Install the handlers, or again if something replaced them since (QtWebEngine
/// starting Chromium): they then pass the signal on to that.
pub fn install_signal_handlers() {
    if CRASH_PATH.get().is_none() && REPORT_FD.load(Relaxed) < 0 {
        return;
    }
    static ALT_STACK: std::sync::Once = std::sync::Once::new();
    // SAFETY: the stack given to `sigaltstack` is leaked, so it stays for the process; the
    // first `backtrace` fills a local array of the length it is told.
    ALT_STACK.call_once(|| unsafe {
        // A stack of its own, for a crash from running out of stack.
        let size = 64 * 1024;
        let stack = libc::stack_t { ss_sp: Box::leak(vec![0u8; size].into_boxed_slice()).as_mut_ptr().cast(), ss_flags: 0, ss_size: size };
        libc::sigaltstack(&stack, std::ptr::null_mut());
        // backtrace() loads libgcc on first use, which allocates: not in a crash.
        let mut frames = [std::ptr::null_mut(); 4];
        backtrace(frames.as_mut_ptr(), 4);
    });
    for (sig, name) in SIGNALS {
        // SAFETY: `sigaction` with zeroed structures (plain numbers and a mask, for which
        // zeroes are a value) and a handler of the C signature SA_SIGINFO calls; PREVIOUS
        // is written only here, on the thread that sets the handlers up, before they can
        // read it for this signal.
        unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            libc::sigaction(sig, std::ptr::null(), &mut current);
            if current.sa_sigaction == on_signal as *const () as usize {
                continue;
            }
            if (*std::ptr::addr_of!(PREVIOUS))[sig as usize].is_some() {
                log::info!("{name} handler replaced since Kite's; Kite's goes first again");
            }
            (*std::ptr::addr_of_mut!(PREVIOUS))[sig as usize] = Some(current);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(sig, &action, std::ptr::null_mut());
        }
    }
}

fn write_fd(fd: libc::c_int, bytes: &[u8]) {
    // SAFETY: `bytes` holds `bytes.len()` bytes; `write` is async-signal-safe.
    unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
}

fn write_number(fd: libc::c_int, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    write_fd(fd, &buf[i..]);
}

/// Where the thread that got a signal goes on when the handler returns (0 if not known).
fn resumes_at(context: *mut libc::c_void) -> usize {
    if context.is_null() {
        return 0;
    }
    // SAFETY: not null, and the kernel's `ucontext_t` for the signal being handled.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        (*(context as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize
    }
    // SAFETY: not null, and the kernel's `ucontext_t` for the signal being handled.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        (*(context as *const libc::ucontext_t)).uc_mcontext.pc as usize
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    0
}

extern "C" fn on_signal(sig: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    // Only async-signal-safe calls from here: open, write, lseek, ftruncate, unlink,
    // close, sigaction, raise (and backtrace, loaded beforehand).
    // Called back by the handler Kite's has called: that one is through, and Kite's
    // goes on below where it called it.
    if IN_PREVIOUS_HANDLER.with(|flag| flag.get()) {
        return;
    }
    // The report, written before anything else is asked (the handler from before may
    // not come back): its file, and how long that was before.
    let mut report: Option<(libc::c_int, libc::off_t)> = None;
    if !IN_HANDLER.swap(true, Relaxed) {
        let page_process = REPORT_FD.load(Relaxed);
        let fd = match CRASH_PATH.get() {
            _ if page_process >= 0 => page_process,
            // SAFETY: a NUL-terminated path made before any signal (`CRASH_PATH`).
            Some(path) => unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC, 0o600) },
            None => -1,
        };
        if fd >= 0 {
            // SAFETY: the descriptor just opened.
            let before = unsafe { libc::lseek(fd, 0, libc::SEEK_END) }.max(0);
            let name = SIGNALS.iter().find(|(s, _)| *s == sig).map(|(_, n)| *n).unwrap_or("?");
            write_fd(fd, concat!("Kite ", env!("CARGO_PKG_VERSION"), " crashed").as_bytes());
            if page_process >= 0 {
                write_fd(fd, b" (a process for pages)");
            }
            write_fd(fd, b"\nsignal: ");
            write_number(fd, sig as u64);
            write_fd(fd, b" (");
            write_fd(fd, name.as_bytes());
            write_fd(fd, b")\npid: ");
            // SAFETY: asks this process's id; async-signal-safe.
            write_number(fd, unsafe { libc::getpid() } as u64);
            write_fd(fd, b"\nthread: ");
            // SAFETY: asks this thread's id; async-signal-safe.
            write_number(fd, unsafe { libc::gettid() } as u64);
            write_fd(fd, b"\n\nBacktrace (addresses; coredumpctl's below names them, if the system kept the core):\n");
            let mut frames = [std::ptr::null_mut(); 64];
            // SAFETY: fills `frames`, at most its length; libgcc was loaded beforehand
            // (`install_signal_handlers`), so nothing is allocated here.
            let n = unsafe { backtrace(frames.as_mut_ptr(), frames.len() as libc::c_int) };
            // SAFETY: the `n` frames just filled, written to the open report.
            unsafe { backtrace_symbols_fd(frames.as_ptr(), n, fd) };
            report = Some((fd, before));
        }
    }
    // On to the handler from before (std's stack overflow check, Chromium's, the
    // JavaScript engine's…).
    let at = resumes_at(context);
    // SAFETY: the handler from before was saved by `sigaction` with its flags, so it has the
    // C signature those flags say (`SA_SIGINFO` or not), and is called with what the kernel
    // gave this one; then only async-signal-safe calls on the report's descriptor and path.
    unsafe {
        if let Some(previous) = (*std::ptr::addr_of!(PREVIOUS))[sig as usize] {
            let h = previous.sa_sigaction;
            if h != libc::SIG_DFL && h != libc::SIG_IGN && h != on_signal as *const () as usize {
                IN_PREVIOUS_HANDLER.with(|flag| flag.set(true));
                if previous.sa_flags & libc::SA_SIGINFO != 0 {
                    let f: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) = std::mem::transmute(h);
                    f(sig, info, context);
                } else {
                    let f: extern "C" fn(libc::c_int) = std::mem::transmute(h);
                    f(sig);
                }
                IN_PREVIOUS_HANDLER.with(|flag| flag.set(false));
            }
        }
        // That handler took care of it if the thread is to go on somewhere else than
        // where the signal came: no crash, then, but a fault that was meant to be
        // caught. kweb's JavaScript engine runs WebAssembly so: what a page's module
        // must not do (reach `unreachable`, divide by zero, read outside its memory) is
        // left to the processor to refuse, and the engine's handler turns that into the
        // exception the page gets. Kite 1.0.0 to 1.0.3 ended here all the same, with a
        // crash report, whenever a page's WebAssembly trapped. The report written above
        // is taken back, and the next fault is looked at anew.
        if at != 0 && resumes_at(context) != at {
            if let Some((fd, before)) = report {
                libc::ftruncate(fd, before);
                let page_process = REPORT_FD.load(Relaxed) >= 0;
                if !page_process {
                    libc::close(fd);
                }
                if before == 0 && !page_process {
                    if let Some(path) = CRASH_PATH.get() {
                        libc::unlink(path.as_ptr());
                    }
                }
                IN_HANDLER.store(false, Relaxed);
            }
            return;
        }
        // A crash: on to the system's handling, so the process ends with a core dump.
        // (Raised now, it's delivered once this returns.)
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}
