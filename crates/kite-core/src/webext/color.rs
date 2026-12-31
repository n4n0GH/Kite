//! Colours as extensions give them (`setBadgeBackgroundColor`): `[r, g, b, a]` or CSS.
//! Kite keeps them as Qt reads them, `#AARRGGBB`, and tells them as four numbers.

use serde_json::{json, Value};

/// The names that are likely. (Qt knows the others too; they are kept as they are.)
const NAMES: &[(&str, [u8; 4])] = &[
    ("black", [0, 0, 0, 255]),
    ("white", [255, 255, 255, 255]),
    ("red", [255, 0, 0, 255]),
    ("green", [0, 128, 0, 255]),
    ("lime", [0, 255, 0, 255]),
    ("blue", [0, 0, 255, 255]),
    ("navy", [0, 0, 128, 255]),
    ("teal", [0, 128, 128, 255]),
    ("yellow", [255, 255, 0, 255]),
    ("orange", [255, 165, 0, 255]),
    ("purple", [128, 0, 128, 255]),
    ("maroon", [128, 0, 0, 255]),
    ("olive", [128, 128, 0, 255]),
    ("silver", [192, 192, 192, 255]),
    ("gray", [128, 128, 128, 255]),
    ("grey", [128, 128, 128, 255]),
    ("transparent", [0, 0, 0, 0]),
];

/// The colour an extension gave, for the interface; None for none, or what is no colour.
pub fn given(color: &Value) -> Option<String> {
    let [r, g, b, a] = match color {
        Value::Array(parts) => {
            let part = |i: usize| parts.get(i).and_then(Value::as_f64).map(|v| v.clamp(0.0, 255.0) as u8);
            [part(0)?, part(1)?, part(2)?, part(3).unwrap_or(255)]
        }
        Value::String(text) => match css(text) {
            Some(color) => color,
            // (A name: Qt knows them, and shows none for what isn't one.)
            None => return Some(text.trim().to_ascii_lowercase()).filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphabetic())),
        },
        _ => return None,
    };
    Some(format!("#{a:02x}{r:02x}{g:02x}{b:02x}"))
}

/// One of `given`'s as extensions are told it.
pub fn told(color: &Option<String>) -> Value {
    let Some(color) = color else { return Value::Null };
    let digits = color.strip_prefix('#').unwrap_or("");
    let at = |i: usize| digits.get(i..i + 2).and_then(|d| u8::from_str_radix(d, 16).ok()).unwrap_or(0);
    match digits.len() {
        8 => json!([at(2), at(4), at(6), at(0)]),
        6 => json!([at(0), at(2), at(4), 255]),
        _ => json!(color),
    }
}

fn css(text: &str) -> Option<[u8; 4]> {
    let text = text.trim().to_ascii_lowercase();
    if let Some((_, color)) = NAMES.iter().find(|(name, _)| *name == text) {
        return Some(*color);
    }
    if let Some(digits) = text.strip_prefix('#') {
        let digit = |i: usize| digits.get(i..i + 1).and_then(|d| u8::from_str_radix(d, 16).ok());
        let short = |i: usize| digit(i).map(|d| d * 17);
        let long = |i: usize| Some(digit(2 * i)? * 16 + digit(2 * i + 1)?);
        return match digits.len() {
            3 => Some([short(0)?, short(1)?, short(2)?, 255]),
            4 => Some([short(0)?, short(1)?, short(2)?, short(3)?]),
            6 => Some([long(0)?, long(1)?, long(2)?, 255]),
            8 => Some([long(0)?, long(1)?, long(2)?, long(3)?]),
            _ => None,
        };
    }
    let inside = text.strip_prefix("rgba(").or(text.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = inside.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    let part = |i: usize, whole: f64| -> Option<u8> {
        let part = parts.get(i)?;
        let value = match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok()? * 2.55,
            None => part.parse::<f64>().ok()? * 255.0 / whole,
        };
        Some(value.clamp(0.0, 255.0).round() as u8)
    };
    match parts.len() {
        3 => Some([part(0, 255.0)?, part(1, 255.0)?, part(2, 255.0)?, 255]),
        4 => Some([part(0, 255.0)?, part(1, 255.0)?, part(2, 255.0)?, part(3, 1.0)?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_as_qt_reads_them_and_back() {
        for (from, to, back) in [
            (json!([255, 0, 0, 255]), "#ffff0000", json!([255, 0, 0, 255])),
            (json!([1, 2, 3]), "#ff010203", json!([1, 2, 3, 255])),
            (json!("#ff000080"), "#80ff0000", json!([255, 0, 0, 128])),
            (json!("#F00"), "#ffff0000", json!([255, 0, 0, 255])),
            (json!("rgba(0, 128, 0, 0.5)"), "#80008000", json!([0, 128, 0, 128])),
            (json!("rgb(100% 0% 0%)"), "#ffff0000", json!([255, 0, 0, 255])),
            (json!("Green"), "#ff008000", json!([0, 128, 0, 255])),
            (json!("rebeccapurple"), "rebeccapurple", json!("rebeccapurple")),
        ] {
            let kept = given(&from);
            assert_eq!((kept.as_deref(), told(&kept)), (Some(to), back), "{from}");
        }
        for none in [json!(null), json!(""), json!("#12"), json!("#ä1"), json!("url(x)"), json!([1, 2])] {
            assert_eq!(given(&none), None, "{none}");
        }
    }
}
