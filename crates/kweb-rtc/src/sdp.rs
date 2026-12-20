//! Session descriptions: their text, taken apart and put together. What the lines mean is
//! `jsep`'s.

use std::fmt::Write;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attributes(pub Vec<Attribute>);

impl Attributes {
    pub fn push(&mut self, name: &str, value: impl Into<String>) {
        self.0.push(Attribute { name: name.into(), value: value.into() });
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |a| a.name == name).map(|a| a.value.as_str())
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|a| a.name == name).map(|a| a.value.as_str())
    }
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// `audio`, `video`, `application`.
    pub kind: String,
    pub port: u16,
    pub protocol: String,
    pub formats: Vec<String>,
    pub attributes: Attributes,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Description {
    pub origin: String,
    pub attributes: Attributes,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SyntaxError {
    pub line: usize,
    pub what: String,
}

/// What an `rtpmap` line says, and the others about the same number.
#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub number: u8,
    pub name: String,
    pub clock: u32,
    pub channels: u32,
    pub parameters: String,
    pub feedback: Vec<String>,
}

impl Format {
    pub fn parameter(&self, name: &str) -> Option<&str> {
        parameter(&self.parameters, name)
    }
}

pub fn parameter<'a>(parameters: &'a str, name: &str) -> Option<&'a str> {
    parameters.split(';').filter_map(|p| p.trim().split_once('=')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, value)| value)
}

impl Section {
    /// One of the connection, or of the whole description.
    pub fn attribute<'a>(&'a self, whole: &'a Description, name: &str) -> Option<&'a str> {
        self.attributes.get(name).or_else(|| whole.attributes.get(name))
    }

    pub fn mid(&self) -> Option<&str> {
        self.attributes.get("mid")
    }

    pub fn direction<'a>(&'a self, whole: &'a Description) -> &'static str {
        ["sendrecv", "sendonly", "recvonly", "inactive"]
            .into_iter()
            .find(|d| self.attributes.has(d))
            .or_else(|| ["sendrecv", "sendonly", "recvonly", "inactive"].into_iter().find(|d| whole.attributes.has(d)))
            .unwrap_or("sendrecv")
    }

    /// Nothing is to go by it: port 0, unless it only says that it goes with another.
    pub fn is_refused(&self) -> bool {
        self.port == 0 && !self.attributes.has("bundle-only")
    }

    pub fn media_formats(&self) -> Vec<Format> {
        // (Numbers that need no `rtpmap`, as old telephones leave it out.)
        let known = |number| match number {
            0 => Some(("PCMU", 8000, 1)),
            8 => Some(("PCMA", 8000, 1)),
            9 => Some(("G722", 8000, 1)),
            _ => None,
        };
        let about = |name: &str, number: u8| -> Vec<String> {
            let of = |value: &str| {
                let (about, rest) = value.split_once(' ')?;
                (about == "*" || about.parse() == Ok(number)).then(|| rest.trim().to_owned())
            };
            self.attributes.all(name).filter_map(of).collect()
        };
        let read = |format: &String| {
            let number: u8 = format.parse().ok().filter(|n| *n < 128)?;
            let map = about("rtpmap", number);
            let (name, clock, channels) = match map.first() {
                Some(map) => {
                    let mut parts = map.split('/');
                    (parts.next()?.to_owned(), parts.next()?.trim().parse().ok()?, parts.next().and_then(|c| c.trim().parse().ok()).unwrap_or(1))
                }
                None => known(number).map(|(name, clock, channels)| (name.to_owned(), clock, channels))?,
            };
            let parameters = about("fmtp", number).into_iter().next().unwrap_or_default();
            Some(Format { number, name, clock, channels, parameters, feedback: about("rtcp-fb", number) })
        };
        self.formats.iter().filter_map(read).collect()
    }

    /// Header extensions: number, which way, name.
    pub fn extensions(&self) -> Vec<(u8, String, String)> {
        let read = |value: &str| {
            let mut parts = value.split_ascii_whitespace();
            let (number, way) = match parts.next()?.split_once('/') {
                Some((number, way)) => (number.to_owned(), way.to_owned()),
                None => (value.split_ascii_whitespace().next()?.to_owned(), String::new()),
            };
            Some((number.parse().ok()?, way, parts.next()?.to_owned()))
        };
        self.attributes.all("extmap").filter_map(read).collect()
    }

    /// `ssrc`s with the one that sends what was lost again.
    pub fn sources(&self) -> Vec<(u32, Option<u32>)> {
        let mut all: Vec<u32> = Vec::new();
        for ssrc in self.attributes.all("ssrc").filter_map(|v| v.split(' ').next()?.parse().ok()) {
            if !all.contains(&ssrc) {
                all.push(ssrc);
            }
        }
        let pairs: Vec<(u32, u32)> = self
            .attributes
            .all("ssrc-group")
            .filter_map(|v| {
                let mut parts = v.split_ascii_whitespace();
                (parts.next()? == "FID").then(|| Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?)))?
            })
            .collect();
        // (Those of other groups, error correction and the old way of several sizes, are not for playing.)
        let others: Vec<u32> = self
            .attributes
            .all("ssrc-group")
            .filter(|v| !v.starts_with("FID"))
            .flat_map(|v| v.split_ascii_whitespace().skip(2).filter_map(|s| s.parse().ok()))
            .collect();
        all.into_iter()
            .filter(|ssrc| !pairs.iter().any(|(_, again)| again == ssrc) && !others.contains(ssrc))
            .map(|ssrc| (ssrc, pairs.iter().find(|(first, _)| *first == ssrc).map(|(_, again)| *again)))
            .collect()
    }

    /// The streams a track is in, and what it is called there.
    pub fn stream_names(&self) -> Option<(Vec<String>, String)> {
        let lines: Vec<&str> = match self.attributes.all("msid").collect::<Vec<_>>() {
            lines if !lines.is_empty() => lines,
            // (As it was before `msid` had a line of its own.)
            _ => self.attributes.all("ssrc").filter_map(|v| v.split_once(" msid:").map(|(_, m)| m)).take(1).collect(),
        };
        let mut streams: Vec<String> = Vec::new();
        let mut track = String::new();
        for line in &lines {
            let mut parts = line.split_ascii_whitespace();
            let stream = parts.next().unwrap_or("-");
            track = parts.next().unwrap_or(&track).to_owned();
            if stream != "-" && !streams.iter().any(|s| s == stream) {
                streams.push(stream.to_owned());
            }
        }
        (!lines.is_empty()).then_some((streams, track))
    }

    /// The names of the layers it sends (`send`) or would take.
    pub fn layers(&self, way: &str) -> Vec<String> {
        let Some(line) = self.attributes.get("simulcast") else { return Vec::new() };
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        let Some(at) = words.iter().position(|w| *w == way) else { return Vec::new() };
        let list = words.get(at + 1).copied().unwrap_or("");
        list.split(';').filter_map(|one| one.split(',').next()).map(|one| one.trim_start_matches('~').to_owned()).filter(|one| !one.is_empty()).collect()
    }
}

impl Description {
    /// The sections that go over one connection.
    pub fn bundle(&self) -> Vec<&str> {
        self.attributes.all("group").filter_map(|v| v.strip_prefix("BUNDLE")).flat_map(str::split_ascii_whitespace).collect()
    }

    pub fn parse(text: &str) -> Result<Self, SyntaxError> {
        let mut description = Self::default();
        let mut lines = text.lines().enumerate().map(|(i, line)| (i + 1, line.trim_end())).filter(|(_, line)| !line.is_empty());
        match lines.next() {
            Some((_, "v=0")) => {}
            Some((line, _)) => return Err(SyntaxError { line, what: "it has to begin with v=0".into() }),
            None => return Err(SyntaxError { line: 0, what: "it is empty".into() }),
        }
        for (number, line) in lines {
            let wrong = |what: &str| SyntaxError { line: number, what: format!("{what}: {}", line.chars().take(120).collect::<String>()) };
            let (letter, rest) = line.split_once('=').filter(|(letter, _)| letter.len() == 1).ok_or_else(|| wrong("not a line of a description"))?;
            match letter {
                "o" => description.origin = rest.to_owned(),
                "m" => {
                    let mut parts = rest.split_ascii_whitespace();
                    let kind = parts.next().ok_or_else(|| wrong("no kind"))?.to_owned();
                    let port = parts.next().and_then(|p| p.split('/').next()?.parse().ok()).ok_or_else(|| wrong("no port"))?;
                    let protocol = parts.next().ok_or_else(|| wrong("no protocol"))?.to_owned();
                    description.sections.push(Section { kind, port, protocol, formats: parts.map(str::to_owned).collect(), attributes: Attributes::default() });
                }
                "a" => {
                    let (name, value) = rest.split_once(':').unwrap_or((rest, ""));
                    if name.is_empty() || matches!(name, "mid" | "rtpmap" | "fmtp" | "ice-ufrag" | "ice-pwd" | "fingerprint") && value.is_empty() {
                        return Err(wrong("not an attribute"));
                    }
                    let to = description.sections.last_mut().map_or(&mut description.attributes, |section| &mut section.attributes);
                    to.push(name, value);
                }
                _ => {}
            }
        }
        Ok(description)
    }

    pub fn text(&self) -> String {
        let mut text = format!("v=0\r\no={}\r\ns=-\r\nt=0 0\r\n", self.origin);
        let attributes = |text: &mut String, attributes: &Attributes| {
            for Attribute { name, value } in &attributes.0 {
                let _ = if value.is_empty() { write!(text, "a={name}\r\n") } else { write!(text, "a={name}:{value}\r\n") };
            }
        };
        attributes(&mut text, &self.attributes);
        for section in &self.sections {
            let _ = write!(text, "m={} {} {} {}\r\nc=IN IP4 0.0.0.0\r\n", section.kind, section.port, section.protocol, section.formats.join(" "));
            attributes(&mut text, &section.attributes);
        }
        text
    }
}
