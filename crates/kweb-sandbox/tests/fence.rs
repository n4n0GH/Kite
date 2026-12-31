//! A process in the sandbox tries what a page that has taken over its process would, and what
//! the engine does all the time.

use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use kweb_sandbox::{enter, Mode, Rules};

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if let [_, inside, mode, folder, outside] = &arguments[..] {
        if inside == "inside" {
            return tries(mode, &PathBuf::from(folder), outside);
        }
    }
    let folder = std::env::temp_dir().join(format!("kweb-sandbox-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("read")).unwrap();
    std::fs::write(folder.join("read/font"), "a font").unwrap();
    std::fs::write(folder.join("secret"), "the user's").unwrap();
    std::fs::create_dir(folder.join("names")).unwrap();
    std::fs::create_dir(folder.join("own")).unwrap();
    std::fs::write(folder.join("names/mail"), "the user's").unwrap();
    std::os::unix::fs::symlink(folder.join("secret"), folder.join("read/way-out")).unwrap();
    let _listens = UnixListener::bind(folder.join("socket")).unwrap();
    let run = |mode: &str| {
        let me = std::env::current_exe().unwrap();
        let out = Command::new(me).arg0("fence").args(["inside", mode]).arg(&folder).arg(std::process::id().to_string()).output().unwrap();
        let (said, errors) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
        assert!(out.status.success(), "{mode}: {:?}\n{said}\n{errors}", out.status);
        (said, errors)
    };

    let (said, errors) = run("on");
    let landlock = !said.contains("files 0");
    let mut bad = Vec::new();
    for line in said.lines() {
        let Some((what, happened)) = line.split_once(": ") else { continue };
        // (Without Landlock, on an old kernel, files are not kept from it.)
        let want = match what.split_once(' ') {
            Some(("may", _)) => "done",
            Some(("file", _)) if landlock => "refused",
            Some(("not", _)) => "refused",
            _ => continue,
        };
        println!("{} {line}", if happened == want { "ok  " } else { "FAIL" });
        if happened != want {
            bad.push(line.to_owned());
        }
    }
    assert!(bad.is_empty() && said.contains("the end"), "{bad:?}\n{errors}");

    // Watched: all of it is done, and what the sandbox would refuse is said.
    let (said, errors) = run("watch");
    assert!(!said.lines().any(|line| line.ends_with(": refused") && !line.contains("ptrace")), "{said}\n{errors}");
    let font = folder.canonicalize().unwrap().join("read/font");
    assert!(!errors.contains(&format!("read {}", font.display())), "{errors}");
    for word in ["read ", "/secret", "write ", "call socket", "call connect", "call clone", "call kill"] {
        assert!(errors.contains(word), "{word:?} is not in {errors}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

fn say<T, E: std::fmt::Display>(what: &str, result: Result<T, E>) {
    println!("{what}: {}", if result.is_ok() { "done" } else { "refused" });
}

fn call(result: libc::c_long) -> std::io::Result<()> {
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn tries(mode: &str, folder: &std::path::Path, outside: &str) {
    let outside: libc::pid_t = outside.parse().unwrap();
    let mode = if mode == "watch" { Mode::Watch } else { Mode::On };
    let (mut one, mut other) = UnixStream::pair().unwrap();
    let rules = Rules {
        read: vec![folder.join("read"), "/proc/self".into(), "/not/there".into()],
        list: vec![folder.join("names")],
        own: vec![folder.join("own")],
        devices: vec!["/dev/null".into()],
    };
    let fence = enter(mode, &rules).unwrap();
    println!("files {}", fence.files);

    // What the engine does.
    say("may read what it is given", std::fs::read(folder.join("read/font")));
    say("may read of itself", std::fs::read("/proc/self/status"));
    say("may list names", std::fs::read_dir(folder.join("names")));
    say("may do as it likes in its own folder", {
        let file = folder.join("own/file");
        let more = folder.join("own/more/folders");
        std::fs::create_dir_all(folder.join("own")).and_then(|()| std::fs::create_dir_all(&more)).and_then(|()| std::fs::remove_dir(&more)).unwrap();
        std::fs::write(&file, "much").and_then(|()| std::fs::write(&file, "x")).and_then(|()| std::fs::read(&file)).and_then(|_| std::fs::remove_file(&file))
    });
    say("may write to /dev/null", std::fs::write("/dev/null", "x"));
    say("may start a thread", std::thread::Builder::new().name("another".into()).spawn(|| 7).map(|t| t.join().unwrap()));
    say("may use what is open", one.write_all(b"word").and_then(|()| other.read_exact(&mut [0; 4])));
    say("may make a pair of sockets", UnixStream::pair());
    // SAFETY: a name that ends with a zero; the descriptor is this test's own.
    say("may share memory", call(unsafe { libc::memfd_create(c"shared".as_ptr(), 0) }.into()));
    let code = [0xc3u8]; // (`ret`)
                         // SAFETY: new memory that nothing else uses, of the length that is said.
    let made = unsafe {
        let at = libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
        std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), 1);
        call(libc::mprotect(at, 4096, libc::PROT_READ | libc::PROT_EXEC).into())
    };
    say("may make code of its own", made);
    // SAFETY: asks for one of this process's limits, into memory of its kind.
    say("may ask for its limits", call(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut std::mem::zeroed()) }.into()));

    // Files.
    say("file of the user's", std::fs::read(folder.join("secret")));
    say("file of the user's, by a link", std::fs::read(folder.join("read/way-out")));
    say("file of the user's, by /proc", std::fs::read(format!("/proc/self/root{}", folder.join("secret").display())));
    say("file list of the user's", std::fs::read_dir(folder));
    say("file of which only the name may be known", std::fs::read(folder.join("names/mail")));
    say("file that is new", std::fs::write(folder.join("read/new"), "x"));
    say("file that is there, to write", std::fs::OpenOptions::new().append(true).open(folder.join("read/font")));
    say("file of another process", std::fs::read(format!("/proc/{outside}/environ")));
    say("file of the system's, not given", std::fs::read("/etc/passwd"));
    say("file of the user's, to delete", std::fs::remove_file(folder.join("names/mail")));
    say("not a new folder", std::fs::create_dir(folder.join("read/folder")));
    say(
        "not another name",
        std::fs::rename(folder.join("read/font"), folder.join("read/font2"))
            .and_then(|()| std::fs::rename(folder.join("read/font2"), folder.join("read/font"))),
    );

    // The world outside.
    say("not a program", Command::new("/bin/true").status());
    say("not a pair of sockets that send letters", std::os::unix::net::UnixDatagram::pair());
    // SAFETY: about a descriptor of this test's own; only numbers are given.
    say("not a signal to another by way of what is open", call(unsafe { libc::fcntl(one.as_raw_fd(), libc::F_SETOWN, outside) }.into()));
    // SAFETY: as above.
    say("may ask how something is open", call(unsafe { libc::fcntl(one.as_raw_fd(), libc::F_GETFL) }.into()));
    say("not another process", {
        // SAFETY: the child only ends.
        let child = unsafe { libc::fork() };
        if child == 0 {
            // SAFETY: ends the child without what the parent has registered for its end.
            unsafe { libc::_exit(0) };
        }
        call(child.into())
    });
    say("not a socket of the network", std::net::UdpSocket::bind("127.0.0.1:0"));
    say("not a socket by a name", UnixStream::connect(folder.join("socket")));
    // SAFETY: no signal: only whether one could be sent.
    say("not a signal", call(unsafe { libc::kill(outside, 0) }.into()));
    // SAFETY: a question about another process; no memory is passed.
    say("not its memory (ptrace)", call(unsafe { libc::ptrace(libc::PTRACE_ATTACH, outside, 0, 0) }));
    let path = CString::new("/").unwrap();
    // SAFETY: a path that ends with a zero.
    say("not another root", call(unsafe { libc::chdir(path.as_ptr()) }.into()));
    // SAFETY: a descriptor that is open; no memory is passed.
    say("not input for a terminal", if mode == Mode::On { call(unsafe { libc::ioctl(one.as_raw_fd(), libc::TIOCSTI, 0) }.into()) } else { Ok(()) });
    println!("the end");
}
