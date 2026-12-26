//! Encodes made-up pictures, decodes them again and says how far they are from what they
//! were, what the bitrate came to and how long it took.
//!
//! `encode [<codec> <width> <height> <pictures> [bitrate] [constant|variable|quantizer] [realtime] [layers]]`;
//! alone, a round of all video codecs. `encode sound`: a round of the sound codecs.

use std::sync::Arc;
use std::time::Instant;

use kweb_codecs::{
    Area, AudioDecoder, AudioDecoderSettings, AudioEncoder, AudioEncoderSettings, BitrateMode, Coded, ColorSpace, Given, OpusSettings, Picture, PixelFormat,
    SampleFormat, Sound, VideoDecoder, VideoDecoderSettings, VideoEncoder, VideoEncoderSettings,
};

/// A slope with a square that moves, and some noise.
fn picture(width: u32, height: u32, at: u32) -> Picture {
    let mut bytes = Vec::with_capacity((width * height * 3 / 2) as usize);
    let mut noise = at.wrapping_mul(7919);
    for y in 0..height {
        for x in 0..width {
            noise = noise.wrapping_mul(1103515245).wrapping_add(12345);
            let square = (x + 1000 - at * 5) % 1000 < 60 && (40..100).contains(&y);
            bytes.push(if square { 220 } else { (50 + x * 120 / width + ((noise >> 16) & 3)) as u8 });
        }
    }
    for plane in 0..2 {
        for y in 0..height.div_ceil(2) {
            for x in 0..width.div_ceil(2) {
                bytes.push((100 + if plane == 0 { y * 100 / height } else { x * 100 / width } + at % 8) as u8);
            }
        }
    }
    Picture::packed(PixelFormat::I420, width, height, bytes, false).expect("a picture")
}

fn rgb(picture: &Picture) -> Vec<u8> {
    let (width, height) = (picture.width(), picture.height());
    let mut out = vec![0; (width * height * 4) as usize];
    assert!(picture.to_rgb(Area::whole(width, height), &ColorSpace::BT709, true, false, width as usize * 4, &mut out));
    out
}

fn far(one: &[u8], other: &[u8]) -> f64 {
    one.iter().zip(other).map(|(one, other)| f64::from(one.abs_diff(*other))).sum::<f64>() / one.len().max(1) as f64
}

fn decode(coded: &[&Coded], codec: &str) -> Result<Vec<(i64, Picture)>, String> {
    let description = coded.first().and_then(|first| first.config.as_ref()).and_then(|config| config.description.clone());
    let mut decoder = VideoDecoder::new(VideoDecoderSettings { codec: codec.into(), description, ..Default::default() }).map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    for one in coded {
        out.extend(decoder.decode(&one.chunk, &Default::default(), &|| ()).map_err(|error| error.to_string())?);
    }
    out.extend(decoder.drain().map_err(|error| error.to_string())?);
    Ok(out.into_iter().map(|one| (one.timestamp, one.picture)).collect())
}

fn go(settings: VideoEncoderSettings, count: u32) {
    let what = format!(
        "{} {}x{} {:?} {:?} realtime {} layers {}",
        settings.codec, settings.width, settings.height, settings.bitrate, settings.mode, settings.realtime, settings.layers
    );
    let codec = settings.codec.clone();
    let (width, height) = (settings.width, settings.height);
    let pictures: Vec<Arc<Picture>> = (0..count.min(30)).map(|at| Arc::new(picture(width, height, at))).collect();
    let mut encoder = match VideoEncoder::new(settings.clone()) {
        Ok(encoder) => encoder,
        Err(trouble) => return println!("{what}: {trouble:?}"),
    };
    let began = Instant::now();
    let mut coded: Vec<Coded> = Vec::new();
    for at in 0..count {
        let given = Given {
            picture: pictures[at as usize % pictures.len()].clone(),
            visible: Area::whole(width, height),
            space: ColorSpace::BT709,
            timestamp: i64::from(at) * 33_333,
            duration: Some(33_333),
            key: at == 7,
            quantizer: None,
        };
        match encoder.encode(&given) {
            Ok(more) => coded.extend(more),
            Err(trouble) => return println!("{what}: {trouble:?} at {at}"),
        }
    }
    let early = coded.len();
    match encoder.drain() {
        Ok(more) => coded.extend(more),
        Err(trouble) => println!("{what}: {trouble:?} at the end"),
    }
    let each = began.elapsed() / count;
    let bytes: usize = coded.iter().map(|one| one.chunk.data.len()).sum();
    let keys: Vec<usize> = coded.iter().enumerate().filter(|(_, one)| one.chunk.key).map(|(at, _)| at).collect();
    println!(
        "{what}: {early}+{} came, {each:.2?} each, {} kbit/s, keys {keys:?}, first {:02x?}",
        coded.len() - early,
        bytes as f64 * 8. / (f64::from(count) / 30.) / 1000.,
        &coded[0].chunk.data[..8.min(coded[0].chunk.data.len())]
    );
    let highest = settings.layers.max(1) - 1;
    for most in (0..=highest).rev() {
        let kept: Vec<&Coded> = coded.iter().filter(|one| one.layer.unwrap_or(0) <= most).collect();
        match decode(&kept, &codec) {
            Ok(back) => {
                let worst =
                    back.iter().map(|(stamp, picture)| far(&rgb(picture), &rgb(&pictures[(stamp / 33_333) as usize % pictures.len()]))).fold(0., f64::max);
                println!("    layers to {most}: {} of {} decoded, {:.1} away at worst", back.len(), kept.len(), worst);
            }
            Err(error) => println!("    layers to {most}: {error}"),
        }
    }
}

/// A tone for each channel, encoded and decoded again.
fn sound(settings: AudioEncoderSettings, frames: usize) {
    let what = format!("{settings:?}");
    let (rate, channels) = (settings.rate, settings.channels);
    let mut encoder = match AudioEncoder::new(settings.clone()) {
        Ok(encoder) => encoder,
        Err(trouble) => return println!("{what}: {trouble:?}"),
    };
    let mut coded = Vec::new();
    let tone = |channel: u32, at: f64| (at * f64::from(300 + channel * 100) * std::f64::consts::TAU).sin() * 0.3;
    for (index, start) in (0..frames).step_by(1000).enumerate() {
        let count = 1000.min(frames - start);
        let samples = (start..start + count).flat_map(|at| (0..channels).map(move |channel| tone(channel, at as f64 / f64::from(rate)) as f32));
        let bytes: Vec<u8> = samples.flat_map(f32::to_le_bytes).collect();
        let sound = Sound::new(SampleFormat::F32, rate as f32, count as u32, channels, Arc::new(bytes)).expect("sound");
        match encoder.encode(&sound, 5000 + index as i64) {
            Ok(more) => coded.extend(more),
            Err(trouble) => return println!("{what}: {trouble:?}"),
        }
    }
    let early = coded.len();
    coded.extend(encoder.drain().expect("the end"));
    let bits: usize = coded.iter().map(|one| one.chunk.data.len() * 8).sum();
    println!("{what}: {early}+{} packets, {:.0} bit/s", coded.len() - early, bits as f64 / (frames as f64 / f64::from(rate)));
    let times: Vec<_> = coded.iter().map(|one| (one.chunk.timestamp, one.chunk.duration.unwrap_or(0))).collect();
    println!("    {:?} ... {:?}, sum {}", &times[..4.min(times.len())], times.last(), times.iter().map(|time| time.1).sum::<u64>());
    let Some(config) = coded.first().and_then(|one| one.config.clone()) else { return println!("    no config") };
    let head = config.description.clone().unwrap_or_default();
    println!(
        "    {} Hz, {} channels, {} configs, {} bytes: {:02x?}",
        config.rate,
        config.channels,
        coded.iter().filter(|one| one.config.is_some()).count(),
        head.len(),
        &head[..30.min(head.len())]
    );
    let decoder =
        AudioDecoder::new(AudioDecoderSettings { codec: settings.codec, rate: config.rate, channels: config.channels, description: config.description });
    let mut decoder = match decoder {
        Ok(decoder) => decoder,
        Err(trouble) => return println!("    {trouble:?}"),
    };
    let mut back = Vec::new();
    for one in &coded {
        back.extend(decoder.decode(&one.chunk).expect("decoded"));
    }
    back.extend(decoder.drain().expect("decoded"));
    let mut samples = Vec::new();
    for heard in &back {
        samples.extend(heard.sound.data().chunks_exact(4).map(|b| f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))));
    }
    let out = f64::from(back[0].sound.rate);
    let count = back[0].sound.channels as usize;
    // How far each channel is from its tone, away from the ends.
    let far: Vec<String> = (0..count)
        .map(|channel| {
            let all = samples.len() / count;
            let sum: f64 = (all / 4..all / 2).map(|at| (samples[at * count + channel] - tone(channel as u32, at as f64 / out)).powi(2)).sum();
            format!("{:.3}", (sum / (all / 4) as f64).sqrt())
        })
        .collect();
    println!("    {} frames back at {out}, off by {}", samples.len() / count, far.join(" "));
}

fn sounds() {
    for codec in ["opus", "vorbis"] {
        for (rate, channels) in [
            (48000, 1),
            (48000, 2),
            (44100, 2),
            (11025, 1),
            (96000, 2),
            (48000, 3),
            (48000, 6),
            (48000, 8),
            (48000, 9),
            (48000, 64),
            (48000, 65),
            (3000, 1),
            (384000, 1),
        ] {
            sound(AudioEncoderSettings { codec: codec.into(), rate, channels, ..Default::default() }, rate as usize);
        }
        for (bitrate, constant) in [(6000, false), (510000, false), (64000, true), (64000, false), (1, false), (u64::MAX, true)] {
            sound(AudioEncoderSettings { codec: codec.into(), rate: 48000, channels: 2, bitrate: Some(bitrate), constant, ..Default::default() }, 48000);
        }
        sound(AudioEncoderSettings { codec: codec.into(), rate: 48000, channels: 2, ..Default::default() }, 10);
    }
    for packet in [2500, 5000, 10000, 40000, 60000] {
        let opus = OpusSettings { packet, ..Default::default() };
        sound(AudioEncoderSettings { codec: "opus".into(), rate: 48000, channels: 2, opus, ..Default::default() }, 48000);
    }
    let opus = OpusSettings { complexity: 0, lost: 100, spare: true, quiet: true, ..Default::default() };
    sound(AudioEncoderSettings { codec: "opus".into(), rate: 48000, channels: 1, opus, ..Default::default() }, 48000);
}

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usual = VideoEncoderSettings {
        codec: "vp8".into(),
        width: 320,
        height: 240,
        bitrate: Some(1_000_000),
        framerate: Some(30.),
        mode: BitrateMode::Variable,
        realtime: false,
        layers: 1,
        annex_b: false,
    };
    if args.first().is_some_and(|arg| arg == "sound") {
        return sounds();
    }
    if args.len() >= 4 {
        let has = |word: &str| args.iter().any(|arg| arg == word);
        let mode = if has("constant") {
            BitrateMode::Constant
        } else if has("quantizer") {
            BitrateMode::Quantizer
        } else {
            BitrateMode::Variable
        };
        let settings = VideoEncoderSettings {
            codec: args[0].clone(),
            width: args[1].parse().unwrap(),
            height: args[2].parse().unwrap(),
            bitrate: args.get(4).and_then(|bits| bits.parse().ok()),
            mode,
            realtime: has("realtime"),
            layers: if has("L1T3") {
                3
            } else if has("L1T2") {
                2
            } else {
                1
            },
            annex_b: has("annexb"),
            ..usual
        };
        return go(settings, args[3].parse().unwrap());
    }
    for codec in [
        "vp8",
        "vp09.00.10.08",
        "vp09.02.10.10",
        "vp09.01.10.08",
        "av01.0.04M.08",
        "av01.0.04M.10",
        "avc1.42001f",
        "avc1.4d001f",
        "avc1.64001f",
        "avc1.42000a",
        "avc3.64001f",
    ] {
        for realtime in [false, true] {
            go(VideoEncoderSettings { codec: codec.into(), realtime, ..usual.clone() }, 40);
        }
        for mode in [BitrateMode::Constant, BitrateMode::Quantizer] {
            go(VideoEncoderSettings { codec: codec.into(), mode, realtime: true, ..usual.clone() }, 40);
        }
        for layers in [2, 3] {
            go(VideoEncoderSettings { codec: codec.into(), layers, realtime: true, ..usual.clone() }, 40);
        }
        for (width, height) in [(1, 1), (2, 2), (17, 33), (16, 16), (1920, 1080)] {
            go(VideoEncoderSettings { codec: codec.into(), width, height, realtime: true, bitrate: Some(4_000_000), ..usual.clone() }, 20);
        }
    }
}
