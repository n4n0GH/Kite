//! The machinery of WebCodecs for kweb: pictures and sounds as script holds them
//! ([`Picture`], [`Sound`]), and what makes them of streams and streams of them, by
//! GStreamer's decoders and encoders.
//!
//! No GStreamer pipeline is involved: a page gives one chunk and is to have what became of
//! it. A decoder's elements stand in a row between two pads of ours, and are worked by one
//! thread each, call by call ([`Worker`]).

mod audio_decoder;
mod audio_encoder;
mod chain;
pub mod guard;
mod names;
mod picture;
mod sound;
mod stream;
mod video_decoder;
mod video_encoder;
mod worker;

pub use audio_decoder::{AudioDecoder, AudioDecoderSettings, Heard};
pub use audio_encoder::{AudioEncoder, AudioEncoderSettings, CodedSound, OpusSettings, SoundConfig};
pub use chain::Trouble;
pub use names::{is_one_name, AudioCodec, Pcm, VideoCodec, VideoName};
pub use picture::{
    alive, limit, srgb_to_display_p3, wait_for_room, Apart, Area, ColorSpace, Layout, Matrix, Packed, Picture, PixelFormat, PlaneShape, Primaries, Store,
    Transfer,
};
pub use sound::{Sample, SampleFormat, Sound};
pub use video_decoder::{Chunk, Decoded, VideoDecoder, VideoDecoderSettings};
pub use video_encoder::{BitrateMode, Coded, CodedConfig, Given, VideoEncoder, VideoEncoderSettings};
pub use worker::{Stop, Worker};
