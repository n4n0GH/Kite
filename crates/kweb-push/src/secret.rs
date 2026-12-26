//! The keys of a subscription, and what a site's server encrypts for it: Message Encryption
//! for Web Push (RFC 8291), which is the `aes128gcm` coding of RFC 8188 with a key agreed on
//! by ECDH on P-256. It is the one coding there is: a UnifiedPush distributor hands over a
//! message's body and none of its headers, which the older `aesgcm` needs; Firefox no longer
//! offers that one either (`PushManager.supportedContentEncodings`).

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use aws_lc_rs::agreement::{agree, PrivateKey, UnparsedPublicKey, ECDH_P256};
use aws_lc_rs::encoding::{AsBigEndian, EcPrivateKeyBin, EcPublicKeyUncompressedBin};
use aws_lc_rs::hkdf::{KeyType, Salt, HKDF_SHA256};
use serde::{Deserialize, Serialize};

/// A point on P-256 as it is sent, uncompressed.
pub const POINT: usize = 65;
const SECRET: usize = 32;
const AUTH: usize = 16;
const SALT: usize = 16;
const TAG: usize = 16;
/// The salt, the size of a record, how long the sender's key is.
const HEADER: usize = SALT + 4 + 1;
/// The smallest record has a tag, what says where the text ends, and one byte of it.
const LEAST_RECORD: usize = TAG + 2;

/// A subscription's own keys. The public one and the shared secret go to the site's server.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Keys {
    #[serde(with = "crate::base64url")]
    pub public: Vec<u8>,
    #[serde(with = "crate::base64url")]
    private: Vec<u8>,
    #[serde(with = "crate::base64url")]
    pub auth: Vec<u8>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys")
    }
}

/// Why a message can't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spoilt {
    /// Shorter than what it has to begin with.
    Short,
    /// Records of a size there can't be.
    RecordSize,
    /// The sender's key is none.
    SenderKey,
    /// It was not encrypted for this subscription, or was changed on the way.
    Encryption,
    /// What marks the end of a record is missing or wrong.
    Padding,
    /// The system's cryptography refused these keys.
    OwnKeys,
}

impl std::fmt::Display for Spoilt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Spoilt::Short => "it is cut short",
            Spoilt::RecordSize => "its records have an impossible size",
            Spoilt::SenderKey => "the sender's key is not one",
            Spoilt::Encryption => "it is not encrypted for this subscription",
            Spoilt::Padding => "its padding is wrong",
            Spoilt::OwnKeys => "the subscription's own keys can't be used",
        })
    }
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

/// HKDF with SHA-256, both steps.
fn derive<const N: usize>(salt: &[u8], secret: &[u8], info: &[&[u8]]) -> Option<[u8; N]> {
    let mut out = [0; N];
    Salt::new(HKDF_SHA256, salt).extract(secret).expand(info, Length(N)).ok()?.fill(&mut out).ok()?;
    Some(out)
}

/// What the records are encrypted with: the key, and what the nonces are made of.
fn record_keys(shared: &[u8], auth: &[u8], receiver: &[u8], sender: &[u8], salt: &[u8]) -> Option<(LessSafeKey, [u8; 12])> {
    let secret: [u8; 32] = derive(auth, shared, &[b"WebPush: info\0", receiver, sender])?;
    let key: [u8; 16] = derive(salt, &secret, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce = derive(salt, &secret, &[b"Content-Encoding: nonce\0"])?;
    Some((LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).ok()?), nonce))
}

fn nonce_of(base: &[u8; 12], record: u64) -> Nonce {
    let mut nonce = *base;
    for (byte, number) in nonce[4..].iter_mut().zip(record.to_be_bytes()) {
        *byte ^= number;
    }
    Nonce::assume_unique_for_key(nonce)
}

/// Whether this is a public key a site's server can have (`applicationServerKey`): a point on
/// P-256, uncompressed.
pub fn is_server_key(key: &[u8]) -> bool {
    // (Agreeing on something with it is what tells whether the point is on the curve.)
    key.len() == POINT
        && key[0] == 4
        && PrivateKey::generate(&ECDH_P256).is_ok_and(|own| agree(&own, UnparsedPublicKey::new(&ECDH_P256, key), (), |_| Ok(())).is_ok())
}

impl Keys {
    /// New ones. (None: the system has no random numbers.)
    pub fn new() -> Option<Keys> {
        let private = PrivateKey::generate(&ECDH_P256).ok()?;
        let public: EcPublicKeyUncompressedBin = private.compute_public_key().ok()?.as_be_bytes().ok()?;
        let bytes: EcPrivateKeyBin = private.as_be_bytes().ok()?;
        let mut auth = vec![0; AUTH];
        aws_lc_rs::rand::fill(&mut auth).ok()?;
        Some(Keys { public: public.as_ref().to_vec(), private: bytes.as_ref().to_vec(), auth })
    }

    /// Whether they have the right form, as those read from a file may not.
    pub fn are_whole(&self) -> bool {
        self.public.len() == POINT && self.private.len() == SECRET && self.auth.len() == AUTH
    }

    /// What the site's server said.
    pub fn open(&self, message: &[u8]) -> Result<Vec<u8>, Spoilt> {
        let (header, rest) = message.split_at_checked(HEADER).ok_or(Spoilt::Short)?;
        let (salt, header) = header.split_at(SALT);
        let record = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if record < LEAST_RECORD {
            return Err(Spoilt::RecordSize);
        }
        if usize::from(header[4]) != POINT {
            return Err(Spoilt::SenderKey);
        }
        let (sender, records) = rest.split_at_checked(POINT).ok_or(Spoilt::Short)?;
        if records.is_empty() {
            return Err(Spoilt::Short);
        }

        let private = PrivateKey::from_private_key(&ECDH_P256, &self.private).map_err(|_| Spoilt::OwnKeys)?;
        let (key, base) = agree(&private, UnparsedPublicKey::new(&ECDH_P256, sender), Spoilt::SenderKey, |shared| {
            record_keys(shared, &self.auth, &self.public, sender, salt).ok_or(Spoilt::OwnKeys)
        })?;

        let mut text = Vec::with_capacity(records.len());
        let last = records.len().div_ceil(record) - 1;
        for (number, chunk) in records.chunks(record).enumerate() {
            let mut chunk = chunk.to_vec();
            let plain = key.open_in_place(nonce_of(&base, number as u64), Aad::empty(), &mut chunk).map_err(|_| Spoilt::Encryption)?;
            // The text ends with a 2 in the last record and a 1 in the others; zeros follow.
            let end = plain.iter().rposition(|byte| *byte != 0).ok_or(Spoilt::Padding)?;
            if plain[end] != if number == last { 2 } else { 1 } {
                return Err(Spoilt::Padding);
            }
            text.extend_from_slice(&plain[..end]);
        }
        Ok(text)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::base64url::{decode, encode};

    /// As a site's server does it: for the tests of what reads it.
    pub(crate) fn encrypt(public: &[u8], auth: &[u8], plain: &[u8], record: usize, padding: usize) -> Vec<u8> {
        let own = PrivateKey::generate(&ECDH_P256).unwrap();
        let mut salt = [0; SALT];
        aws_lc_rs::rand::fill(&mut salt).unwrap();
        encrypt_with(&own, &salt, public, auth, plain, record, padding)
    }

    fn encrypt_with(own: &PrivateKey, salt: &[u8], public: &[u8], auth: &[u8], plain: &[u8], record: usize, padding: usize) -> Vec<u8> {
        let sender: EcPublicKeyUncompressedBin = own.compute_public_key().unwrap().as_be_bytes().unwrap();
        let sender = sender.as_ref();
        let (key, base) =
            agree(own, UnparsedPublicKey::new(&ECDH_P256, public), (), |shared| Ok(record_keys(shared, auth, public, sender, salt).unwrap())).unwrap();
        let mut out = [salt, &(record as u32).to_be_bytes(), &[POINT as u8], sender].concat();
        let room = record - TAG - 1;
        let parts: Vec<&[u8]> = if plain.is_empty() { vec![&[]] } else { plain.chunks(room).collect() };
        for (number, part) in parts.iter().enumerate() {
            let last = number == parts.len() - 1;
            let mut bytes = part.to_vec();
            bytes.push(if last { 2 } else { 1 });
            bytes.resize(bytes.len() + if last { padding } else { 0 }, 0);
            key.seal_in_place_append_tag(nonce_of(&base, number as u64), Aad::empty(), &mut bytes).unwrap();
            out.extend(bytes);
        }
        out
    }

    /// RFC 8291, section 5 and appendix A.
    fn of_the_rfc() -> (Keys, Vec<u8>) {
        let keys = Keys {
            public: decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap(),
            private: decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94").unwrap(),
            auth: decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap(),
        };
        let message = decode("DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN").unwrap();
        (keys, message)
    }

    #[test]
    fn the_example_of_rfc_8291() {
        let (keys, message) = of_the_rfc();
        assert_eq!(keys.open(&message).unwrap(), b"When I grow up, I want to be a watermelon");
        let own = PrivateKey::from_private_key(&ECDH_P256, &decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap()).unwrap();
        let salt = decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let again = encrypt_with(&own, &salt, &keys.public, &keys.auth, b"When I grow up, I want to be a watermelon", 4096, 0);
        assert_eq!(encode(&again), encode(&message), "and the tests' own encryption is the RFC's");
    }

    /// RFC 8188, sections 3.1 and 3.2: the coding by itself, whose key comes from elsewhere.
    #[test]
    fn the_examples_of_rfc_8188() {
        fn open(message: &str, secret: &str) -> Vec<u8> {
            let (message, secret) = (decode(message).unwrap(), decode(secret).unwrap());
            let (salt, id) = (&message[..SALT], usize::from(message[HEADER - 1]));
            let record = u32::from_be_bytes(message[SALT..SALT + 4].try_into().unwrap()) as usize;
            let key: [u8; 16] = derive(salt, &secret, &[b"Content-Encoding: aes128gcm\0"]).unwrap();
            let base: [u8; 12] = derive(salt, &secret, &[b"Content-Encoding: nonce\0"]).unwrap();
            let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).unwrap());
            let mut text = Vec::new();
            for (number, chunk) in message[HEADER + id..].chunks(record).enumerate() {
                let mut chunk = chunk.to_vec();
                let plain = key.open_in_place(nonce_of(&base, number as u64), Aad::empty(), &mut chunk).unwrap();
                text.extend_from_slice(&plain[..plain.iter().rposition(|byte| *byte != 0).unwrap()]);
            }
            text
        }
        assert_eq!(open("I1BsxtFttlv3u_Oo94xnmwAAEAAA-NAVub2qFgBEuQKRapoZu-IxkIva3MEB1PD-ly8Thjg", "yqdlZ-tYemfogSmv7Ws5PQ"), b"I am the walrus");
        assert_eq!(
            open("uNCkWiNYzKTnBN9ji3-qWAAAABkCYTHOG8chz_gnvgOqdGYovxyjuqRyJFjEDyoF1Fvkj6hQPdPHI51OEUKEpgz3SsLWIqS_uA", "BO3ZVPxUlnLORbVGMpbT1Q"),
            b"I am the walrus"
        );
    }

    #[test]
    fn new_keys_read_what_is_encrypted_for_them() {
        let keys = Keys::new().unwrap();
        assert!(keys.are_whole());
        for (length, record, padding) in
            [(0, 4096, 0), (1, 18, 0), (1, 18, 0), (500, 18, 0), (500, 100, 9), (3993, 4096, 0), (82, 100, 1), (83, 100, 0), (84, 100, 0)]
        {
            let plain: Vec<u8> = (0..length).map(|n| (n % 251) as u8).collect();
            let message = encrypt(&keys.public, &keys.auth, &plain, record, padding);
            assert_eq!(keys.open(&message).as_deref(), Ok(&plain[..]), "{length} bytes in records of {record}, padded by {padding}");
        }
    }

    #[test]
    fn what_was_changed_is_not_read() {
        let keys = Keys::new().unwrap();
        let message = encrypt(&keys.public, &keys.auth, b"twelve bytes, and some", 30, 0);
        for at in [0, SALT + 3, HEADER - 1, HEADER, HEADER + 40, HEADER + POINT, message.len() - 1] {
            let mut changed = message.clone();
            changed[at] ^= 1;
            assert!(keys.open(&changed).is_err(), "byte {at}");
        }
        for length in 0..message.len() {
            assert!(keys.open(&message[..length]).is_err(), "cut to {length}");
        }
        assert_eq!(Keys::new().unwrap().open(&message), Err(Spoilt::Encryption), "for another");
        let mut same_key = keys.clone();
        same_key.auth[0] ^= 1;
        assert_eq!(same_key.open(&message), Err(Spoilt::Encryption), "the shared secret counts");
        // (The first record alone, which says that it isn't the last.)
        assert_eq!(keys.open(&message[..HEADER + POINT + 30]), Err(Spoilt::Padding));
        assert_eq!(keys.open(&[[0; 16].as_slice(), &[0, 0, 0, 17, 65], &[4; 100]].concat()), Err(Spoilt::RecordSize));
    }

    #[test]
    fn keys_of_servers() {
        assert!(is_server_key(&Keys::new().unwrap().public));
        assert!(!is_server_key(&[]));
        assert!(!is_server_key(&[0; POINT]));
        assert!(!is_server_key(&[4; POINT]), "not on the curve");
        let mut compressed = Keys::new().unwrap().public;
        compressed.truncate(33);
        compressed[0] = 2;
        assert!(!is_server_key(&compressed));
        let mut hybrid = Keys::new().unwrap().public;
        hybrid[0] = 6 + (hybrid[64] & 1);
        assert!(!is_server_key(&hybrid));
    }

    #[test]
    fn kept_and_read_again() {
        let keys = Keys::new().unwrap();
        let text = serde_json::to_string(&keys).unwrap();
        assert_eq!(serde_json::from_str::<Keys>(&text).unwrap(), keys);
        assert!(!format!("{keys:?}").contains(&encode(&keys.auth)), "the log never has them");
    }
}
