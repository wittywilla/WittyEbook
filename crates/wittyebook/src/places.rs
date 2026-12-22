// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How far each person has read each book: the reader says so with every place it keeps
//! (`PUT /reader/{item}/place`), and the shelf shows it. The host opens a book where it was left; this
//! is what the module needs to say "42%", "finished" and "next in the series" on any host.

use crate::store::{Db, Error};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The table, for the store's migrations.
pub const TABLE: &str = "CREATE TABLE IF NOT EXISTS places (
	   user_id TEXT NOT NULL,
	   item_id TEXT NOT NULL,
	   position REAL NOT NULL DEFAULT 0,
	   total REAL NOT NULL DEFAULT 0,
	   done INTEGER NOT NULL DEFAULT 0,
	   at INTEGER NOT NULL,
	   PRIMARY KEY (user_id, item_id)) WITHOUT ROWID;
	 CREATE INDEX IF NOT EXISTS places_item ON places(item_id);";

/// Where a person is in a book.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Place {
    /// The chapter or page, plus how far into it.
    pub position: f64,
    /// How many there are.
    pub total: f64,
    /// Read to the end.
    pub done: bool,
    /// When, in Unix seconds. The module says it, never the reader.
    #[serde(skip_deserializing)]
    pub at: i64,
}

impl Place {
    /// Whether it is a place in a book at all.
    pub fn fits(&self) -> bool {
        let sound = |n: f64| n.is_finite() && (0.0..1e7).contains(&n);
        sound(self.position) && sound(self.total) && self.position <= self.total
    }

    /// How far through, 0 to 1.
    pub fn share(&self) -> f64 {
        if self.total > 0.0 { (self.position / self.total).clamp(0.0, 1.0) } else { 0.0 }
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
        let at = self.seconds();
        self.c().execute(
            "INSERT INTO places(user_id, item_id, position, total, done, at) VALUES(?, ?, ?, ?, ?, ?)
             ON CONFLICT(user_id, item_id) DO UPDATE SET
               position = excluded.position, total = excluded.total, done = excluded.done, at = excluded.at",
            params![user, item, p.position, p.total, p.done, at],
        )?;
        Ok(())
    }
}
