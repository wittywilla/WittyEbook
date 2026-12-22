// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's reader settings. The rows of the Books settings page (layout, page colour, font, size,
//! spacing, margins, justify, brightness, warmth, read-aloud speed) are the server's person settings,
//! so the page and the reader are one place. What else a reader keeps (its pen, colour names, and the
//! choices made for one book, by its `key`) is kept here, at most 16 KB written out.

use crate::host::Hosting;
use crate::model::{Fail, Who};
use crate::store::Db;
use serde_json::{Map, Number, Value, json};
use std::collections::BTreeMap;

/// The most the settings may be, written out, in bytes.
pub const MOST_SETTINGS: usize = 16 * 1024;

/// How one of the page's rows is checked.
enum Rule {
    /// One of these words.
    Words(&'static [&'static str]),
    /// A whole number in this range.
    Whole(i64, i64),
    /// True or false.
    Flag,
}

/// The rows of the settings page (`settings.json`), and what each may be.
const ROWS: &[(&str, Rule)] = &[
    ("layout", Rule::Words(&["auto", "single", "book", "scroll"])),
    ("pageColour", Rule::Words(&["light", "sepia", "dark", "black"])),
    ("font", Rule::Words(&["publisher", "serif", "sans", "readable", "mono"])),
    ("textSize", Rule::Whole(60, 250)),
    ("lineSpacing", Rule::Whole(110, 220)),
    ("margins", Rule::Whole(0, 6)),
    ("justify", Rule::Flag),
    ("brightness", Rule::Whole(35, 100)),
    ("warmth", Rule::Whole(0, 100)),
    ("readAloudSpeed", Rule::Words(&["0.75", "1", "1.25", "1.5", "2"])),
];

/// Whether a key is one of the page's rows.
pub fn is_row(key: &str) -> bool {
    ROWS.iter().any(|(k, _)| *k == key)
}

/// A row's value made fit: a number is rounded and brought into range; anything else that doesn't
/// fit is nothing.
fn fit(rule: &Rule, v: &Value) -> Option<Value> {
    match rule {
        Rule::Words(all) => v.as_str().filter(|s| all.contains(s)).map(|s| json!(s)),
        Rule::Whole(lo, hi) => {
            v.as_f64().filter(|f| f.is_finite()).map(|f| Value::Number(Number::from((f.round() as i64).clamp(*lo, *hi))))
        }
        Rule::Flag => v.as_bool().map(Value::Bool),
    }
}

/// Splits what a reader saved: the page's rows that fit, and the rest.
pub fn split(values: &Map<String, Value>) -> (BTreeMap<String, Value>, Map<String, Value>) {
    let (mut rows, mut rest) = (BTreeMap::new(), Map::new());
    for (k, v) in values {
        match ROWS.iter().find(|(name, _)| name == k) {
            Some((_, rule)) => {
                if let Some(v) = fit(rule, v) {
                    rows.insert(k.clone(), v);
                }
            }
            None => {
                rest.insert(k.clone(), v.clone());
            }
        }
    }
    (rows, rest)
}

/// GET: the person's settings: what the reader keeps, with the page's rows as the server has them.
pub async fn get<H: Hosting>(host: &H, db: &Db, who: &Who) -> Result<Value, Fail> {
    let mut values: Map<String, Value> =
        db.settings(&who.id)?.and_then(|j| serde_json::from_str::<Value>(&j).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    // A row of the page is the server's; one the reader once kept itself is not.
    values.retain(|k, _| !is_row(k));
    for (k, v) in host.my_settings().await? {
        if is_row(&k) {
            values.insert(k, v);
        }
    }
    // The study tools' choices are WittyInk's, the same in every reader; without it the reader has its defaults.
    if let Some(ink) = host.ink_fetch().await {
        values.extend(ink.into_iter().filter(|(k, _)| witty_ink::is_ink_key(k)));
    }
    Ok(json!({"values": values, "define": crate::define::dictionary_on(host).await, "files": true}))
}

/// PUT: keeps the settings, replacing what the reader kept. The page's rows go to the server, which
/// keeps them with the person's other settings.
pub async fn put<H: Hosting>(host: &H, db: &Db, who: &Who, body: &[u8]) -> Result<Value, Fail> {
    if body.len() > MOST_SETTINGS + 64 {
        return Err(Fail::limit("the settings are more than 16 KB"));
    }
    let v: Value = serde_json::from_slice(body).map_err(|_| Fail::bad("that isn't settings"))?;
    let values = v.get("values").and_then(Value::as_object).ok_or_else(|| Fail::bad("values is an object"))?;
    if serde_json::to_vec(values).map_or(0, |b| b.len()) > MOST_SETTINGS {
        return Err(Fail::limit("the settings are more than 16 KB"));
    }
    // The study tools' choices go to WittyInk first: a value it refuses is refused whole, and nothing is kept.
    let (ink, own): (BTreeMap<String, Value>, BTreeMap<String, Value>) =
        witty_ink::split(values.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    host.ink_store(ink).await?;
    let own: Map<String, Value> = own.into_iter().collect();
    let (rows, rest) = split(&own);
    db.put_settings(&who.id, &Value::Object(rest).to_string())?;
    if !rows.is_empty() {
        host.set_my_settings(rows).await?;
    }
    get(host, db, who).await.map(|mut a| {
        a.as_object_mut().map(|o| o.remove("define"));
        a
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_made_to_fit() {
        let v = json!({"textSize": 999, "layout": "nonsense", "justify": false, "margins": 2.4, "pen": {"a": 1}, "readAloudSpeed": "1.5"});
        let (rows, rest) = split(v.as_object().unwrap());
        assert_eq!(rows["textSize"], 250);
        assert!(!rows.contains_key("layout"));
        assert_eq!(rows["justify"], false);
        assert_eq!(rows["margins"], 2);
        assert_eq!(rows["readAloudSpeed"], "1.5");
        assert_eq!(rest["pen"]["a"], 1);
    }
}
