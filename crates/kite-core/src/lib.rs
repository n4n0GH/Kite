// Every unsafe operation in an `unsafe` block of its own, with a `// SAFETY:` comment
// saying why it holds (the audit of 2026-12-17).
#![warn(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]
#![recursion_limit = "512"]
//! Kite browser backend.
//!
//! Everything that does not need a GUI lives here so it can be unit tested
//! without Qt: profile handling, history, bookmarks, sessions, search engines,
//! content blocking and the WebExtension runtime (manifest parsing, XPI
//! installation from addons.mozilla.org, storage and API dispatch).

pub mod adblock;
pub mod backup;
pub mod bookmarks;
pub mod browser_import;
pub mod camera;
pub mod certs;
pub mod certview;
pub mod config;
pub mod crashlog;
pub mod db;
pub mod desktopcolors;
pub mod downloads;
pub mod external;
pub mod favicons;
pub mod filemanager;
pub mod fillfields;
pub mod filter_syntax;
pub mod formfill;
pub mod history;
pub mod html_filters;
pub mod httpleads;
pub mod instance;
pub mod kwallet;
pub mod kwin;
pub mod location;
pub mod lockedkey;
pub mod midi;
pub mod net;
pub mod parental;
pub mod passwords;
pub mod paths;
pub mod plasma;
pub mod plugins;
pub mod portable;
pub mod privacy;
pub mod privatecolors;
pub mod profiles;
pub mod reader;
pub mod revocation;
pub mod safebrowsing;
pub mod screensaver;
pub mod sealed;
pub mod search;
pub mod session;
pub mod settings;
pub mod settings_index;
pub mod shared;
pub mod shown;
pub mod sitesettings;
pub mod speech_models;
pub mod standin;
pub mod startpage;
pub mod translate;
pub mod util;
pub mod webext;
pub mod welcome;
pub mod widevine;
pub mod zmachine;

pub use paths::Profile;
pub use rusqlite;
