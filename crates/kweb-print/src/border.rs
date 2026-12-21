//! Borders: of colours and styles, and of pictures.

use krilla::geom::{Point, Transform};
use krilla::paint::{FillRule, LineCap};
use krilla::surface::Surface;
use webrender_api::units::LayoutSize;
use webrender_api::{BorderRadius, BorderStyle, ColorF, NinePatchBorder, NormalBorder, RepeatMode};

use crate::list::Rect;
use crate::shapes::{fill_path, filled, rect_path, stroke_path, stroked, Shape};

fn inset(rect: &Rect, widths: &[f32; 4], by: f32) -> Rect {
    let [top, right, bottom, left] = widths.map(|width| width * by);
    let mut inner = *rect;
    inner.min.x += left;
    inner.min.y += top;
    inner.max.x = (inner.max.x - right).max(inner.min.x);
    inner.max.y = (inner.max.y - bottom).max(inner.min.y);
    inner
}

fn inset_radii(radii: &BorderRadius, widths: &[f32; 4], by: f32) -> BorderRadius {
    let [top, right, bottom, left] = widths.map(|width| width * by);
    let less = |radius: LayoutSize, x: f32, y: f32| LayoutSize::new((radius.width - x).max(0.), (radius.height - y).max(0.));
    BorderRadius {
        top_left: less(radii.top_left, left, top),
        top_right: less(radii.top_right, right, top),
        bottom_left: less(radii.bottom_left, left, bottom),
        bottom_right: less(radii.bottom_right, right, bottom),
    }
}

fn darker(color: ColorF) -> ColorF {
    ColorF { r: color.r * 0.6, g: color.g * 0.6, b: color.b * 0.6, a: color.a }
}

/// The light side of a border that is to look raised or sunk: black has none, so it takes a
/// gray.
fn lighter(color: ColorF) -> ColorF {
    let least = |value: f32| value.max(0.3);
    if color.r.max(color.g).max(color.b) < 0.3 {
        ColorF { r: least(color.r), g: least(color.g), b: least(color.b), a: color.a }
    } else {
        color
    }
}

/// The ring between two parts of the border's width, 0 being its outer edge and 1 its inner.
fn ring(surface: &mut Surface<'_>, bounds: &Rect, widths: &[f32; 4], radii: &BorderRadius, from: f32, to: f32, color: ColorF) {
    let mut shape = Shape::new();
    shape.rounded(&inset(bounds, widths, from), &inset_radii(radii, widths, from));
    let inner = inset(bounds, widths, to);
    if !inner.is_empty() {
        shape.rounded(&inner, &inset_radii(radii, widths, to));
    }
    if let Some(path) = shape.finish() {
        fill_path(surface, &path, filled(color, FillRule::EvenOdd));
    }
}

/// Dashes or dots of about their usual length that come out even on a line.
fn dashes(style: BorderStyle, width: f32, length: f32) -> (LineCap, Vec<f32>) {
    if style == BorderStyle::Dotted {
        let count = (length / (2. * width)).round().max(1.);
        (LineCap::Round, vec![0.001, length / count - 0.001])
    } else {
        // (A dash is two widths long and the gap between two is one.)
        let count = ((length / width - 2.) / 3.).round().max(0.);
        let unit = length / (count * 3. + 2.);
        (LineCap::Butt, vec![unit * 2., unit])
    }
}

pub fn draw(surface: &mut Surface<'_>, bounds: &Rect, widths: &[f32; 4], border: &NormalBorder) {
    let sides = [border.top, border.right, border.bottom, border.left];
    let shown: Vec<usize> =
        (0..4).filter(|&at| widths[at] > 0. && sides[at].color.a > 0. && !matches!(sides[at].style, BorderStyle::None | BorderStyle::Hidden)).collect();
    if shown.is_empty() {
        return;
    }
    let radii = &border.radius;
    let alike = shown.len() == 4 && sides.iter().all(|side| *side == sides[0]);
    let even = widths.iter().all(|width| *width == widths[0]);
    match sides[shown[0]].style {
        BorderStyle::Solid if alike => return ring(surface, bounds, widths, radii, 0., 1., sides[0].color),
        BorderStyle::Double if alike => {
            ring(surface, bounds, widths, radii, 0., 1. / 3., sides[0].color);
            return ring(surface, bounds, widths, radii, 2. / 3., 1., sides[0].color);
        }
        style @ (BorderStyle::Dashed | BorderStyle::Dotted) if alike && even && !radii.is_zero() => {
            let middle = inset(bounds, widths, 0.5);
            let mut shape = Shape::new();
            shape.rounded(&middle, &inset_radii(radii, widths, 0.5));
            let (cap, dash) = dashes(style, widths[0], (middle.width() + middle.height()) * 2.);
            if let Some(path) = shape.finish() {
                stroke_path(surface, &path, stroked(sides[0].color, widths[0], cap, Some(dash)));
            }
            return;
        }
        _ => {}
    }

    // Side by side, each up to the lines from the corners of the box to those of its inside.
    let (left, top, right, bottom) = (bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y);
    let [wide_top, wide_right, wide_bottom, wide_left] = *widths;
    // (On along that line up to the middle of the box, for round corners.)
    let far = |x: f32, y: f32| {
        if radii.is_zero() {
            return 1.;
        }
        let along = |wide: f32, length: f32| if wide > 0. { length / 2. / wide } else { f32::MAX };
        let far = along(x, bounds.width()).min(along(y, bounds.height()));
        if far == f32::MAX {
            1.
        } else {
            far
        }
    };
    let corner = |x: f32, y: f32, wide_x: f32, wide_y: f32, sign_x: f32, sign_y: f32| {
        let far = far(wide_x, wide_y);
        [(x, y), (x + sign_x * wide_x * far, y + sign_y * wide_y * far)]
    };
    let top_left = corner(left, top, wide_left, wide_top, 1., 1.);
    let top_right = corner(right, top, wide_right, wide_top, -1., 1.);
    let bottom_right = corner(right, bottom, wide_right, wide_bottom, -1., -1.);
    let bottom_left = corner(left, bottom, wide_left, wide_bottom, 1., -1.);
    for at in shown {
        let (one, two) = match at {
            0 => (top_left, top_right),
            1 => (top_right, bottom_right),
            2 => (bottom_right, bottom_left),
            _ => (bottom_left, top_left),
        };
        let mut area = Shape::new();
        area.polygon(&[one[0], two[0], two[1], one[1]]);
        let Some(area) = area.finish() else {
            continue;
        };
        let side = sides[at];
        let width = widths[at];
        if side.style == BorderStyle::Solid && radii.is_zero() {
            fill_path(surface, &area, filled(side.color, FillRule::NonZero));
            continue;
        }
        surface.push_clip_path(&area, &FillRule::NonZero);
        // (Which sides of a sunk border lie in the shade: the top and the left.)
        let shaded = at == 0 || at == 3;
        let (dark, light) = (darker(side.color), lighter(side.color));
        match side.style {
            BorderStyle::Double => {
                ring(surface, bounds, widths, radii, 0., 1. / 3., side.color);
                ring(surface, bounds, widths, radii, 2. / 3., 1., side.color);
            }
            BorderStyle::Groove | BorderStyle::Ridge => {
                let sunk = (side.style == BorderStyle::Groove) == shaded;
                ring(surface, bounds, widths, radii, 0., 0.5, if sunk { dark } else { light });
                ring(surface, bounds, widths, radii, 0.5, 1., if sunk { light } else { dark });
            }
            BorderStyle::Inset | BorderStyle::Outset => {
                let sunk = (side.style == BorderStyle::Inset) == shaded;
                ring(surface, bounds, widths, radii, 0., 1., if sunk { dark } else { light });
            }
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let half = width / 2.;
                let (from, to) = match at {
                    0 => ((left, top + half), (right, top + half)),
                    1 => ((right - half, top), (right - half, bottom)),
                    2 => ((left, bottom - half), (right, bottom - half)),
                    _ => ((left + half, top), (left + half, bottom)),
                };
                let mut line = Shape::new();
                let mut length = if at % 2 == 0 { right - left } else { bottom - top };
                if radii.is_zero() {
                    // (Dots begin and end within the line.)
                    let within = if side.style == BorderStyle::Dotted { half } else { 0. };
                    let (x, y) = if at % 2 == 0 { (within, 0.) } else { (0., within) };
                    length -= 2. * within;
                    line.move_to(from.0 + x, from.1 + y);
                    line.line_to(to.0 - x, to.1 - y);
                } else {
                    let middle = inset(bounds, widths, 0.5);
                    line.rounded(&middle, &inset_radii(radii, widths, 0.5));
                    length = (middle.width() + middle.height()) * 2.;
                }
                if let Some(line) = line.finish() {
                    let (cap, dash) = dashes(side.style, width, length.max(width));
                    stroke_path(surface, &line, stroked(side.color, width, cap, Some(dash)));
                }
            }
            _ => ring(surface, bounds, widths, radii, 0., 1., side.color),
        }
        surface.pop();
    }
}

/// A border of a picture cut in nine: `whole` draws the picture as large as it is told, from
/// the origin.
pub fn draw_patch(surface: &mut Surface<'_>, bounds: &Rect, widths: &[f32; 4], patch: &NinePatchBorder, mut whole: impl FnMut(&mut Surface<'_>, f32, f32)) {
    let (width, height) = (patch.width as f32, patch.height as f32);
    let slice = [patch.slice.top, patch.slice.right, patch.slice.bottom, patch.slice.left].map(|cut| cut as f32);
    let columns = [
        ((0., slice[3]), (bounds.min.x, widths[3])),
        ((slice[3], width - slice[3] - slice[1]), (bounds.min.x + widths[3], bounds.width() - widths[3] - widths[1])),
        ((width - slice[1], slice[1]), (bounds.max.x - widths[1], widths[1])),
    ];
    let rows = [
        ((0., slice[0]), (bounds.min.y, widths[0])),
        ((slice[0], height - slice[0] - slice[2]), (bounds.min.y + widths[0], bounds.height() - widths[0] - widths[2])),
        ((height - slice[2], slice[2]), (bounds.max.y - widths[2], widths[2])),
    ];
    for (row, ((from_y, tall), (to_y, high))) in rows.into_iter().enumerate() {
        for (column, ((from_x, broad), (to_x, wide))) in columns.into_iter().enumerate() {
            if tall <= 0. || broad <= 0. || high <= 0. || wide <= 0. || (row == 1 && column == 1 && !patch.fill) {
                continue;
            }
            // A side keeps its shape by the border's width; the middle by the sides'.
            let side_scale = |slice: f32, width: f32| if slice > 0. { width / slice } else { 1. };
            let scale_x = if column != 1 {
                wide / broad
            } else if row == 1 {
                side_scale(slice[0], widths[0])
            } else {
                high / tall
            };
            let scale_y = if row != 1 {
                high / tall
            } else if column == 1 {
                side_scale(slice[3], widths[3])
            } else {
                wide / broad
            };
            let (tiles_x, tile_x, gap_x) = if column == 1 { tiled(patch.repeat_horizontal, broad * scale_x, wide) } else { (1, wide, 0.) };
            let (tiles_y, tile_y, gap_y) = if row == 1 { tiled(patch.repeat_vertical, tall * scale_y, high) } else { (1, high, 0.) };
            let area = Rect::new((to_x, to_y).into(), (to_x + wide, to_y + high).into());
            let Some(area) = rect_path(&area) else {
                continue;
            };
            surface.push_clip_path(&area, &FillRule::NonZero);
            // (Repeated tiles are set from the middle.)
            let start = |repeat: RepeatMode, count: usize, tile: f32, gap: f32, room: f32| match repeat {
                RepeatMode::Repeat if count > 1 => (room - count as f32 * tile) / 2.,
                RepeatMode::Space => gap,
                _ => 0.,
            };
            let start_x = if column == 1 { start(patch.repeat_horizontal, tiles_x, tile_x, gap_x, wide) } else { 0. };
            let start_y = if row == 1 { start(patch.repeat_vertical, tiles_y, tile_y, gap_y, high) } else { 0. };
            for y in 0..tiles_y {
                for x in 0..tiles_x {
                    let at = Point::from_xy(to_x + start_x + x as f32 * (tile_x + gap_x), to_y + start_y + y as f32 * (tile_y + gap_y));
                    let tile = Rect::new((at.x, at.y).into(), (at.x + tile_x, at.y + tile_y).into());
                    let Some(tile) = rect_path(&tile) else {
                        continue;
                    };
                    surface.push_clip_path(&tile, &FillRule::NonZero);
                    let (by_x, by_y) = (tile_x / broad, tile_y / tall);
                    surface.push_transform(&Transform::from_translate(at.x - from_x * by_x, at.y - from_y * by_y));
                    whole(surface, width * by_x, height * by_y);
                    surface.pop();
                    surface.pop();
                }
            }
            surface.pop();
        }
    }
}

/// How many tiles go into a side, how large each is, and what is between two.
fn tiled(repeat: RepeatMode, tile: f32, room: f32) -> (usize, f32, f32) {
    // (No more than anyone could see: a page may ask for a million.)
    const MOST: f32 = 500.;
    if tile <= 0. {
        return (1, room, 0.);
    }
    match repeat {
        RepeatMode::Stretch => (1, room, 0.),
        RepeatMode::Repeat => {
            // (An odd number, so that one is in the middle.)
            let count = (room / tile).ceil().clamp(1., MOST) as usize;
            let count = if count > 1 && count % 2 == 0 { count + 1 } else { count };
            (count, tile, 0.)
        }
        RepeatMode::Round => {
            let count = (room / tile).round().clamp(1., MOST);
            (count as usize, room / count, 0.)
        }
        RepeatMode::Space => {
            let count = (room / tile).floor().clamp(0., MOST);
            (count as usize, tile, (room - count * tile) / (count + 1.))
        }
    }
}
