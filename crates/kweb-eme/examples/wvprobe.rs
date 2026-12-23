//! The Widevine CDM that is there, through kweb's host, offline: `wvprobe`. It is initialized and
//! asked for a session with Widevine init data (a `pssh` with one key id); what it says is
//! printed. No licence server is asked.
use std::sync::mpsc;
use std::time::Duration;

fn main() {
    println!("library {:?}, version {:?}", kweb_eme::widevine::library(), kweb_eme::widevine::version());
    let (events, heard) = mpsc::channel();
    let (ready, is_ready) = mpsc::channel();
    let told = events.clone();
    // (WVPROBE_FOLDER=<folder>: with persistent state, its files kept there.)
    let storage = match std::env::var_os("WVPROBE_FOLDER") {
        Some(folder) => kweb_eme::widevine::Storage::Folder(folder.into()),
        None => kweb_eme::widevine::Storage::None,
    };
    kweb_eme::widevine::new_instance(
        1,
        storage,
        Box::new(move |event| {
            let _ = told.send(format!("{event:?}").chars().take(160).collect::<String>());
        }),
        Box::new(move |instance| {
            let _ = ready.send(instance);
        }),
    );
    let Ok(Some(instance)) = is_ready.recv_timeout(Duration::from_secs(10)) else {
        println!("no instance");
        return;
    };
    println!("instance {instance}");
    // A Widevine pssh: version 0, its data the WidevinePsshData protobuf with a key id (field 2).
    let mut data = vec![0x12, 0x10];
    data.extend(1..=16u8);
    let mut pssh = vec![0, 0, 0, 0, b'p', b's', b's', b'h', 0, 0, 0, 0];
    pssh.extend([0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed]);
    pssh.extend((data.len() as u32).to_be_bytes());
    pssh.extend(data);
    let size = pssh.len() as u32;
    pssh[..4].copy_from_slice(&size.to_be_bytes());
    let (reply, answered) = mpsc::channel();
    kweb_eme::widevine::create_session(
        instance,
        "cenc",
        pssh,
        Box::new(move |answer| {
            let _ = reply.send(answer);
        }),
    );
    println!("session {:?}", answered.recv_timeout(Duration::from_secs(10)));
    while let Ok(event) = heard.recv_timeout(Duration::from_secs(2)) {
        println!("event {event}");
    }
    // An unknown key: no key.
    let sample = kweb_eme::widevine::Sample { clear: false, data: vec![0; 32], cbcs: None, key_id: [9; 16], iv: vec![0; 8], subsamples: vec![], timestamp: 0 };
    println!("decrypt without its key: {:?}", kweb_eme::widevine::decrypt(instance, sample).map(|bytes| bytes.len()));
    kweb_eme::widevine::destroy(instance);
}
