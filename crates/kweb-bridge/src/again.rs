//! Running this program once more.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// The program that runs, to be run once more and called `name`: by what the system has of it,
/// whatever has become of its file (an update may have put another in its place).
///
/// Where a program brings a C library of its own along, as Kite's AppImage does for systems
/// with an older one, that library's loader is what the system runs, with the program as an
/// argument. So it is again.
pub fn this_program(name: &str) -> Command {
    let mut command = Command::new("/proc/self/exe");
    command.arg0(name);
    if run_by_a_loader() {
        let line = std::fs::read("/proc/self/cmdline").unwrap_or_default();
        command.args(for_the_loader(&line, name).into_iter().flatten());
    }
    command
}

/// Whether it is a loader that was run, and not this program. (Its file's name doesn't tell:
/// the AppImage's is called "kite", as that is what system monitors show.) The system tells
/// each program where it put the loader it needs, and a loader that was run needs none.
fn run_by_a_loader() -> bool {
    // SAFETY: a number is asked for, and one comes back.
    unsafe { libc::getauxval(libc::AT_BASE) == 0 }
}

/// What the loader was told before the program's own arguments: its options, with another
/// name for the program, and the program.
fn for_the_loader(line: &[u8], name: &str) -> Option<Vec<OsString>> {
    /// Those followed by a value.
    const WITH_VALUE: [&str; 7] = ["--library-path", "--inhibit-rpath", "--audit", "--preload", "--argv0", "--glibc-hwcaps-prepend", "--glibc-hwcaps-mask"];
    let mut words = line.split(|byte| *byte == 0).map(<[u8]>::to_vec);
    words.next()?;
    let mut all: Vec<OsString> = vec!["--argv0".into(), name.into()];
    loop {
        let word = words.next().filter(|word| !word.is_empty())?;
        if !word.starts_with(b"--") {
            all.push(OsString::from_vec(word));
            return Some(all);
        }
        let value = if WITH_VALUE.iter().any(|option| option.as_bytes() == word) { Some(words.next()?) } else { None };
        if word != b"--argv0" {
            all.push(OsString::from_vec(word));
            all.extend(value.map(OsString::from_vec));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::for_the_loader;
    use std::process::Command;

    fn of(words: &[&str]) -> Option<Vec<String>> {
        let line: Vec<u8> = words.iter().flat_map(|word| [word.as_bytes(), &[0]].concat()).collect();
        Some(for_the_loader(&line, "page")?.into_iter().map(|word| word.into_string().unwrap()).collect())
    }

    #[test]
    fn a_program_run_by_its_own_loader() {
        let kite = ["/a/usr/glibc/kite", "--library-path", "/a/usr/glibc:/a/usr/lib", "--argv0", "/a/usr/bin/kite", "/a/usr/bin/kite", "--private"];
        assert_eq!(of(&kite).unwrap(), ["--argv0", "page", "--library-path", "/a/usr/glibc:/a/usr/lib", "/a/usr/bin/kite"]);
        assert_eq!(of(&["/lib/ld-linux.so.2", "--inhibit-cache", "/a/kite"]).unwrap(), ["--argv0", "page", "--inhibit-cache", "/a/kite"]);
        // (A loader asked something, and no program.)
        assert_eq!(of(&["/lib/ld-linux.so.2", "--help"]), None);
        assert_eq!(of(&[]), None);
    }

    /// This test's program, by itself and by a loader with another name, each once more.
    #[test]
    fn once_more_either_way() {
        const ROUND: &str = "KWEB_TEST_AGAIN";
        let me = ["--exact", "again::tests::once_more_either_way", "--nocapture"];
        match std::env::var(ROUND).as_deref() {
            Ok("first") => {
                let again = super::this_program("a-page").args(me).env(ROUND, "again").output().unwrap();
                assert!(again.status.success(), "{again:?}");
                print!("{}", String::from_utf8(again.stdout).unwrap());
            }
            Ok(_) => {
                let line = std::fs::read("/proc/self/cmdline").unwrap();
                println!("<{} {}>", super::run_by_a_loader(), String::from_utf8_lossy(line.split(|byte| *byte == 0).next().unwrap()));
            }
            Err(_) => {
                let said = |mut command: Command| {
                    let output = command.args(me).env(ROUND, "first").output().unwrap();
                    assert!(output.status.success(), "{output:?}");
                    String::from_utf8(output.stdout).unwrap()
                };
                let program = std::env::current_exe().unwrap();
                assert!(!super::run_by_a_loader());
                assert!(said(Command::new(&program)).contains("<false a-page>"));

                let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
                // SAFETY: as above.
                let at = format!("{:x}-", unsafe { libc::getauxval(libc::AT_BASE) });
                let loader = maps.lines().find(|line| line.starts_with(&at)).and_then(|line| line.split_whitespace().last()).unwrap();
                let named = std::env::temp_dir().join(format!("kweb-again-{}", std::process::id()));
                std::fs::copy(loader, &named).unwrap();
                let mut by_it = Command::new(&named);
                by_it.arg("--argv0").arg("kite").arg(&program);
                let answer = said(by_it);
                std::fs::remove_file(&named).unwrap();
                assert!(answer.contains("<true a-page>"), "{answer}");
            }
        }
    }
}
