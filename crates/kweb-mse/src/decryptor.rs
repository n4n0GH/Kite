//! kweb's decryptor: a GStreamer element of the "Decryptor" kind, which `parsebin` puts after a
//! demuxer whose streams are encrypted (Common Encryption: `application/x-cenc`,
//! `application/x-cbcs`; WebM's: `application/x-webm-enc`). Each sample's key is that of the page's `MediaKeys` for the player
//! whose pipeline it is in (`kweb_eme::keys`); it waits for one that has not come yet.
//!
//! The player marks its pipeline with its number ([`mark_pipeline`]); the key store knows which
//! `MediaKeys` that player has (`setMediaKeys`). In a Media Source's own pipeline, which demuxes
//! what is appended, the decryptor is not put: samples are kept encrypted, and decrypted as
//! they are played (`gstappendpipeline.c`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use glib::prelude::*;
use gst::prelude::*;
use gst::subclass::prelude::*;
use gst_base::subclass::prelude::*;
use gstreamer as gst;
use gstreamer_base as gst_base;

/// The name of the pipeline's mark: the player's number.
const MARK: &str = "kweb-player";

/// Marks a player's pipeline with its number, for the decryptors in it.
pub fn mark_pipeline(pipeline: &gst::Element, player: u64) {
    // SAFETY: a `u64` kept under a name only this module reads, as a `u64`.
    unsafe { pipeline.set_data(MARK, player) };
}

/// The fields of encrypted caps that the decrypted ones do not have.
const ENCRYPTION_FIELDS: [&str; 5] = ["protection-system", "original-media-type", "encryption-algorithm", "encoding-scope", "cipher-mode"];

const SYSTEMS: [&str; 2] = [kweb_eme::COMMON_SYSTEM, kweb_eme::WIDEVINE_SYSTEM];

glib::wrapper! {
    pub struct Decryptor(ObjectSubclass<imp::Decryptor>) @extends gst_base::BaseTransform, gst::Element, gst::Object;
}

/// Registers the element ("kwebdecrypt"), once.
pub fn register() -> Result<(), glib::BoolError> {
    gst::Element::register(None, "kwebdecrypt", gst::Rank::PRIMARY, Decryptor::static_type())
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Decryptor {
        /// The player whose pipeline this is (0: not found yet).
        player: AtomicU64,
        /// A sample waited for its key, and the player was told (`kweb-waiting-for-key`).
        waiting: AtomicBool,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Decryptor {
        const NAME: &'static str = "KwebDecryptor";
        type Type = super::Decryptor;
        type ParentType = gst_base::BaseTransform;
    }

    impl ObjectImpl for Decryptor {}
    impl GstObjectImpl for Decryptor {}

    impl ElementImpl for Decryptor {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static METADATA: std::sync::LazyLock<gst::subclass::ElementMetadata> = std::sync::LazyLock::new(|| {
                gst::subclass::ElementMetadata::new("kweb decryptor", "Decryptor", "Decrypts Common Encryption with the keys of a page's MediaKeys", "Kite")
            });
            Some(&METADATA)
        }

        fn pad_templates() -> &'static [gst::PadTemplate] {
            static TEMPLATES: std::sync::LazyLock<Vec<gst::PadTemplate>> = std::sync::LazyLock::new(|| {
                let mut sink = gst::Caps::new_empty();
                for name in ["application/x-cenc", "application/x-cbcs"] {
                    for system in SYSTEMS {
                        sink.get_mut().unwrap().append_structure(gst::Structure::builder(name).field("protection-system", system).build());
                    }
                }
                // (WebM's encryption, AES-CTR frame by frame: matroskademux's samples have the same
                // protection metadata, and no system.)
                sink.get_mut().unwrap().append_structure(gst::Structure::new_empty("application/x-webm-enc"));
                vec![
                    gst::PadTemplate::new("sink", gst::PadDirection::Sink, gst::PadPresence::Always, &sink).unwrap(),
                    gst::PadTemplate::new("src", gst::PadDirection::Src, gst::PadPresence::Always, &gst::Caps::new_any()).unwrap(),
                ]
            });
            TEMPLATES.as_ref()
        }
    }

    impl BaseTransformImpl for Decryptor {
        const MODE: gst_base::subclass::BaseTransformMode = gst_base::subclass::BaseTransformMode::AlwaysInPlace;
        const PASSTHROUGH_ON_SAME_CAPS: bool = false;
        const TRANSFORM_IP_ON_PASSTHROUGH: bool = false;

        fn transform_caps(&self, direction: gst::PadDirection, caps: &gst::Caps, filter: Option<&gst::Caps>) -> Option<gst::Caps> {
            let mut out = gst::Caps::new_empty();
            {
                let out = out.get_mut().unwrap();
                if direction == gst::PadDirection::Sink {
                    // Encrypted → what is in it.
                    for structure in caps.iter() {
                        let Ok(original) = structure.get::<&str>("original-media-type") else {
                            continue;
                        };
                        let mut decrypted = structure.to_owned();
                        decrypted.set_name(original);
                        for field in ENCRYPTION_FIELDS {
                            decrypted.remove_field(field);
                        }
                        out.append_structure(decrypted);
                    }
                } else if caps.is_any() {
                    return Some(Self::pad_templates()[0].caps().clone());
                } else {
                    // What is in it → encrypted, by each system and scheme, and as WebM's.
                    for structure in caps.iter() {
                        let mut webm = structure.to_owned();
                        webm.set("original-media-type", structure.name().as_str());
                        webm.set_name("application/x-webm-enc");
                        out.append_structure(webm);
                        for name in ["application/x-cenc", "application/x-cbcs"] {
                            for system in SYSTEMS {
                                let mut encrypted = structure.to_owned();
                                encrypted.set("original-media-type", structure.name().as_str());
                                encrypted.set("protection-system", system);
                                encrypted.set_name(name);
                                out.append_structure(encrypted);
                            }
                        }
                    }
                }
            }
            Some(match filter {
                Some(filter) => filter.intersect_with_mode(&out, gst::CapsIntersectMode::First),
                None => out,
            })
        }

        fn transform_ip(&self, buffer: &mut gst::BufferRef) -> Result<gst::FlowSuccess, gst::FlowError> {
            let Some(meta) = buffer.meta::<gst::ProtectionMeta>() else {
                return Ok(gst::FlowSuccess::Ok);
            };
            let info = meta.info().to_owned();
            if let Some(mut meta) = buffer.meta_mut::<gst::ProtectionMeta>() {
                let _ = meta.remove();
            }
            if !info.get::<bool>("encrypted").unwrap_or(true) {
                return Ok(gst::FlowSuccess::Ok);
            }
            let bytes = |name: &str| -> Option<Vec<u8>> {
                let buffer = info.get::<gst::Buffer>(name).ok()?;
                let map = buffer.map_readable().ok()?;
                Some(map.as_slice().to_vec())
            };
            let Some(id) = bytes("kid").and_then(|id| <[u8; 16]>::try_from(id).ok()) else {
                gst::element_imp_error!(self, gst::StreamError::Decrypt, ["An encrypted sample without a key id"]);
                return Err(gst::FlowError::Error);
            };
            let iv_size = info.get::<u32>("iv_size").unwrap_or(0);
            let iv = if iv_size > 0 { bytes("iv") } else { bytes("constant_iv") }.unwrap_or_default();
            let count = info.get::<u32>("subsample_count").unwrap_or(0) as usize;
            let mut subsamples = Vec::with_capacity(count);
            if count > 0 {
                let entries = bytes("subsamples").unwrap_or_default();
                for entry in entries.chunks_exact(6).take(count) {
                    subsamples.push((u16::from_be_bytes([entry[0], entry[1]]) as u32, u32::from_be_bytes([entry[2], entry[3], entry[4], entry[5]])));
                }
            }
            let scheme = match info.get::<&str>("cipher-mode").unwrap_or("cenc") {
                "cbcs" => kweb_eme::decrypt::Scheme::Cbcs {
                    crypt: info.get::<u32>("crypt_byte_block").unwrap_or(0) as u8,
                    skip: info.get::<u32>("skip_byte_block").unwrap_or(0) as u8,
                },
                _ => kweb_eme::decrypt::Scheme::Cenc,
            };
            let player = self.player();
            let sink = self.obj().static_pad("sink");
            let flushing = || sink.as_ref().is_some_and(|pad| pad.pad_flags().contains(gst::PadFlags::FLUSHING));
            // The key, or the CDM that has it: at once, or once it comes (told once).
            loop {
                let found = match kweb_eme::keys::wait_for(player, &id, || false) {
                    Some(found) => found,
                    None => {
                        if !self.waiting.swap(true, Ordering::Relaxed) {
                            kweb_eme::keys::tell_waiting(player);
                            let message = gst::message::Element::builder(gst::Structure::new_empty("kweb-waiting-for-key")).src(&*self.obj()).build();
                            let _ = self.obj().post_message(message);
                        }
                        kweb_eme::keys::wait_for(player, &id, || !flushing()).ok_or(gst::FlowError::Flushing)?
                    }
                };
                self.waiting.store(false, Ordering::Relaxed);
                let mut map = buffer.map_writable().map_err(|_| gst::FlowError::Error)?;
                let outcome = match found {
                    kweb_eme::keys::Found::Key(key) => {
                        kweb_eme::decrypt::decrypt(scheme, &key, &iv, &subsamples, map.as_mut_slice()).map_err(|fault| format!("{fault:?}"))
                    }
                    kweb_eme::keys::Found::Cdm(instance) => {
                        let sample = kweb_eme::widevine::Sample {
                            data: map.as_slice().to_vec(),
                            cbcs: match scheme {
                                kweb_eme::decrypt::Scheme::Cbcs { crypt, skip } => Some((crypt as u32, skip as u32)),
                                kweb_eme::decrypt::Scheme::Cenc => None,
                            },
                            key_id: id,
                            iv: iv.clone(),
                            subsamples: subsamples.clone(),
                            timestamp: 0,
                        };
                        match kweb_eme::widevine::decrypt(instance, sample) {
                            Ok(clear) if clear.len() == map.len() => {
                                map.as_mut_slice().copy_from_slice(&clear);
                                Ok(())
                            }
                            // (The key went between: waited for again.)
                            Err(2) => continue,
                            Ok(_) => Err("the CDM gave back another length".to_owned()),
                            Err(status) => Err(format!("the CDM's status {status}")),
                        }
                    }
                };
                if let Err(fault) = outcome {
                    drop(map);
                    gst::element_imp_error!(self, gst::StreamError::Decrypt, ["A sample could not be decrypted: {}", fault]);
                    return Err(gst::FlowError::Error);
                }
                break;
            }
            Ok(gst::FlowSuccess::Ok)
        }

        fn sink_event(&self, event: gst::Event) -> bool {
            if let gst::EventView::FlushStart(_) = event.view() {
                kweb_eme::keys::wake();
            }
            self.parent_sink_event(event)
        }

        fn unit_size(&self, _caps: &gst::Caps) -> Option<usize> {
            None
        }
    }

    impl Decryptor {
        /// The player whose pipeline this is: its mark (`mark_pipeline`) on the outermost bin.
        fn player(&self) -> u64 {
            let known = self.player.load(Ordering::Relaxed);
            if known != 0 {
                return known;
            }
            let mut top: gst::Object = self.obj().clone().upcast();
            while let Some(parent) = top.parent() {
                top = parent;
            }
            // SAFETY: the mark is a `u64`, set by `mark_pipeline` alone.
            let player = unsafe { top.data::<u64>(MARK).map(|player| *player.as_ref()) }.unwrap_or(0);
            self.player.store(player, Ordering::Relaxed);
            player
        }
    }
}
