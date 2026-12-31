//! `browsedata.db` — the same SQLite schema Falkon uses, so a Falkon
//! profile's database can be dropped into a Kite profile and just work.

use rusqlite::Connection;
use std::path::Path;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS autofill (
    id INTEGER PRIMARY KEY, server TEXT NOT NULL, data TEXT, password TEXT,
    username TEXT, last_used INTEGER DEFAULT 0 NOT NULL);
CREATE INDEX IF NOT EXISTS autofill_serverindex ON autofill (server);
CREATE TABLE IF NOT EXISTS autofill_exceptions (id INTEGER PRIMARY KEY, server TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS autofill_exception_serverindex ON autofill_exceptions (server);
CREATE TABLE IF NOT EXISTS history (
    id INTEGER PRIMARY KEY, url TEXT NOT NULL, title TEXT,
    date INTEGER DEFAULT 0 NOT NULL, count INTEGER DEFAULT 0 NOT NULL);
CREATE INDEX IF NOT EXISTS history_titleindex ON history (title);
CREATE UNIQUE INDEX IF NOT EXISTS history_urluniqueindex ON history (url);
CREATE TABLE IF NOT EXISTS kite_cert_exceptions (
    host TEXT NOT NULL, fingerprint TEXT NOT NULL, description TEXT, added INTEGER, UNIQUE (host, fingerprint));
CREATE TABLE IF NOT EXISTS search_engines (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, url TEXT, icon BLOB, shortcut TEXT,
    suggestionsUrl TEXT, suggestionsParameters TEXT, postData TEXT);
CREATE TABLE IF NOT EXISTS icons (id INTEGER PRIMARY KEY, url TEXT NOT NULL, icon BLOB);
CREATE UNIQUE INDEX IF NOT EXISTS icons_urluniqueindex ON icons (url);
CREATE TABLE IF NOT EXISTS site_settings (
    id INTEGER PRIMARY KEY, server TEXT NOT NULL,
    zoom_level INTEGER DEFAULT -1, allow_cookies INTEGER DEFAULT 0,
    wa_autoload_images INTEGER DEFAULT 0, wa_js_enabled INTEGER DEFAULT 0,
    wa_js_open_windows INTEGER DEFAULT 0, wa_js_access_clipboard INTEGER DEFAULT 0,
    wa_js_can_paste INTEGER DEFAULT 0, wa_js_window_activation INTEGER DEFAULT 0,
    wa_local_storage INTEGER DEFAULT 0, wa_fullscreen_support INTEGER DEFAULT 0,
    wa_run_insecure_content INTEGER DEFAULT 0, wa_playback_needs_gesture INTEGER DEFAULT 0,
    wa_reading_from_canvas INTEGER DEFAULT 0, wa_force_dark_mode INTEGER DEFAULT 0,
    f_notifications INTEGER DEFAULT 0, f_geolocation INTEGER DEFAULT 0,
    f_media_audio_capture INTEGER DEFAULT 0, f_media_video_capture INTEGER DEFAULT 0,
    f_media_audio_video_capture INTEGER DEFAULT 0, f_mouse_lock INTEGER DEFAULT 0,
    f_desktop_video_capture INTEGER DEFAULT 0, f_desktop_audio_video_capture INTEGER DEFAULT 0);
CREATE UNIQUE INDEX IF NOT EXISTS site_settings_serveruniqueindex ON site_settings (server);
"#;

/// The profile's database. One that is damaged is kept under another name
/// (`util::set_aside`), and a new one is begun: Kite couldn't start with it.
pub fn open(path: &Path) -> anyhow::Result<Connection> {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    match open_as_it_is(path) {
        Err(e) if e.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code()).is_some_and(|c| matches!(c, DatabaseCorrupt | NotADatabase)) => {
            anyhow::ensure!(crate::util::set_aside(path, &e.to_string()), e);
            // (What was still to be written into it: no part of the new one.)
            for rest in ["-wal", "-shm"] {
                let mut name = path.as_os_str().to_owned();
                name.push(rest);
                let _ = std::fs::remove_file(name);
            }
            open_as_it_is(path)
        }
        opened => opened,
    }
}

fn open_as_it_is(path: &Path) -> anyhow::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // (What is deleted is overwritten: history that was cleared can't be read from the file.)
    conn.pragma_update(None, "secure_delete", "ON")?;
    conn.execute_batch(SCHEMA)?;
    upgrade(&conn)?;
    Ok(conn)
}

/// Columns Kite added to Falkon's schema, for databases created before them.
fn upgrade(conn: &Connection) -> anyhow::Result<()> {
    let has = |table: &str, col: &str| -> anyhow::Result<bool> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names: Vec<String> = stmt.query_map([], |r| r.get(1))?.collect::<Result<_, _>>()?;
        Ok(names.iter().any(|n| n == col))
    };
    for (col, kind) in [
        ("kite_css", "TEXT DEFAULT ''"),
        ("kite_js", "TEXT DEFAULT ''"),
        ("kite_fp", "INTEGER DEFAULT 0"),
        ("kite_midi", "INTEGER DEFAULT 0"),
        ("kite_midi_sysex", "INTEGER DEFAULT 0"),
        ("kite_ua", "TEXT DEFAULT ''"),
        ("kite_handlers", "TEXT DEFAULT ''"),
        ("kite_autoplay", "INTEGER DEFAULT 0"),
    ] {
        if !has("site_settings", col)? {
            conn.execute_batch(&format!("ALTER TABLE site_settings ADD COLUMN {col} {kind}"))?;
        }
    }
    Ok(())
}

pub fn open_in_memory() -> anyhow::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(SCHEMA)?;
    upgrade(&conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_damaged_database_is_kept_and_a_new_one_begun() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browsedata.db");
        let broken = "this is no database, and it is long enough to be looked at as one. ".repeat(20);
        std::fs::write(&path, &broken).unwrap();
        let db = super::open(&path).unwrap();
        crate::history::add_visit(&db, "https://a.example/", "").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("browsedata.db.damaged")).unwrap(), broken);
        // One that can't be opened for another reason isn't put away.
        assert!(super::open(&dir.path().join("no/such/folder/browsedata.db")).is_err());
    }

    /// A profile's database from before Kite's own columns (as Falkon, or an older Kite,
    /// left it) is brought up to date when opened, its rows kept; opening it again
    /// changes nothing.
    #[test]
    fn an_old_database_is_brought_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browsedata.db");
        {
            let old = rusqlite::Connection::open(&path).unwrap();
            old.execute_batch(
                "CREATE TABLE site_settings (id INTEGER PRIMARY KEY, server TEXT NOT NULL, zoom_level INTEGER DEFAULT -1);
                 INSERT INTO site_settings (server, zoom_level) VALUES ('example.org', 5);",
            )
            .unwrap();
        }
        let columns = |c: &rusqlite::Connection| -> Vec<String> {
            let mut stmt = c.prepare("PRAGMA table_info(site_settings)").unwrap();
            stmt.query_map([], |r| r.get(1)).unwrap().collect::<Result<_, _>>().unwrap()
        };
        let db = super::open(&path).unwrap();
        let have = columns(&db);
        for col in ["kite_css", "kite_js", "kite_fp", "kite_midi", "kite_midi_sysex", "kite_ua", "kite_handlers", "kite_autoplay"] {
            assert!(have.iter().any(|c| c == col), "{col} added");
        }
        let (zoom, ua): (i64, String) =
            db.query_row("SELECT zoom_level, kite_ua FROM site_settings WHERE server = 'example.org'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((zoom, ua.as_str()), (5, ""), "the row kept, the new column empty");
        drop(db);
        let again = super::open(&path).unwrap();
        assert_eq!(columns(&again), have);
    }
}
