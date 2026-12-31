//! The document's list of things, sheet by sheet into the PDF.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use euclid::default::{Point2D, Vector2D};
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::blend::BlendMode;
use krilla::destination::XyzDestination;
use krilla::error::KrillaError;
use krilla::geom::{Point, Rect as PdfRect, Size, Transform};
use krilla::image::{BitsPerComponent, CustomImage, ImageColorspace};
use krilla::mask::{Mask, MaskType};
use krilla::metadata::Metadata;
use krilla::page::PageSettings;
use krilla::paint::{Fill as PdfFill, FillRule, LineCap, LinearGradient, Paint, Pattern, RadialGradient, SpreadMethod, Stop, SweepGradient};
use krilla::surface::Surface;
use krilla::text::{Font as PdfFont, Glyph as PdfGlyph, GlyphId, Tag};
use webrender_api::{BoxShadowClipMode, ColorF, ExtendMode, GradientStop, ImageKey, LineOrientation, LineStyle, MixBlendMode, PipelineId};

use crate::list::{around, read, Affine, ClipShape, ColorChange, Fill, Glyph, Item, Kind, List, Rect};
use crate::shapes::{color, fill_path, filled, part, rect_path, stroke_path, stroked, transform, Shape};
use crate::{border, shadow, Document, Image, LinkTo, Picture, Pixels};

/// A CSS pixel in the PDF's points.
const POINTS: f32 = 0.75;

/// How deep frames in frames are drawn.
pub(crate) const MOST_DEPTH: usize = 8;

/// How deep groups and masks in one another are drawn: what is in more of them is left out.
const MOST_WITHIN: usize = 1000;

/// How many masks that leave out what they share with what is below them ("exclude") are drawn as
/// that, one in another. Each takes twice what is below it; more would take for ever.
const MOST_DOUBLED: usize = 6;

/// What a PDF cannot hold, as it turned out: these fonts, whose letters are drawn as shapes,
/// and the files of pictures, which are drawn from their pixels.
#[derive(Default)]
struct Refused {
    fonts: Vec<PdfFont>,
    files: bool,
}

pub fn write(document: &Document) -> Result<Vec<u8>, String> {
    let mut refused = Refused::default();
    loop {
        // (The library looks into a font and a picture only as it writes them.)
        match write_without(document, &refused) {
            Ok(pdf) => return Ok(pdf),
            Err(KrillaError::Font(font, _)) if !refused.fonts.contains(&font) && refused.fonts.len() < 64 => refused.fonts.push(font),
            Err(KrillaError::Image(..)) if !refused.files => refused.files = true,
            Err(error) => return Err(format!("{error:?}")),
        }
    }
}

fn write_without(document: &Document, refused: &Refused) -> Result<Vec<u8>, KrillaError> {
    let mut pdf = krilla::Document::new();
    let mut metadata = Metadata::new().creator("Kite".into()).producer("kweb".into());
    if !document.title.is_empty() {
        metadata = metadata.title(document.title.clone());
    }
    if let Some(language) = &document.language {
        metadata = metadata.language(language.clone());
    }
    pdf.set_metadata(metadata);

    let main = Drawn::new(&document.picture, refused);
    let links = main.links(0);
    let scale = document.scale;
    let height = |sheet: &crate::Sheet| sheet.until - sheet.from;
    for sheet in &document.sheets {
        let size = (sheet.width * POINTS, sheet.height * POINTS);
        let Some(settings) = PageSettings::from_wh(size.0, size.1) else {
            continue;
        };
        let mut page = pdf.start_page_with(settings);
        // From the layout's pixels to the sheet's points, its area's corner at the origin.
        let to_sheet = Affine::scale(scale * POINTS, scale * POINTS).then_translate(Vector2D::new(sheet.left * POINTS, sheet.top * POINTS));
        let to_layout = to_sheet.inverse().unwrap_or_default();
        // How far the area goes to the sides, in the layout's pixels: to the sheet's edges.
        let whole = around(&to_layout, &Rect::new(Point2D::zero(), Point2D::new(size.0, size.1)));
        let shown = Rect::new(Point2D::new(whole.min.x, sheet.at), Point2D::new(whole.max.x, sheet.at + height(sheet)));

        let mut surface = page.surface();
        if let Some(canvas) = document.picture.canvas.filter(|canvas| canvas.a > 0.) {
            if let Some(path) = rect_path(&Rect::new(Point2D::zero(), Point2D::new(size.0, size.1))) {
                fill_path(&mut surface, &path, filled(canvas, FillRule::NonZero));
            }
        }
        surface.push_transform(&transform(&to_sheet));
        let part = Part {
            moved: Vector2D::new(0., sheet.at - sheet.from),
            shown,
            held: Some(whole),
            // (What a line has beyond itself: marks set high, underlines.)
            lines: sheet.lines.iter().map(|line| (crate::list::rect(line).inflate(3., 6.), (line.min.y + line.max.y) / 2.)).collect(),
        };
        main.draw(&mut surface, &part, 0);
        for again in &sheet.again {
            let area = Rect::new(Point2D::new(again.part.min.x, again.at), Point2D::new(again.part.max.x, again.at + again.part.height()));
            main.draw(&mut surface, &Part { moved: Vector2D::new(0., again.at - again.part.min.y), shown: area, held: None, lines: vec![] }, 0);
        }
        surface.pop();
        surface.push_transform(&Transform::from_scale(POINTS, POINTS));
        for label in &sheet.labels {
            let glyphs: Vec<Glyph> = label.glyphs.iter().map(|(id, x, y)| Glyph { id: *id, x: *x, y: *y }).collect();
            main.draw_text(&mut surface, label.text, 0, &glyphs, label.color, false);
        }
        surface.pop();
        surface.finish();

        for (area, moves, to) in &links {
            let area = if *moves { area.translate(part.moved).intersection(&shown) } else { area.intersection(&whole) };
            let Some(area) = area.filter(|area| area.width() > 0.5 && area.height() > 0.5) else {
                continue;
            };
            let area = around(&to_sheet, &area);
            let Some(area) = PdfRect::from_ltrb(area.min.x, area.min.y, area.max.x, area.max.y) else {
                continue;
            };
            let target = match to {
                LinkTo::Address(address) => Target::Action(Action::Link(LinkAction::new(address.clone()))),
                LinkTo::Place(place) => {
                    let Some((space, point)) = document.picture.places.get(place) else {
                        continue;
                    };
                    let Some(space) = main.space_of(*space) else {
                        continue;
                    };
                    let place = space.to_document.transform_point(point.to_untyped());
                    let on = document.sheets.iter().position(|sheet| place.y < sheet.until).unwrap_or(document.sheets.len() - 1);
                    let sheet = &document.sheets[on];
                    let down = (place.y - sheet.from).max(0.) + sheet.at;
                    let point = Point::from_xy(0., (sheet.top + down * scale) * POINTS);
                    Target::Destination(XyzDestination::new(on, point).into())
                }
            };
            page.add_annotation(Annotation::new_link(LinkAnnotation::new(area, target), None));
        }
        page.finish();
    }
    pdf.finish()
}

/// Which part of a document is drawn, and where.
struct Part {
    /// How far what moves with the document is moved.
    moved: Vector2D<f32>,
    /// Where that is seen, after it.
    shown: Rect,
    /// Where what is held by the sheet is seen; `None` leaves it out.
    held: Option<Rect>,
    /// The lines that its edges go through, with all they have, and where their middle is.
    lines: Vec<(Rect, f32)>,
}

impl Part {
    /// Whether a height in the document is on this part of it.
    fn has(&self, y: f32) -> bool {
        let y = y + self.moved.y;
        self.shown.min.y <= y && y < self.shown.max.y
    }
}

/// A document that is drawn, with what was made for it already.
struct Drawn<'a> {
    picture: &'a Picture,
    refused: &'a Refused,
    list: List,
    spaces: HashMap<webrender_api::SpatialId, usize>,
    fonts: Vec<std::cell::OnceCell<Option<PdfFont>>>,
    images: std::cell::RefCell<HashMap<(ImageKey, bool), Option<krilla::image::Image>>>,
    shadows: std::cell::RefCell<HashMap<usize, Option<(Rect, krilla::image::Image)>>>,
    frames: HashMap<PipelineId, Drawn<'a>>,
    /// In how many groups and masks what is being drawn is, and in how many that are doubled.
    within: std::cell::Cell<usize>,
    doubled: std::cell::Cell<usize>,
}

impl<'a> Drawn<'a> {
    fn new(picture: &'a Picture, refused: &'a Refused) -> Self {
        Self {
            picture,
            refused,
            list: read(picture),
            spaces: crate::list::space_ids(picture),
            fonts: picture.fonts.iter().map(|_| Default::default()).collect(),
            images: Default::default(),
            shadows: Default::default(),
            within: Default::default(),
            doubled: Default::default(),
            frames: picture.frames.iter().map(|(id, frame)| (*id, Drawn::new(frame, refused))).collect(),
        }
    }

    fn space_of(&self, id: webrender_api::SpatialId) -> Option<crate::list::Space> {
        self.spaces.get(&id).map(|at| self.list.spaces[*at])
    }

    /// Its links and its frames': where in the document, whether that moves with it, and where
    /// they lead. (A link in a frame to a place in the frame leads nowhere on paper.)
    fn links(&self, depth: usize) -> Vec<(Rect, bool, &'a LinkTo)> {
        let mut links: Vec<(Rect, bool, &LinkTo)> = self
            .picture
            .links
            .iter()
            .filter(|link| depth == 0 || matches!(link.to, LinkTo::Address(_)))
            .filter_map(|link| {
                let space = self.space_of(link.space)?;
                Some((around(&space.to_document, &crate::list::rect(&link.rect)), space.moves, &link.to))
            })
            .collect();
        if depth >= MOST_DEPTH {
            return links;
        }
        for item in &self.list.items {
            let Kind::Frame(id, area) = &item.kind else {
                continue;
            };
            let Some(frame) = self.frames.get(id) else {
                continue;
            };
            let space = self.list.spaces[item.space];
            let all = Rect::new(Point2D::zero(), Point2D::new(area.width(), area.height()));
            links.extend(frame.links(depth + 1).into_iter().filter_map(|(link, _, to)| {
                let link = link.intersection(&all)?.translate(area.min.to_vector());
                Some((around(&space.to_document, &link), space.moves, to))
            }));
        }
        links
    }

    fn draw(&self, surface: &mut Surface<'_>, part: &Part, depth: usize) {
        self.draw_items(surface, part, 0..self.list.items.len(), &mut vec![], depth);
    }

    fn draw_items(&self, surface: &mut Surface<'_>, part: &Part, items: Range<usize>, colors: &mut Vec<Vec<ColorChange>>, depth: usize) {
        let within = self.within.get();
        if within < MOST_WITHIN {
            self.within.set(within + 1);
            self.draw_items_within(surface, part, items, colors, depth);
            self.within.set(within);
        }
    }

    fn draw_items_within(&self, surface: &mut Surface<'_>, part: &Part, items: Range<usize>, colors: &mut Vec<Vec<ColorChange>>, depth: usize) {
        // What is masked is drawn through what its mask (the last thing in its group) lets
        // through; the layers of a mask likewise through one another.
        if let Some((mask, end, operator)) = self.last_mask(items.clone()) {
            let (below, above) = (items.start..mask, mask + 1..end);
            let mut through = |of: &Range<usize>, inverted: bool, what: &Range<usize>| {
                let mask = self.mask(surface, part, of.clone(), inverted, depth);
                surface.push_mask(mask);
                self.draw_items(surface, part, what.clone(), colors, depth);
                surface.pop();
            };
            match operator {
                MixBlendMode::MaskSubtract => through(&below, true, &above),
                MixBlendMode::MaskExclude => {
                    let doubled = self.doubled.get();
                    self.doubled.set(doubled + 1);
                    through(&above, true, &below);
                    if doubled < MOST_DOUBLED {
                        through(&below, true, &above);
                    }
                    self.doubled.set(doubled);
                }
                _ => through(&above, false, &below),
            }
            self.draw_items(surface, part, end + 1..items.end, colors, depth);
            return;
        }
        let mut chain: Option<(Option<usize>, bool, bool)> = None;
        let mut pushed = 0;
        let mut at = items.start;
        while at < items.end {
            let item = &self.list.items[at];
            let next = match &item.kind {
                Kind::Group(_, end) => end + 1,
                _ => at + 1,
            };
            // (A group is of things that move and things that do not, maybe.)
            let grouped = matches!(item.kind, Kind::Group(..));
            let space = self.list.spaces[item.space];
            let seen = |moves: bool| {
                if moves {
                    item.bounds.translate(part.moved).intersects(&part.shown)
                } else {
                    part.held.is_some_and(|held| item.bounds.intersects(&held))
                }
            };
            // Text is not cut in two between sheets, where a line had to be: the line is on the
            // one that has its middle, whole. So is a text that is in no line known here.
            let on_a_line =
                (space.moves && !grouped).then(|| part.lines.iter().find(|(line, _)| line.contains_box(&item.bounds))).flatten().map(|(_, middle)| *middle);
            let on_itself = || {
                let Kind::Text { text, glyphs, .. } = &item.kind else {
                    return None;
                };
                let bounds = item.bounds.translate(part.moved);
                let first = glyphs.first().filter(|_| space.moves && (bounds.min.y < part.shown.min.y || bounds.max.y > part.shown.max.y))?;
                let up = self.picture.texts[*text].size * 0.35;
                Some(space.to_document.transform_point(Point2D::new(first.x, first.y - up)).y)
            };
            let middle = on_a_line.or_else(on_itself);
            let is_seen = match middle {
                Some(middle) => part.has(middle),
                None => seen(space.moves) || grouped && seen(!space.moves),
            };
            if !is_seen {
                at = next;
                continue;
            }
            let to_part = space.moves && !grouped && middle.is_none();
            // (The clips of a group are of its own space; what is in it has them too.)
            let wanted = (item.chain, space.moves, to_part);
            if chain != Some(wanted) {
                for _ in 0..pushed {
                    surface.pop();
                }
                pushed = self.push_clips(surface, part, item.chain, to_part);
                chain = Some(wanted);
            }
            match &item.kind {
                Kind::Group(group, end) => {
                    let before = begin_group(surface, group);
                    if !group.colors.is_empty() {
                        colors.push(group.colors.clone());
                    }
                    self.draw_items(surface, part, at + 1..*end, colors, depth);
                    if !group.colors.is_empty() {
                        colors.pop();
                    }
                    for _ in 0..before {
                        surface.pop();
                    }
                }
                Kind::End => {}
                _ => {
                    let mut own = space.to_document;
                    if space.moves {
                        own = own.then_translate(part.moved);
                    }
                    surface.push_transform(&transform(&own));
                    let clipped = item.clip_rect.as_ref().and_then(rect_path);
                    if let Some(clip) = &clipped {
                        surface.push_clip_path(clip, &FillRule::NonZero);
                    }
                    self.draw_item(surface, at, item, colors, depth);
                    if clipped.is_some() {
                        surface.pop();
                    }
                    surface.pop();
                }
            }
            at = next;
        }
        for _ in 0..pushed {
            surface.pop();
        }
    }

    /// The last of the groups among these (not in others of them) that is a mask for what is
    /// before it: where it begins, where it ends, and how the two are put together.
    fn last_mask(&self, items: Range<usize>) -> Option<(usize, usize, MixBlendMode)> {
        let mut found = None;
        let mut at = items.start;
        while at < items.end {
            let Kind::Group(group, end) = &self.list.items[at].kind else {
                at += 1;
                continue;
            };
            if matches!(group.blend, MixBlendMode::MaskIntersect | MixBlendMode::MaskSubtract | MixBlendMode::MaskExclude) {
                found = Some((at, *end, group.blend));
            }
            at = end + 1;
        }
        found
    }

    /// A mask that lets through what these things cover, or what they do not.
    fn mask(&self, surface: &mut Surface<'_>, part: &Part, items: Range<usize>, inverted: bool, depth: usize) -> Mask {
        let mut builder = surface.stream_builder();
        let mut within = builder.surface();
        if inverted {
            // White, and black where they are: by how light it is.
            let all = part.held.map_or(part.shown, |held| held.union(&part.shown));
            let all = rect_path(&all.inflate(1., 1.));
            let fill = |within: &mut Surface<'_>, color| {
                if let Some(all) = &all {
                    fill_path(within, all, filled(color, FillRule::NonZero));
                }
            };
            fill(&mut within, ColorF::WHITE);
            let covered = self.mask(&mut within, part, items, false, depth);
            within.push_mask(covered);
            fill(&mut within, ColorF::BLACK);
            within.pop();
        } else {
            self.draw_items(&mut within, part, items, &mut vec![], depth);
        }
        within.finish();
        Mask::new(builder.finish(), if inverted { MaskType::Luminosity } else { MaskType::Alpha })
    }

    /// Cuts what follows to the part of the sheet and to a chain of clips; how often to pop.
    fn push_clips(&self, surface: &mut Surface<'_>, part: &Part, chain: Option<usize>, to_part: bool) -> usize {
        let mut pushed = 0;
        if to_part {
            if let Some(path) = rect_path(&part.shown) {
                surface.push_clip_path(&path, &FillRule::NonZero);
                pushed += 1;
            }
        }
        let mut at = chain;
        while let Some(chain) = at {
            let (clips, before) = &self.list.chains[chain];
            for clip in clips {
                let clip = &self.list.clips[*clip];
                let space = self.list.spaces[clip.space];
                let mut to = space.to_document;
                if space.moves {
                    to = to.then_translate(part.moved);
                }
                let mut shape = Shape::through(&to);
                let mut rule = FillRule::NonZero;
                match &clip.shape {
                    ClipShape::Rect(rect) => {
                        // (Most cut nothing off this sheet.)
                        let flat = to.m12 == 0. && to.m21 == 0.;
                        if flat && around(&to, rect).contains_box(&part.held.unwrap_or(part.shown).union(&part.shown)) {
                            continue;
                        }
                        shape.rect(rect)
                    }
                    ClipShape::Rounded(rect, radii) => shape.rounded(rect, radii),
                    ClipShape::Outside(rect, radii) => {
                        rule = FillRule::EvenOdd;
                        shape.rect(&rect.inflate(20000., 20000.));
                        shape.rounded(rect, radii);
                    }
                    ClipShape::Mask(key, rect) => {
                        let Some(mask) = self.picture.masks.get(key) else {
                            continue;
                        };
                        if mask.evenodd {
                            rule = FillRule::EvenOdd;
                        }
                        let corners: Vec<_> = mask.corners.iter().map(|(x, y)| (rect.min.x + x, rect.min.y + y)).collect();
                        shape.polygon(&corners);
                    }
                }
                // (A clip of no size lets nothing through.)
                let path = shape.finish().or_else(|| rect_path(&Rect::new(Point2D::new(-2., -2.), Point2D::new(-1., -1.))));
                if let Some(path) = path {
                    surface.push_clip_path(&path, &rule);
                    pushed += 1;
                }
            }
            at = *before;
        }
        pushed
    }

    fn draw_item(&self, surface: &mut Surface<'_>, at: usize, item: &Item, colors: &[Vec<ColorChange>], depth: usize) {
        let change = |color: ColorF| colors.iter().rev().flatten().fold(color, |color, change| change.apply(color));
        match &item.kind {
            Kind::Fill(area, fill, tiles) => match tiles {
                Some((tile, gap)) => self.fill_tiles(surface, area, fill, *tile, *gap, colors),
                None => {
                    if let Fill::Color(of) = fill {
                        if let Some(path) = rect_path(area) {
                            fill_path(surface, &path, filled(change(*of), FillRule::NonZero));
                        }
                    } else {
                        surface.push_transform(&Transform::from_translate(area.min.x, area.min.y));
                        self.fill_one(surface, fill, area.width(), area.height(), colors);
                        surface.pop();
                    }
                }
            },
            Kind::Text { text, first, glyphs, color: of, shape_only } => self.draw_text(surface, *text, *first, glyphs, change(*of), *shape_only),
            Kind::Line(line) => draw_line(surface, line, change(line.color)),
            Kind::Border(area, widths, normal) => {
                let mut normal = *normal;
                for side in [&mut normal.top, &mut normal.right, &mut normal.bottom, &mut normal.left] {
                    side.color = change(side.color);
                }
                border::draw(surface, area, widths, &normal);
            }
            Kind::NinePatch(area, widths, patch, fill) => border::draw_patch(surface, area, widths, patch, |surface, width, height| {
                // (A gradient is made for the size the picture has.)
                let (own_width, own_height) = (patch.width as f32, patch.height as f32);
                if matches!(fill, Fill::Image(..)) {
                    return self.fill_one(surface, fill, width, height, colors);
                }
                surface.push_transform(&Transform::from_scale(width / own_width, height / own_height));
                self.fill_one(surface, fill, own_width, own_height, colors);
                surface.pop();
            }),
            Kind::Shadow(drawn) => self.draw_shadow(surface, at, drawn, change(drawn.color)),
            Kind::Frame(id, area) => {
                // (A frame in a frame in a frame … ends.)
                let Some(frame) = self.frames.get(id).filter(|_| depth < MOST_DEPTH) else {
                    return;
                };
                let Some(clip) = rect_path(area) else {
                    return;
                };
                surface.push_clip_path(&clip, &FillRule::NonZero);
                surface.push_transform(&Transform::from_translate(area.min.x, area.min.y));
                let all = Rect::new(Point2D::zero(), Point2D::new(area.width(), area.height()));
                if let Some(canvas) = frame.picture.canvas.filter(|canvas| canvas.a > 0.) {
                    if let Some(path) = rect_path(&all) {
                        fill_path(surface, &path, filled(change(canvas), FillRule::NonZero));
                    }
                }
                let mut colors = colors.to_vec();
                let part = Part { moved: Vector2D::zero(), shown: all, held: Some(all), lines: vec![] };
                frame.draw_items(surface, &part, 0..frame.list.items.len(), &mut colors, depth + 1);
                surface.pop();
                surface.pop();
            }
            Kind::Group(..) | Kind::End => {}
        }
    }

    /// Fills a box from the origin.
    fn fill_one(&self, surface: &mut Surface<'_>, fill: &Fill, width: f32, height: f32, colors: &[Vec<ColorChange>]) {
        let change = |color: ColorF| colors.iter().rev().flatten().fold(color, |color, change| change.apply(color));
        let stops = |stops: &[GradientStop]| -> Vec<Stop> {
            let mut least = 0f32;
            stops
                .iter()
                .map(|stop| {
                    let of = change(stop.color);
                    least = least.max(stop.offset);
                    Stop { offset: part(least), color: color(of).into(), opacity: part(of.a) }
                })
                .collect()
        };
        let spread = |mode: ExtendMode| match mode {
            ExtendMode::Clamp => SpreadMethod::Pad,
            ExtendMode::Repeat => SpreadMethod::Repeat,
        };
        let paint: Paint = match fill {
            Fill::Color(of) => color(change(*of)).into(),
            Fill::Linear(gradient, list) => LinearGradient {
                x1: gradient.start_point.x,
                y1: gradient.start_point.y,
                x2: gradient.end_point.x,
                y2: gradient.end_point.y,
                transform: Transform::identity(),
                spread_method: spread(gradient.extend_mode),
                stops: stops(list),
                anti_alias: false,
            }
            .into(),
            Fill::Radial(gradient, list) => {
                let radius = gradient.radius.width.max(0.001);
                let flat = Affine::translation(-gradient.center.x, -gradient.center.y)
                    .then_scale(1., gradient.radius.height.max(0.001) / radius)
                    .then_translate(gradient.center.to_vector().to_untyped());
                RadialGradient {
                    fx: gradient.center.x,
                    fy: gradient.center.y,
                    fr: gradient.start_offset * radius,
                    cx: gradient.center.x,
                    cy: gradient.center.y,
                    cr: gradient.end_offset * radius,
                    transform: transform(&flat),
                    spread_method: spread(gradient.extend_mode),
                    stops: stops(list),
                    anti_alias: false,
                }
                .into()
            }
            Fill::Conic(gradient, list) => {
                // (Its angles run from the top with the clock; the library's from the right.)
                let turned = Transform::from_rotate_at(gradient.angle.to_degrees() - 90., gradient.center.x, gradient.center.y);
                SweepGradient {
                    cx: gradient.center.x,
                    cy: gradient.center.y,
                    start_angle: gradient.start_offset * 360.,
                    end_angle: gradient.end_offset * 360.,
                    transform: turned,
                    spread_method: spread(gradient.extend_mode),
                    stops: stops(list),
                    anti_alias: false,
                }
                .into()
            }
            Fill::Image(key, _) if self.draw_shapes(surface, *key, width, height, &change) => return,
            Fill::Image(key, smooth) => {
                let Some(image) = self.image(*key, *smooth, colors) else {
                    return;
                };
                if let Some(size) = Size::from_wh(width, height) {
                    surface.draw_image(image, size);
                }
                return;
            }
        };
        let opacity = match fill {
            Fill::Color(of) => part(change(*of).a),
            _ => part(1.),
        };
        // (A gradient of one stop, or none: that colour, or nothing.)
        if let Fill::Linear(_, list) | Fill::Radial(_, list) | Fill::Conic(_, list) = fill {
            if list.len() < 2 {
                return;
            }
        }
        if let Some(path) = rect_path(&Rect::new(Point2D::zero(), Point2D::new(width, height))) {
            fill_path(surface, &path, PdfFill { paint, opacity, rule: FillRule::NonZero });
        }
    }

    fn fill_tiles(&self, surface: &mut Surface<'_>, area: &Rect, fill: &Fill, tile: Vector2D<f32>, gap: Vector2D<f32>, colors: &[Vec<ColorChange>]) {
        let step = tile + gap;
        if tile.x <= 0. || tile.y <= 0. || step.x <= 0. || step.y <= 0. {
            return;
        }
        let Some(path) = rect_path(area) else {
            return;
        };
        let (columns, rows) = ((area.width() / step.x).ceil(), (area.height() / step.y).ceil());
        if columns * rows <= 6. {
            surface.push_clip_path(&path, &FillRule::NonZero);
            for row in 0..rows as usize {
                for column in 0..columns as usize {
                    surface.push_transform(&Transform::from_translate(area.min.x + column as f32 * step.x, area.min.y + row as f32 * step.y));
                    self.fill_one(surface, fill, tile.x, tile.y, colors);
                    surface.pop();
                }
            }
            surface.pop();
            return;
        }
        let mut stream = surface.stream_builder();
        let mut one = stream.surface();
        self.fill_one(&mut one, fill, tile.x, tile.y, colors);
        one.finish();
        let pattern = Pattern { stream: stream.finish(), transform: Transform::from_translate(area.min.x, area.min.y), width: step.x, height: step.y };
        fill_path(surface, &path, PdfFill { paint: pattern.into(), opacity: part(1.), rule: FillRule::NonZero });
    }

    fn font(&self, at: usize) -> Option<PdfFont> {
        self.fonts
            .get(at)?
            .get_or_init(|| {
                let font = &self.picture.fonts[at];
                let data = krilla::Data::from(font.data.clone());
                if font.variations.is_empty() {
                    PdfFont::new(data, font.index)
                } else {
                    let variations: Vec<(Tag, f32)> = font.variations.iter().map(|(tag, value)| (Tag::new(tag), *value)).collect();
                    PdfFont::new_variable(data, font.index, &variations)
                }
            })
            .clone()
    }

    fn draw_text(&self, surface: &mut Surface<'_>, text: usize, first: usize, glyphs: &[Glyph], of: ColorF, shape_only: bool) {
        let known = &self.picture.texts[text];
        let (Some(start), Some(font)) = (glyphs.first(), self.font(known.font)) else {
            return;
        };
        let own = &self.picture.fonts[known.font];
        let shape_only = shape_only || self.refused.fonts.contains(&font);
        let size = known.size.max(0.01);
        let drawn: Vec<Placed> = glyphs
            .iter()
            .enumerate()
            .map(|(at, glyph)| Placed {
                id: glyph.id,
                part: known.parts.get(first + at).cloned().unwrap_or(0..0),
                advance: glyphs.get(at + 1).map_or(0., |next| next.x - glyph.x) / size,
                up: (start.y - glyph.y) / size,
            })
            .collect();
        surface.set_fill(Some(filled(of, FillRule::NonZero)));
        // (As WebRender makes a font bold: a line around the letters, by their size.)
        surface.set_stroke(own.bold.then(|| stroked(of, known.size / 24., LineCap::Butt, None)));
        if own.slanted {
            const SLANT: f32 = 0.249_328; // tan(14°)
            surface.push_transform(&Transform::from_row(1., 0., -SLANT, 1., start.x, start.y));
            surface.draw_glyphs(Point::from_xy(0., 0.), &drawn, font, &known.text, known.size, shape_only);
            surface.pop();
        } else {
            surface.draw_glyphs(Point::from_xy(start.x, start.y), &drawn, font, &known.text, known.size, shape_only);
        }
        surface.set_stroke(None);
    }

    /// Draws a picture that is of shapes, if it is one and they all have words in a PDF.
    fn draw_shapes(&self, surface: &mut Surface<'_>, key: ImageKey, width: f32, height: f32, change: &dyn Fn(ColorF) -> ColorF) -> bool {
        let Some(Image::Vector { tree, transform: own, size, is_whole: true, .. }) = self.picture.images.get(&key) else {
            return false;
        };
        if size.0 <= 0. || size.1 <= 0. || !crate::svg::is_simple(tree.root()) {
            return false;
        }
        let Some(clip) = rect_path(&Rect::new(Point2D::zero(), Point2D::new(width, height))) else {
            return true;
        };
        surface.push_clip_path(&clip, &FillRule::NonZero);
        surface.push_transform(&Transform::from_scale(width / size.0, height / size.1));
        let [sx, ky, kx, sy, tx, ty] = *own;
        surface.push_transform(&Transform::from_row(sx, ky, kx, sy, tx, ty));
        crate::svg::draw(surface, tree.root(), change);
        surface.pop();
        surface.pop();
        surface.pop();
        true
    }

    fn image(&self, key: ImageKey, smooth: bool, colors: &[Vec<ColorChange>]) -> Option<krilla::image::Image> {
        // (Seen through a filter it is another; few are.)
        if colors.is_empty() {
            if let Some(known) = self.images.borrow().get(&(key, smooth)) {
                return known.clone();
            }
        }
        let known = self.picture.images.get(&key)?;
        let made = (|| {
            let pixels = match known {
                Image::Raster { pixels, file } => {
                    if let Some(file) = file.as_ref().filter(|file| colors.is_empty() && !self.refused.files && is_plain_jpeg(file)) {
                        if let Ok(image) = krilla::image::Image::from_jpeg(file.clone().into(), smooth) {
                            return Some(image);
                        }
                    }
                    pixels()?
                }
                // (Four dots to a CSS pixel: 384 to an inch.)
                Image::Vector { pixels, .. } => pixels(4.)?,
            };
            krilla::image::Image::from_custom(Straight::of(pixels, colors)?, smooth).ok()
        })();
        if colors.is_empty() {
            self.images.borrow_mut().insert((key, smooth), made.clone());
        }
        made
    }

    fn draw_shadow(&self, surface: &mut Surface<'_>, at: usize, drawn: &webrender_api::BoxShadowDisplayItem, of: ColorF) {
        if of.a <= 0. {
            return;
        }
        let bounds = crate::list::rect(&drawn.box_bounds);
        let mut clip = Shape::new();
        let rule = match drawn.clip_mode {
            // Only around the box, not under it: it may be seen through.
            BoxShadowClipMode::Outset => {
                let (shape, _) = shadow::shape(drawn);
                let reach = drawn.blur_radius * 3. + 1.;
                clip.rect(&shape.union(&bounds).inflate(reach, reach));
                clip.rounded(&bounds, &drawn.border_radius);
                FillRule::EvenOdd
            }
            BoxShadowClipMode::Inset => {
                clip.rounded(&bounds, &drawn.border_radius);
                FillRule::NonZero
            }
        };
        let Some(clip) = clip.finish() else {
            return;
        };
        surface.push_clip_path(&clip, &rule);
        if drawn.blur_radius < 0.5 {
            let (shape, radii) = shadow::shape(drawn);
            let mut path = Shape::new();
            if drawn.clip_mode == BoxShadowClipMode::Inset {
                path.rect(&bounds.inflate(1., 1.).union(&shape.inflate(1., 1.)));
            }
            if !shape.is_empty() {
                path.rounded(&shape, &radii);
            }
            if let Some(path) = path.finish() {
                fill_path(surface, &path, filled(of, FillRule::EvenOdd));
            }
        } else {
            let mut shadows = self.shadows.borrow_mut();
            let made = shadows.entry(at).or_insert_with(|| {
                let density = shadow::blurred(drawn)?;
                let area = density.area;
                let bytes = color(of);
                let image = Straight {
                    width: density.width,
                    height: density.height,
                    colors: Arc::new([bytes.red(), bytes.green(), bytes.blue()].repeat(density.values.len())),
                    opacity: Some(Arc::new(density.values.iter().map(|value| (*value as f32 * of.a).round() as u8).collect())),
                };
                Some((area, krilla::image::Image::from_custom(image, true).ok()?))
            });
            if let Some((area, image)) = made {
                if let Some(size) = Size::from_wh(area.width(), area.height()) {
                    surface.push_transform(&Transform::from_translate(area.min.x, area.min.y));
                    surface.draw_image(image.clone(), size);
                    surface.pop();
                }
            }
        }
        surface.pop();
    }
}

/// Begins a group; how often to pop for its end.
fn begin_group(surface: &mut Surface<'_>, group: &crate::list::Group) -> usize {
    let mut pushed = 0;
    let blend = match group.blend {
        MixBlendMode::Normal => None,
        MixBlendMode::Multiply => Some(BlendMode::Multiply),
        MixBlendMode::Screen => Some(BlendMode::Screen),
        MixBlendMode::Overlay => Some(BlendMode::Overlay),
        MixBlendMode::Darken => Some(BlendMode::Darken),
        MixBlendMode::Lighten => Some(BlendMode::Lighten),
        MixBlendMode::ColorDodge => Some(BlendMode::ColorDodge),
        MixBlendMode::ColorBurn => Some(BlendMode::ColorBurn),
        MixBlendMode::HardLight => Some(BlendMode::HardLight),
        MixBlendMode::SoftLight => Some(BlendMode::SoftLight),
        MixBlendMode::Difference => Some(BlendMode::Difference),
        MixBlendMode::Exclusion => Some(BlendMode::Exclusion),
        MixBlendMode::Hue => Some(BlendMode::Hue),
        MixBlendMode::Saturation => Some(BlendMode::Saturation),
        MixBlendMode::Color => Some(BlendMode::Color),
        MixBlendMode::Luminosity => Some(BlendMode::Luminosity),
        // (Masks: `Drawn::draw_items`.)
        MixBlendMode::PlusLighter | MixBlendMode::MaskIntersect | MixBlendMode::MaskSubtract | MixBlendMode::MaskExclude => None,
    };
    if let Some(blend) = blend {
        surface.push_blend_mode(blend);
        pushed += 1;
    }
    if group.opacity < 1. {
        surface.push_opacity(part(group.opacity));
        pushed += 1;
    } else if group.isolated || blend.is_some() {
        surface.push_isolated();
        pushed += 1;
    }
    pushed
}

fn draw_line(surface: &mut Surface<'_>, line: &webrender_api::LineDisplayItem, of: ColorF) {
    let area = crate::list::rect(&line.area);
    let across = line.orientation == LineOrientation::Horizontal;
    let (length, thick) = if across { (area.width(), area.height()) } else { (area.height(), area.width()) };
    if length <= 0. || thick <= 0. {
        return;
    }
    if line.style == LineStyle::Solid {
        if let Some(path) = rect_path(&area) {
            fill_path(surface, &path, filled(of, FillRule::NonZero));
        }
        return;
    }
    // Along the middle of its area.
    let at = |along: f32, over: f32| if across { (area.min.x + along, area.min.y + over) } else { (area.min.x + over, area.min.y + along) };
    let mut shape = Shape::new();
    let (from, to) = (at(0., thick / 2.), at(length, thick / 2.));
    shape.move_to(from.0, from.1);
    let stroke = match line.style {
        LineStyle::Dotted => {
            shape.line_to(to.0, to.1);
            stroked(of, thick, LineCap::Round, Some(vec![0.001, thick * 2.]))
        }
        LineStyle::Dashed => {
            shape.line_to(to.0, to.1);
            stroked(of, thick, LineCap::Butt, Some(vec![thick * 3., thick * 3.]))
        }
        _ => {
            // Waves as high as the area, each half as long as it is high twice over.
            let width = line.wavy_line_thickness.max(0.5);
            let high = (thick - width).max(0.5) / 2.;
            let half = (thick * 1.2).max(1.);
            let mut up = true;
            // (No line of a page has so many; one that said so would be drawn for ever.)
            for wave in 0..(length / half).ceil().min(100_000.) as usize {
                let along = wave as f32 * half;
                let over = thick / 2. + if up { -high * 1.8 } else { high * 1.8 };
                shape.curve_to(at(along + half * 0.4, over), at(along + half * 0.6, over), at(along + half, thick / 2.));
                up = !up;
            }
            stroked(of, width, LineCap::Butt, None)
        }
    };
    if let Some(clip) = rect_path(&area) {
        surface.push_clip_path(&clip, &FillRule::NonZero);
        if let Some(path) = shape.finish() {
            stroke_path(surface, &path, stroke);
        }
        surface.pop();
    }
}

/// A glyph where the layout has set it, in parts of the font's size: the library asks for a
/// size of its own.
struct Placed {
    id: u32,
    part: std::ops::Range<usize>,
    advance: f32,
    up: f32,
}

impl PdfGlyph for Placed {
    fn glyph_id(&self) -> GlyphId {
        GlyphId::new(self.id)
    }
    fn text_range(&self) -> std::ops::Range<usize> {
        self.part.clone()
    }
    fn x_advance(&self, size: f32) -> f32 {
        self.advance * size
    }
    fn x_offset(&self, _size: f32) -> f32 {
        0.
    }
    fn y_offset(&self, size: f32) -> f32 {
        self.up * size
    }
    fn y_advance(&self, _size: f32) -> f32 {
        0.
    }
    fn location(&self) -> Option<krilla::surface::Location> {
        None
    }
}

/// A picture as a PDF has it: colours, and opacity apart.
#[derive(Clone, Hash)]
struct Straight {
    width: u32,
    height: u32,
    colors: Arc<Vec<u8>>,
    opacity: Option<Arc<Vec<u8>>>,
}

impl Straight {
    fn of(pixels: Pixels, changes: &[Vec<ColorChange>]) -> Option<Self> {
        let count = pixels.width as usize * pixels.height as usize;
        if count == 0 || pixels.data.len() < count * 4 {
            return None;
        }
        let mut colors = Vec::with_capacity(count * 3);
        let mut opacity = Vec::with_capacity(count);
        let changes: Vec<ColorChange> = changes.iter().rev().flatten().copied().collect();
        // (Neighbours are often alike.)
        let mut last: Option<([u8; 4], [u8; 4])> = None;
        for pixel in pixels.data[..count * 4].as_chunks::<4>().0 {
            let changed = match last {
                Some((from, to)) if from == *pixel => to,
                _ => {
                    let [one, green, two, alpha] = *pixel;
                    let (red, blue) = if pixels.bgra { (two, one) } else { (one, two) };
                    let straight = |value: u8| if alpha == 0 { 0 } else { ((value as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8 };
                    let mut to = [straight(red), straight(green), straight(blue), alpha];
                    if !changes.is_empty() {
                        let unit = |value: u8| value as f32 / 255.;
                        let changed = changes.iter().fold(ColorF::new(unit(to[0]), unit(to[1]), unit(to[2]), unit(to[3])), |color, change| change.apply(color));
                        to = [changed.r, changed.g, changed.b, changed.a].map(|value| (value * 255.).round() as u8);
                    }
                    to
                }
            };
            last = Some((*pixel, changed));
            colors.extend_from_slice(&changed[..3]);
            opacity.push(changed[3]);
        }
        let opaque = opacity.iter().all(|value| *value == 255);
        Some(Self { width: pixels.width, height: pixels.height, colors: Arc::new(colors), opacity: (!opaque).then(|| Arc::new(opacity)) })
    }
}

impl CustomImage for Straight {
    fn color_channel(&self) -> &[u8] {
        &self.colors
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.opacity.as_ref().map(|opacity| opacity.as_slice())
    }
    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> ImageColorspace {
        ImageColorspace::Rgb
    }
}

/// Whether a file is a JPEG that a PDF shows as the page does: of three colours or gray, and
/// not turned by what its camera noted (which a PDF does not look at).
pub(crate) fn is_plain_jpeg(file: &[u8]) -> bool {
    if !file.starts_with(&[0xff, 0xd8]) {
        return false;
    }
    let mut at = 2;
    while let Some([0xff, marker, high, low, rest @ ..]) = file.get(at..) {
        let length = u16::from_be_bytes([*high, *low]) as usize;
        match marker {
            // The size and the number of colours (all kinds of frames but the arithmetic).
            0xc0..=0xc2 => return matches!(rest.get(5), Some(1 | 3)),
            0xe1 if rest.starts_with(b"Exif\0\0") && turned(rest.get(6..length.saturating_sub(2)).unwrap_or_default()) => return false,
            0xda | 0xd9 => return false,
            _ => {}
        }
        at += 2 + length.max(2);
    }
    false
}

/// Whether the notes of a camera say that the picture is to be turned.
fn turned(exif: &[u8]) -> bool {
    let little = exif.starts_with(b"II");
    let short = |at: usize| {
        let bytes: [u8; 2] = exif.get(at..at + 2)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) })
    };
    let long = |at: usize| {
        let bytes: [u8; 4] = exif.get(at..at + 4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) } as usize)
    };
    let Some(first) = long(4) else {
        return false;
    };
    let count = short(first).unwrap_or(0) as usize;
    (0..count).map(|at| first + 2 + at * 12).any(|entry| short(entry) == Some(0x0112) && short(entry + 8).is_some_and(|way| way != 1))
}
