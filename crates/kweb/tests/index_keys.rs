//! The keys under which a value stands in the indexes of its store, read from the value as it is
//! on disk (`structured_data/index_keys.rs` in Servo's `servo-constellation-traits`): of values as
//! Kite wrote them (`stored_values.txt`), and of bytes that nobody but a page out for harm would
//! write. They are read in the browser's own process, so whatever they are, it comes to an end.

use servo_constellation_traits::{index_keys, set_number, StructuredSerializedData};
use storage_traits::indexeddb::{IndexedDBKeyType, KeyPath};

fn stored() -> impl Iterator<Item = (&'static str, &'static str, Vec<u8>)> {
    include_str!("stored_values.txt").lines().filter(|line| !line.starts_with('#')).map(|line| {
        let [version, kind, hex] = line.split(' ').collect::<Vec<_>>().try_into().unwrap();
        (version, kind, (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap()).collect())
    })
}

fn path(path: &str) -> KeyPath {
    KeyPath::String(path.into())
}

fn keys(value: &[u8], at: &str) -> Vec<IndexedDBKeyType> {
    index_keys(value, &[(&path(at), false)]).remove(0)
}

fn text(text: &str) -> IndexedDBKeyType {
    IndexedDBKeyType::String(text.into())
}

/// A value of these words of SpiderMonkey's, after its header.
fn value_of(words: &[u64]) -> Vec<u8> {
    let words = [0xFFF1_0000_0000_0000].iter().chain(words);
    let data = StructuredSerializedData { serialized: words.flat_map(|word| word.to_le_bytes()).collect(), ..Default::default() };
    data.to_stored().unwrap()
}

const fn pair(tag: u32, data: u32) -> u64 {
    (tag as u64) << 32 | data as u64
}
const INT32: u32 = 0xFFFF_0003;
const STRING: u32 = 0xFFFF_0004;
const ARRAY: u32 = 0xFFFF_0007;
const OBJECT: u32 = 0xFFFF_0008;
const REFERENCE: u32 = 0xFFFF_000D;
const END: u64 = pair(0xFFFF_0013, 0);
/// A name of one letter.
const fn name(letter: u8) -> [u64; 2] {
    [pair(STRING, 1 << 31 | 1), letter as u64]
}

#[test]
fn keys_of_values_of_every_version() {
    let mut seen = 0;
    for (version, kind, value) in stored() {
        // (What a bitmap was is lost, and its value can't be read.)
        if kind == "bitmap" && keys(&value, "id").is_empty() {
            continue;
        }
        let id = format!("v{version}-{kind}");
        let of_id = keys(&value, "id");
        let [IndexedDBKeyType::String(found)] = &of_id[..] else { panic!("{id}: {of_id:?}") };
        assert!(found.ends_with(&format!("-{kind}")), "{id}: {found}");
        let [IndexedDBKeyType::String(by)] = &keys(&value, "by")[..] else { panic!("{id}") };
        let both = KeyPath::Sequence(vec!["by".into(), "id".into()]);
        let both = index_keys(&value, &[(&both, false)]).remove(0);
        assert_eq!(both, [IndexedDBKeyType::Array(vec![text(by), text(found)])]);
        assert!(keys(&value, "nothing").is_empty() && keys(&value, "").is_empty() && keys(&value, "by.no").is_empty());
        let number = |at: &str| keys(&value, at);
        match kind {
            "string" => assert_eq!((number("v"), number("v.length")), (vec![text("just text")], vec![IndexedDBKeyType::Number(9.)])),
            "slice" => assert_eq!((number("v.size"), number("v.type")), (vec![IndexedDBKeyType::Number(3.)], vec![text("a/b")])),
            "file" => assert_eq!((number("v.name"), number("v.lastModified")), (vec![text("näme.txt")], vec![IndexedDBKeyType::Number(5.)])),
            _ => {}
        }
        seen += 1;
    }
    assert!(seen > 20, "{seen}");
}

/// Cut anywhere, and with any byte another: some key or none, and it ends.
#[test]
fn damaged_values_do_no_harm() {
    let paths = [path("v"), path("v.length"), path("v.size"), path("by"), path(""), KeyPath::Sequence(vec!["id".into(), "v".into()])];
    let indexes: Vec<_> = paths.iter().flat_map(|path| [(path, false), (path, true)]).collect();
    for (.., value) in stored().filter(|(.., value)| value.len() < 1500) {
        for end in 0..value.len() {
            assert_eq!(index_keys(&value[..end], &indexes).len(), indexes.len());
        }
        let mut changed = value.clone();
        for at in 0..value.len() {
            for bits in [0x01, 0x10, 0x80, 0xFF] {
                changed[at] ^= bits;
                assert_eq!(index_keys(&changed, &indexes).len(), indexes.len());
                let _ = set_number(&mut changed.clone(), &paths[0], 5.);
                changed[at] ^= bits;
            }
        }
    }
}

/// Arrays that hold the same one twice, each the one before it: few words, and as a key more
/// numbers than there is memory for. Likewise an array in itself, and arrays without end.
#[test]
fn values_that_never_end() {
    let began = std::time::Instant::now();
    // [[1, 2], 0, 0], then 40 times [the one before, the one before]
    let mut words = vec![pair(OBJECT, 0)];
    for number in 0..40 {
        words.extend([pair(INT32, number), pair(ARRAY, 2)]);
        let element = if number == 0 { pair(INT32, 1) } else { pair(REFERENCE, number) };
        words.extend([pair(INT32, 0), element, pair(INT32, 1), element, END]);
    }
    words.extend(name(b'k'));
    words.extend([pair(REFERENCE, 40), END]);
    let many = value_of(&words);
    assert!(keys(&many, "k").is_empty());
    assert!(index_keys(&many, &[(&path("k"), true)])[0].is_empty());

    let mut itself = vec![pair(OBJECT, 0)];
    itself.extend(name(b'k'));
    itself.extend([pair(ARRAY, 1), pair(INT32, 0), pair(REFERENCE, 1), END, END]);
    assert!(keys(&value_of(&itself), "k").is_empty());

    let mut deep = vec![pair(ARRAY, 1); 1];
    for _ in 0..200_000 {
        deep.extend([pair(INT32, 0), pair(ARRAY, 1)]);
    }
    assert!(keys(&value_of(&deep), "").is_empty());
    deep.extend(vec![END; 200_001]);
    assert!(keys(&value_of(&deep), "").is_empty());
    // As long as they say they are, they are not.
    for length in [1 << 30, u32::MAX, 1 << 31 | 0x3FFF_FFFF] {
        assert!(keys(&value_of(&[pair(STRING, length), 0]), "").is_empty());
    }
    assert!(keys(&value_of(&[pair(0xFFFF_001F, 0), u64::MAX, 0]), "").is_empty());
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}

#[test]
fn the_number_a_store_gives() {
    let mut words = vec![pair(OBJECT, 0)];
    words.extend(name(b'a'));
    words.push(pair(OBJECT, 0));
    words.extend(name(b'b'));
    words.extend([pair(INT32, 0), END]);
    words.extend(name(b'c'));
    words.extend([pair(REFERENCE, 1), END]);
    let value = value_of(&words);
    for number in [1., 7., 2147483647., 2147483648., 9007199254740992.] {
        let mut numbered = value.clone();
        assert!(set_number(&mut numbered, &path("a.b"), number).is_some());
        assert_eq!(numbered.len(), value.len());
        assert_eq!(keys(&numbered, "a.b"), [IndexedDBKeyType::Number(number)]);
        assert_eq!(keys(&numbered, "c.b"), [IndexedDBKeyType::Number(number)]);
    }
    // Only where a number is, and in what is written today.
    for wrong in ["a", "b", "a.b.c", "", "c.a"] {
        assert!(set_number(&mut value.clone(), &path(wrong), 1.).is_none(), "{wrong}");
    }
}
