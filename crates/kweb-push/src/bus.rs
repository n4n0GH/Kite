//! The desktop's push distributor, over D-Bus (UnifiedPush, DBUS_0.3.0:
//! <https://unifiedpush.org/developers/spec/dbus/>). KDE's is `kunifiedpush-distributor`;
//! which push service it uses is set up in System Settings.
//!
//! Kite asks it for an address for each subscription, named by a token, and it calls Kite
//! with what is sent there. For that Kite has a name on the bus ([`Address::name`]). The
//! distributor starts what a D-Bus service file says for that name when nobody has it
//! ([`crate::keeper`]), and, when it starts itself, drops the subscriptions of names that no
//! service file is there for: without one all addresses change with every login.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use futures_util::StreamExt;
use zbus::fdo::RequestNameFlags;
use zbus::{block_on, Connection, OwnedVariant, Variant};

use crate::base64url;
use crate::mailbox::{Delivered, Letter, PostOffice, What};

const DISTRIBUTORS: &str = "org.unifiedpush.Distributor";
const KDES: &str = "org.unifiedpush.Distributor.kde";
const DISTRIBUTOR_PATH: &str = "/org/unifiedpush/Distributor";
const DISTRIBUTOR_INTERFACE: &str = "org.unifiedpush.Distributor2";
const CONNECTOR_PATH: &str = "/org/unifiedpush/Connector";
const BUS: &str = "org.freedesktop.DBus";
/// The program's name on the desktop.
const APP: &str = "io.github.n4n0gh.kite";
/// A distributor that waits for the network answers when it is back; a page doesn't.
const PATIENCE: Duration = Duration::from_secs(20);

type Words = HashMap<String, OwnedVariant>;

/// Where Kite is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub name: String,
    /// The program that keeps the mail while no Kite runs, with its arguments. None: its
    /// service file comes with the package (a Flatpak's: nothing in the sandbox could make
    /// one that the desktop sees).
    pub keeper: Option<Vec<String>>,
}

impl Address {
    /// `base` holds the profiles: a Kite with other profiles is another one to the
    /// distributor. `program` is how to start Kite again.
    pub fn of(base: &Path, program: &Path) -> Address {
        if Path::new("/.flatpak-info").exists() {
            return Address { name: APP.into(), keeper: None };
        }
        // (As it is on the disk, or the same folder would be two.)
        let base = base.canonicalize().unwrap_or_else(|_| base.to_owned());
        let keeper = [program.to_string_lossy().into_owned(), crate::keeper::ARGUMENT.into(), base.to_string_lossy().into_owned()];
        Address { name: format!("{APP}.push{:08x}", short_hash(base.as_os_str().as_bytes())), keeper: Some(keeper.to_vec()) }
    }
}

/// FNV-1a, folded: the same in every build, which the standard library's is not said to be.
fn short_hash(bytes: &[u8]) -> u32 {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
    (hash ^ (hash >> 32)) as u32
}

/// Why there is no subscription.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No session bus.
    NoBus,
    /// No distributor runs.
    NoDistributor,
    /// It has no push service set up, or wants something else of the user.
    NotSetUp,
    /// It said no, or nothing.
    Refused(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::NoBus => f.write_str("there is no session bus"),
            Trouble::NoDistributor => f.write_str("the desktop has no UnifiedPush distributor running"),
            Trouble::NotSetUp => f.write_str("the desktop's push distributor has no push service set up"),
            Trouble::Refused(why) => write!(f, "the push distributor refused: {why}"),
        }
    }
}

/// Kite as the distributor calls it.
struct Connector {
    office: PostOffice,
    /// Hears the tokens nobody knows, and "" each time something came.
    came: Sender<String>,
}

fn text(words: &Words, key: &str) -> String {
    words.get(key).and_then(|value| <&str>::try_from(value).ok()).unwrap_or_default().to_owned()
}

impl Connector {
    fn deliver(&self, words: &Words, what: What, body: Vec<u8>) -> zbus::fdo::Result<()> {
        let letter = Letter { token: text(words, "token"), what, body, when: crate::now() };
        let _ = self.came.send(String::new());
        match self.office.deliver(&letter) {
            Delivered::Yes => Ok(()),
            // (Not taken: the distributor keeps it, if it can.)
            Delivered::Failed => Err(zbus::fdo::Error::Failed("it could not be kept".into())),
            Delivered::Nonsense => {
                log::warn!("push: the distributor said something that isn't in its specification");
                Ok(())
            }
            Delivered::Unknown => {
                if letter.what != What::Over {
                    let _ = self.came.send(letter.token);
                }
                Ok(())
            }
        }
    }
}

#[zbus::interface(name = "org.unifiedpush.Connector2")]
impl Connector {
    fn message(&self, args: Words) -> zbus::fdo::Result<Words> {
        let name = text(&args, "id");
        let body = args.get("message").and_then(|value| Vec::<u8>::try_from(value.clone()).ok()).unwrap_or_default();
        self.deliver(&args, What::Message { name: name.clone() }, body)?;
        // (By its name the distributor knows that it has arrived.)
        let mut answer = Words::new();
        if !name.is_empty() {
            if let Ok(name) = Variant::from(name).try_into() {
                answer.insert("id".into(), name);
            }
        }
        Ok(answer)
    }

    fn new_endpoint(&self, args: Words) -> zbus::fdo::Result<Words> {
        // (KDE's has none for a moment while its push service is changed.)
        let endpoint = text(&args, "endpoint");
        if !endpoint.is_empty() {
            self.deliver(&args, What::Endpoint(endpoint), Vec::new())?;
        }
        Ok(Words::new())
    }

    fn unregistered(&self, args: Words) -> zbus::fdo::Result<Words> {
        self.deliver(&args, What::Over, Vec::new())?;
        Ok(Words::new())
    }
}

/// How the name is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Claim {
    /// A running Kite: before a keeper; behind another Kite, until that one ends.
    Kite,
    /// The keeper: only if nobody else has it, and for as long as nobody else wants it.
    Keeper,
}

#[derive(Clone)]
pub(crate) struct Bus {
    connection: Connection,
}

impl Bus {
    /// Connects, and is there to be called. `came` hears a token that nobody knows, and ""
    /// whenever something came.
    pub(crate) fn connect(name: &str, claim: Claim, office: PostOffice, came: Sender<String>) -> zbus::Result<Bus> {
        let flags = match claim {
            Claim::Kite => RequestNameFlags::REPLACE_EXISTING,
            Claim::Keeper => RequestNameFlags::ALLOW_REPLACEMENT | RequestNameFlags::DO_NOT_QUEUE,
        };
        block_on(async {
            let serving = |builder: zbus::connection::Builder<'static>| {
                builder.method_timeout(PATIENCE).serve_at(CONNECTOR_PATH, Connector { office: office.clone(), came: came.clone() })
            };
            let connection = kite_bus::connect(kite_bus::Bus::Session, serving).await?;
            connection.request_name_with_flags(name.to_owned(), flags).await?;
            Ok(Bus { connection })
        })
    }

    fn call<R: for<'d> serde::Deserialize<'d> + zbus::Type>(&self, member: &str, body: &(impl serde::Serialize + zbus::DynamicType)) -> zbus::Result<R> {
        block_on(self.connection.call_method(Some(BUS), "/org/freedesktop/DBus", Some(BUS), member, body))?.body().deserialize()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.connection.is_closed()
    }

    pub(crate) fn has_name(&self, name: &str) -> bool {
        let owner: zbus::Result<String> = self.call("GetNameOwner", &name);
        owner.is_ok_and(|owner| self.connection.unique_name().is_some_and(|own| own.as_str() == owner))
    }

    pub(crate) fn release_name(&self, name: &str) {
        let _ = block_on(self.connection.release_name(name.to_owned()));
    }

    /// The distributor to use: the one `UNIFIEDPUSH_DISTRIBUTOR` names, else KDE's, else the
    /// first there is.
    pub(crate) fn distributor(&self) -> Option<String> {
        let there: Vec<String> = self.call("ListNames", &()).ok()?;
        choose(there, std::env::var("UNIFIEDPUSH_DISTRIBUTOR").ok().as_deref())
    }

    fn ask(&self, distributor: &str, member: &str, words: HashMap<&str, Variant<'_>>) -> zbus::Result<Words> {
        block_on(self.connection.call_method(Some(distributor), DISTRIBUTOR_PATH, Some(DISTRIBUTOR_INTERFACE), member, &(words,)))?.body().deserialize()
    }

    /// Asks for an address for `token`, which comes as a call ([`What::Endpoint`]), possibly
    /// before this returns; also if it has one already. `name` is where Kite is called.
    pub(crate) fn register(&self, name: &str, token: &str, description: &str, server_key: Option<&[u8]>) -> Result<(), Trouble> {
        let distributor = self.distributor().ok_or(Trouble::NoDistributor)?;
        let mut words = HashMap::from([("service", Variant::from(name)), ("token", Variant::from(token)), ("description", Variant::from(description))]);
        if let Some(key) = server_key {
            words.insert("vapid", Variant::from(base64url::encode(key)));
        }
        let answer = self.ask(&distributor, "Register", words).map_err(|error| Trouble::Refused(error.to_string()))?;
        match (text(&answer, "success").as_str(), text(&answer, "reason").as_str()) {
            ("REGISTRATION_SUCCEEDED", _) => Ok(()),
            (_, "ACTION_REQUIRED") => Err(Trouble::NotSetUp),
            (_, reason) => Err(Trouble::Refused(reason.to_owned())),
        }
    }

    /// Whether there was a distributor to tell.
    pub(crate) fn unregister(&self, token: &str) -> bool {
        let Some(distributor) = self.distributor() else { return false };
        let answer = self.ask(&distributor, "Unregister", HashMap::from([("token", Variant::from(token))]));
        if let Err(error) = &answer {
            log::info!("push: the distributor could not be told that a subscription is over: {error}");
        }
        answer.is_ok()
    }

    /// Calls `arrived` whenever a distributor comes to the bus; returns when the bus is gone.
    pub(crate) fn watch_distributors(&self, arrived: impl Fn()) -> zbus::Result<()> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(BUS)
            .interface(BUS)
            .member("NameOwnerChanged")
            .arg0ns(DISTRIBUTORS)
            .build()?;
        let mut messages = block_on(zbus::MessageStream::for_match_rule(rule, &self.connection, None))?;
        // (Each waited for by itself: `arrived` asks the bus things too.)
        while let Some(message) = block_on(messages.next()) {
            let Ok(message) = message else { continue };
            let (_, _, new): (String, String, String) = message.body().deserialize()?;
            if !new.is_empty() {
                arrived();
            }
        }
        Ok(())
    }

    /// Has the desktop start the keeper when something comes and no Kite runs. `data_home`:
    /// where the user's service files are.
    pub(crate) fn install_keeper(&self, address: &Address, data_home: Option<PathBuf>) {
        let startable = |bus: &Bus| -> bool { bus.call::<Vec<String>>("ListActivatableNames", &()).is_ok_and(|names| names.contains(&address.name)) };
        let Some(command) = &address.keeper else {
            if !startable(self) {
                log::warn!(
                    "push: no D-Bus service file for {}: sites' push addresses will change with every login, and nothing arrives while Kite is closed",
                    address.name
                );
            }
            return;
        };
        let Some(folder) = data_home.map(|home| home.join("dbus-1/services")) else { return };
        let file = folder.join(format!("{}.service", address.name));
        let Some(wanted) = service_file(&address.name, command) else {
            return log::warn!("push: Kite can't be started for messages from where it is");
        };
        if std::fs::read_to_string(&file).is_ok_and(|there| there == wanted) && startable(self) {
            return;
        }
        if let Err(error) = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, wanted)) {
            return log::warn!("push: {} can't be written: {error}", file.display());
        }
        // (Some buses look for new files themselves, others have to be told.)
        let _: zbus::Result<()> = self.call("ReloadConfig", &());
    }
}

/// No subscription is left: nothing is to be started for them.
pub(crate) fn uninstall_keeper(address: &Address, data_home: Option<PathBuf>) {
    if let (Some(_), Some(home)) = (&address.keeper, data_home) {
        let _ = std::fs::remove_file(home.join("dbus-1/services").join(format!("{}.service", address.name)));
    }
}

/// Where the desktop looks for the user's own service files.
pub(crate) fn data_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")),
    }
}

/// None: a path that can't be written so that all buses read the same.
fn service_file(name: &str, command: &[String]) -> Option<String> {
    // (A new line would be another key of the file; and one of the two buses there are takes a
    // backslash for the beginning of an escape before it looks for quotes.)
    if command.iter().any(|word| word.contains(|c: char| c.is_control() || c == '\\')) {
        return None;
    }
    // (Read as a shell would read it, without its variables; a quote stands within the other
    // kind, for want of the backslash.)
    let quoted: Vec<String> = command.iter().map(|word| format!("'{}'", word.replace('\'', r#"'"'"'"#))).collect();
    Some(format!(
        "# Written by Kite, for push messages that come while it is closed: they are kept until it is started.\n[D-BUS Service]\nName={name}\nExec={}\n",
        quoted.join(" ")
    ))
}

fn choose(mut there: Vec<String>, wanted: Option<&str>) -> Option<String> {
    there.retain(|name| name.strip_prefix(DISTRIBUTORS).is_some_and(|rest| rest.starts_with('.')));
    there.sort();
    // (The specification has the whole name there, KDE's library its last part.)
    let is_wanted = |name: &&String| {
        wanted.is_some_and(|wanted| *name == wanted || name.strip_prefix(DISTRIBUTORS).and_then(|rest| rest.strip_prefix('.')) == Some(wanted))
    };
    there.iter().find(is_wanted).or_else(|| there.iter().find(|name| *name == KDES)).or_else(|| there.first()).cloned()
}

/// What the desktop has for push messages, for the settings to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Desktop {
    /// It has a distributor, of this name.
    Distributor(String),
    NoDistributor,
    NoBus,
}

/// Looks. (Takes a moment: not on the interface's thread.)
pub fn desktop() -> Desktop {
    match block_on(kite_bus::connect(kite_bus::Bus::Session, |builder| builder.method_timeout(Duration::from_secs(3)))) {
        Ok(connection) => Bus { connection }.distributor().map_or(Desktop::NoDistributor, Desktop::Distributor),
        Err(_) => Desktop::NoBus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn which_distributor() {
        let all = names(&["org.kde.x", "org.unifiedpush.Distributor.z", "org.unifiedpush.Distributor.kde", "org.unifiedpush.Distributor.a", ":1.5"]);
        assert_eq!(choose(all.clone(), None).as_deref(), Some("org.unifiedpush.Distributor.kde"));
        assert_eq!(choose(all.clone(), Some("org.unifiedpush.Distributor.z")).as_deref(), Some("org.unifiedpush.Distributor.z"));
        assert_eq!(choose(all.clone(), Some("a")).as_deref(), Some("org.unifiedpush.Distributor.a"));
        assert_eq!(choose(all, Some("gone")).as_deref(), Some("org.unifiedpush.Distributor.kde"));
        assert_eq!(choose(names(&["org.unifiedpush.Distributor.z", "org.unifiedpush.Distributor.b"]), None).as_deref(), Some("org.unifiedpush.Distributor.b"));
        assert_eq!(choose(names(&["org.unifiedpush.DistributorX", "org.unifiedpush.Connector.x"]), None), None);
    }

    #[test]
    fn a_name_for_each_folder_of_profiles() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let name = |folder: &Path| Address::of(folder, Path::new("/usr/bin/kite")).name;
        assert_eq!(name(one.path()), name(&one.path().join(".")));
        assert_ne!(name(one.path()), name(two.path()));
        assert!(zbus::names::WellKnownName::try_from(name(one.path())).is_ok());
    }

    #[test]
    fn service_files_are_quoted() {
        let file = service_file("a.b", &names(&["/home/it's me/kite", "--x", "/a b"])).unwrap();
        assert!(file.contains("\nExec='/home/it'\"'\"'s me/kite' '--x' '/a b'\n"), "{file}");
        for word in ["/a\nExec=/b", "/a\\b", "/a\rb"] {
            assert_eq!(service_file("a.b", &names(&["/kite", word])), None, "{word:?}");
        }
    }
}
