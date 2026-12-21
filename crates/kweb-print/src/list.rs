//! WebRender's drawing list as a plain list of things to draw, each with where it is and
//! what it is cut off by, so that it can be gone through once for every sheet.

use std::collections::HashMap;

use euclid::default::{Box2D, Point2D, Transform2D, Transform3D, Vector2D};
use webrender_api::units::LayoutRect;
use webrender_api::{
    BorderDetails, BorderRadius, BoxShadowDisplayItem, BuiltDisplayList, ClipChainId, ClipId, ClipMode, ColorF, CommonItemProperties, ConicGradient,
    DisplayItem, FilterOp, Gradient, GradientStop, ImageKey, LineDisplayItem, MixBlendMode, NinePatchBorder, NinePatchBorderSource, NormalBorder, PipelineId,
    PrimitiveFlags, PropertyBinding, RadialGradient, ReferenceTransformBinding, Shadow, SpatialId, SpatialTreeItem, YuvData,
};

use crate::Picture;

pub type Rect = Box2D<f32>;
pub type Affine = Transform2D<f32>;

/// A coordinate space of the list.
#[derive(Clone, Copy)]
pub struct Space {
    /// From it to the document.
    pub to_document: Affine,
    /// Whether it moves with the document from sheet to sheet, or is held by the sheet
    /// (`position: fixed`).
    pub moves: bool,
    /// Whether what is in it is seen from behind.
    pub from_behind: bool,
}

/// One clip: what is drawn is cut to all of a chain's.
pub struct Clip {
    pub space: usize,
    pub shape: ClipShape,
}

pub enum ClipShape {
    Rect(Rect),
    Rounded(Rect, BorderRadius),
    /// All but this.
    Outside(Rect, BorderRadius),
    Mask(ImageKey, Rect),
}

pub enum Fill {
    Color(ColorF),
    Linear(Gradient, Vec<GradientStop>),
    Radial(RadialGradient, Vec<GradientStop>),
    Conic(ConicGradient, Vec<GradientStop>),
    Image(ImageKey, bool),
}

pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

pub enum Kind {
    /// A box filled with one thing, or with tiles of it: the size of a tile and what is
    /// between two.
    Fill(Rect, Fill, Option<(Vector2D<f32>, Vector2D<f32>)>),
    Text {
        /// Of `Picture::texts`, and its first glyph there.
        text: usize,
        first: usize,
        glyphs: Vec<Glyph>,
        color: ColorF,
        /// A shadow: a shape, not text.
        shape_only: bool,
    },
    Line(LineDisplayItem),
    Border(Rect, [f32; 4], NormalBorder),
    NinePatch(Rect, [f32; 4], NinePatchBorder, Fill),
    Shadow(BoxShadowDisplayItem),
    Frame(PipelineId, Rect),
    /// Up to its `End`, drawn as one; the item its end is at.
    Group(Group, usize),
    End,
}

pub struct Group {
    pub opacity: f32,
    pub blend: MixBlendMode,
    pub colors: Vec<ColorChange>,
    pub isolated: bool,
}

pub struct Item {
    pub space: usize,
    /// Of `List::chains`.
    pub chain: Option<usize>,
    /// Cut to this too, in its own space.
    pub clip_rect: Option<Rect>,
    /// Where it is in the document.
    pub bounds: Rect,
    pub kind: Kind,
}

pub struct List {
    pub spaces: Vec<Space>,
    pub clips: Vec<Clip>,
    /// Chains of clips: the last, and the chain before it.
    pub chains: Vec<(Vec<usize>, Option<usize>)>,
    pub items: Vec<Item>,
}

/// A filter that changes colours: five columns of four, as WebRender has them.
#[derive(Clone, Copy)]
pub struct ColorChange([f32; 20]);

impl ColorChange {
    fn of(filter: &FilterOp) -> Option<ColorChange> {
        let lerp = |to: [[f32; 3]; 3], amount: f32| {
            let amount = amount.clamp(0., 1.);
            let mut matrix = [0.; 20];
            for column in 0..3 {
                for row in 0..3 {
                    let same = if column == row { 1. } else { 0. };
                    matrix[column * 4 + row] = same + (to[column][row] - same) * amount;
                }
            }
            matrix[15] = 1.;
            matrix
        };
        const GRAY: [[f32; 3]; 3] = [[0.2126; 3], [0.7152; 3], [0.0722; 3]];
        let matrix = match *filter {
            FilterOp::Grayscale(amount) => lerp(GRAY, amount),
            FilterOp::Sepia(amount) => lerp([[0.393, 0.349, 0.272], [0.769, 0.686, 0.534], [0.189, 0.168, 0.131]], amount),
            FilterOp::Saturate(amount) => {
                // (More than 1 goes away from gray.)
                let mut matrix = [0.; 20];
                for (column, gray) in GRAY.iter().enumerate() {
                    for (row, gray) in gray.iter().enumerate() {
                        let same = if column == row { 1. } else { 0. };
                        matrix[column * 4 + row] = gray + (same - gray) * amount;
                    }
                }
                matrix[15] = 1.;
                matrix
            }
            FilterOp::HueRotate(angle) => {
                let (sin, cos) = angle.sin_cos();
                #[rustfmt::skip]
                let matrix = [
                    0.2126 + cos * 0.7874 - sin * 0.2126, 0.2126 - cos * 0.2126 + sin * 0.143, 0.2126 - cos * 0.2126 - sin * 0.7874, 0.,
                    0.7152 - cos * 0.7152 - sin * 0.7152, 0.7152 + cos * 0.2848 + sin * 0.140, 0.7152 - cos * 0.7152 + sin * 0.7152, 0.,
                    0.0722 - cos * 0.0722 + sin * 0.9278, 0.0722 - cos * 0.0722 - sin * 0.283, 0.0722 + cos * 0.9278 + sin * 0.0722, 0.,
                    0., 0., 0., 1.,
                    0., 0., 0., 0.,
                ];
                matrix
            }
            FilterOp::Brightness(amount) => Self::scaled(amount, 0.),
            FilterOp::Contrast(amount) => Self::scaled(amount, 0.5 - 0.5 * amount),
            FilterOp::Invert(amount) => Self::scaled(1. - 2. * amount.clamp(0., 1.), amount.clamp(0., 1.)),
            FilterOp::ColorMatrix(matrix) => matrix,
            _ => return None,
        };
        Some(ColorChange(matrix))
    }

    fn scaled(by: f32, plus: f32) -> [f32; 20] {
        let mut matrix = [0.; 20];
        for color in 0..3 {
            matrix[color * 5] = by;
            matrix[16 + color] = plus;
        }
        matrix[15] = 1.;
        matrix
    }

    pub fn apply(&self, color: ColorF) -> ColorF {
        let from = [color.r, color.g, color.b, color.a, 1.];
        let to = |row: usize| (0..5).map(|column| from[column] * self.0[column * 4 + row]).sum::<f32>().clamp(0., 1.);
        ColorF::new(to(0), to(1), to(2), to(3))
    }
}

pub fn rect(rect: &LayoutRect) -> Rect {
    Rect::new(Point2D::new(rect.min.x, rect.min.y), Point2D::new(rect.max.x, rect.max.y))
}

/// The box around a box that is in another space.
pub fn around(transform: &Affine, rect: &Rect) -> Rect {
    transform.outer_transformed_box(rect)
}

fn value<T: Copy>(binding: &PropertyBinding<T>) -> T {
    match binding {
        PropertyBinding::Value(value) => *value,
        PropertyBinding::Binding(_, value) => *value,
    }
}

fn spaces(picture: &Picture) -> (Vec<Space>, HashMap<SpatialId, usize>) {
    let root_frame = SpatialId::root_reference_frame(picture.pipeline);
    let root_scroll = SpatialId::root_scroll_node(picture.pipeline);
    let mut whole: Vec<(Transform3D<f32>, bool)> = vec![(Transform3D::identity(), false), (Transform3D::identity(), true)];
    let mut known = HashMap::from([(root_frame, 0), (root_scroll, 1)]);
    picture.list.iter_spatial_tree(|item| {
        let (id, parent, transform) = match item {
            SpatialTreeItem::ScrollFrame(frame) => {
                let by = picture.scrolled.get(&frame.external_id).copied().unwrap_or_default();
                (frame.scroll_frame_id, frame.parent_space, Transform3D::translation(-by.x, -by.y, 0.))
            }
            SpatialTreeItem::ReferenceFrame(frame) => {
                let own = match &frame.reference_frame.transform {
                    ReferenceTransformBinding::Static { binding } => value(binding).to_untyped(),
                    ReferenceTransformBinding::Computed { .. } => Transform3D::identity(),
                };
                (frame.reference_frame.id, frame.parent_spatial_id, own.then(&Transform3D::translation(frame.origin.x, frame.origin.y, 0.)))
            }
            // (A sheet does not scroll: a sticky box is where it is without.)
            SpatialTreeItem::StickyFrame(frame) => (frame.id, frame.parent_spatial_id, Transform3D::identity()),
            SpatialTreeItem::Invalid => return,
        };
        if known.contains_key(&id) {
            return;
        }
        let (parent, moves) = whole[known.get(&parent).copied().unwrap_or(0)];
        known.insert(id, whole.len());
        whole.push((transform.then(&parent), moves));
    });
    let spaces = whole
        .iter()
        .map(|(transform, moves)| {
            // (Of a perspective, what it does at the box's own corner.)
            let w = if transform.m44.abs() < 1e-6 { 1. } else { transform.m44 };
            Space {
                to_document: Affine::new(transform.m11 / w, transform.m12 / w, transform.m21 / w, transform.m22 / w, transform.m41 / w, transform.m42 / w),
                moves: *moves,
                from_behind: transform.is_backface_visible(),
            }
        })
        .collect();
    (spaces, known)
}

/// The spaces by the list's own numbers, for what was noted beside it.
pub fn space_ids(picture: &Picture) -> HashMap<SpatialId, usize> {
    spaces(picture).1
}

/// Text and lines that a `text-shadow` is of, until all are known.
struct Shadowed {
    shadows: Vec<Shadow>,
    items: Vec<Item>,
}

struct Reader {
    spaces: Vec<Space>,
    space_of: HashMap<SpatialId, usize>,
    chains: Vec<(Vec<usize>, Option<usize>)>,
    chain_of: HashMap<ClipChainId, usize>,
    items: Vec<Item>,
    /// The groups open now.
    groups: Vec<usize>,
    shadowed: Option<Shadowed>,
}

pub fn read(picture: &Picture) -> List {
    let (spaces, space_of) = spaces(picture);
    let mut reader = Reader { spaces, space_of, chains: vec![], chain_of: HashMap::new(), items: vec![], groups: vec![], shadowed: None };
    let mut clips = vec![];
    let mut clip_of: HashMap<ClipId, usize> = HashMap::new();
    let mut text = (0, 0);
    // (The stops of a gradient that a border is drawn with come before it.)
    let list: &BuiltDisplayList = &picture.list;
    let mut iter = list.iter();
    while let Some(item) = iter.next() {
        let stops = || item.gradient_stops().iter().collect::<Vec<_>>();
        match item.item() {
            DisplayItem::RectClip(clip) => {
                clip_of.insert(clip.id, clips.len());
                clips.push(Clip { space: reader.space(clip.spatial_id), shape: ClipShape::Rect(rect(&clip.clip_rect)) });
            }
            DisplayItem::RoundedRectClip(clip) => {
                clip_of.insert(clip.id, clips.len());
                let (area, radii) = (rect(&clip.clip.rect), clip.clip.radii);
                clips.push(Clip {
                    space: reader.space(clip.spatial_id),
                    shape: match clip.clip.mode {
                        ClipMode::Clip => ClipShape::Rounded(area, radii),
                        ClipMode::ClipOut => ClipShape::Outside(area, radii),
                    },
                });
            }
            DisplayItem::ImageMaskClip(clip) => {
                clip_of.insert(clip.id, clips.len());
                clips.push(Clip { space: reader.space(clip.spatial_id), shape: ClipShape::Mask(clip.image_mask.image, rect(&clip.image_mask.rect)) });
            }
            DisplayItem::ClipChain(chain) => {
                let own = item.clip_chain_items().iter().filter_map(|id| clip_of.get(&id).copied()).collect();
                let parent = chain.parent.and_then(|parent| reader.chain_of.get(&parent).copied());
                reader.chain_of.insert(chain.id, reader.chains.len());
                reader.chains.push((own, parent));
            }
            DisplayItem::Rectangle(filled) => {
                let color = value(&filled.color);
                if color.a > 0. {
                    reader.add(&filled.common, Kind::Fill(rect(&filled.bounds), Fill::Color(color), None));
                }
            }
            DisplayItem::Text(drawn) => {
                let glyphs: Vec<Glyph> = item.glyphs().iter().map(|glyph| Glyph { id: glyph.index, x: glyph.point.x, y: glyph.point.y }).collect();
                while picture.texts.get(text.0).is_some_and(|known| known.parts.len() <= text.1) {
                    text = (text.0 + 1, 0);
                }
                let (at, first) = text;
                text.1 += glyphs.len();
                if picture.texts.get(at).is_none() || drawn.color.a <= 0. && reader.shadowed.is_none() {
                    continue;
                }
                reader.add(&drawn.common, Kind::Text { text: at, first, glyphs, color: drawn.color, shape_only: false });
            }
            DisplayItem::Line(line) => reader.add(&line.common, Kind::Line(*line)),
            DisplayItem::Border(border) => {
                let widths = [border.widths.top, border.widths.right, border.widths.bottom, border.widths.left];
                let kind = match border.details {
                    BorderDetails::Normal(normal) => Kind::Border(rect(&border.bounds), widths, normal),
                    BorderDetails::NinePatch(patch) => {
                        let fill = match patch.source {
                            NinePatchBorderSource::Image(key, _) => Fill::Image(key, true),
                            NinePatchBorderSource::Gradient(gradient) => Fill::Linear(gradient, stops()),
                            NinePatchBorderSource::RadialGradient(gradient) => Fill::Radial(gradient, stops()),
                            NinePatchBorderSource::ConicGradient(gradient) => Fill::Conic(gradient, stops()),
                        };
                        Kind::NinePatch(rect(&border.bounds), widths, patch, fill)
                    }
                };
                reader.add(&border.common, kind);
            }
            DisplayItem::BoxShadow(shadow) => reader.add(&shadow.common, Kind::Shadow(*shadow)),
            DisplayItem::Gradient(filled) => {
                let tiles = tiles(&filled.bounds, filled.tile_size, filled.tile_spacing);
                reader.add(&filled.common, Kind::Fill(rect(&filled.bounds), Fill::Linear(filled.gradient, stops()), tiles));
            }
            DisplayItem::RadialGradient(filled) => {
                let tiles = tiles(&filled.bounds, filled.tile_size, filled.tile_spacing);
                reader.add(&filled.common, Kind::Fill(rect(&filled.bounds), Fill::Radial(filled.gradient, stops()), tiles));
            }
            DisplayItem::ConicGradient(filled) => {
                let tiles = tiles(&filled.bounds, filled.tile_size, filled.tile_spacing);
                reader.add(&filled.common, Kind::Fill(rect(&filled.bounds), Fill::Conic(filled.gradient, stops()), tiles));
            }
            DisplayItem::Image(image) => {
                let smooth = image.image_rendering != webrender_api::ImageRendering::Pixelated;
                reader.add(&image.common, Kind::Fill(rect(&image.bounds), Fill::Image(image.image_key, smooth), None));
            }
            DisplayItem::RepeatingImage(image) => {
                let smooth = image.image_rendering != webrender_api::ImageRendering::Pixelated;
                let tiles = Some((image.stretch_size.to_vector().to_untyped(), image.tile_spacing.to_vector().to_untyped()));
                reader.add(&image.common, Kind::Fill(rect(&image.bounds), Fill::Image(image.image_key, smooth), tiles));
            }
            DisplayItem::YuvImage(image) => {
                let (YuvData::NV12(key, _) | YuvData::P010(key, _) | YuvData::NV16(key, _) | YuvData::PlanarYCbCr(key, _, _) | YuvData::InterleavedYCbCr(key)) =
                    image.yuv_data;
                reader.add(&image.common, Kind::Fill(rect(&image.bounds), Fill::Image(key, true), None));
            }
            DisplayItem::Iframe(frame) => {
                let common = CommonItemProperties::new(frame.clip_rect, frame.space_and_clip);
                reader.add(&common, Kind::Frame(frame.pipeline_id, rect(&frame.bounds)));
            }
            DisplayItem::PushStackingContext(pushed) => {
                let mut group = Group { opacity: 1., blend: pushed.stacking_context.mix_blend_mode, colors: vec![], isolated: false };
                for filter in item.filters().iter() {
                    match filter {
                        FilterOp::Opacity(_, opacity) => group.opacity *= opacity,
                        filter => group.colors.extend(ColorChange::of(&filter)),
                    }
                }
                group.isolated = pushed.stacking_context.flags.contains(webrender_api::StackingContextFlags::IS_BLEND_CONTAINER);
                let chain = pushed.stacking_context.clip_chain_id.and_then(|chain| reader.chain_of.get(&chain).copied());
                let space = reader.space(pushed.spatial_id);
                reader.groups.push(reader.items.len());
                reader.items.push(Item { space, chain, clip_rect: None, bounds: Rect::zero(), kind: Kind::Group(group, 0) });
            }
            DisplayItem::PopStackingContext => reader.end_group(),
            DisplayItem::PushShadow(pushed) => {
                reader.shadowed.get_or_insert_with(|| Shadowed { shadows: vec![], items: vec![] }).shadows.push(pushed.shadow);
            }
            DisplayItem::PopAllShadows => reader.end_shadows(),
            // (Where a click goes; the marks around frames, whose spaces are known; and
            // what a PDF cannot do to what is below.)
            DisplayItem::HitTest(_)
            | DisplayItem::BackdropFilter(_)
            | DisplayItem::PushReferenceFrame(_)
            | DisplayItem::PopReferenceFrame
            | DisplayItem::SetGradientStops
            | DisplayItem::SetFilterOps
            | DisplayItem::SetFilterData
            | DisplayItem::SetPoints
            | DisplayItem::DebugMarker(_) => {}
        }
    }
    reader.end_shadows();
    while !reader.groups.is_empty() {
        reader.end_group();
    }
    List { spaces: reader.spaces, clips, chains: reader.chains, items: reader.items }
}

/// `None` if one tile covers the box.
fn tiles(bounds: &LayoutRect, size: webrender_api::units::LayoutSize, spacing: webrender_api::units::LayoutSize) -> Option<(Vector2D<f32>, Vector2D<f32>)> {
    let covers = size.width >= bounds.width() - 0.01 && size.height >= bounds.height() - 0.01;
    (!covers).then(|| (size.to_vector().to_untyped(), spacing.to_vector().to_untyped()))
}

impl Reader {
    fn space(&self, id: SpatialId) -> usize {
        self.space_of.get(&id).copied().unwrap_or(0)
    }

    fn add(&mut self, common: &CommonItemProperties, kind: Kind) {
        let space = self.space(common.spatial_id);
        if self.spaces[space].from_behind && !common.flags.contains(PrimitiveFlags::IS_BACKFACE_VISIBLE) {
            return;
        }
        let clip_rect = rect(&common.clip_rect);
        // Where it draws: within its clip, and most things within their own box.
        let (own, clipped) = match &kind {
            Kind::Fill(area, ..) => {
                let clipped = !clip_rect.contains_box(area);
                (area.intersection(&clip_rect), clipped)
            }
            // (Dots and waves are drawn from the start of the page on, so that those of one line
            // are in step, and cut to their part of it.)
            Kind::Line(line) => {
                let area = rect(&line.area);
                (area.intersection(&clip_rect), !clip_rect.contains_box(&area))
            }
            Kind::Border(area, ..) | Kind::NinePatch(area, ..) | Kind::Frame(_, area) => (area.intersection(&clip_rect), false),
            _ => (Some(clip_rect), false),
        };
        let Some(own) = own.filter(|own| !own.is_empty()) else {
            return;
        };
        let item = Item {
            space,
            chain: self.chain_of.get(&common.clip_chain_id).copied(),
            clip_rect: clipped.then_some(clip_rect),
            bounds: around(&self.spaces[space].to_document, &own),
            kind,
        };
        match &mut self.shadowed {
            Some(shadowed) => shadowed.items.push(item),
            None => self.items.push(item),
        }
    }

    fn end_group(&mut self) {
        let Some(start) = self.groups.pop() else {
            return;
        };
        let end = self.items.len();
        let bounds = self.items[start + 1..end].iter().map(|item| item.bounds).reduce(|all, bounds| all.union(&bounds)).unwrap_or_default();
        self.items.push(Item { space: self.items[start].space, chain: None, clip_rect: None, bounds, kind: Kind::End });
        self.items[start].bounds = bounds;
        if let Kind::Group(_, at) = &mut self.items[start].kind {
            *at = end;
        }
    }

    /// The shadows of what came since they were pushed, then that itself.
    fn end_shadows(&mut self) {
        let Some(shadowed) = self.shadowed.take() else {
            return;
        };
        for shadow in &shadowed.shadows {
            if shadow.color.a <= 0. {
                continue;
            }
            // A blur by the shape at a few places around, each a part as dense: a PDF has
            // none of its own, and a picture of the letters would not be sharp where the
            // blur is small.
            let blur = shadow.blur_radius;
            let places: Vec<(f32, f32)> = if blur < 0.75 {
                vec![(0., 0.)]
            } else {
                std::iter::once((0., 0.))
                    .chain((0..12).map(|at| {
                        let (sin, cos) = (at as f32 * std::f32::consts::FRAC_PI_6).sin_cos();
                        let far = blur * if at % 2 == 0 { 0.28 } else { 0.62 };
                        (cos * far, sin * far)
                    }))
                    .collect()
            };
            // (As much colour in all as the shape has: thin as letters are, the places lie
            // beside one another more than over one another.)
            let color = ColorF { a: shadow.color.a / places.len() as f32, ..shadow.color };
            for (x, y) in places {
                let by = Vector2D::new(shadow.offset.x + x, shadow.offset.y + y);
                for item in &shadowed.items {
                    let kind = match &item.kind {
                        Kind::Text { text, first, glyphs, color: _, shape_only: _ } => Kind::Text {
                            text: *text,
                            first: *first,
                            glyphs: glyphs.iter().map(|glyph| Glyph { id: glyph.id, x: glyph.x + by.x, y: glyph.y + by.y }).collect(),
                            color,
                            shape_only: true,
                        },
                        Kind::Line(line) => {
                            let mut line = *line;
                            line.area = line.area.translate(by.cast_unit());
                            line.color = color;
                            Kind::Line(line)
                        }
                        Kind::Fill(area, Fill::Color(_), _) => Kind::Fill(area.translate(by), Fill::Color(color), None),
                        _ => continue,
                    };
                    let reach = blur + by.x.abs().max(by.y.abs());
                    self.items.push(Item {
                        space: item.space,
                        chain: item.chain,
                        clip_rect: item.clip_rect.map(|clip| clip.translate(by)),
                        bounds: item.bounds.inflate(reach, reach),
                        kind,
                    });
                }
            }
        }
        self.items.extend(shadowed.items.into_iter().filter(|item| !matches!(&item.kind, Kind::Text { color, .. } if color.a <= 0.)));
    }
}
