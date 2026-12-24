// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The items left with no cover, and why: each is logged once, however often it is looked at again. A file that can
//! give no picture is remembered as such and left alone until it changes.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    size: u64,
    reason: String,
    /// Another look at the same file would end the same way.
    hopeless: bool,
}

/// What has been said, by item. Kept in the module's folder when it has one.
#[derive(Default)]
pub struct Noted {
    file: Option<PathBuf>,
    kept: Mutex<Option<BTreeMap<String, Note>>>,
}

impl Noted {
    /// Notes kept in the module's data folder.
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { file: dir.map(|d| d.join("no-cover.json")), kept: Mutex::new(None) }
    }

    fn with<T>(&self, f: impl FnOnce(&mut BTreeMap<String, Note>) -> T) -> T {
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let notes = kept.get_or_insert_with(|| {
            let read = self.file.as_ref().and_then(|p| std::fs::read(p).ok());
            read.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
        });
        f(notes)
    }

    /// Whether this very file is known to give no picture.
    pub fn hopeless(&self, item: &str, size: u64) -> bool {
        self.with(|n| n.get(item).is_some_and(|n| n.hopeless && n.size == size))
    }

    /// Another version of the module may draw what this one couldn't: everything is looked at again. What was said
    /// isn't said again.
    pub fn look_again(&self) {
        self.with(|n| n.values_mut().for_each(|n| n.hopeless = false));
    }

    /// Says why an item has no cover, unless that was said of this file before. `file` is its name in the library.
    /// Returns whether it was said now.
    pub fn warn(&self, item: &str, file: &str, size: u64, reason: &str, hopeless: bool) -> bool {
        self.with(|notes| {
            if notes.get(item).is_some_and(|n| n.size == size && n.reason == reason) {
                return false;
            }
            tracing::warn!(cat = "library", "no cover for a book: {file} (item {item}): {reason}");
            notes.insert(item.to_owned(), Note { size, reason: reason.to_owned(), hopeless });
            if let Some(path) = &self.file
                && let Ok(bytes) = serde_json::to_vec(notes)
            {
                // A note that can't be kept is said again after a restart, and nothing else is lost.
                let _ = std::fs::write(path, bytes);
            }
            true
        })
    }
}

#[cfg(test)]
mod noted_tests {
    use super::*;

    #[test]
    fn a_reason_is_said_once_and_again_only_for_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let noted = Noted::new(Some(dir.path().into()));
        assert!(noted.warn("1", "a.cbz", 10, "damaged", true));
        assert!(!noted.warn("1", "a.cbz", 10, "damaged", true));
        // The next process remembers.
        let noted = Noted::new(Some(dir.path().into()));
        assert!(!noted.warn("1", "a.cbz", 10, "damaged", true));
        assert!(noted.hopeless("1", 10) && !noted.hopeless("1", 11) && !noted.hopeless("2", 10));
        assert!(noted.warn("1", "a.cbz", 11, "damaged", true));
    }
}
