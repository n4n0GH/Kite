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
    // (An area smaller than a pixel is one pixel with it in the middle: were the pixel made to
    // fit, the blur would reach over any number of them.)
    let pixels = |count: usize, length: f32| if count == 1 { fine.min(1. / length) } else { count as f32 / length };
    let (fine_x, fine_y) = (pixels(width, area.width()), pixels(height, area.height()));
    let from = (area.center().x - width as f32 / fine_x / 2., area.center().y - height as f32 / fine_y / 2.);
    // (What of a pixel a box can cover that is itself smaller than one.)
    let most = (shape.width() * fine_x).clamp(0., 1.) * (shape.height() * fine_y).clamp(0., 1.);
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
            let at = (from.0 + (x as f32 - reach_x as f32 + 0.5) / fine_x, from.1 + (y as f32 - reach_y as f32 + 0.5) / fine_y);
            values[y * wide + x] = covered(&shape, &radii, at, 1. / fine_x) * most;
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

#[cfg(test)]
mod tests {
    use super::*;
    use webrender_api::units::{LayoutPoint, LayoutRect, LayoutVector2D};
    use webrender_api::{ClipChainId, ColorF, CommonItemProperties, PipelineId, SpaceAndClipInfo};

    fn of(width: f32, height: f32, blur: f32, clip_mode: BoxShadowClipMode) -> Density {
        let box_bounds = LayoutRect::from_origin_and_size(LayoutPoint::new(10., 10.), LayoutSize::new(width, height));
        let space = SpaceAndClipInfo::root_scroll(PipelineId::dummy());
        let shadow = BoxShadowDisplayItem {
            common: CommonItemProperties::new(box_bounds, SpaceAndClipInfo { clip_chain_id: ClipChainId::INVALID, ..space }),
            box_bounds,
            offset: LayoutVector2D::zero(),
            color: ColorF::BLACK,
            blur_radius: blur,
            spread_radius: 0.,
            border_radius: BorderRadius::zero(),
            shadow_radius: BorderRadius::zero(),
            clip_mode,
        };
        blurred(&shadow).unwrap()
    }

    #[test]
    fn an_ordinary_one() {
        let outset = of(800., 40., 20., BoxShadowClipMode::Outset);
        let (wide, tall) = (outset.width as usize, outset.height as usize);
        let at = |x: usize, y: usize| outset.values[y * wide + x];
        assert!(at(wide / 2, tall / 2) > 220 && at(0, 0) < 5, "{} {}", at(wide / 2, tall / 2), at(0, 0));
        let inset = of(800., 40., 20., BoxShadowClipMode::Inset);
        let (wide, tall) = (inset.width as usize, inset.height as usize);
        assert!(inset.values[tall / 2 * wide + wide / 2] < 40 && inset.values[0] > 150);
    }

    /// (Each as large as it is fine, these took gigabytes.)
    #[test]
    fn a_blur_much_larger_than_its_box() {
        for (width, height, blur) in [(10., 10., 100_000.), (1., 1., 100_000.), (0.01, 500., 3_000.), (500., 0.01, 1e30)] {
            let inset = of(width, height, blur, BoxShadowClipMode::Inset);
            assert!(inset.values.len() < 1000 && inset.values.iter().all(|value| *value > 200), "{width}x{height}, {blur}: {:?}", inset.values);
        }
        let outset = of(1., 1., 100., BoxShadowClipMode::Outset);
        assert!(outset.values.iter().all(|value| *value < 3), "{:?}", outset.values.iter().max());
    }
}
