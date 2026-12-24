//! [`crate::Mode::Watch`]: what the sandbox would refuse is done, and said once, on the
//! standard error or in the file `KWEB_SANDBOX_LOG` names: "sandbox: read /etc/passwd".
//!
//! The filter stops at each such call with a signal (SIGSYS). Its handler does what was asked
//! in the caller's place, by the one instruction the filter lets through ([`does_from`]).

use std::io;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::OnceLock;

use libc::c_long;

use crate::Rules;

static RULES: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
/// Those with files that can be written.
static OWN: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
/// Where it is said.
static SAYS: AtomicI32 = AtomicI32::new(2);

/// Allowed by the filter, but looked at here: which files, and that nobody holds off the signal.
#[cfg(target_arch = "x86_64")]
pub(crate) const LOOKED_AT: &[c_long] = &[libc::SYS_openat, libc::SYS_open, libc::SYS_rt_sigprocmask];
#[cfg(not(target_arch = "x86_64"))]
pub(crate) const LOOKED_AT: &[c_long] = &[];

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".text",
    ".globl kweb_sandbox_do",
    ".hidden kweb_sandbox_do",
    "kweb_sandbox_do:",
    "mov rax, rdi",
    "mov r11, rsi",
    "mov rdi, [r11]",
    "mov rsi, [r11 + 8]",
    "mov rdx, [r11 + 16]",
    "mov r10, [r11 + 24]",
    "mov r8, [r11 + 32]",
    "mov r9, [r11 + 40]",
    "syscall",
    ".globl kweb_sandbox_done",
    ".hidden kweb_sandbox_done",
    "kweb_sandbox_done:",
    "ret",
);
#[cfg(target_arch = "x86_64")]
extern "C" {
    fn kweb_sandbox_do(number: c_long, arguments: *const [i64; 6]) -> i64;
    fn kweb_sandbox_done();
}

/// Where the calls the filter lets through come from.
pub(crate) fn does_from() -> u64 {
    #[cfg(target_arch = "x86_64")]
    return kweb_sandbox_done as *const () as u64;
    #[cfg(not(target_arch = "x86_64"))]
    return 0;
}

#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn begin(_: &Rules) -> io::Result<()> {
    Err(io::Error::other("the sandbox can be watched on x86-64 only"))
}

#[cfg(target_arch = "x86_64")]
pub(crate) fn begin(rules: &Rules) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let named = |paths: &[std::path::PathBuf]| -> Vec<Vec<u8>> {
        paths.iter().filter_map(|path| std::fs::canonicalize(path).ok()).map(|path| path.as_os_str().as_bytes().to_vec()).collect()
    };
    let _ = OWN.set(named(&rules.own));
    // (As the kernel names them, which is how they are compared.)
    let _ = RULES.set([&rules.read, &rules.own, &rules.list, &rules.devices].into_iter().flat_map(|paths| named(paths)).collect());
    if let Some(log) = std::env::var_os("KWEB_SANDBOX_LOG") {
        let log = std::fs::OpenOptions::new().append(true).create(true).open(log)?;
        SAYS.store(std::os::fd::IntoRawFd::into_raw_fd(log), Ordering::Relaxed);
    }
    // SAFETY: all of it zero is a valid value: no flags, nothing held off.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = stopped as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER | libc::SA_ONSTACK | libc::SA_RESTART;
    // SAFETY: a handler of the kind the flags say, which does only what a handler may.
    if unsafe { libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
extern "C" fn stopped(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    // SAFETY: the kernel's own, for the length of this call, on this thread's stack.
    let context = unsafe { &mut *context.cast::<libc::ucontext_t>() };
    let register = |r: libc::c_int| context.uc_mcontext.gregs[r as usize];
    let number = register(libc::REG_RAX) as c_long;
    let arguments =
        [register(libc::REG_RDI), register(libc::REG_RSI), register(libc::REG_RDX), register(libc::REG_R10), register(libc::REG_R8), register(libc::REG_R9)];
    let result = if number == libc::SYS_rt_sigprocmask {
        // SAFETY: what the caller asked with, as the kernel would take it.
        unsafe { hold_off(context, &arguments) }
    } else {
        // SAFETY: exactly what the caller asked for.
        let result = unsafe { kweb_sandbox_do(number, &arguments) };
        look(number, &arguments, result);
        result
    };
    context.uc_mcontext.gregs[libc::REG_RAX as usize] = result;
}

/// `sigprocmask`, done to what is put back when the handler ends; without this signal, which
/// would end the process if it came while it is held off.
///
/// # Safety
/// The addresses in `arguments` are valid as those of the system call have to be.
#[cfg(target_arch = "x86_64")]
unsafe fn hold_off(context: &mut libc::ucontext_t, arguments: &[i64; 6]) -> i64 {
    let mask = std::ptr::from_mut(&mut context.uc_sigmask).cast::<u64>();
    let [how, set, old, ..] = *arguments;
    // SAFETY: the first eight bytes of the mask are what the kernel puts back; the other two as
    // the caller has promised.
    unsafe {
        let before = *mask;
        if set != 0 {
            let given = *(set as *const u64) & !(1 << (libc::SIGSYS - 1));
            *mask = match how as libc::c_int {
                libc::SIG_BLOCK => before | given,
                libc::SIG_UNBLOCK => before & !given,
                libc::SIG_SETMASK => given,
                _ => return -i64::from(libc::EINVAL),
            };
        }
        if old != 0 {
            *(old as *mut u64) = before;
        }
    }
    0
}

#[cfg(target_arch = "x86_64")]
fn look(number: c_long, arguments: &[i64; 6], result: i64) {
    let mut line = Line::new();
    line.text(b"sandbox: ");
    if number == libc::SYS_openat || number == libc::SYS_open {
        // (What is not there would not be with a sandbox either.)
        if result < 0 {
            return;
        }
        let flags = arguments[if number == libc::SYS_open { 1 } else { 2 }] as i32;
        let writes = flags & libc::O_ACCMODE != libc::O_RDONLY;
        let mut name = [0; 512];
        let Some(path) = name_of(result, &mut name) else { return };
        let inside = |rule: &Vec<u8>| path.starts_with(rule) && (path.len() == rule.len() || path[rule.len()] == b'/' || rule.ends_with(b"/"));
        let device = path.starts_with(b"/dev/");
        // (Not a file with a name: a pipe, memory.)
        let own = OWN.get().is_some_and(|own| own.iter().any(inside));
        if !path.starts_with(b"/") || own || (!writes || device) && RULES.get().is_some_and(|rules| rules.iter().any(inside)) {
            return;
        }
        line.text(if writes { b"write " } else { b"read " });
        line.text(path);
    } else {
        line.text(b"call ");
        line.text(name_of_call(number).as_bytes());
        for argument in &arguments[..3] {
            line.text(b" ");
            line.number(*argument as u64);
        }
        if let Some(at) = path_argument(number) {
            line.text(b" ");
            // SAFETY: the call took it for a string that ends with a zero; it was that, or the call
            // failed with "bad address".
            if result != -i64::from(libc::EFAULT) && arguments[at] != 0 {
                line.text(unsafe { std::ffi::CStr::from_ptr(arguments[at] as *const libc::c_char) }.to_bytes());
            }
        }
        if number == libc::SYS_connect && arguments[1] != 0 {
            // SAFETY: an address as long as is said, which the call has read.
            let address = unsafe { std::slice::from_raw_parts(arguments[1] as *const u8, (arguments[2] as usize).min(110)) };
            line.text(b" ");
            line.text(address);
        }
    }
    line.say();
}

/// The name of a file that is open.
#[cfg(target_arch = "x86_64")]
fn name_of(fd: i64, name: &mut [u8; 512]) -> Option<&[u8]> {
    let mut link = Line::new();
    link.text(b"/proc/self/fd/");
    link.number(fd as u64);
    link.text(b"\0");
    let arguments = [libc::AT_FDCWD.into(), link.bytes.as_ptr() as i64, name.as_mut_ptr() as i64, name.len() as i64, 0, 0];
    // SAFETY: a string that ends with a zero, and memory of the length that is said.
    let length = unsafe { kweb_sandbox_do(libc::SYS_readlinkat, &arguments) };
    name.get(..usize::try_from(length).ok()?)
}

#[cfg(target_arch = "x86_64")]
fn path_argument(number: c_long) -> Option<usize> {
    Some(match number {
        libc::SYS_mkdir | libc::SYS_unlink | libc::SYS_rmdir | libc::SYS_rename | libc::SYS_chmod | libc::SYS_creat | libc::SYS_execve | libc::SYS_truncate => {
            0
        }
        libc::SYS_chdir | libc::SYS_symlink | libc::SYS_link => 0,
        libc::SYS_mkdirat | libc::SYS_unlinkat | libc::SYS_renameat | libc::SYS_renameat2 | libc::SYS_fchmodat | libc::SYS_utimensat | libc::SYS_openat2 => 1,
        _ => return None,
    })
}

/// The names of those that are likely; the others go by their numbers.
#[cfg(target_arch = "x86_64")]
fn name_of_call(number: c_long) -> &'static str {
    macro_rules! names {
        ($($name:ident)*) => { match number { $(n if n == libc::$name => &stringify!($name)[4..],)* _ => "?" } };
    }
    names!(SYS_socket SYS_connect SYS_bind SYS_listen SYS_accept SYS_accept4 SYS_sendto SYS_mkdir SYS_unlink SYS_rmdir SYS_rename SYS_chmod SYS_creat SYS_execve
        SYS_truncate SYS_chdir SYS_mkdirat SYS_unlinkat SYS_renameat SYS_renameat2 SYS_fchmodat SYS_utimensat SYS_openat2 SYS_clone SYS_fork SYS_vfork SYS_kill
        SYS_tkill SYS_tgkill SYS_prctl SYS_ioctl SYS_prlimit64 SYS_setrlimit SYS_getrlimit SYS_sched_setscheduler SYS_sched_setparam SYS_sched_setaffinity
        SYS_sched_setattr SYS_sched_getattr SYS_setpriority SYS_getpriority SYS_ioprio_set SYS_wait4 SYS_waitid SYS_ptrace SYS_process_vm_readv SYS_inotify_init1 SYS_inotify_add_watch
        SYS_inotify_rm_watch SYS_shmget SYS_shmat SYS_shmctl SYS_shmdt SYS_semget SYS_signalfd4 SYS_socketpair SYS_memfd_secret SYS_symlink SYS_link SYS_fchmod SYS_splice SYS_tee SYS_capget
        SYS_getxattr SYS_lgetxattr SYS_fgetxattr SYS_setsid SYS_alarm SYS_setitimer SYS_timer_create SYS_timer_settime SYS_timer_delete SYS_rt_sigpending SYS_rt_sigsuspend SYS_pause SYS_kcmp
        SYS_fanotify_init SYS_seccomp SYS_landlock_create_ruleset SYS_mseal SYS_readahead SYS_sync_file_range SYS_name_to_handle_at SYS_pidfd_open)
}

/// One line, put together without any memory of the heap.
#[cfg(target_arch = "x86_64")]
struct Line {
    bytes: [u8; 640],
    length: usize,
}

#[cfg(target_arch = "x86_64")]
impl Line {
    fn new() -> Self {
        Self { bytes: [0; 640], length: 0 }
    }

    fn text(&mut self, text: &[u8]) {
        for byte in text {
            if self.length < self.bytes.len() - 1 {
                // (A socket's address has bytes that are no text.)
                self.bytes[self.length] = if *byte == 0 && text.len() > 1 { b'.' } else { *byte };
                self.length += 1;
            }
        }
    }

    fn number(&mut self, mut number: u64) {
        let mut digits = [0; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (number % 10) as u8;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        self.text(&digits[at..]);
    }

    /// Says it, if it has not been said yet. (Addresses in memory make more of one: only the
    /// first 256 are remembered.)
    fn say(&mut self) {
        static SAID: [AtomicU64; 256] = [const { AtomicU64::new(0) }; 256];
        let hash = self.bytes[..self.length].iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)) | 1;
        for place in &SAID {
            match place.compare_exchange(0, hash, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(said) if said == hash => return,
                Err(_) => {}
            }
        }
        self.bytes[self.length] = b'\n';
        let arguments = [SAYS.load(Ordering::Relaxed).into(), self.bytes.as_ptr() as i64, self.length as i64 + 1, 0, 0, 0];
        // SAFETY: memory of the length that is said.
        unsafe { kweb_sandbox_do(libc::SYS_write, &arguments) };
    }
}
