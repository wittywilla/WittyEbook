// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The reader's notes and places as WittyInk's file of notes has them (`witty-ink`, its docs/FORMAT.md): what
//! `notes.json`, the shared feature and `exportKept` are made of. A note that is there already (the same kind,
//! place, quote and stroke) stays as it is, so taking a file in twice changes nothing.

use crate::store::{Db, Error};
use rusqlite::params;
use witty_ink::notes::{Note, fresh};
use witty_ink::places::Place;

const COLS: &str = "id, kind, chapter, pos, quote, prefix, suffix, color, note, data, created_at";

fn note(r: &rusqlite::Row) -> rusqlite::Result<Note> {
    Ok(Note {
        id: r.get(0)?,
        kind: r.get(1)?,
        chapter: r.get(2)?,
        pos: r.get(3)?,
        quote: r.get(4)?,
        prefix: r.get(5)?,
        suffix: r.get(6)?,
        color: r.get(7)?,
        note: r.get(8)?,
        data: r.get(9)?,
        created: r.get(10)?,
    })
}

impl Db {
    /// A person's notes in a book, in its order.
    pub fn ink_notes(&self, user: &str, item: &str) -> Result<Vec<Note>, Error> {
        let c = self.c();
        let mut q = c.prepare(&format!("SELECT {COLS} FROM annotations WHERE user_id = ? AND item_id = ? ORDER BY pos, id"))?;
        Ok(q.query_map(params![user, item], note)?.collect::<Result<_, _>>()?)
    }

    /// The books a person has notes or a place in.
    pub fn noted(&self, user: &str) -> Result<Vec<String>, Error> {
        let c = self.c();
        let mut q = c.prepare("SELECT item_id FROM annotations WHERE user_id = ?1 UNION SELECT item_id FROM places WHERE user_id = ?1")?;
        Ok(q.query_map([user], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// The person's place in a book.
    pub fn ink_place(&self, user: &str, item: &str) -> Result<Option<Place>, Error> {
        Ok(self.place(user, item)?.map(|p| Place { position: p.position, total: p.total, done: p.done, at: p.at }))
    }

    /// Adds the notes of a file that aren't there yet, and says how many those were.
    pub fn add_new(&self, user: &str, item: &str, notes: Vec<Note>) -> Result<usize, Error> {
        let now = self.seconds();
        let have: Vec<_> = self.ink_notes(user, item)?.iter().map(Note::key).collect();
        let mut c = self.c();
        let tx = c.transaction()?;
        let mut added = 0;
        for n in fresh(have, notes.into_iter().filter_map(|n| n.check().ok()).collect()) {
            let made = if n.created > 0 { n.created.min(now) } else { now };
            added += tx.execute(
                "INSERT INTO annotations(user_id, item_id, kind, chapter, pos, quote, prefix, suffix, color, note, data, created_at)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                params![user, item, n.kind, n.chapter, n.pos, n.quote, n.prefix, n.suffix, n.color, n.note, n.data, made],
            )?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Takes a place from a file when it is newer than the person's own.
    pub fn bring_place(&self, user: &str, item: &str, p: &Place) -> Result<(), Error> {
        let at = p.at.clamp(0, self.seconds());
        if p.fits() && self.place(user, item)?.is_none_or(|here| at > here.at) {
            let place = crate::places::Place { position: p.position, total: p.total, done: p.done, at };
            if place.fits() {
                self.put_place_at(user, item, &place, at)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(quote: &str) -> Note {
        Note { kind: "highlight".into(), quote: quote.into(), ..Note::default() }
    }

    #[test]
    fn a_file_taken_in_twice_adds_nothing_and_a_removed_person_keeps_nothing() {
        let d = tempfile::tempdir().unwrap();
        let db = Db::open(d.path()).unwrap();
        assert_eq!(db.add_new("1", "5", vec![mark("a"), mark("a")]).unwrap(), 1);
        assert_eq!(db.add_new("1", "5", vec![mark("a")]).unwrap(), 0);
        assert!(db.ink_notes("2", "5").unwrap().is_empty(), "nobody else's");
        db.bring_place("1", "5", &Place { position: 1.0, total: 2.0, done: false, at: 10 }).unwrap();
        db.bring_place("1", "5", &Place { position: 0.0, total: 2.0, done: false, at: 5 }).unwrap();
        assert_eq!(db.ink_place("1", "5").unwrap().unwrap().position, 1.0);
        db.forget_user("1").unwrap();
        assert!(db.noted("1").unwrap().is_empty());
    }
}
