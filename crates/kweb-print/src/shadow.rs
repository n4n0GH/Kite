//! Shadows of boxes. One that is not blurred is a shape; a PDF has no blur, so a blurred one
//! is a picture, as fine as its blur needs.

use webrender_api::units::LayoutSize;
use webrender_api::{BorderRadius, BoxShadowClipMode, BoxShadowDisplayItem};

use crate::list::{rect, Rect};

/// How dense a shadow is, over a part of its box's space.
pub struct Density {
    pub area: Rect,
    pub width: u32,
    pub height: u32,
    pub values: Vec<u8>,
}

pub fn shape(shadow: &BoxShadowDisplayItem) -> (Rect, BorderRadius) {
    let bounds = rect(&shadow.box_bounds).translate(shadow.offset.to_untyped());
    let spread = match shadow.clip_mode {
        BoxShadowClipMode::Outset => shadow.spread_radius,
        BoxShadowClipMode::Inset => -shadow.spread_radius,
    };
    (bounds.inflate(spread, spread), shadow.shadow_radius)
}

/// The blurred shadow, or `None` if there is nothing of it.
pub fn blurred(shadow: &BoxShadowDisplayItem) -> Option<Density> {
    let (shape, radii) = shape(shadow);
    let sigma = shadow.blur_radius / 2.;
    let area = match shadow.clip_mode {
        BoxShadowClipMode::Outset => shape.inflate(sigma * 3., sigma * 3.),
        BoxShadowClipMode::Inset => rect(&shadow.box_bounds),
    };
    if area.is_empty() {
        return None;
    }
    // Three pixels to a sigma, and no more than two to a CSS pixel.
    let fine = (3. / sigma).min(2.).min(1400. / area.width().max(area.height()));
    let width = (area.width() * fine).ceil().max(1.) as usize;
    let height = (area.height() * fine).ceil().max(1.) as usize;
    let (fine_x, fine_y) = (width as f32 / area.width(), height as f32 / area.height());
    let kernel = |sigma: f32| {
        let reach = (sigma * 3.).ceil() as i32;
        let weights: Vec<f32> = (-reach..=reach).map(|at| (-(at * at) as f32 / (2. * sigma * sigma)).exp()).collect();
        let sum: f32 = weights.iter().sum();
        (reach as usize, weights.into_iter().map(|weight| weight / sum).collect::<Vec<_>>())
    };
    let (reach_x, weights_x) = kernel(sigma * fine_x);
    let (reach_y, weights_y) = kernel(sigma * fine_y);
    // (With what is around the picture, as far as the blur reaches: an inset shadow goes on
    // there.)
    let (wide, tall) = (width + 2 * reach_x, height + 2 * reach_y);
    let mut values = vec![0f32; wide * tall];
    for y in 0..tall {
        for x in 0..wide {
            let at = (area.min.x + (x as f32 - reach_x as f32 + 0.5) / fine_x, area.min.y + (y as f32 - reach_y as f32 + 0.5) / fine_y);
            values[y * wide + x] = covered(&shape, &radii, at, 1. / fine_x);
        }
    }
    let blur = |from: &[f32], step: usize, weights: &[f32]| -> f32 { weights.iter().enumerate().map(|(at, weight)| from[at * step] * weight).sum() };
    let mut across = vec![0f32; width * tall];
    for y in 0..tall {
        for x in 0..width {
            across[y * width + x] = blur(&values[y * wide + x..], 1, &weights_x);
        }
    }
    let inset = shadow.clip_mode == BoxShadowClipMode::Inset;
    let mut blurred = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let value = blur(&across[y * width + x..], width, &weights_y);
            let value = if inset { 1. - value } else { value };
            blurred[y * width + x] = (value.clamp(0., 1.) * 255.).round() as u8;
        }
    }
    Some(Density { area, width: width as u32, height: height as u32, values: blurred })
}

/// How much of the pixel around a point, `size` wide, the rounded box covers.
fn covered(shape: &Rect, radii: &BorderRadius, (x, y): (f32, f32), size: f32) -> f32 {
    // How far the point is within the box: of a round corner, from its curve.
    let mut within = (x - shape.min.x).min(shape.max.x - x).min(y - shape.min.y).min(shape.max.y - y);
    let corner = |radius: LayoutSize, from_x: f32, from_y: f32| {
        (radius.width > 0. && radius.height > 0. && from_x < radius.width && from_y < radius.height).then(|| {
            let (over_x, over_y) = ((radius.width - from_x) / radius.width, (radius.height - from_y) / radius.height);
            (1. - (over_x * over_x + over_y * over_y).sqrt()) * radius.width.min(radius.height)
        })
    };
    let (left, top, right, bottom) = (x - shape.min.x, y - shape.min.y, shape.max.x - x, shape.max.y - y);
    for (radius, from_x, from_y) in
        [(radii.top_left, left, top), (radii.top_right, right, top), (radii.bottom_left, left, bottom), (radii.bottom_right, right, bottom)]
    {
        if let Some(from_curve) = corner(radius, from_x, from_y) {
            within = within.min(from_curve);
        }
    }
    (within / size + 0.5).clamp(0., 1.)
}
