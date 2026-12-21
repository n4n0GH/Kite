//! Where a sheet best ends: the weighing of places, for the layout (servo-layout,
//! `print/pages.rs`), which knows what is where. It is here, and not there, so that its
//! tests run with Kite's (the patched Servo crates are no part of the workspace).
//!
//! Heights are in the layout's own units, 60 to a CSS pixel.

/// From where to where something reaches down the document.
pub type Stretch = (i32, i32);

/// The units of a CSS pixel.
pub const PIXEL: i32 = 60;

/// What it costs to cut through something, against leaving a hundredth of the sheet empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight(f32);

impl Weight {
    /// A picture, a control, a frame that a sheet has room for.
    pub const PICTURE: Weight = Weight(120.);
    /// What the page says is not to be cut.
    pub const AVOID: Weight = Weight(90.);
    /// A row of a table.
    pub const ROW: Weight = Weight(35.);
    /// Between a heading and what follows.
    pub const HEADING: Weight = Weight(40.);
    /// Too few lines of a paragraph on a side.
    pub const FEW_LINES: Weight = Weight(6.);
    /// A box of nothing but its colour.
    pub const PLAIN: Weight = Weight(12.);
    /// Between the edge of a box and its content.
    pub const EDGE: Weight = Weight(8.);

    /// A line of text: some more than to leave its height empty, so that a text is cut between
    /// lines if it has the place. Not much more, since a line that is cut through, for lines
    /// beside it that are not level, is drawn whole on one of the sheets.
    pub fn line(height: i32, sheet: i32) -> Weight {
        Weight(3. + 130. * height as f32 / sheet.max(1) as f32)
    }
}

/// How far within a stretch a place is, 1 being well within it: by its end there is often no
/// more than the edge of something.
fn depth((top, bottom): Stretch, at: i32) -> f32 {
    let from_end = (at - top).min(bottom - at) as f32;
    let well_within = ((bottom - top) as f32 / 4.).min((48 * PIXEL) as f32);
    (from_end / well_within.max(1.)).min(1.)
}

/// The place that costs the least to end a sheet at that begins at `from` and has room up to
/// `limit`. `whole` is what is better not cut through, in the order of the tops.
pub fn best(whole: &[(Stretch, Weight)], from: i32, limit: i32) -> i32 {
    let near: Vec<&(Stretch, Weight)> = whole.iter().take_while(|((top, _), _)| *top < limit).filter(|((_, bottom), _)| *bottom > from).collect();
    let sheet = (limit - from).max(1) as f32;
    let mut best = (f32::MAX, limit);
    let places = near.iter().flat_map(|((top, bottom), _)| [*top, *bottom]);
    for at in std::iter::once(limit).chain(places) {
        // (Not next to nothing on a sheet.)
        if at <= from + PIXEL || at > limit {
            continue;
        }
        let empty = (limit - at) as f32 / sheet * 100.;
        if empty >= best.0 {
            continue;
        }
        let through: f32 = near.iter().filter(|((top, bottom), _)| *top < at && at < *bottom).map(|(stretch, weight)| weight.0 * depth(*stretch, at)).sum();
        if empty + through < best.0 {
            best = (empty + through, at);
        }
    }
    best.1
}

/// A number as the usual counter styles write it, for what a page prints in its margins.
pub fn number(value: usize, style: &str) -> String {
    let letters = |first: u8| {
        let (mut rest, mut text) = (value, vec![]);
        while rest > 0 {
            rest -= 1;
            text.push(first + (rest % 26) as u8);
            rest /= 26;
        }
        text.iter().rev().map(|letter| *letter as char).collect::<String>()
    };
    let roman = || {
        const PARTS: [(usize, &str); 13] = [
            (1000, "M"),
            (900, "CM"),
            (500, "D"),
            (400, "CD"),
            (100, "C"),
            (90, "XC"),
            (50, "L"),
            (40, "XL"),
            (10, "X"),
            (9, "IX"),
            (5, "V"),
            (4, "IV"),
            (1, "I"),
        ];
        let (mut rest, mut text) = (value, String::new());
        for (part, letters) in PARTS {
            while rest >= part {
                rest -= part;
                text.push_str(letters);
            }
        }
        text
    };
    match style {
        "none" => String::new(),
        "decimal-leading-zero" => format!("{value:02}"),
        "lower-alpha" | "lower-latin" => letters(b'a'),
        "upper-alpha" | "upper-latin" => letters(b'A'),
        "lower-roman" => roman().to_lowercase(),
        "upper-roman" => roman(),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn px(at: i32) -> i32 {
        at * PIXEL
    }

    /// Lines one after the other, on a sheet of this height.
    fn lines(count: i32, height: i32, sheet: i32) -> Vec<(Stretch, Weight)> {
        (0..count).map(|line| ((px(line * height), px((line + 1) * height)), Weight::line(px(height), px(sheet)))).collect()
    }

    fn sorted(mut things: Vec<(Stretch, Weight)>) -> Vec<(Stretch, Weight)> {
        things.sort_by_key(|(stretch, _)| *stretch);
        things
    }

    #[test]
    fn between_lines() {
        assert_eq!(best(&lines(60, 20, 1010), 0, px(1010)), px(1000));
        // Also where lines are tall, or the sheet is small.
        assert_eq!(best(&lines(20, 70, 1000), 0, px(1000)), px(980));
        assert_eq!(best(&lines(60, 20, 190), px(1000), px(1190)), px(1180));
    }

    #[test]
    fn a_paragraphs_first_lines() {
        let mut text = lines(60, 20, 1010);
        text.push(((px(980), px(1020)), Weight::FEW_LINES));
        assert_eq!(best(&sorted(text), 0, px(1010)), px(980));
    }

    #[test]
    fn figures_beside_text() {
        // Two that overlap a little, as they float beside lines all the way: the second goes
        // to the next sheet, and the first does not follow it.
        let mut things = lines(60, 20, 1000);
        things.push(((px(300), px(710)), Weight::AVOID));
        things.push(((px(700), px(1100)), Weight::AVOID));
        let at = best(&sorted(things), 0, px(1000));
        assert!((px(700)..=px(710)).contains(&at), "{}", at / PIXEL);
    }

    #[test]
    fn lines_that_are_not_level() {
        // Two columns: through as few lines as can be, near the end of the sheet.
        let mut things = lines(60, 20, 1000);
        things.extend(lines(45, 27, 1000));
        assert!(best(&sorted(things), 0, px(1000)) >= px(970));
    }

    #[test]
    fn a_picture_goes_to_the_next_sheet() {
        let mut things = lines(35, 20, 1000);
        things.push(((px(700), px(1200)), Weight::PICTURE));
        assert_eq!(best(&things, 0, px(1000)), px(700));
    }

    #[test]
    fn numbers() {
        assert_eq!(number(12, "decimal"), "12");
        assert_eq!(number(27, "lower-alpha"), "aa");
        assert_eq!(number(26, "upper-latin"), "Z");
        assert_eq!(number(1994, "lower-roman"), "mcmxciv");
        assert_eq!(number(3, "decimal-leading-zero"), "03");
    }
}
