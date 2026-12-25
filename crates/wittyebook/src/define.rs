// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Word definitions (`internal/server/api_reading.go` `handleDictionary`): a word is looked up in a
//! free online dictionary by the module, so a person's device never talks to it. The word is the one
//! thing sent, and the module is allowed to reach that one address only.

use crate::host::Hosting;
use crate::model::Fail;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

/// The dictionary's address, up to the word.
pub const DICTIONARY: &str = "https://api.dictionaryapi.dev/api/v2/entries/en/";

/// The host the module asks, which `network` permits.
#[cfg(test)]
pub const HOST: &str = "api.dictionaryapi.dev";

/// A word is at most this many characters.
const MOST_CHARS: usize = 40;

/// What is read of an answer, in bytes.
const MOST_ANSWER: u64 = 1 << 20;

/// Senses kept for each part of speech.
const SENSES: usize = 3;

/// Words kept: past this the list starts again.
const KEPT: usize = 5000;

/// One entry, as the apps are given it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Entry {
    /// The word.
    pub word: String,
    /// How it is said.
    pub phonetic: String,
    /// What it means, by part of speech.
    pub meanings: Vec<Meaning>,
}

/// The meanings of a word as one part of speech.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Meaning {
    /// Noun, verb and so on.
    pub part_of_speech: String,
    /// Its senses.
    pub definitions: Vec<Sense>,
}

/// One sense.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Sense {
    /// What it means.
    pub definition: String,
    /// A use of it.
    pub example: String,
}

/// What asks the dictionary.
pub trait Dictionary: Send + Sync {
    /// The entries of a word: none when the dictionary doesn't know it, and a refusal (502) when it
    /// doesn't answer.
    fn fetch(&self, word: &str) -> impl Future<Output = Result<Vec<Entry>, Fail>> + Send;
}

/// The online dictionary.
pub struct Online;

/// A word as it goes in an address.
fn encode(word: &str) -> String {
    let mut out = String::new();
    for b in word.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn ask(word: &str) -> Result<Vec<Entry>, Fail> {
    let down = || Fail::new(502, "EBOOK502", "the dictionary did not answer");
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
    let mut res = agent.get(format!("{DICTIONARY}{}", encode(word))).call().map_err(|e| {
        tracing::warn!(cat = "library", "the dictionary on the internet can't be reached: {e}");
        down()
    })?;
    match res.status().as_u16() {
        404 => Ok(vec![]),
        200 => {
            let text = res.body_mut().with_config().limit(MOST_ANSWER).read_to_string().map_err(|_| down())?;
            serde_json::from_str(&text).map_err(|_| down())
        }
        _ => Err(down()),
    }
}

impl Dictionary for Online {
    async fn fetch(&self, word: &str) -> Result<Vec<Entry>, Fail> {
        let word = word.to_owned();
        tokio::task::spawn_blocking(move || ask(&word)).await.map_err(Fail::failed)?
    }
}

/// What was asked lately.
#[derive(Default)]
pub struct Cache(Mutex<HashMap<String, Vec<Entry>>>);

/// Whether the administrator has the dictionary on (it is, until they say otherwise).
pub async fn dictionary_on<H: Hosting>(host: &H) -> bool {
    host.settings().await.ok().and_then(|s| s.get("dictionary").and_then(Value::as_bool)).unwrap_or(true)
}

/// The word to look up: lower case, with what isn't a letter, an apostrophe or a hyphen trimmed from
/// its ends.
pub fn clean(word: &str) -> Result<String, Fail> {
    let w: String = word.trim_matches(|c: char| !c.is_alphabetic() && c != '\'' && c != '-').to_lowercase();
    if w.is_empty() || w.chars().count() > MOST_CHARS {
        return Err(Fail::bad("choose one word"));
    }
    Ok(w)
}

/// GET: a word's definitions. `on` is the administrator's say (the module's setting); with it off,
/// there is no dictionary and the reader leaves the button out.
pub async fn define<D: Dictionary>(dict: &D, cache: &Cache, on: bool, word: &str) -> Result<Value, Fail> {
    if !on {
        return Err(Fail::no_dictionary());
    }
    let word = clean(word)?;
    let hit = cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&word).cloned();
    if let Some(entries) = hit {
        return Ok(json!({"definitions": entries}));
    }
    let mut entries = dict.fetch(&word).await?;
    for e in &mut entries {
        for m in &mut e.meanings {
            m.definitions.truncate(SENSES);
        }
    }
    let mut kept = cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.len() > KEPT {
        kept.clear();
    }
    kept.insert(word, entries.clone());
    Ok(json!({"definitions": entries}))
}
