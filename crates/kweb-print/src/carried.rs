//! A document laid out for paper, on its way from a page's process to Kite's, which writes it.

use std::sync::Arc;

use kweb_bridge::{Bytes, Question};
use serde::{Deserialize, Serialize};
use webrender_api::units::{LayoutPoint, LayoutVector2D};
use webrender_api::{BuiltDisplayList, BuiltDisplayListDescriptor, ColorF, DisplayListPayload, ExternalScrollId, ImageKey, PipelineId, SpatialId};

use crate::{Link, Mask, Sheet, Text};

/// (A question: the page's side stays until Kite has it. It may be large.)
pub(crate) static WRITE: Question<(u64, Document), ()> = Question::with_slow("write a PDF", |(job, document)| {
    let Some(done) = crate::given(job) else { return };
    let written = match document.unpacked() {
        Some(mut document) => crate::write(&mut document),
        None => Err("the page could not be read".into()),
    };
    let _ = done.send(written);
});

#[derive(Deserialize, Serialize)]
pub(crate) struct Document {
    title: String,
    language: Option<String>,
    picture: Picture,
    sheets: Vec<Sheet>,
    scale: f32,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Picture {
    items: Bytes,
    spatial_tree: Bytes,
    descriptor: BuiltDisplayListDescriptor,
    pipeline: PipelineId,
    texts: Vec<Text>,
    fonts: Vec<Font>,
    images: Vec<(ImageKey, Image)>,
    masks: Vec<(ImageKey, Mask)>,
    canvas: Option<ColorF>,
    scrolled: Vec<(ExternalScrollId, LayoutVector2D)>,
    links: Vec<Link>,
    places: Vec<(usize, (SpatialId, LayoutPoint))>,
    #[serde(deserialize_with = "frames")]
    frames: Vec<(PipelineId, Picture)>,
    awaited: Vec<(PipelineId, crate::FrameNumber)>,
}

/// The frames of a picture, no deeper in one another than any page has them: they are read one
/// within the other, on a stack that has an end.
fn frames<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<(PipelineId, Picture)>, D::Error> {
    thread_local!(static WITHIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    let within = WITHIN.get();
    if within > 8 * crate::draw::MOST_DEPTH {
        return Err(serde::de::Error::custom("too many frames in one another"));
    }
    WITHIN.set(within + 1);
    let read = Vec::deserialize(from);
    WITHIN.set(within);
    read
}

#[derive(Deserialize, Serialize)]
struct Font {
    data: Bytes,
    index: u32,
    variations: Vec<([u8; 4], f32)>,
    bold: bool,
    slanted: bool,
}

#[derive(Deserialize, Serialize)]
enum Image {
    /// A photo, as the file that goes into the PDF.
    Jpeg(Bytes),
    Pixels {
        width: u32,
        height: u32,
        data: Bytes,
        bgra: bool,
    },
    /// Shapes that all have words in a PDF, as an SVG file.
    Shapes {
        svg: String,
        transform: [f32; 6],
        size: (f32, f32),
    },
}

impl Document {
    pub(crate) fn of(document: crate::Document) -> Self {
        let crate::Document { title, language, picture, sheets, scale } = document;
        Document { title, language, picture: Picture::of(picture), sheets, scale }
    }

    fn unpacked(self) -> Option<crate::Document> {
        let Document { title, language, picture, sheets, scale } = self;
        Some(crate::Document { title, language, picture: picture.unpacked()?, sheets, scale })
    }
}

impl Picture {
    pub(crate) fn of(picture: crate::Picture) -> Self {
        let (payload, descriptor) = picture.list.into_data();
        Picture {
            items: Bytes(payload.items_data),
            spatial_tree: Bytes(payload.spatial_tree),
            descriptor,
            pipeline: picture.pipeline,
            texts: picture.texts,
            fonts: picture
                .fonts
                .into_iter()
                .map(|font| Font {
                    data: Bytes((*font.data).as_ref().to_vec()),
                    index: font.index,
                    variations: font.variations,
                    bold: font.bold,
                    slanted: font.slanted,
                })
                .collect(),
            images: picture.images.into_iter().filter_map(|(key, image)| Some((key, Image::of(image)?))).collect(),
            masks: picture.masks.into_iter().collect(),
            canvas: picture.canvas,
            scrolled: picture.scrolled.into_iter().collect(),
            links: picture.links,
            places: picture.places.into_iter().collect(),
            frames: picture.frames.into_iter().map(|(id, frame)| (id, Picture::of(frame))).collect(),
            awaited: picture.awaited,
        }
    }

    pub(crate) fn unpacked(self) -> Option<crate::Picture> {
        let payload = DisplayListPayload { items_data: self.items.0, spatial_tree: self.spatial_tree.0 };
        Some(crate::Picture {
            list: BuiltDisplayList::from_data(payload, self.descriptor),
            pipeline: self.pipeline,
            texts: self.texts,
            fonts: self
                .fonts
                .into_iter()
                .map(|font| crate::Font { data: Arc::new(font.data.0), index: font.index, variations: font.variations, bold: font.bold, slanted: font.slanted })
                .collect(),
            images: self.images.into_iter().filter_map(|(key, image)| Some((key, image.unpacked()?))).collect(),
            masks: self.masks.into_iter().collect(),
            canvas: self.canvas,
            scrolled: self.scrolled.into_iter().collect(),
            links: self.links,
            places: self.places.into_iter().collect(),
            frames: self.frames.into_iter().filter_map(|(id, frame)| Some((id, frame.unpacked()?))).collect(),
            awaited: self.awaited,
        })
    }
}

impl Image {
    fn of(image: crate::Image) -> Option<Self> {
        let pixels = match image {
            crate::Image::Raster { file: Some(file), .. } if crate::draw::is_plain_jpeg(&file) => return Some(Image::Jpeg(Bytes(file.to_vec()))),
            crate::Image::Raster { pixels, .. } => pixels()?,
            crate::Image::Vector { tree, transform, size, is_whole, pixels } => {
                if is_whole && crate::svg::is_simple(tree.root()) {
                    let svg = tree.to_string(&usvg::WriteOptions::default());
                    return Some(Image::Shapes { svg, transform, size });
                }
                // (Four dots to a CSS pixel, as where it is drawn.)
                pixels(4.)?
            }
        };
        Some(Image::Pixels { width: pixels.width, height: pixels.height, data: Bytes(pixels.data), bgra: pixels.bgra })
    }

    fn unpacked(self) -> Option<crate::Image> {
        Some(match self {
            Image::Jpeg(file) => {
                let file = Arc::new(file.0);
                let own = file.clone();
                crate::Image::Raster { pixels: Box::new(move || decoded(&own)), file: Some(file) }
            }
            Image::Pixels { width, height, data, bgra } => {
                crate::Image::Raster { pixels: Box::new(move || Some(crate::Pixels { width, height, data: data.0.clone(), bgra })), file: None }
            }
            Image::Shapes { svg, transform, size } => {
                let tree = Arc::new(usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?);
                let own = tree.clone();
                let pixels = move |finer: f32| {
                    let (width, height) = ((size.0 * finer).ceil() as u32, (size.1 * finer).ceil() as u32);
                    let mut drawn = resvg::tiny_skia::Pixmap::new(width, height)?;
                    let [sx, ky, kx, sy, tx, ty] = transform;
                    let transform = resvg::tiny_skia::Transform::from_row(sx, ky, kx, sy, tx, ty).post_scale(finer, finer);
                    resvg::render(&own, transform, &mut drawn.as_mut());
                    Some(crate::Pixels { width, height, data: drawn.take(), bgra: false })
                };
                crate::Image::Vector { tree, transform, size, is_whole: true, pixels: Box::new(pixels) }
            }
        })
    }
}

/// A photo's pixels, for where the file itself does not do (seen through a filter).
fn decoded(file: &[u8]) -> Option<crate::Pixels> {
    let picture = image::load_from_memory_with_format(file, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    Some(crate::Pixels { width: picture.width(), height: picture.height(), data: picture.into_raw(), bgra: false })
}
