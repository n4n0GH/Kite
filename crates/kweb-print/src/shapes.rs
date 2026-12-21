//! Shapes and paints in the PDF library's words.

use euclid::default::Point2D;
use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, Paint, Stroke, StrokeDash};
use krilla::surface::Surface;
use webrender_api::{BorderRadius, ColorF};

use crate::list::{Affine, Rect};

pub fn transform(from: &Affine) -> Transform {
    Transform::from_row(from.m11, from.m12, from.m21, from.m22, from.m31, from.m32)
}

pub fn part(value: f32) -> NormalizedF32 {
    NormalizedF32::new(value.clamp(0., 1.)).unwrap_or(NormalizedF32::ONE)
}

pub fn color(from: ColorF) -> rgb::Color {
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    rgb::Color::new(byte(from.r), byte(from.g), byte(from.b))
}

pub fn filled(from: ColorF, rule: FillRule) -> Fill {
    Fill { paint: Paint::from(color(from)), opacity: part(from.a), rule }
}

pub fn stroked(from: ColorF, width: f32, cap: LineCap, dash: Option<Vec<f32>>) -> Stroke {
    Stroke {
        paint: Paint::from(color(from)),
        width,
        line_cap: cap,
        opacity: part(from.a),
        dash: dash.map(|array| StrokeDash { array, offset: 0. }),
        ..Stroke::default()
    }
}

pub fn fill_path(surface: &mut Surface<'_>, path: &Path, fill: Fill) {
    surface.set_stroke(None);
    surface.set_fill(Some(fill));
    surface.draw_path(path);
}

pub fn stroke_path(surface: &mut Surface<'_>, path: &Path, stroke: Stroke) {
    surface.set_fill(None);
    surface.set_stroke(Some(stroke));
    surface.draw_path(path);
}

/// A shape of straight and round lines, in a space of its own.
pub struct Shape<'a> {
    builder: PathBuilder,
    /// To the space it is drawn in.
    to: Option<&'a Affine>,
}

impl<'a> Shape<'a> {
    pub fn new() -> Self {
        Self { builder: PathBuilder::new(), to: None }
    }

    pub fn through(to: &'a Affine) -> Self {
        Self { builder: PathBuilder::new(), to: Some(to) }
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        match self.to {
            Some(to) => to.transform_point(Point2D::new(x, y)).to_tuple(),
            None => (x, y),
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.move_to(x, y);
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.line_to(x, y);
    }

    pub fn curve_to(&mut self, one: (f32, f32), two: (f32, f32), to: (f32, f32)) {
        let (one, two, to) = (self.at(one.0, one.1), self.at(two.0, two.1), self.at(to.0, to.1));
        self.builder.cubic_to(one.0, one.1, two.0, two.1, to.0, to.1);
    }

    pub fn close(&mut self) {
        self.builder.close();
    }

    pub fn polygon(&mut self, corners: &[(f32, f32)]) {
        for (at, (x, y)) in corners.iter().enumerate() {
            if at == 0 {
                self.move_to(*x, *y);
            } else {
                self.line_to(*x, *y);
            }
        }
        self.close();
    }

    pub fn rect(&mut self, rect: &Rect) {
        let (min, max) = (rect.min, rect.max);
        self.polygon(&[(min.x, min.y), (max.x, min.y), (max.x, max.y), (min.x, max.y)]);
    }

    pub fn rounded(&mut self, rect: &Rect, radii: &BorderRadius) {
        if radii.is_zero() {
            return self.rect(rect);
        }
        // (How far the two middle points of a quarter of a circle are from its corner.)
        const NEAR: f32 = 1. - 0.552_284_8;
        let (left, top, right, bottom) = (rect.min.x, rect.min.y, rect.max.x, rect.max.y);
        // Radii larger than the box are made smaller together.
        let fit = |length: f32, one: f32, two: f32| if one + two > length && one + two > 0. { length.max(0.) / (one + two) } else { 1. };
        let by = fit(right - left, radii.top_left.width, radii.top_right.width)
            .min(fit(right - left, radii.bottom_left.width, radii.bottom_right.width))
            .min(fit(bottom - top, radii.top_left.height, radii.bottom_left.height))
            .min(fit(bottom - top, radii.top_right.height, radii.bottom_right.height));
        let of = |radius: webrender_api::units::LayoutSize| (radius.width.max(0.) * by, radius.height.max(0.) * by);
        let (tl, tr, br, bl) = (of(radii.top_left), of(radii.top_right), of(radii.bottom_right), of(radii.bottom_left));
        self.move_to(left + tl.0, top);
        self.line_to(right - tr.0, top);
        self.curve_to((right - tr.0 * NEAR, top), (right, top + tr.1 * NEAR), (right, top + tr.1));
        self.line_to(right, bottom - br.1);
        self.curve_to((right, bottom - br.1 * NEAR), (right - br.0 * NEAR, bottom), (right - br.0, bottom));
        self.line_to(left + bl.0, bottom);
        self.curve_to((left + bl.0 * NEAR, bottom), (left, bottom - bl.1 * NEAR), (left, bottom - bl.1));
        self.line_to(left, top + tl.1);
        self.curve_to((left, top + tl.1 * NEAR), (left + tl.0 * NEAR, top), (left + tl.0, top));
        self.close();
    }

    pub fn finish(self) -> Option<Path> {
        self.builder.finish()
    }
}

pub fn rect_path(rect: &Rect) -> Option<Path> {
    let mut shape = Shape::new();
    shape.rect(rect);
    shape.finish()
}
