//! With a made-up folder and pipes for the devices: none of the computer's is looked at.

use super::*;
use std::fs::{create_dir_all, remove_file, write, File, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

fn pad(root: &Path, number: u32, name: &str, keys: &str) -> File {
    let folder = root.join(format!("sys/class/input/event{number}/device"));
    create_dir_all(folder.join("id")).unwrap();
    create_dir_all(folder.join("capabilities")).unwrap();
    write(folder.join("name"), format!("{name}\n")).unwrap();
    write(folder.join("id/vendor"), "045e\n").unwrap();
    write(folder.join("id/product"), "028e\n").unwrap();
    write(folder.join("capabilities/key"), keys).unwrap();
    write(folder.join("capabilities/abs"), "3003f\n").unwrap();
    write(folder.join("absinfo"), "0 0 -32768 32767\n1 0 -32768 32767\n2 0 0 255\n16 0 -1 1\n").unwrap();
    let pipe = root.join(format!("dev/input/event{number}"));
    let path = std::ffi::CString::new(pipe.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    // (For reading too, so that it opens before anybody reads.)
    OpenOptions::new().read(true).write(true).open(pipe).unwrap()
}

fn say(pipe: &mut File, events: &[(u16, u16, i32)]) {
    let mut bytes = vec![];
    for (kind, code, value) in events.iter().chain(&[(0, 0, 0)]) {
        bytes.extend_from_slice(&vec![0; size_of::<libc::input_event>() - 8]);
        bytes.extend_from_slice(&kind.to_ne_bytes());
        bytes.extend_from_slice(&code.to_ne_bytes());
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    pipe.write_all(&bytes).unwrap();
}

fn until(what: &str, done: impl Fn(&[Option<Pad>]) -> bool) -> Vec<Option<Pad>> {
    let start = Instant::now();
    loop {
        let pads = pads();
        if done(&pads) {
            return pads;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{what}: {pads:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const XBOX: &str = "7cdb000000000000 0 0 0 0\n";

// (One test: there is one hub, and the folder is in the environment.)
#[test]
fn controllers_come_say_something_and_go() {
    let root = std::env::temp_dir().join(format!("kweb-gamepad-{}", std::process::id()));
    create_dir_all(root.join("dev/input")).unwrap();
    // SAFETY: before any thread of ours reads the environment.
    unsafe { std::env::set_var("KWEB_TEST_GAMEPADS", &root) };
    // A keyboard, which is not to be opened: opening its pipe would wait for a writer.
    drop(pad(&root, 0, "Keyboard", "402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe\n"));
    let mut first = pad(&root, 3, "First", XBOX);

    let told = Arc::new(Mutex::new(0));
    let count = told.clone();
    let watching = watch(move || *count.lock().unwrap() += 1);
    let pads = until("the first", |pads| pads.len() == 1);
    let one = pads[0].clone().unwrap();
    assert_eq!((one.id.as_str(), one.standard, one.used), ("045e-028e-First", true, None));
    assert_eq!((one.buttons.len(), one.axes.len()), (17, 4));

    say(&mut first, &[(1, 0x130, 1), (3, 0, 32767)]);
    let pads = until("a button", |pads| pads[0].as_ref().unwrap().buttons[0] == 1.0);
    let now = pads[0].clone().unwrap();
    assert_eq!((now.axes[0], now.serial), (1.0, one.serial));
    assert_eq!(now.used, Some(now.changed));
    assert!(*told.lock().unwrap() >= 2);

    // A trigger that is hardly touched is nobody's doing.
    let before = now.used;
    say(&mut first, &[(3, 2, 10)]);
    let pads = until("a trigger", |pads| pads[0].as_ref().unwrap().buttons[6] > 0.0);
    assert_eq!(pads[0].as_ref().unwrap().used, before);

    // Another one gets the next number and keeps it when the first goes.
    let second = pad(&root, 5, "Second", XBOX);
    until("the second", |pads| pads.len() == 2);
    remove_file(root.join("dev/input/event3")).unwrap();
    let pads = until("the first gone", |pads| pads[0].is_none());
    assert_eq!(pads[1].as_ref().unwrap().id, "045e-028e-Second");
    let second_one = pads[1].as_ref().unwrap().serial;
    let _third = pad(&root, 6, "Third", XBOX);
    let pads = until("the third", |pads| pads[0].is_some());
    assert_eq!((pads.len(), pads[0].as_ref().unwrap().id.as_str()), (2, "045e-028e-Third"));

    // A second page that watches changes nothing; with the last one all are let go.
    let also = watch(|| ());
    drop(watching);
    assert_eq!(super::pads().len(), 2);
    drop(also);
    assert!(super::pads().is_empty());
    let start = Instant::now();
    let threads = || {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .flatten()
            .any(|task| std::fs::read_to_string(task.path().join("comm")).is_ok_and(|name| name.trim() == "kweb-gamepads"))
    };
    while threads() {
        assert!(start.elapsed() < Duration::from_secs(5), "the thread is still there");
        std::thread::sleep(Duration::from_millis(5));
    }

    // And one who comes back finds them again.
    let again = watch(|| ());
    let pads = until("both again", |pads| pads.len() == 2 && pads.iter().all(Option::is_some));
    // (By the system's numbers this time, and each still the one it was.)
    assert_eq!(pads[0].as_ref().unwrap().serial, second_one);
    drop((again, second));
    std::fs::remove_dir_all(root).unwrap();
}
