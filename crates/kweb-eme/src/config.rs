//! `navigator.requestMediaKeySystemAccess`: of the configurations a page offers, the first that
//! the key system can do, as it is to be given back (`getConfiguration()`). As Firefox answers,
//! with its words: they are what pages see.

/// What a configuration says of an identifier or of state kept between sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Required,
    Optional,
    NotAllowed,
}

impl Requirement {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "required" => Some(Self::Required),
            "optional" => Some(Self::Optional),
            "not-allowed" => Some(Self::NotAllowed),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Optional => "optional",
            Self::NotAllowed => "not-allowed",
        }
    }
}

/// A kind of media the page wants to play: its type with codecs, how it is encrypted, how
/// robust the key system is to be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capability {
    pub content_type: String,
    pub encryption_scheme: Option<String>,
    pub robustness: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub label: String,
    pub init_data_types: Vec<String>,
    pub audio: Vec<Capability>,
    pub video: Vec<Capability>,
    pub distinctive_identifier: Requirement,
    pub persistent_state: Requirement,
    /// Not given: only temporary sessions.
    pub session_types: Option<Vec<String>>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            label: String::new(),
            init_data_types: Vec::new(),
            audio: Vec::new(),
            video: Vec::new(),
            distinctive_identifier: Requirement::Optional,
            persistent_state: Requirement::Optional,
            session_types: None,
        }
    }
}

/// Why none is given: a `TypeError` or a `NotSupportedError`, with Firefox's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    TypeError(&'static str),
    NotSupported(&'static str),
}

/// What Widevine can do for the media: in software, as the CDM is on Linux.
const WIDEVINE_ROBUSTNESS: [&str; 3] = ["", "SW_SECURE_CRYPTO", "SW_SECURE_DECODE"];

/// Whether a page is refused one of the configurations it offers only because there is no
/// Widevine CDM: with one, it could play.
pub fn lacks_widevine(key_system: &str, offered: &[Configuration], playable: impl Fn(&str) -> bool) -> bool {
    key_system == crate::WIDEVINE
        && crate::widevine::is_missing()
        && offered.iter().any(|configuration| configuration_of(configuration, &WIDEVINE_ROBUSTNESS, true, &playable).is_some())
}

/// The init data types Clear Key reads.
pub const INIT_DATA_TYPES: [&str; 3] = ["cenc", "keyids", "webm"];

/// The configuration of `key_system` to give, of those offered. `playable` says whether media of
/// a type (with its codecs) can be played at all.
pub fn supported(key_system: &str, offered: &[Configuration], playable: impl Fn(&str) -> bool) -> Result<Configuration, Refusal> {
    if key_system.is_empty() {
        return Err(Refusal::TypeError("Key system string is empty"));
    }
    if offered.is_empty() {
        return Err(Refusal::TypeError("Candidate MediaKeySystemConfigs is empty"));
    }
    let robustness: &[&str] = match key_system {
        crate::CLEAR_KEY => &[""],
        crate::WIDEVINE if crate::widevine::available() => &WIDEVINE_ROBUSTNESS,
        crate::WIDEVINE => return Err(Refusal::NotSupported("Widevine EME disabled")),
        _ => return Err(Refusal::NotSupported("Key system is unsupported")),
    };
    offered
        .iter()
        .find_map(|configuration| configuration_of(configuration, robustness, key_system == crate::WIDEVINE, &playable))
        .ok_or(Refusal::NotSupported("Key system configuration is not supported"))
}

/// `keeps`: the key system can keep state (Widevine's CDM, in the site's folder).
fn configuration_of(offered: &Configuration, robustness: &[&str], keeps: bool, playable: &impl Fn(&str) -> bool) -> Option<Configuration> {
    let init_data_types: Vec<String> = offered.init_data_types.iter().filter(|kind| INIT_DATA_TYPES.contains(&kind.as_str())).cloned().collect();
    if !offered.init_data_types.is_empty() && init_data_types.is_empty() {
        return None;
    }
    // Clear Key keeps nothing and has no identifier.
    if offered.distinctive_identifier == Requirement::Required || (offered.persistent_state == Requirement::Required && !keeps) {
        return None;
    }
    let session_types = offered.session_types.clone().unwrap_or_else(|| vec!["temporary".to_owned()]);
    if session_types.iter().any(|kind| kind != "temporary") {
        return None;
    }
    let capabilities = |asked: &[Capability]| -> Option<Vec<Capability>> {
        let given: Vec<Capability> = asked
            .iter()
            .filter(|capability| {
                !capability.content_type.is_empty()
                    && robustness.contains(&capability.robustness.as_str())
                    && capability.encryption_scheme.as_deref().is_none_or(|scheme| matches!(scheme, "cenc" | "cbcs" | "cbcs-1-9"))
                    && playable(&capability.content_type)
            })
            .cloned()
            .collect();
        (asked.is_empty() || !given.is_empty()).then_some(given)
    };
    Some(Configuration {
        label: offered.label.clone(),
        init_data_types,
        audio: capabilities(&offered.audio)?,
        video: capabilities(&offered.video)?,
        distinctive_identifier: Requirement::NotAllowed,
        // (Kept where the page asks for it: else not.)
        persistent_state: if offered.persistent_state == Requirement::Required { Requirement::Required } else { Requirement::NotAllowed },
        session_types: Some(session_types),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(kind: &str) -> Capability {
        Capability { content_type: kind.into(), ..Default::default() }
    }

    fn playable(kind: &str) -> bool {
        kind.contains("avc1") || kind.contains("mp4a") || kind.contains("vp9")
    }

    #[test]
    fn as_firefox_answers() {
        let _turn = crate::widevine::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let offered = Configuration {
            label: "x".into(),
            init_data_types: vec!["cenc".into(), "keyids".into(), "webm".into()],
            video: vec![video(r#"video/mp4; codecs="avc1.42E01E""#), video(r#"video/webm; codecs="vp9""#)],
            audio: vec![video(r#"audio/mp4; codecs="mp4a.40.2""#)],
            ..Default::default()
        };
        let given = supported(crate::CLEAR_KEY, &[offered.clone()], playable).unwrap();
        assert_eq!(given.video.len(), 2);
        assert_eq!(given.label, "x");
        assert_eq!(given.distinctive_identifier, Requirement::NotAllowed);
        assert_eq!(given.session_types, Some(vec!["temporary".to_owned()]));
        assert_eq!(supported("", &[offered.clone()], playable), Err(Refusal::TypeError("Key system string is empty")));
        assert_eq!(supported(crate::CLEAR_KEY, &[], playable), Err(Refusal::TypeError("Candidate MediaKeySystemConfigs is empty")));
        assert_eq!(supported("org.example", &[offered.clone()], playable), Err(Refusal::NotSupported("Key system is unsupported")));
        // (Widevine as there is a CDM on the machine or not.)
        let widevine = supported(crate::WIDEVINE, &[offered.clone()], playable);
        if crate::widevine::available() {
            assert!(widevine.is_ok());
        } else {
            assert_eq!(widevine, Err(Refusal::NotSupported("Widevine EME disabled")));
        }
        // (It lacks one if there is none and there is something to play with it.)
        let hardware = Configuration {
            video: vec![Capability { robustness: "HW_SECURE_ALL".into(), ..video(r#"video/mp4; codecs="avc1.42E01E""#) }],
            ..Default::default()
        };
        assert_eq!(lacks_widevine(crate::WIDEVINE, &[hardware.clone(), offered.clone()], playable), crate::widevine::is_missing());
        assert!(!lacks_widevine(crate::WIDEVINE, &[hardware], playable));
        assert!(!lacks_widevine(crate::CLEAR_KEY, &[offered], playable));
        // An empty one is given back empty.
        let nothing = supported(crate::CLEAR_KEY, &[Configuration::default()], playable).unwrap();
        assert!(nothing.video.is_empty() && nothing.init_data_types.is_empty());
    }

    #[test]
    fn what_is_refused() {
        let unplayable = Configuration { video: vec![video(r#"video/mp4; codecs="bogus""#)], ..Default::default() };
        let persistent = Configuration { session_types: Some(vec!["persistent-license".into()]), ..Default::default() };
        let robust = Configuration {
            video: vec![Capability { robustness: "SW_SECURE_CRYPTO".into(), ..video(r#"video/mp4; codecs="avc1.42E01E""#) }],
            ..Default::default()
        };
        for one in [unplayable, persistent, robust] {
            assert_eq!(supported(crate::CLEAR_KEY, &[one], playable), Err(Refusal::NotSupported("Key system configuration is not supported")));
        }
    }
}
