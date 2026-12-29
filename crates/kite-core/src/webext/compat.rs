//! Compatibility shims for extension code written against Firefox internals.
//!
//! uBlock Origin injects its scriptlets (the page-world code that strips
//! e.g. YouTube's video ads) from a content script by inserting an inline
//! `<script>` element, then checks it ran through `window.wrappedJSObject`.
//! Firefox and Chrome both exempt scripts inserted by extension content
//! scripts from the page's CSP and Trusted Types; QtWebEngine's isolated
//! worlds have no such exemption, so on sites like YouTube the insertion is
//! refused, and `wrappedJSObject` doesn't exist at all.
//!
//! Scripts Kite itself runs in the main world (user scripts and
//! `runJavaScript`) are not subject to CSP. So uBO's injector is recognised
//! and its scriptlets are run in the main world directly, while the
//! content-script side only records that they were injected.
//!
//! And pictures in the colour of the element that shows them ([`context_fill_css`],
//! [`context_fill_svg`]).

use serde_json::Value;

/// uBO's Firefox scriptlet injector, split apart.
#[derive(Debug, Clone, PartialEq)]
pub struct MainWorldInjection {
    /// The code with the injector replaced by an isolated-world stub.
    pub isolated: String,
    /// Code to run in the page's main world.
    pub main: String,
}

const MARKER: &str = "self.uBO_scriptletsInjected !== undefined";
const ARG_START: &str = ")({\"hostname\":";

/// The wrapper since uBO 1.70: the code for the page's world is handed to a function that
/// runs the isolated world's scriptlets itself, and puts the page's into it with a
/// `<script>` in a closed shadow tree, or from a `blob:` address. A page's policy stops
/// both, and whether it worked is read through `wrappedJSObject`.
const NEWER_MARKER: &str = "function uBO_legacyIsolatedWorldWrapper(";
const NEWER_ARG_START: &str = ")({\"sentinel\":";

fn split_newer_injector(code: &str) -> Option<MainWorldInjection> {
    let arg = code.rfind(NEWER_ARG_START)? + 2;
    let mut it = serde_json::Deserializer::from_str(&code[arg..]).into_iter::<Value>();
    let mut details = it.next()?.ok()?;
    let rest = &code[arg + it.byte_offset()..];
    let main = details["mainCode"].as_str()?.to_owned();
    details["mainCode"] = Value::Null;
    let isolated = format!("{}{details}{rest}", &code[..arg]);
    // It begins with the name of the site it is for. uBO sends it as the page is asked for,
    // when the one before may still be shown: that one isn't to have it. (A document without
    // an address, about:blank, is its page's.)
    let host = code.strip_prefix("// ").and_then(|rest| rest.split_once('\n')).map(|(host, _)| serde_json::to_string(host.trim()).unwrap());
    let there = |code: String| match &host {
        Some(host) => format!("if (['', {host}].includes(location.hostname)) {{\n{code}\n}}"),
        None => code,
    };
    Some(MainWorldInjection { isolated: there(isolated), main: there(main) })
}

/// Find uBO's scriptlet injector in `code` (as passed to
/// `contentScripts.register` / `tabs.executeScript`).
pub fn split_main_world_injector(code: &str) -> Option<MainWorldInjection> {
    if code.contains(NEWER_MARKER) {
        return split_newer_injector(code);
    }
    let marker = code.find(MARKER)?;
    if !code.contains("wrappedJSObject") {
        return None;
    }
    let start = code[..marker].rfind("(function(details)")?;
    let arg = marker + code[marker..].find(ARG_START)? + 2;
    let mut it = serde_json::Deserializer::from_str(&code[arg..]).into_iter::<Value>();
    let details = it.next()?.ok()?;
    let rest = &code[arg + it.byte_offset()..];
    let rest = rest.strip_prefix(");").or_else(|| rest.strip_prefix(')'))?;
    let end = code.len() - rest.len();

    let hostname = details["hostname"].as_str().unwrap_or_default();
    let scriptlets = details["scriptlets"].as_str().unwrap_or_default();
    let host = serde_json::to_string(hostname).unwrap();
    let filters = serde_json::to_string(&details["filters"]).unwrap();
    // Run once per document even if both the registered script and
    // executeScript deliver it.
    let guard = serde_json::to_string(&format!("__kiteScriptlets{:016x}", fnv1a(scriptlets))).unwrap();
    let main = format!(
        "(function() {{\n\
         if ({host} !== '' && location.hostname !== {host}) return;\n\
         if (Object.prototype.hasOwnProperty.call(self, {guard})) return;\n\
         Object.defineProperty(self, {guard}, {{ value: true }});\n\
         {scriptlets}\n\
         }})();"
    );
    let stub =
        format!("if (self.uBO_scriptletsInjected === undefined && ({host} === '' || location.hostname === {host})) self.uBO_scriptletsInjected = {filters};");
    Some(MainWorldInjection { isolated: format!("{}{stub}{}", &code[..start], &code[end..]), main })
}

/// The declarations of a block of CSS (without its braces), at the `;` between them.
fn declarations(block: &str) -> Vec<&str> {
    let (mut out, mut from, mut depth) = (vec![], 0, 0i32);
    let mut structure = Structure::default();
    for (i, b) in block.bytes().enumerate() {
        match structure.of(b, block.as_bytes().get(i + 1).copied()) {
            Some(b'(') => depth += 1,
            Some(b')') => depth -= 1,
            Some(b';') if depth <= 0 => {
                out.push(&block[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&block[from..]);
    out
}

/// Goes through CSS a byte at a time and says which are its own: not in a comment or string.
#[derive(Default)]
struct Structure {
    quote: Option<u8>,
    comment: bool,
    before: u8,
}

impl Structure {
    fn of(&mut self, b: u8, next: Option<u8>) -> Option<u8> {
        let before = std::mem::replace(&mut self.before, b);
        if self.comment {
            if before == b'*' && b == b'/' {
                self.comment = false;
                self.before = 0;
            }
            return None;
        }
        if let Some(q) = self.quote {
            if before == b'\\' {
                self.before = 0;
            } else if b == q {
                self.quote = None;
            }
            return None;
        }
        match b {
            b'/' if next == Some(b'*') => {
                self.comment = true;
                self.before = 0;
                None
            }
            b'"' | b'\'' => {
                self.quote = Some(b);
                None
            }
            _ => Some(b),
        }
    }
}

/// An extension's SVG picture without Firefox's `context-fill`, the colour of the element that
/// shows it: QtWebEngine has it for markers only, and leaves a shape out that asks for it
/// elsewhere. Without such a colour Firefox takes what stands behind it, or black.
pub fn context_fill_svg(svg: &str) -> std::borrow::Cow<'_, str> {
    const NAME: &str = "context-fill";
    let mut parts = svg.split(NAME);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let value = part.trim_start();
        if part.starts_with('-') {
            // (`context-fill-opacity`: unknown, which makes it 1.)
            out.push_str(NAME);
            out.push_str(part);
        } else if value.is_empty() || value.starts_with(['"', '\'', ';', '}', '<', '!']) {
            out.push_str("black");
            out.push_str(part);
        } else {
            out.push_str(value);
        }
    }
    if out == svg {
        svg.into()
    } else {
        out.into()
    }
}

/// A picture drawn in the `fill` of the element that shows it: Firefox's own icons and
/// extensions written for it do that with an SVG filter on `FillPaint`, which QtWebEngine
/// takes for the picture itself, in its own colours. The same comes of the picture as a mask
/// over that colour. (`fill` is kept in a property of Kite's beside it: it may be another rule
/// that sets it, for the pointer over it say.) `paints` says whether a filter's address is of
/// such a one.
pub fn context_fill_css(css: &str, paints: impl Fn(&str) -> bool) -> std::borrow::Cow<'_, str> {
    let address = |value: &str| {
        let inside = value.trim().strip_prefix("url(")?.strip_suffix(')')?;
        Some(inside.trim().trim_matches(['"', '\'']).to_owned())
    };
    let property =
        |d: &str| d.split_once(':').map(|(name, value)| (name.rsplit("*/").next().unwrap_or(name).trim().to_ascii_lowercase(), value.trim().to_owned()));
    let is_filter = |d: &str| property(d).is_some_and(|(name, value)| name == "filter" && address(&value).is_some_and(|a| paints(&a)));
    if !css.contains("filter") || !css.contains("fill") {
        return css.into();
    }
    // (The innermost blocks: the declarations of a rule.)
    let (mut blocks, mut open) = (vec![], None);
    let mut structure = Structure::default();
    for (i, b) in css.bytes().enumerate() {
        match structure.of(b, css.as_bytes().get(i + 1).copied()) {
            Some(b'{') => open = Some(i + 1),
            Some(b'}') => blocks.extend(open.take().map(|from| from..i)),
            _ => {}
        }
    }
    if !blocks.iter().any(|b| declarations(&css[b.clone()]).into_iter().any(is_filter)) {
        return css.into();
    }
    let (mut out, mut done) = (String::with_capacity(css.len() + 512), 0);
    for block in blocks {
        out.push_str(&css[done..block.start]);
        done = block.end;
        let all = declarations(&css[block]);
        let masked = all.iter().any(|d| is_filter(d));
        let last = all.len() - 1;
        for (i, d) in all.into_iter().enumerate() {
            match property(d) {
                Some((name, _)) if masked && name == "filter" => out.push_str("background-color: var(--kite-context-fill, currentColor)"),
                Some((name, value))
                    if masked && matches!(name.as_str(), "background-image" | "background-position" | "background-repeat" | "background-size") =>
                {
                    out.push_str(&format!("{}: {value}", name.replace("background", "mask")));
                }
                Some((name, value)) if name == "fill" => out.push_str(&format!("{d}; --kite-context-fill: {value}")),
                _ => out.push_str(d),
            }
            if i != last {
                out.push(';');
            }
        }
    }
    out.push_str(&css[done..]);
    out.into()
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_that_ask_for_their_elements_colour() {
        assert_eq!(
            context_fill_svg(
                r#"<path fill="context-fill" fill-opacity="context-fill-opacity"/><rect fill="context-fill light-dark(black, white)"/><g style="fill: context-fill; x: 1"/>"#
            ),
            r#"<path fill="black" fill-opacity="context-fill-opacity"/><rect fill="light-dark(black, white)"/><g style="fill: black; x: 1"/>"#
        );
        assert_eq!(context_fill_svg("<svg fill=\"red\"/>"), "<svg fill=\"red\"/>");
    }

    #[test]
    fn pictures_in_the_elements_colour() {
        let paints = |a: &str| a == "/img/filters.svg#fill";
        // As Multi-Account Containers has it.
        let css = "/* a { filter } */ .icon { background-image: var(--i); background-size: 16px; fill: var(--c); filter: url('/img/filters.svg#fill'); }\n@media all { .row:hover .icon { fill: #0094fb } }";
        assert_eq!(
            context_fill_css(css, paints),
            "/* a { filter } */ .icon {mask-image: var(--i);mask-size: 16px; fill: var(--c); --kite-context-fill: var(--c);background-color: var(--kite-context-fill, currentColor); }\n@media all { .row:hover .icon { fill: #0094fb ; --kite-context-fill: #0094fb} }"
        );
        // Another filter, or none, or only in a string or comment: nothing changes.
        for css in [
            ".a { fill: red; filter: url(/img/filters.svg#blur); background-image: url(a;b.png) }",
            ".a { fill: red; content: \"filter: url('/img/filters.svg#fill')\" }",
            ".a { fill: red; /* filter: url(/img/filters.svg#fill); */ }",
            "svg { fill: red }",
            "",
        ] {
            assert_eq!(context_fill_css(css, paints), css);
        }
    }
    use serde_json::json;

    /// Shaped like uBO's `vAPI.scriptletsInjector` output.
    fn injector(details: &Value) -> String {
        format!(
            "(function(details) {{\n            if ( self.uBO_scriptletsInjected !== undefined ) {{ return; }}\n            const s = document.createElement('script');\n            if ( self.wrappedJSObject[details.sentinel] ) {{ return 0; }}\n        }})({});",
            serde_json::to_string(details).unwrap()
        )
    }

    #[test]
    fn splits_ubo_injector() {
        let d = json!({"hostname": "www.youtube.com", "scriptlets": "try { setConstant('a', '}); ') } catch {}", "filters": "youtube.com##+js(x)", "sentinel": "abc"});
        let code = format!("// logger\n\n{}\n\n// isolated part", injector(&d));
        let r = split_main_world_injector(&code).unwrap();
        assert!(r.isolated.starts_with("// logger\n\nif (self.uBO_scriptletsInjected === undefined"));
        assert!(r.isolated.ends_with("self.uBO_scriptletsInjected = \"youtube.com##+js(x)\";\n\n// isolated part"));
        assert!(!r.isolated.contains("wrappedJSObject"));
        assert!(r.main.contains("try { setConstant('a', '}); ') } catch {}"));
        assert!(r.main.contains("location.hostname !== \"www.youtube.com\""));
    }

    /// As uBO 1.77 puts it together (`uBO_assembleLegacyCode`).
    #[test]
    fn splits_the_newer_wrapper() {
        let newer = |details: &str| {
            format!("// a.example\n(function uBO_legacyIsolatedWorldWrapper(details) {{\n  own();\n  if ( details.mainCode ) {{ self.wrappedJSObject[details.sentinel]; }}\n  return 0;\n}})({details});")
        };
        let main = r#"(function(){ f(")({\"sentinel\":"); })();"#;
        let r = split_main_world_injector(&newer(&format!(r#"{{"sentinel":"s-1","mainCode":{}}}"#, json!(main)))).unwrap();
        assert_eq!(r.main, format!("if (['', \"a.example\"].includes(location.hostname)) {{\n{main}\n}}"));
        assert!(r.isolated.contains("own();") && r.isolated.contains("\"mainCode\":null") && !r.isolated.contains("f("), "{}", r.isolated);
        // Nothing for the page's world: run as it is.
        assert_eq!(split_main_world_injector(&newer(r#"{"sentinel":"s-1"}"#)), None);
    }

    #[test]
    fn leaves_other_code_alone() {
        assert_eq!(split_main_world_injector("console.log(1)"), None);
        assert_eq!(split_main_world_injector("if (self.uBO_scriptletsInjected !== undefined) {}"), None);
    }
}
