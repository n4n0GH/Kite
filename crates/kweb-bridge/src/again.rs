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
    let line = std::fs::read("/proc/self/cmdline").unwrap_or_default();
    command.args(for_the_loader(&line, name).into_iter().flatten());
    command
}

/// What the loader was told before the program's own arguments, if it is a loader that was
/// run: its options, with another name for the program, and the program.
fn for_the_loader(line: &[u8], name: &str) -> Option<Vec<OsString>> {
    /// Those followed by a value.
    const WITH_VALUE: [&str; 7] = ["--library-path", "--inhibit-rpath", "--audit", "--preload", "--argv0", "--glibc-hwcaps-prepend", "--glibc-hwcaps-mask"];
    let mut words = line.split(|byte| *byte == 0).map(<[u8]>::to_vec);
    let run = String::from_utf8(words.next()?).ok()?;
    let file = run.rsplit('/').next()?;
    if !file.starts_with("ld-") || !file.contains(".so") {
        return None;
    }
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

    fn of(words: &[&str]) -> Option<Vec<String>> {
        let line: Vec<u8> = words.iter().flat_map(|word| [word.as_bytes(), &[0]].concat()).collect();
        Some(for_the_loader(&line, "page")?.into_iter().map(|word| word.into_string().unwrap()).collect())
    }

    #[test]
    fn a_program_by_itself() {
        assert_eq!(of(&["/usr/bin/kite", "--private", "https://example.org/"]), None);
        assert_eq!(of(&["ld-kite", "x"]), None);
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn a_program_run_by_its_own_loader() {
        let kite =
            ["/a/usr/glibc/ld-linux-x86-64.so.2", "--library-path", "/a/usr/glibc:/a/usr/lib", "--argv0", "/a/usr/bin/kite", "/a/usr/bin/kite", "--private"];
        assert_eq!(of(&kite).unwrap(), ["--argv0", "page", "--library-path", "/a/usr/glibc:/a/usr/lib", "/a/usr/bin/kite"]);
        assert_eq!(of(&["/lib/ld-linux.so.2", "--inhibit-cache", "/a/kite"]).unwrap(), ["--argv0", "page", "--inhibit-cache", "/a/kite"]);
        // (A loader asked something, and no program.)
        assert_eq!(of(&["/lib/ld-linux.so.2", "--help"]), None);
    }
}
