//! A piece of sound as an `AudioData` holds it.

use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Sample {
    U8,
    S16,
    S32,
    F32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SampleFormat {
    pub sample: Sample,
    /// Each channel's samples together, not each moment's.
    pub planar: bool,
}

impl SampleFormat {
    pub const F32: Self = Self { sample: Sample::F32, planar: false };

    pub fn bytes(self) -> usize {
        match self.sample {
            Sample::U8 => 1,
            Sample::S16 => 2,
            Sample::S32 | Sample::F32 => 4,
        }
    }
}

/// Samples, which don't change; `AudioData`s share them.
#[derive(Clone)]
pub struct Sound {
    pub format: SampleFormat,
    pub rate: f32,
    pub frames: u32,
    pub channels: u32,
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sound({:?} {} x {} at {})", self.format, self.frames, self.channels, self.rate)
    }
}

impl Sound {
    /// How many bytes so much sound is.
    pub fn size(format: SampleFormat, frames: u32, channels: u32) -> Option<usize> {
        (frames as usize).checked_mul(channels as usize)?.checked_mul(format.bytes())
    }

    /// None where the data is too short.
    pub fn new(format: SampleFormat, rate: f32, frames: u32, channels: u32, data: Arc<dyn AsRef<[u8]> + Send + Sync>) -> Option<Self> {
        let size = Self::size(format, frames, channels)?;
        (frames > 0 && channels > 0 && (*data).as_ref().len() >= size).then_some(Self { format, rate, frames, channels, data })
    }

    pub fn bytes(&self) -> usize {
        Self::size(self.format, self.frames, self.channels).unwrap_or(0)
    }

    pub fn data(&self) -> &[u8] {
        (*self.data).as_ref()
    }

    /// How long it is, in microseconds, as Firefox counts it.
    pub fn duration(&self) -> u64 {
        (1_000_000f32 * self.frames as f32 / self.rate) as u64
    }

    /// Writes the samples of some frames as `format`: the channel `plane` alone if that is
    /// planar, or else all channels by turns. False where it doesn't fit.
    pub fn copy_to(&self, format: SampleFormat, plane: u32, frames: Range<u32>, out: &mut [u8]) -> bool {
        let channels = self.channels as usize;
        let count = frames.len();
        let written = if format.planar { count } else { count * channels };
        let Some(out) = out.get_mut(..written * format.bytes()) else {
            return false;
        };
        if frames.end > self.frames || plane >= self.channels || (plane > 0 && !format.planar) {
            return false;
        }
        let (start, plane) = (frames.start as usize, plane as usize);
        // Where a channel's first sample is, and how far it is to its next.
        let from = |channel: usize| {
            if self.format.planar {
                (channel * self.frames as usize + start, 1)
            } else {
                (start * channels + channel, channels)
            }
        };
        let data = self.data();
        if self.format == format {
            let (first, _) = if format.planar { from(plane) } else { (start * channels, 1) };
            let bytes = format.bytes();
            out.copy_from_slice(&data[first * bytes..(first + written) * bytes]);
            return true;
        }
        let picked = if format.planar { plane..plane + 1 } else { 0..channels };
        let step = if format.planar { 1 } else { channels };
        for (place, channel) in picked.enumerate() {
            let (first, stride) = from(channel);
            convert(self.format.sample, format.sample, data, first, stride, out, place, step, count);
        }
        true
    }
}

impl Sample {
    /// A sample between -1 and 1, or as a number of 32 bits, whose upper bits a smaller kind is.
    /// (All as Firefox makes them.)
    pub(crate) fn to_float(self, bytes: &[u8]) -> f32 {
        match self {
            Sample::U8 => {
                let value = bytes[0] as f32 - 128.;
                value / if value >= 0. { 127. } else { 128. }
            }
            Sample::S16 => {
                let value = i16::from_le_bytes([bytes[0], bytes[1]]) as f32;
                value / if value >= 0. { 32767. } else { 32768. }
            }
            Sample::S32 => {
                let value = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64;
                (value / if value >= 0. { 2147483647. } else { 2147483648. }) as f32
            }
            Sample::F32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        }
    }

    fn to_int(self, bytes: &[u8]) -> i32 {
        match self {
            Sample::U8 => (bytes[0] as i32 - 128) << 24,
            Sample::S16 => (i16::from_le_bytes([bytes[0], bytes[1]]) as i32) << 16,
            Sample::S32 => i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            Sample::F32 => {
                let value = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64;
                (value * if value >= 0. { 2147483647. } else { 2147483648. }) as i32
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn convert(from: Sample, to: Sample, data: &[u8], first: usize, stride: usize, out: &mut [u8], place: usize, step: usize, count: usize) {
    let (size, out_size) = (SampleFormat { sample: from, planar: false }.bytes(), SampleFormat { sample: to, planar: false }.bytes());
    for index in 0..count {
        let bytes = &data[(first + index * stride) * size..][..size];
        let at = (place + index * step) * out_size;
        let out = &mut out[at..at + out_size];
        match to {
            Sample::F32 => out.copy_from_slice(&from.to_float(bytes).to_le_bytes()),
            Sample::S32 => out.copy_from_slice(&from.to_int(bytes).to_le_bytes()),
            Sample::S16 => {
                let value = if from == Sample::F32 { (from.to_float(bytes) * 32768.) as i16 } else { (from.to_int(bytes) >> 16) as i16 };
                out.copy_from_slice(&value.to_le_bytes());
            }
            Sample::U8 => out[0] = if from == Sample::F32 { (from.to_float(bytes) * 128. + 128.) as u8 } else { ((from.to_int(bytes) >> 24) + 128) as u8 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S16: SampleFormat = SampleFormat { sample: Sample::S16, planar: false };

    fn ints(sound: &Sound, format: SampleFormat, plane: u32, frames: Range<u32>) -> Vec<i16> {
        let mut out = vec![0; 64];
        assert!(sound.copy_to(format, plane, frames.clone(), &mut out));
        let count = frames.len() * if format.planar { 1 } else { sound.channels as usize };
        out[..count * 2].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn samples_become_what_firefox_makes_of_them() {
        // (bg/wcframe1.html's "sound f32 to s16" and "sound u8 to s16".)
        let floats: Vec<u8> = [0f32, 0.5, -0.5, 1., -1., 1.5, -1.5, 0.1].iter().flat_map(|v| v.to_le_bytes()).collect();
        let sound = Sound::new(SampleFormat::F32, 8000., 4, 2, Arc::new(floats)).unwrap();
        assert_eq!(ints(&sound, S16, 0, 0..4), [0, 16384, -16384, 32767, -32768, 32767, -32768, 3276]);
        assert_eq!(ints(&sound, SampleFormat { planar: true, ..S16 }, 1, 1..3), [32767, 32767]);
        let bytes = vec![11u8, 48, 85, 122, 159, 196, 233, 14];
        let sound = Sound::new(SampleFormat { sample: Sample::U8, planar: true }, 8000., 4, 2, Arc::new(bytes)).unwrap();
        assert_eq!(ints(&sound, S16, 0, 0..4), [-29952, 7936, -20480, 17408, -11008, 26880, -1536, -29184]);
        assert_eq!(sound.duration(), 500);
        let mut small = [0; 3];
        assert!(!sound.copy_to(sound.format, 0, 0..4, &mut small));
        assert!(!sound.copy_to(sound.format, 2, 0..1, &mut small));
        assert!(!sound.copy_to(sound.format, 0, 3..5, &mut small));
    }
}
