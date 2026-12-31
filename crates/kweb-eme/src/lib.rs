//! Protected media for kweb: what the Encrypted Media Extensions need that is not the DOM's or
//! GStreamer's. Which configurations of a key system are offered (`config`), what a page's
//! init data says (`initdata`), the Clear Key key system's sessions (`clearkey`), the keys that
//! sessions made usable, for the pipelines that decrypt (`keys`), and the decryption of a
//! sample (`decrypt`). servo-script makes the page's objects of these; kweb-mse's decryptor
//! element decrypts what GStreamer's demuxers find encrypted.

pub mod clearkey;
pub mod config;
pub mod decrypt;
pub mod h264;
pub mod header;
pub mod initdata;
pub mod keys;
pub mod widevine;

/// The Clear Key key system's name, as pages ask for it.
pub const CLEAR_KEY: &str = "org.w3.clearkey";
/// Widevine's name ([`widevine`]: with Google's own module, where the user has it).
pub const WIDEVINE: &str = "com.widevine.alpha";

/// The system ids of `pssh` boxes: the "common" one that Clear Key reads, and Widevine's.
pub const COMMON_SYSTEM_ID: [u8; 16] = [0x10, 0x77, 0xef, 0xec, 0xc0, 0xb2, 0x4d, 0x02, 0xac, 0xe3, 0x3c, 0x1e, 0x52, 0xe2, 0xfb, 0x4b];
pub const COMMON_SYSTEM: &str = "1077efec-c0b2-4d02-ace3-3c1e52e2fb4b";
pub const WIDEVINE_SYSTEM: &str = "edef8ba9-79d6-4ace-a3c8-27dcd51d21ed";

/// A key's id: 16 bytes, as CENC has them.
pub type KeyId = [u8; 16];
/// An AES-128 key.
pub type Key = [u8; 16];

/// base64url without padding, as Clear Key's messages have it.
pub fn base64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// base64url, with or without padding (and the plain alphabet, which pages send too).
pub fn from_base64url(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let text = text.trim_end_matches('=').replace('+', "-").replace('/', "_");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok()
}
