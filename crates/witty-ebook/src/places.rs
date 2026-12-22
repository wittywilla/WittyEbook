// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How far a person has read a book: the place a reader keeps, which a shelf shows as "42%" or
//! "finished". [`crate::store`] keeps them.

use serde::{Deserialize, Serialize};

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
