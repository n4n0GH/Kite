//! seccomp (<https://docs.kernel.org/userspace-api/seccomp_filter.html>): which system calls
//! there are. A program in the kernel's small language is asked at each; what is not in its
//! lists is refused with "not permitted".

use std::io;

use libc::{c_long, sock_filter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// "Not permitted" (EPERM).
    Refused,
    /// Done all the same, and said ([`crate::watch`]).
    Watched,
}

/// Those that are harmless whatever they are asked with: they are about this process, its
/// memory, its threads and the files it has open. (Which files it can open is Landlock's.)
#[rustfmt::skip]
pub(crate) const ALLOWED: &[c_long] = &[
    // What is open.
    libc::SYS_read, libc::SYS_write, libc::SYS_readv, libc::SYS_writev, libc::SYS_pread64, libc::SYS_pwrite64,
    libc::SYS_preadv, libc::SYS_pwritev, libc::SYS_preadv2, libc::SYS_pwritev2, libc::SYS_lseek, libc::SYS_close, libc::SYS_close_range, libc::SYS_dup,
    libc::SYS_dup3, libc::SYS_fstat, libc::SYS_fstatfs, libc::SYS_ftruncate, libc::SYS_fallocate,
    libc::SYS_fadvise64, libc::SYS_flock, libc::SYS_fsync, libc::SYS_fdatasync, libc::SYS_getdents64, libc::SYS_sendfile, libc::SYS_copy_file_range,
    // What can be opened, and what is known of files that can't.
    libc::SYS_newfstatat, libc::SYS_statx, libc::SYS_faccessat, libc::SYS_faccessat2,
    libc::SYS_readlinkat, libc::SYS_statfs, libc::SYS_getcwd,
    // Waiting for it.
    libc::SYS_ppoll, libc::SYS_pselect6, libc::SYS_epoll_create1, libc::SYS_epoll_ctl, libc::SYS_epoll_pwait, libc::SYS_epoll_pwait2,
    libc::SYS_eventfd2, libc::SYS_timerfd_create, libc::SYS_timerfd_settime, libc::SYS_timerfd_gettime, libc::SYS_pipe2,
    // Sockets that are open already: Kite's process gave them.
    libc::SYS_sendmsg, libc::SYS_recvmsg, libc::SYS_sendmmsg, libc::SYS_recvmmsg, libc::SYS_recvfrom, libc::SYS_shutdown,
    libc::SYS_getsockname, libc::SYS_getpeername, libc::SYS_getsockopt, libc::SYS_setsockopt,
    // Memory.
    libc::SYS_brk, libc::SYS_mmap, libc::SYS_munmap, libc::SYS_mremap, libc::SYS_mprotect, libc::SYS_madvise, libc::SYS_mincore,
    libc::SYS_msync, libc::SYS_mlock, libc::SYS_mlock2, libc::SYS_munlock, libc::SYS_memfd_create, libc::SYS_membarrier, libc::SYS_pkey_mprotect,
    libc::SYS_pkey_alloc, libc::SYS_pkey_free,
    // Threads.
    libc::SYS_futex, libc::SYS_futex_waitv, libc::SYS_set_robust_list, libc::SYS_get_robust_list, libc::SYS_rseq, libc::SYS_set_tid_address, libc::SYS_exit,
    libc::SYS_exit_group, libc::SYS_gettid, libc::SYS_sched_yield, libc::SYS_sched_getaffinity, libc::SYS_sched_getparam, libc::SYS_sched_getscheduler,
    libc::SYS_sched_get_priority_max, libc::SYS_sched_get_priority_min, libc::SYS_getcpu, libc::SYS_restart_syscall,
    // Signals within the process.
    libc::SYS_rt_sigaction, libc::SYS_rt_sigreturn, libc::SYS_rt_sigtimedwait, libc::SYS_sigaltstack,
    // The time.
    libc::SYS_clock_gettime, libc::SYS_clock_getres, libc::SYS_clock_nanosleep, libc::SYS_nanosleep, libc::SYS_gettimeofday, libc::SYS_times,
    // What the process is and has used.
    libc::SYS_getpid, libc::SYS_getppid, libc::SYS_getpgid, libc::SYS_getsid, libc::SYS_getuid, libc::SYS_geteuid, libc::SYS_getgid, libc::SYS_getegid, libc::SYS_getresuid,
    libc::SYS_getresgid, libc::SYS_getgroups, libc::SYS_getrusage, libc::SYS_getrandom, libc::SYS_uname, libc::SYS_sysinfo, libc::SYS_umask,
];

/// The older forms of some of them, which newer computers never had.
#[cfg(target_arch = "x86_64")]
#[rustfmt::skip]
pub(crate) const ALLOWED_TOO: &[c_long] = &[
    libc::SYS_stat, libc::SYS_lstat, libc::SYS_access, libc::SYS_readlink, libc::SYS_poll, libc::SYS_select, libc::SYS_epoll_create,
    libc::SYS_epoll_wait, libc::SYS_eventfd, libc::SYS_pipe, libc::SYS_dup2, libc::SYS_getdents, libc::SYS_arch_prctl, libc::SYS_time, libc::SYS_getpgrp,
];
#[cfg(not(target_arch = "x86_64"))]
pub(crate) const ALLOWED_TOO: &[c_long] = &[];

/// Those that programs are ready to do without, and which would only fill a log.
#[rustfmt::skip]
pub(crate) const REFUSED_QUIETLY: &[(c_long, i32)] = &[
    // (The C library then takes `clone`, whose flags can be looked at; this one's are in memory.)
    (libc::SYS_clone3, libc::ENOSYS),
    (libc::SYS_io_uring_setup, libc::ENOSYS),
    (libc::SYS_mbind, libc::EPERM), (libc::SYS_get_mempolicy, libc::EPERM), (libc::SYS_set_mempolicy, libc::EPERM),
    // (Mesa's, for its threads that may wait.)
    (libc::SYS_setpriority, libc::EPERM), (libc::SYS_sched_setscheduler, libc::EPERM), (libc::SYS_sched_setaffinity, libc::EPERM),
];

#[cfg(target_arch = "x86_64")]
const ARCHITECTURE: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const ARCHITECTURE: u32 = 0xc000_00b7;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("kweb-sandbox knows no system calls of this architecture");

const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
const EQUAL: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
const AT_LEAST: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
const AND: u16 = (libc::BPF_ALU | libc::BPF_AND | libc::BPF_K) as u16;
const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;

/// Where things are in what the kernel asks with (`seccomp_data`).
const NUMBER: u32 = 0;
const ARCH: u32 = 4;
const AT: u32 = 8;
const fn low(argument: u32) -> u32 {
    16 + 8 * argument
}
const fn high(argument: u32) -> u32 {
    low(argument) + 4
}

const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
const fn error(number: i32) -> u32 {
    libc::SECCOMP_RET_ERRNO | (number as u32 & libc::SECCOMP_RET_DATA)
}

const fn op(code: u16, k: u32) -> sock_filter {
    sock_filter { code, jt: 0, jf: 0, k }
}
/// Goes on with the next if it is so, and `otherwise` further if not.
const fn unless(code: u16, k: u32, otherwise: u8) -> sock_filter {
    sock_filter { code, jt: 0, jf: otherwise, k }
}

/// The program.
fn program(refused: Refused, writes: bool) -> Vec<sock_filter> {
    let watched = refused == Refused::Watched;
    let no = if watched { libc::SECCOMP_RET_TRAP } else { error(libc::EPERM) };
    let mut p = vec![op(LOAD, ARCH), sock_filter { code: EQUAL, jt: 1, jf: 0, k: ARCHITECTURE }, op(RETURN, libc::SECCOMP_RET_KILL_PROCESS)];
    if watched {
        // What `watch` does in place of the process.
        let at = crate::watch::does_from();
        p.extend([op(LOAD, AT), unless(EQUAL, at as u32, 3), op(LOAD, AT + 4), unless(EQUAL, (at >> 32) as u32, 1), op(RETURN, ALLOW)]);
    }
    p.push(op(LOAD, NUMBER));
    // (x86-64's other set of calls, with numbers of their own.)
    if cfg!(target_arch = "x86_64") {
        p.extend([unless(AT_LEAST, 0x4000_0000, 1), op(RETURN, error(libc::ENOSYS))]);
    }
    let trapped = if watched { crate::watch::LOOKED_AT } else { &[] };
    for call in trapped {
        p.extend([unless(EQUAL, *call as u32, 1), op(RETURN, libc::SECCOMP_RET_TRAP)]);
    }
    for call in ALLOWED.iter().chain(ALLOWED_TOO) {
        p.extend([unless(EQUAL, *call as u32, 1), op(RETURN, ALLOW)]);
    }
    if !watched {
        p.extend([unless(EQUAL, libc::SYS_rt_sigprocmask as u32, 1), op(RETURN, ALLOW)]);
    }
    for (call, number) in REFUSED_QUIETLY {
        p.extend([unless(EQUAL, *call as u32, 1), op(RETURN, error(*number))]);
    }
    // Those that depend on what they are asked with. Each ends with an answer.
    let mut only = |call: c_long, asks: &[sock_filter]| {
        p.push(unless(EQUAL, call as u32, asks.len() as u8));
        p.extend_from_slice(asks);
    };
    // Files: which, and what for, is Landlock's to say. Without it only to read.
    let to_write = (libc::O_ACCMODE | libc::O_CREAT | libc::O_TRUNC) as u32;
    let mut open = |call: c_long, flags: u32| {
        let reads = [op(LOAD, low(flags)), op(AND, to_write), unless(EQUAL, 0, 1), op(RETURN, ALLOW), op(RETURN, error(libc::EACCES))];
        let any = [op(RETURN, ALLOW)];
        only(call, if writes { &any } else { &reads });
    };
    open(libc::SYS_openat, 2);
    #[cfg(target_arch = "x86_64")]
    open(libc::SYS_open, 1);
    let change = [op(RETURN, if writes { ALLOW } else { error(libc::EACCES) })];
    only(libc::SYS_unlinkat, &change);
    only(libc::SYS_mkdirat, &change);
    #[cfg(target_arch = "x86_64")]
    for call in [libc::SYS_unlink, libc::SYS_mkdir, libc::SYS_rmdir] {
        only(call, &change);
    }
    // A thread, and no process: with all the flags that make it one.
    let thread = (libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SIGHAND) as u32;
    only(libc::SYS_clone, &[op(LOAD, low(0)), op(AND, thread), unless(EQUAL, thread, 1), op(RETURN, ALLOW), op(RETURN, no)]);
    // A signal to one of its own threads. (`abort`, and the engine's to stop a script.)
    // SAFETY: only asks for this process's number.
    let own = unsafe { libc::getpid() } as u32;
    only(libc::SYS_tgkill, &[op(LOAD, low(0)), unless(EQUAL, own, 1), op(RETURN, ALLOW), op(RETURN, no)]);
    // A pair of sockets, which are connected with each other and nothing else. (Not such as send
    // single letters: one of those can send to any socket that has a name.)
    let kind = !(libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK) as u32;
    only(
        libc::SYS_socketpair,
        &[
            op(LOAD, low(0)),
            unless(EQUAL, libc::AF_UNIX as u32, 5),
            op(LOAD, low(1)),
            op(AND, kind),
            sock_filter { code: EQUAL, jt: 1, jf: 0, k: libc::SOCK_STREAM as u32 },
            unless(EQUAL, libc::SOCK_SEQPACKET as u32, 1),
            op(RETURN, ALLOW),
            op(RETURN, no),
        ],
    );
    // What is open, and how. (Not to have the kernel send a signal to somebody about it.)
    let mut asks = vec![op(LOAD, low(1))];
    for what in [libc::F_SETOWN, F_SETOWN_EX, F_SETSIG] {
        asks.extend([unless(EQUAL, what as u32, 1), op(RETURN, no)]);
    }
    asks.push(op(RETURN, ALLOW));
    only(libc::SYS_fcntl, &asks);
    // To the one a socket is connected with, not to an address.
    only(libc::SYS_sendto, &[op(LOAD, low(4)), unless(EQUAL, 0, 3), op(LOAD, high(4)), unless(EQUAL, 0, 1), op(RETURN, ALLOW), op(RETURN, no)]);
    // What it may be: its limits to read, not to set.
    only(
        libc::SYS_prlimit64,
        &[
            op(LOAD, low(0)),
            unless(EQUAL, 0, 5),
            op(LOAD, low(2)),
            unless(EQUAL, 0, 3),
            op(LOAD, high(2)),
            unless(EQUAL, 0, 1),
            op(RETURN, ALLOW),
            op(RETURN, no),
        ],
    );
    // Its threads' names, and harmless questions.
    let mut asks = vec![op(LOAD, low(0))];
    for what in [libc::PR_SET_NAME, libc::PR_GET_NAME, libc::PR_CAPBSET_READ, libc::PR_GET_DUMPABLE, libc::PR_SET_TIMERSLACK, PR_SET_VMA] {
        asks.extend([unless(EQUAL, what as u32, 1), op(RETURN, ALLOW)]);
    }
    asks.push(op(RETURN, if watched { no } else { error(libc::EINVAL) }));
    only(libc::SYS_prctl, &asks);
    // Of what is open: how much there is to read, and whether to wait; the graphics card's
    // own (letter 'd', and NVIDIA's 'F'), where Landlock let it be opened.
    only(
        libc::SYS_ioctl,
        &[
            op(LOAD, low(1)),
            unless(EQUAL, libc::FIONREAD as u32, 1),
            op(RETURN, ALLOW),
            unless(EQUAL, libc::FIONBIO as u32, 1),
            op(RETURN, ALLOW),
            op(AND, 0xff00),
            unless(EQUAL, (b'd' as u32) << 8, 1),
            op(RETURN, ALLOW),
            unless(EQUAL, (b'F' as u32) << 8, 1),
            op(RETURN, ALLOW),
            op(RETURN, error(libc::ENOTTY)),
        ],
    );
    p.push(op(RETURN, no));
    p
}

const PR_SET_VMA: libc::c_int = 0x5356_4d41;
const F_SETSIG: libc::c_int = 10;
const F_SETOWN_EX: libc::c_int = 15;

pub(crate) fn forbid(refused: Refused, writes: bool) -> io::Result<()> {
    let program = program(refused, writes);
    let given = libc::sock_fprog { len: program.len() as u16, filter: program.as_ptr().cast_mut() };
    // SAFETY: `given` names `program` with its length, and both live until the call is over; the
    // kernel copies them. (With the flag it is for all threads, if there is more than one.)
    let done = unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, libc::SECCOMP_FILTER_FLAG_TSYNC, &given) };
    match done {
        0 => Ok(()),
        ..=-1 => Err(io::Error::last_os_error()),
        thread => Err(io::Error::other(format!("thread {thread} has another filter"))),
    }
}
