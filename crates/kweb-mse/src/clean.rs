//! Memory for pictures and sounds that begins as zeros.
//!
//! GStreamer gives its elements memory as the C library left it: with what was in it before,
//! which in a page's process may be a film of another site. A decoder writes a picture only as
//! far as its data goes: FFmpeg's, in slices on several threads, leaves out what a damaged or a
//! forged stream leaves out, and a page reads the picture with a canvas or a `VideoDecoder`
//! (kwebt/wcold.py). A decoder that starts gets its pictures from here, and uses them again for
//! the same stream only.

use std::sync::{Once, OnceLock};

use glib::subclass::prelude::*;
use glib::translate::*;
use gst::prelude::*;
use gst::subclass::prelude::*;
use gstreamer as gst;

#[derive(Default)]
pub struct Clean;

/// GStreamer's own, which makes the memory (and has it back: it is of its kind).
static PLAIN: OnceLock<gst::Allocator> = OnceLock::new();

#[glib::object_subclass]
impl ObjectSubclass for Clean {
    const NAME: &'static str = "KwebCleanAllocator";
    type Type = CleanAllocator;
    type ParentType = gst::Allocator;
}

glib::wrapper! {
    pub struct CleanAllocator(ObjectSubclass<Clean>) @extends gst::Allocator, gst::Object;
}

impl ObjectImpl for Clean {}
impl GstObjectImpl for Clean {}

// SAFETY: `alloc` gives what GStreamer's allocator gave, whole and unmapped, or null; `free` is
// never asked for such memory, which names GStreamer's allocator as its own.
unsafe impl AllocatorImpl for Clean {
    unsafe fn alloc(&self, size: usize, params: &gst::AllocationParams) -> *mut gst::ffi::GstMemory {
        let Some(plain) = PLAIN.get() else { return std::ptr::null_mut() };
        // SAFETY: `params` is only read; the memory is new and ours alone, and what is written
        // is as much as the map says there is.
        unsafe {
            let memory = gst::ffi::gst_allocator_alloc(plain.to_glib_none().0, size, params.to_glib_none().0 as *mut _);
            if memory.is_null() {
                return memory;
            }
            let mut map = std::mem::MaybeUninit::<gst::ffi::GstMapInfo>::zeroed().assume_init();
            if gst::ffi::gst_memory_map(memory, &mut map, gst::ffi::GST_MAP_WRITE) != glib::ffi::GFALSE {
                std::ptr::write_bytes(map.data, 0, map.size);
                gst::ffi::gst_memory_unmap(memory, &mut map);
            }
            memory
        }
    }
}

/// Every element's memory begins as zeros from now on, unless it brings its own. To be called
/// once GStreamer is initialised; calling it again does nothing.
pub fn clean_memory() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // (By its name: GStreamer's `ALLOCATOR_SYSMEM`.)
        let Some(plain) = gst::Allocator::find(Some("SystemMemory")) else {
            gst::warning!(gst::CAT_DEFAULT, "GStreamer's allocator not found");
            return;
        };
        if PLAIN.set(plain).is_ok() {
            glib::Object::new::<CleanAllocator>().set_default();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_begins_as_zeros() {
        gst::init().unwrap();
        clean_memory();
        clean_memory();
        // What is given back dirty comes again, from the same place more often than not.
        for size in [100, 5000, 100_000] {
            for _ in 0..50 {
                let mut buffer = gst::Buffer::with_size(size).unwrap();
                assert_eq!(buffer.size(), size);
                let mut map = buffer.get_mut().unwrap().map_writable().unwrap();
                assert!(map.iter().all(|byte| *byte == 0));
                map.fill(0xaa);
            }
        }
        assert!(gst::Buffer::with_size(10).unwrap().peek_memory(0).is_type("SystemMemory"));
    }
}
