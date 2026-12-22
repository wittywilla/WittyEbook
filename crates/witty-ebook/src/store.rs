// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The reader's database: a SQLite file in a folder the caller names (the format is in docs/DATA.md), with the notes (bookmarks,
//! highlights and handwriting), the places and the reader settings of each person. It refers to the server's
//! item and user ids as they are.

use crate::places::Place;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// The database's name in the module's folder.
pub const FILE: &str = "wittyebook.db";

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// No such note.
    NotFound,
    /// The database said no.
    Db(rusqlite::Error),
    /// The folder couldn't be made.
    Io(std::io::Error),
    /// There is no data folder.
    NoFolder,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("not found"),
            Self::Db(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::NoFolder => f.write_str("no data folder (WITTY_DATA): WittyEbook needs the data permission"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

/// The places' table.
const PLACES: &str = "CREATE TABLE IF NOT EXISTS places (
	   user_id TEXT NOT NULL,
	   item_id TEXT NOT NULL,
	   position REAL NOT NULL DEFAULT 0,
	   total REAL NOT NULL DEFAULT 0,
	   done INTEGER NOT NULL DEFAULT 0,
	   at INTEGER NOT NULL,
	   PRIMARY KEY (user_id, item_id)) WITHOUT ROWID;
	 CREATE INDEX IF NOT EXISTS places_item ON places(item_id);";

/// The schema, in order; each runs once.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS annotations (
	   id INTEGER PRIMARY KEY AUTOINCREMENT,
	   user_id TEXT NOT NULL,
	   item_id INTEGER NOT NULL,
	   kind TEXT NOT NULL,
	   chapter INTEGER NOT NULL DEFAULT 0,
	   pos REAL NOT NULL DEFAULT 0,
	   quote TEXT NOT NULL DEFAULT '',
	   prefix TEXT NOT NULL DEFAULT '',
	   suffix TEXT NOT NULL DEFAULT '',
	   color TEXT NOT NULL DEFAULT '',
	   note TEXT NOT NULL DEFAULT '',
	   data TEXT NOT NULL DEFAULT '',
	   created_at INTEGER NOT NULL);
	 CREATE INDEX IF NOT EXISTS annotations_book ON annotations(user_id, item_id, pos);
	 CREATE TABLE IF NOT EXISTS reader_settings (
	   user_id TEXT PRIMARY KEY,
	   json TEXT NOT NULL);",
    // Item ids are the server's own text: a number on one host, a name on another.
    "CREATE TABLE annotations_text (
	   id INTEGER PRIMARY KEY AUTOINCREMENT,
	   user_id TEXT NOT NULL,
	   item_id TEXT NOT NULL,
	   kind TEXT NOT NULL,
	   chapter INTEGER NOT NULL DEFAULT 0,
	   pos REAL NOT NULL DEFAULT 0,
	   quote TEXT NOT NULL DEFAULT '',
	   prefix TEXT NOT NULL DEFAULT '',
	   suffix TEXT NOT NULL DEFAULT '',
	   color TEXT NOT NULL DEFAULT '',
	   note TEXT NOT NULL DEFAULT '',
	   data TEXT NOT NULL DEFAULT '',
	   created_at INTEGER NOT NULL);
	 INSERT INTO annotations_text SELECT id, user_id, CAST(item_id AS TEXT), kind, chapter, pos, quote, prefix, suffix,
	   color, note, data, created_at FROM annotations;
	 DROP TABLE annotations;
	 ALTER TABLE annotations_text RENAME TO annotations;
	 CREATE INDEX annotations_book ON annotations(user_id, item_id, pos);",
    PLACES,
];

/// One note, as the apps are given it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Note {
    /// Its number.
    pub id: i64,
    /// The book.
    pub item_id: String,
    /// `bookmark`, `highlight` or `ink`.
    pub kind: String,
    /// The chapter it is in.
    pub chapter: i64,
    /// The chapter plus how far into it.
    pub pos: f64,
    /// The text a highlight is of.
    pub quote: String,
    /// A little text before it.
    pub prefix: String,
    /// A little text after it.
    pub suffix: String,
    /// A named colour or `#rrggbb`; empty for none.
    pub color: String,
    /// What the person wrote.
    pub note: String,
    /// Ink: the stroke, as JSON text.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub data: String,
    /// When it was made, in Unix seconds.
    pub created: i64,
}

/// WittyEbook's database.
pub struct Db {
    conn: Mutex<Connection>,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Db {
    /// Opens (and makes, or brings up to date) the database in `dir`.
    pub fn open(dir: &Path) -> Result<Self, Error> {
        if dir.as_os_str().is_empty() {
            return Err(Error::NoFolder);
        }
        make_folder(dir).map_err(Error::Io)?;
        let conn = Connection::open(dir.join(FILE))?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let db = Self { conn: Mutex::new(conn), now: Box::new(unix_now) };
        db.migrate()?;
        Ok(db)
    }

    pub(crate) fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding it leaves the database itself sound.
        self.conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Now, in Unix seconds.
    pub(crate) fn seconds(&self) -> i64 {
        (self.now)()
    }

    fn migrate(&self) -> Result<(), Error> {
        let mut c = self.c();
        c.execute("CREATE TABLE IF NOT EXISTS schema (version INTEGER NOT NULL)", [])?;
        let v: i64 = c.query_row("SELECT COALESCE(MAX(version), 0) FROM schema", [], |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(v as usize) {
            let tx = c.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute("DELETE FROM schema", [])?;
            tx.execute("INSERT INTO schema(version) VALUES(?)", [i as i64 + 1])?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Writes what the write-ahead log holds into the file, so a copy of the file is whole.
    pub fn flush(&self) -> Result<(), Error> {
        self.c().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).optional()?;
        Ok(())
    }

    /// One person's notes in a book, in reading order.
    pub fn notes(&self, user: &str, item: &str) -> Result<Vec<Note>, Error> {
        let c = self.c();
        let mut q = c.prepare(
            "SELECT id, item_id, kind, chapter, pos, quote, prefix, suffix, color, note, data, created_at
             FROM annotations WHERE user_id = ? AND item_id = ? ORDER BY pos, id",
        )?;
        let rows = q.query_map(params![user, item], |r| {
            Ok(Note {
                id: r.get(0)?,
                item_id: r.get(1)?,
                kind: r.get(2)?,
                chapter: r.get(3)?,
                pos: r.get(4)?,
                quote: r.get(5)?,
                prefix: r.get(6)?,
                suffix: r.get(7)?,
                color: r.get(8)?,
                note: r.get(9)?,
                data: r.get(10)?,
                created: r.get(11)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many notes a person has in a book.
    pub fn count(&self, user: &str, item: &str) -> Result<usize, Error> {
        let n: i64 =
            self.c().query_row("SELECT COUNT(*) FROM annotations WHERE user_id = ? AND item_id = ?", params![user, item], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// Adds a note, which is checked already, and gives it back with its number and time.
    pub fn add(&self, user: &str, n: &Note) -> Result<Note, Error> {
        let now = (self.now)();
        let id = {
            let c = self.c();
            c.execute(
                "INSERT INTO annotations(user_id, item_id, kind, chapter, pos, quote, prefix, suffix, color, note, data, created_at)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                params![user, n.item_id, n.kind, n.chapter, n.pos, n.quote, n.prefix, n.suffix, n.color, n.note, n.data, now],
            )?;
            c.last_insert_rowid()
        };
        Ok(Note { id, created: now, ..n.clone() })
    }

    /// Puts in `count` copies of a note at once, in one transaction (a test's way to fill a book).
    #[doc(hidden)]
    pub fn add_many(&self, user: &str, n: &Note, count: usize) -> Result<(), Error> {
        let now = (self.now)();
        let mut c = self.c();
        let t = c.transaction()?;
        {
            let mut q = t.prepare(
                "INSERT INTO annotations(user_id, item_id, kind, chapter, pos, quote, prefix, suffix, color, note, data, created_at)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for _ in 0..count {
                q.execute(params![user, n.item_id, n.kind, n.chapter, n.pos, n.quote, n.prefix, n.suffix, n.color, n.note, n.data, now])?;
            }
        }
        t.commit()?;
        Ok(())
    }

    /// Changes a note's colour and words: nothing else of a note changes.
    pub fn update(&self, user: &str, item: &str, id: i64, color: &str, note: &str) -> Result<(), Error> {
        let n = self.c().execute(
            "UPDATE annotations SET color = ?, note = ? WHERE id = ? AND user_id = ? AND item_id = ?",
            params![color, note, id, user, item],
        )?;
        if n == 0 { Err(Error::NotFound) } else { Ok(()) }
    }

    /// Removes a note of the person's.
    pub fn delete(&self, user: &str, item: &str, id: i64) -> Result<(), Error> {
        let n = self.c().execute("DELETE FROM annotations WHERE id = ? AND user_id = ? AND item_id = ?", params![id, user, item])?;
        if n == 0 { Err(Error::NotFound) } else { Ok(()) }
    }

    /// The person's reader settings, as the JSON text they were saved as.
    pub fn settings(&self, user: &str) -> Result<Option<String>, Error> {
        Ok(self.c().query_row("SELECT json FROM reader_settings WHERE user_id = ?", [user], |r| r.get(0)).optional()?)
    }

    /// Keeps the person's reader settings, replacing what was kept.
    pub fn put_settings(&self, user: &str, json: &str) -> Result<(), Error> {
        self.c().execute(
            "INSERT INTO reader_settings(user_id, json) VALUES(?, ?) ON CONFLICT(user_id) DO UPDATE SET json = excluded.json",
            params![user, json],
        )?;
        Ok(())
    }

    /// Removes everything kept for an account that went.
    pub fn forget_user(&self, user: &str) -> Result<(), Error> {
        let c = self.c();
        c.execute("DELETE FROM annotations WHERE user_id = ?", [user])?;
        c.execute("DELETE FROM reader_settings WHERE user_id = ?", [user])?;
        c.execute("DELETE FROM places WHERE user_id = ?", [user])?;
        Ok(())
    }

    /// Sets the clock, for tests.
    #[doc(hidden)]
    pub fn with_clock(mut self, now: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.now = Box::new(now);
        self
    }
}

impl Db {
    /// Every place a person has.
    pub fn places(&self, user: &str) -> Result<HashMap<String, Place>, Error> {
        let c = self.c();
        let mut q = c.prepare_cached("SELECT item_id, position, total, done, at FROM places WHERE user_id = ?")?;
        let rows =
            q.query_map([user], |r| Ok((r.get(0)?, Place { position: r.get(1)?, total: r.get(2)?, done: r.get(3)?, at: r.get(4)? })))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person's place in one book.
    pub fn place(&self, user: &str, item: &str) -> Result<Option<Place>, Error> {
        let c = self.c();
        let one = c
            .query_row("SELECT position, total, done, at FROM places WHERE user_id = ? AND item_id = ?", params![user, item], |r| {
                Ok(Place { position: r.get(0)?, total: r.get(1)?, done: r.get(2)?, at: r.get(3)? })
            })
            .optional()?;
        Ok(one)
    }

    /// Keeps the person's place, replacing the one before.
    pub fn put_place(&self, user: &str, item: &str, p: &Place) -> Result<(), Error> {
        self.put_place_at(user, item, p, self.seconds())
    }

    /// Keeps a place with the time it was reached, as one taken in from elsewhere.
    pub(crate) fn put_place_at(&self, user: &str, item: &str, p: &Place, at: i64) -> Result<(), Error> {
        self.c().execute(
            "INSERT INTO places(user_id, item_id, position, total, done, at) VALUES(?, ?, ?, ?, ?, ?)
             ON CONFLICT(user_id, item_id) DO UPDATE SET
               position = excluded.position, total = excluded.total, done = excluded.done, at = excluded.at",
            params![user, item, p.position, p.total, p.done, at],
        )?;
        Ok(())
    }
}

fn make_folder(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}
