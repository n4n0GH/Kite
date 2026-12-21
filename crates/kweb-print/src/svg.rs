//! SVG pictures as shapes: what of one a PDF can take, which is nearly all of what icons,
//! logos and charts are made of. One with more in it (a filter, a mask, a pattern, a picture)
//! is drawn from its pixels instead.

use krilla::color::rgb;
use krilla::geom::{Path as PdfPath, PathBuilder, Transform};
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, LinearGradient, Paint, RadialGradient, SpreadMethod, Stop, Stroke, StrokeDash};
use krilla::surface::Surface;
use usvg::tiny_skia_path::PathSegment;
use webrender_api::ColorF;

use crate::shapes::{color, part};

/// Whether all of a picture can be drawn here.
pub fn is_simple(group: &usvg::Group) -> bool {
    group.filters().is_empty()
        && group.mask().is_none()
        && group.blend_mode() == usvg::BlendMode::Normal
        && group.clip_path().is_none_or(|clip| clip.clip_path().is_none() && clip_is_simple(clip.root()))
        && group.children().iter().all(|node| match node {
            usvg::Node::Group(group) => is_simple(group),
            usvg::Node::Path(path) => {
                let simple = |paint: &usvg::Paint| !matches!(paint, usvg::Paint::Pattern(_));
                path.fill().is_none_or(|fill| simple(fill.paint())) && path.stroke().is_none_or(|stroke| simple(stroke.paint()))
            }
            usvg::Node::Text(text) => is_simple(text.flattened()),
            usvg::Node::Image(_) => false,
        })
}

/// Whether a clip is of filled shapes alone, all by one rule.
fn clip_is_simple(group: &usvg::Group) -> bool {
    fn rules(group: &usvg::Group, found: &mut Vec<usvg::FillRule>) -> bool {
        group.clip_path().is_none()
            && group.children().iter().all(|node| match node {
                usvg::Node::Group(group) => rules(group, found),
                usvg::Node::Path(path) => {
                    found.extend(path.fill().map(|fill| fill.rule()));
                    true
                }
                usvg::Node::Text(text) => rules(text.flattened(), found),
                usvg::Node::Image(_) => false,
            })
    }
    let mut found = vec![];
    // (Two shapes that lie over one another cut a hole by the even-odd rule.)
    rules(group, &mut found) && (found.len() < 2 || found.iter().all(|rule| *rule == usvg::FillRule::NonZero))
}

fn transform(from: usvg::Transform) -> Transform {
    Transform::from_row(from.sx, from.ky, from.kx, from.sy, from.tx, from.ty)
}

fn add(builder: &mut PathBuilder, path: &usvg::tiny_skia_path::Path) {
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(to) => builder.move_to(to.x, to.y),
            PathSegment::LineTo(to) => builder.line_to(to.x, to.y),
            PathSegment::QuadTo(one, to) => builder.quad_to(one.x, one.y, to.x, to.y),
            PathSegment::CubicTo(one, two, to) => builder.cubic_to(one.x, one.y, two.x, two.y, to.x, to.y),
            PathSegment::Close => builder.close(),
        }
    }
}

/// Draws what [`is_simple`] said yes to. `change` is what filters around the picture make of
/// a colour.
pub fn draw(surface: &mut Surface<'_>, group: &usvg::Group, change: &dyn Fn(ColorF) -> ColorF) {
    surface.push_transform(&transform(group.transform()));
    let mut pushed = 1;
    if let Some(clip) = group.clip_path() {
        let mut builder = PathBuilder::new();
        let mut rule = FillRule::NonZero;
        clip_shapes(&mut builder, clip.root(), clip.transform(), &mut rule);
        match builder.finish() {
            Some(path) => {
                surface.push_clip_path(&path, &rule);
                pushed += 1;
            }
            // (A clip with nothing in it lets nothing through.)
            None => {
                surface.pop();
                return;
            }
        }
    }
    if group.opacity().get() < 1. {
        surface.push_opacity(part(group.opacity().get()));
        pushed += 1;
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => draw(surface, group, change),
            usvg::Node::Path(path) => draw_path(surface, path, change),
            usvg::Node::Text(text) => draw(surface, text.flattened(), change),
            usvg::Node::Image(_) => {}
        }
    }
    for _ in 0..pushed {
        surface.pop();
    }
}

fn clip_shapes(builder: &mut PathBuilder, group: &usvg::Group, to: usvg::Transform, rule: &mut FillRule) {
    let to = to.pre_concat(group.transform());
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => clip_shapes(builder, group, to, rule),
            usvg::Node::Path(path) if path.is_visible() => {
                if path.fill().is_some_and(|fill| fill.rule() == usvg::FillRule::EvenOdd) {
                    *rule = FillRule::EvenOdd;
                }
                if let Some(path) = path.data().clone().transform(to) {
                    add(builder, &path);
                }
            }
            usvg::Node::Text(text) => clip_shapes(builder, text.flattened(), to, rule),
            _ => {}
        }
    }
}

fn draw_path(surface: &mut Surface<'_>, path: &usvg::Path, change: &dyn Fn(ColorF) -> ColorF) {
    if !path.is_visible() {
        return;
    }
    let mut builder = PathBuilder::new();
    add(&mut builder, path.data());
    let Some(shape) = builder.finish() else {
        return;
    };
    let fill = path.fill().and_then(|fill| {
        let (paint, opacity) = paint(fill.paint(), fill.opacity().get(), change)?;
        let rule = match fill.rule() {
            usvg::FillRule::NonZero => FillRule::NonZero,
            usvg::FillRule::EvenOdd => FillRule::EvenOdd,
        };
        Some(Fill { paint, opacity: part(opacity), rule })
    });
    let stroke = path.stroke().and_then(|stroke| {
        let (paint, opacity) = paint(stroke.paint(), stroke.opacity().get(), change)?;
        Some(Stroke {
            paint,
            width: stroke.width().get(),
            miter_limit: stroke.miterlimit().get(),
            line_cap: match stroke.linecap() {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            line_join: match stroke.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            opacity: part(opacity),
            dash: stroke.dasharray().map(|array| StrokeDash { array: array.to_vec(), offset: stroke.dashoffset() }),
        })
    });
    let fills = |surface: &mut Surface<'_>, shape: &PdfPath| {
        if let Some(fill) = fill.clone() {
            crate::shapes::fill_path(surface, shape, fill);
        }
    };
    let strokes = |surface: &mut Surface<'_>, shape: &PdfPath| {
        if let Some(stroke) = stroke.clone() {
            crate::shapes::stroke_path(surface, shape, stroke);
        }
    };
    match path.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            fills(surface, &shape);
            strokes(surface, &shape);
        }
        usvg::PaintOrder::StrokeAndFill => {
            strokes(surface, &shape);
            fills(surface, &shape);
        }
    }
}

fn paint(from: &usvg::Paint, opacity: f32, change: &dyn Fn(ColorF) -> ColorF) -> Option<(Paint, f32)> {
    let unit = |of: usvg::Color, opacity: f32| ColorF::new(of.red as f32 / 255., of.green as f32 / 255., of.blue as f32 / 255., opacity);
    let stops = |of: &[usvg::Stop]| -> Vec<Stop> {
        of.iter()
            .map(|stop| {
                let changed = change(unit(stop.color(), stop.opacity().get()));
                let to: rgb::Color = color(changed);
                Stop { offset: part(stop.offset().get()), color: to.into(), opacity: part(changed.a) }
            })
            .collect()
    };
    let spread = |of: usvg::SpreadMethod| match of {
        usvg::SpreadMethod::Pad => SpreadMethod::Pad,
        usvg::SpreadMethod::Reflect => SpreadMethod::Reflect,
        usvg::SpreadMethod::Repeat => SpreadMethod::Repeat,
    };
    Some(match from {
        usvg::Paint::Color(of) => {
            let changed = change(unit(*of, opacity));
            (color(changed).into(), changed.a)
        }
        usvg::Paint::LinearGradient(of) => (
            LinearGradient {
                x1: of.x1(),
                y1: of.y1(),
                x2: of.x2(),
                y2: of.y2(),
                transform: transform(of.transform()),
                spread_method: spread(of.spread_method()),
                stops: stops(of.stops()),
                anti_alias: false,
            }
            .into(),
            opacity,
        ),
        usvg::Paint::RadialGradient(of) => (
            RadialGradient {
                fx: of.fx(),
                fy: of.fy(),
                fr: of.fr().get(),
                cx: of.cx(),
                cy: of.cy(),
                cr: of.r().get(),
                transform: transform(of.transform()),
                spread_method: spread(of.spread_method()),
                stops: stops(of.stops()),
                anti_alias: false,
            }
            .into(),
            opacity,
        ),
        usvg::Paint::Pattern(_) => return None,
    })
}
