//! Decodes a list of chunks, says what came of it and how long it took; or damages them again
//! and again to see that nothing worse than an error comes of it.
//!
//! `decode <list> [damage <rounds> [seed]]`. A list is text (target/kite-test/bg/wcdump.js
//! makes it of an MP4 or a WebM): "video|audio <codec> <width|rate> <height|channels>
//! <description in hex, or ->", then a line for each chunk: "key|delta <timestamp> <duration|->
//! <data in hex>".

use std::sync::Arc;
use std::time::Instant;

use kweb_codecs::{Area, AudioDecoder, AudioDecoderSettings, Chunk, Layout, Picture, Trouble, VideoDecoder, VideoDecoderSettings};

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2).filter_map(|at| u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).ok()).collect()
}

/// FNV-1a, as bg/wcdec1.js has it.
fn hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193))
}

fn planes(picture: &Picture) -> Vec<u8> {
    let (width, height) = (picture.width(), picture.height());
    let (mut layouts, mut size) = (Vec::new(), 0);
    for plane in picture.format().planes() {
        layouts.push(Layout { offset: size as u32, stride: plane.row(width) as u32 });
        size += plane.row(width) * plane.rows(height);
    }
    let mut out = vec![0; size];
    assert!(picture.copy_to(picture.format(), Area::whole(width, height), &layouts, &mut out));
    out
}

enum Decoder {
    Video(VideoDecoder),
    Audio(AudioDecoder),
}

#[derive(Default)]
struct Outcome {
    lines: Vec<String>,
    hashes: Vec<u8>,
    samples: Vec<f32>,
    count: usize,
}

impl Decoder {
    /// Decodes a chunk, or without one what is left.
    fn work(&mut self, chunk: Option<&Chunk>, outcome: &mut Outcome, look: bool) -> Result<(), Trouble> {
        match self {
            Self::Video(decoder) => {
                let decoded = match chunk {
                    Some(chunk) => decoder.decode(chunk, &Default::default(), &|| ())?,
                    None => decoder.drain()?,
                };
                for one in decoded {
                    outcome.count += 1;
                    if look {
                        let planes = planes(&one.picture);
                        outcome.hashes.extend(format!("{:x},", hash(&planes)).bytes());
                        let (width, height) = (one.picture.width(), one.picture.height());
                        outcome.lines.push(format!(
                            "{}/{:?} {:?} {width}x{height} as {:?} {:?} {:x}",
                            one.timestamp,
                            one.duration,
                            one.picture.format(),
                            one.display,
                            one.space,
                            hash(&planes)
                        ));
                    }
                }
            }
            Self::Audio(decoder) => {
                let heard = match chunk {
                    Some(chunk) => decoder.decode(chunk)?,
                    None => decoder.drain()?,
                };
                for one in heard {
                    outcome.count += 1;
                    outcome.lines.push(format!("{} {:?}", one.timestamp, one.sound));
                    outcome
                        .samples
                        .extend(one.sound.data().chunks_exact(4 * one.sound.channels as usize).map(|bytes| f32::from_le_bytes(bytes[..4].try_into().unwrap())));
                }
            }
        }
        Ok(())
    }
}

fn main() {
    env_logger::init();
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("the list");
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().expect("a first line").split(' ').collect();
    let description = (head[4] != "-").then(|| bytes(head[4]));
    let chunks: Vec<Chunk> = lines
        .map(|line| {
            let parts: Vec<&str> = line.split(' ').collect();
            Chunk { key: parts[0] == "key", timestamp: parts[1].parse().unwrap(), duration: parts[2].parse().ok(), data: Arc::new(bytes(parts[3])) }
        })
        .collect();
    let make = |description: Option<Vec<u8>>| {
        if head[0] == "video" {
            VideoDecoder::new(VideoDecoderSettings { codec: head[1].into(), description, ..Default::default() }).map(Decoder::Video)
        } else {
            let (rate, channels) = (head[2].parse().unwrap(), head[3].parse().unwrap());
            AudioDecoder::new(AudioDecoderSettings { codec: head[1].into(), rate, channels, description }).map(Decoder::Audio)
        }
    };
    if args.get(2).is_some_and(|word| word == "damage") {
        let rounds: u32 = args.get(3).and_then(|rounds| rounds.parse().ok()).unwrap_or(100);
        let mut seed: u64 = args.get(4).and_then(|seed| seed.parse().ok()).unwrap_or(1);
        let mut random = move |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below.max(1)
        };
        let (mut errors, mut out, mut refused) = (0, 0, 0);
        for _ in 0..rounds {
            let mut description = description.clone();
            if let Some(bytes) = description.as_mut().filter(|bytes| !bytes.is_empty()) {
                if random(4) == 0 {
                    let at = random(bytes.len());
                    bytes[at] = random(256) as u8;
                }
            }
            let Ok(mut decoder) = make(description) else {
                refused += 1;
                continue;
            };
            let mut outcome = Outcome::default();
            for chunk in chunks.iter().take(12) {
                let mut data = chunk.data.to_vec();
                if random(2) == 0 {
                    for _ in 0..=random(6) {
                        let within = if random(2) == 0 { data.len().min(40) } else { data.len() };
                        let at = random(within);
                        match random(4) {
                            0 => data[at] = random(256) as u8,
                            1 => data[at] ^= 1 << random(8),
                            2 => data.truncate(at + 1),
                            _ => data.insert(at, random(256) as u8),
                        }
                    }
                }
                let damaged = Chunk { data: Arc::new(data), ..chunk.clone() };
                if decoder.work(Some(&damaged), &mut outcome, true).is_err() {
                    errors += 1;
                    break;
                }
            }
            let _ = decoder.work(None, &mut outcome, true);
            out += outcome.count;
        }
        println!("{rounds} rounds: {errors} errors, {refused} refused, {out} came out");
        return;
    }
    let mut decoder = match make(description.clone()) {
        Ok(decoder) => decoder,
        Err(trouble) => return println!("no decoder: {trouble:?}"),
    };
    let mut outcome = Outcome::default();
    let result = chunks.iter().try_for_each(|chunk| decoder.work(Some(chunk), &mut outcome, true)).and_then(|()| decoder.work(None, &mut outcome, true));
    for line in outcome.lines.iter().take(3).chain(outcome.lines.last()) {
        println!("  {line}");
    }
    let loud = |part: &[f32]| (part.iter().map(|sample| sample * sample).sum::<f32>() / part.len().max(1) as f32).sqrt();
    println!(
        "{} of {} chunks, {result:?}, planes {:x}, {} samples, {:.3}",
        outcome.count,
        chunks.len(),
        hash(outcome.hashes.strip_suffix(b",").unwrap_or_default()),
        outcome.samples.len(),
        loud(&outcome.samples)
    );
    // Again after a flush, for the time.
    let began = Instant::now();
    let mut again = Outcome::default();
    let result = chunks.iter().try_for_each(|chunk| decoder.work(Some(chunk), &mut again, false)).and_then(|()| decoder.work(None, &mut again, false));
    println!("again: {} {result:?} in {:.2?}, {:.2?} each", again.count, began.elapsed(), began.elapsed() / chunks.len().max(1) as u32);
}
