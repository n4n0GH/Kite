//! kweb's pages on the desktop's accessibility bus, as cpp/access.cpp sees them: calls and
//! their answers, and the events pages have (`kweb::access`).
//!
//! What comes with a call and what goes back is packed as Qt's `QDataStream` has it: numbers
//! big endian, a text as its length in bytes and UTF-8, a list as its length and its members.

use std::ffi::{c_char, c_int, CStr};

use kweb::access::{self, Arg, Place, Ref, Rule, Val};

use crate::ffi::KiteBuf;

/// Reads what C++ has packed.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (part, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*part)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take::<1>().map(|[byte]| byte)
    }
    fn int(&mut self) -> Option<i32> {
        self.take().map(i32::from_be_bytes)
    }
    fn text(&mut self) -> Option<String> {
        let length = u32::from_be_bytes(self.take()?);
        // (What a null QByteArray has for a length.)
        if length == u32::MAX {
            return Some(String::new());
        }
        let (part, rest) = self.0.split_at_checked(length as usize)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(part).into_owned())
    }
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let length = u32::from_be_bytes(self.take()?);
        (0..length).map(|_| one(self)).collect()
    }
    fn reference(&mut self) -> Option<Ref> {
        Some(match self.byte()? {
            0 => Ref::Nothing,
            1 => Ref::Program,
            2 => Ref::View,
            _ => Ref::Node(u64::from_be_bytes(self.take()?), u32::from_be_bytes(self.take()?)),
        })
    }
    fn argument(&mut self) -> Option<Arg> {
        Some(match self.byte()? {
            1 => Arg::Int(self.int()?),
            2 => Arg::Uint(u32::from_be_bytes(self.take()?)),
            3 => Arg::Bool(self.byte()? != 0),
            4 => Arg::Double(f64::from_be_bytes(self.take()?)),
            5 => Arg::Text(self.text()?),
            6 => Arg::Rule(Box::new(Rule {
                states: self.list(Self::int)?,
                all_states: self.int()?,
                attributes: self.list(|me| Some((me.text()?, me.text()?)))?,
                all_attributes: self.int()?,
                roles: self.list(Self::int)?,
                all_roles: self.int()?,
                interfaces: self.list(Self::text)?,
                all_interfaces: self.int()?,
                invert: self.byte()? != 0,
            })),
            7 => Arg::Selections(self.list(|me| Some((me.reference()?, me.int()?, me.reference()?, me.int()?)))?),
            _ => return None,
        })
    }
}

/// Packs for C++.
#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn byte(&mut self, byte: u8) {
        self.0.push(byte);
    }
    fn int(&mut self, int: i32) {
        self.0.extend_from_slice(&int.to_be_bytes());
    }
    fn uint(&mut self, uint: u32) {
        self.0.extend_from_slice(&uint.to_be_bytes());
    }
    fn text(&mut self, text: &str) {
        self.uint(text.len() as u32);
        self.0.extend_from_slice(text.as_bytes());
    }
    fn list<T>(&mut self, list: &[T], mut one: impl FnMut(&mut Self, &T)) {
        self.uint(list.len() as u32);
        for item in list {
            one(self, item);
        }
    }
    fn reference(&mut self, to: Ref) {
        match to {
            Ref::Nothing => self.byte(0),
            Ref::Program => self.byte(1),
            Ref::View => self.byte(2),
            Ref::Node(page, id) | Ref::Link(page, id) => {
                self.byte(if matches!(to, Ref::Link(..)) { 4 } else { 3 });
                self.0.extend_from_slice(&page.to_be_bytes());
                self.uint(id);
            }
        }
    }
    fn value(&mut self, value: &Val) {
        match value {
            Val::Short(short) => {
                self.byte(1);
                self.0.extend_from_slice(&short.to_be_bytes());
            }
            Val::Int(int) => {
                self.byte(2);
                self.int(*int);
            }
            Val::Uint(uint) => {
                self.byte(3);
                self.uint(*uint);
            }
            Val::Bool(bool) => {
                self.byte(4);
                self.byte(*bool as u8);
            }
            Val::Double(double) => {
                self.byte(5);
                self.0.extend_from_slice(&double.to_be_bytes());
            }
            Val::Text(text) => {
                self.byte(6);
                self.text(text);
            }
            Val::Ref(to) => {
                self.byte(7);
                self.reference(*to);
            }
            Val::Refs(all) => {
                self.byte(8);
                self.list(all, |me, to| me.reference(*to));
            }
            Val::Uints(all) => {
                self.byte(9);
                self.list(all, |me, uint| me.uint(*uint));
            }
            Val::Ints(all) => {
                self.byte(10);
                self.list(all, |me, int| me.int(*int));
            }
            Val::Strings(all) => {
                self.byte(11);
                self.list(all, |me, text| me.text(text));
            }
            Val::Pairs(all) => {
                self.byte(12);
                self.list(all, |me, (name, value)| {
                    me.text(name);
                    me.text(value);
                });
            }
            Val::Relations(all) => {
                self.byte(13);
                self.list(all, |me, (kind, to)| {
                    me.uint(*kind);
                    me.list(to, |me, to| me.reference(*to));
                });
            }
            Val::Rect(x, y, width, height) => {
                self.byte(14);
                [x, y, width, height].into_iter().for_each(|int| self.int(*int));
            }
            Val::Two(one, two) => {
                self.byte(15);
                self.int(*one);
                self.int(*two);
            }
            Val::Actions(all) => {
                self.byte(16);
                self.list(all, |me, (name, description, key)| [name, description, key].into_iter().for_each(|text| me.text(text)));
            }
            Val::Selections(all) => {
                self.byte(17);
                self.list(all, |me, (from, start, to, end, backwards)| {
                    me.reference(*from);
                    me.int(*start);
                    me.reference(*to);
                    me.int(*end);
                    me.byte(*backwards as u8);
                });
            }
            Val::Ranges(all) => {
                self.byte(18);
                self.list(all, |me, (start, end, content, text)| {
                    me.int(*start);
                    me.int(*end);
                    me.text(content);
                    me.text(text);
                });
            }
            Val::Any(value) => {
                self.byte(19);
                self.value(value);
            }
            Val::Properties(all) => {
                self.byte(20);
                self.list(all, |me, (name, value)| {
                    me.text(name);
                    me.value(value);
                });
            }
        }
    }
}

/// `news` is called, from any thread, when there are events to take and there were none.
#[no_mangle]
pub extern "C" fn kweb_access_start(news: extern "C" fn()) {
    crate::ffi::guard("kweb_access_start", || access::set_news(Box::new(move || news())))
}

/// Whether anything asks what is in pages.
#[no_mangle]
pub extern "C" fn kweb_access_want(wanted: c_int) {
    crate::ffi::guard("kweb_access_want", || access::set_wanted(wanted != 0))
}

/// A view has the focus of the keyboard, or no longer.
#[no_mangle]
pub extern "C" fn kweb_access_active(view: u64, active: c_int) {
    crate::ffi::guard("kweb_access_active", || access::set_active(view, active != 0))
}

/// The document of a view: as a reference (nothing while it has said nothing).
#[no_mangle]
pub extern "C" fn kweb_access_top(view: u64) -> KiteBuf {
    crate::ffi::guard("kweb_access_top", || {
        let mut out = Writer::default();
        out.reference(access::top(view).unwrap_or(Ref::Nothing));
        KiteBuf::from_vec(out.0)
    })
}

/// What has happened in pages since the last call: for each the view's number, whose event it
/// is, its group, name and detail, two numbers and a value.
#[no_mangle]
pub extern "C" fn kweb_access_events() -> KiteBuf {
    crate::ffi::guard("kweb_access_events", || {
        let mut out = Writer::default();
        for (view, event) in access::take_events() {
            out.0.extend_from_slice(&view.to_be_bytes());
            out.reference(event.at);
            [event.group, event.name, &event.detail].into_iter().for_each(|text| out.text(text));
            out.int(event.one);
            out.int(event.two);
            out.value(&event.with);
        }
        KiteBuf::from_vec(out.0)
    })
}

/// Answers a call for an element of a page. `place`: where the view is in its window (x, y) and
/// on the screen (x, y), and how large a pixel of CSS is in it. False: there is no such thing.
#[no_mangle]
pub unsafe extern "C" fn kweb_access_answer(
    view: u64,
    page: u64,
    id: u32,
    interface: *const c_char,
    member: *const c_char,
    arguments: *const u8,
    length: usize,
    place: *const f32,
    answer: *mut KiteBuf,
) -> bool {
    crate::ffi::guard("kweb_access_answer", || {
        // SAFETY: `interface` and `member` are NUL-terminated strings, `arguments` has `length`
        // bytes (or is null with none), `place` five floats and `answer` room for one buffer,
        // all C++'s for the call.
        let (interface, member, packed, place) = unsafe {
            (
                CStr::from_ptr(interface).to_string_lossy(),
                CStr::from_ptr(member).to_string_lossy(),
                if length == 0 { &[][..] } else { std::slice::from_raw_parts(arguments, length) },
                &*place.cast::<[f32; 5]>(),
            )
        };
        let mut reader = Reader(packed);
        let arguments: Vec<Arg> = std::iter::from_fn(|| reader.argument()).collect();
        let place = Place { in_window: (place[0], place[1]), on_screen: (place[2], place[3]), scale: place[4] };
        let Some(values) = access::answer(view, Ref::Node(page, id), &interface, &member, &arguments, &place) else { return false };
        let mut out = Writer::default();
        values.iter().for_each(|value| out.value(value));
        // SAFETY: as above.
        unsafe { answer.write(KiteBuf::from_vec(out.0)) };
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cpp_packs_is_read() {
        let mut packed = Writer::default();
        packed.byte(1);
        packed.int(-3);
        packed.byte(5);
        packed.text("Grün");
        packed.byte(7);
        packed.uint(1);
        packed.reference(Ref::Node(1 << 40, 7));
        packed.int(2);
        packed.reference(Ref::View);
        packed.int(4);
        let mut reader = Reader(&packed.0);
        let read: Vec<Arg> = std::iter::from_fn(|| reader.argument()).collect();
        assert_eq!(read, [Arg::Int(-3), Arg::Text("Grün".into()), Arg::Selections(vec![(Ref::Node(1 << 40, 7), 2, Ref::View, 4)])]);
        // Cut short, or a length that is not there.
        assert_eq!(Reader(&packed.0[..3]).argument(), None);
        assert_eq!(Reader(&[5, 255, 0, 0, 0, 1]).argument(), None);
    }
}
