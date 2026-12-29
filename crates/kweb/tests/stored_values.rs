//! What sites have saved in their databases stays readable, whatever changes in the engine:
//! `stored_values.txt` has values as released versions of Kite wrote them (each line: the version,
//! the kind, the bytes). Values that a version writes in a new way are added, and none is taken out:
//! the profiles of those versions are still there.
//!
//! In 1.1.11 a field more in the middle of `StructuredSerializedData` made everything unreadable
//! that sites had saved before. If this fails after a change or an upgrade of Servo, don't write
//! the lines anew: see `structured_data/stored.rs` in Servo's `servo-constellation-traits`.

use servo_base::id::{PipelineNamespace, PipelineNamespaceId, TEST_NAMESPACE};
use servo_constellation_traits::{BlobData, SerializableCryptoKeyHandle, StoredValueError, StructuredSerializedData};

const LINES: &str = include_str!("stored_values.txt");
/// The first version that writes as `StructuredSerializedData::to_stored` does.
const MARKED: &str = "1.1.15";

fn values() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let bytes = |hex: &str| (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect();
    let mut found = vec![];
    for line in LINES.lines().filter(|line| !line.starts_with('#')) {
        let [version, kind, hex] = line.split(' ').collect::<Vec<_>>().try_into().unwrap();
        found.push((version, kind, bytes(hex)));
    }
    found
}

/// Blobs get new numbers, of this thread's.
fn numbers() {
    let _: PipelineNamespaceId = TEST_NAMESPACE;
    PipelineNamespace::install(TEST_NAMESPACE);
}

fn text(data: &BlobData) -> &str {
    let BlobData::Memory(bytes) = data else { panic!("{data:?}") };
    std::str::from_utf8(bytes).unwrap()
}

fn only<K, V>(objects: Option<impl IntoIterator<Item = (K, V)>>) -> V {
    let mut objects = objects.expect("there is one of these").into_iter();
    let (_, object) = objects.next().unwrap();
    assert!(objects.next().is_none());
    object
}

#[test]
fn values_of_every_version_are_read() {
    numbers();
    let mut seen = 0;
    for (version, kind, bytes) in values() {
        let read = StructuredSerializedData::from_stored(&bytes);
        if kind == "bitmap" && version != MARKED {
            // An address or a file's place was all there was of it.
            assert_eq!(read.err(), Some(StoredValueError::Unreadable), "{version} {kind}");
            continue;
        }
        let read = read.unwrap_or_else(|_| panic!("{version} {kind} can't be read"));
        // SpiderMonkey's data is whole: words of 8 bytes, the first of them its header.
        assert!(read.serialized.len() >= 16 && read.serialized.len().is_multiple_of(8), "{version} {kind}");
        match kind {
            "string" => {
                let text = b"just text";
                assert!(read.serialized.windows(text.len()).any(|part| part == text));
            }
            "slice" => {
                let blob = only(read.blobs);
                assert_eq!((text(blob.blob_data()), &*blob.type_string()), ("234", "a/b"));
            }
            "file" => {
                let file = only(read.files);
                assert_eq!((text(file.blob_impl.blob_data()), &*file.name, file.modified), ("in it", "näme.txt", 5));
            }
            "filelist" => {
                let files = only(read.file_lists).files;
                let files: Vec<_> = files.iter().map(|file| (&*file.name, text(file.blob_impl.blob_data()))).collect();
                assert_eq!(files, [("1", "one"), ("2", "two")]);
            }
            "quad" => {
                let quad = only(read.quads);
                assert_eq!((quad.p1.x, quad.p4.x, quad.p4.y), (1., 4., 9.));
            }
            "matrix" => assert_eq!(read.matrices.map(|matrices| matrices.len()), Some(2)),
            "error" => assert_eq!(only(read.exceptions).message, "why"),
            "pixels" => {
                let picture = only(read.image_data);
                assert_eq!((picture.width, picture.height, &*picture.data), (2, 1, &[1, 2, 3, 255, 9, 8, 7, 255][..]));
            }
            "bitmap" => {
                let picture = only(read.image_bitmaps).bitmap_data;
                assert_eq!((picture.size().width, picture.size().height, picture.data().len()), (2, 1, 8));
            }
            // (Up to 1.1.10 these three had each other's numbers.)
            "hmac" => assert!(matches!(&only(read.crypto_keys).handle, SerializableCryptoKeyHandle::HmacKey(key) if key[..] == [3; 32])),
            "hkdf" => assert!(matches!(&only(read.crypto_keys).handle, SerializableCryptoKeyHandle::HkdfSecret(key) if key[..] == [4; 32])),
            "pbkdf2" => assert!(matches!(&only(read.crypto_keys).handle, SerializableCryptoKeyHandle::Pbkdf2Password(key) if key[..] == [5; 32])),
            _ => panic!("nothing is known of {kind}"),
        }
        seen += 1;
    }
    assert!(seen >= 34, "{seen}");
}

#[test]
fn values_are_written_as_before() {
    numbers();
    for (version, kind, bytes) in values() {
        let Ok(read) = StructuredSerializedData::from_stored(&bytes) else { continue };
        let written = read.to_stored().unwrap();
        // (A blob's own number is another each time, and two matrices have no order.)
        if version == MARKED && !matches!(kind, "slice" | "file" | "filelist" | "matrix") {
            assert_eq!(written, bytes, "{kind}: a type of it is written in another way now");
        }
        assert_eq!(written.len(), StructuredSerializedData::from_stored(&written).unwrap().to_stored().unwrap().len(), "{version} {kind}");
    }
}

#[test]
fn blobs_get_numbers_of_their_own() {
    numbers();
    let (.., bytes) = values().into_iter().find(|(_, kind, _)| *kind == "slice").unwrap();
    let number = || only(StructuredSerializedData::from_stored(&bytes).unwrap().blobs).blob_id();
    assert_ne!(number(), number());
}

#[test]
fn what_is_no_value_is_refused() {
    numbers();
    for (version, kind, bytes) in values() {
        // (What follows SpiderMonkey's data may end sooner in one version than in another: a value cut
        // there can be one still. It must only not end the page.)
        let serialized = StructuredSerializedData::from_stored(&bytes).map_or(0, |read| read.serialized.len());
        for length in 0..bytes.len() {
            let cut = StructuredSerializedData::from_stored(&bytes[..length]);
            assert!(cut.is_err() || length > serialized, "{version} {kind} cut at {length}");
        }
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 0xff;
            let _ = StructuredSerializedData::from_stored(&changed);
        }
    }
    let later = b"\0kw\x02\x08\0\0\0\0\0\0\0\0";
    assert!(StructuredSerializedData::from_stored(later).is_err());
    let unknown_kind = b"\0kw\x01\x08\0\0\0\0\0\0\0\0\xc8\x00";
    assert!(StructuredSerializedData::from_stored(unknown_kind).is_err());
    let of_a_message = StructuredSerializedData { ports: Some(Default::default()), ..Default::default() };
    assert_eq!(of_a_message.to_stored(), Err(StoredValueError::NotForStorage));
}
