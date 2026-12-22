// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's notes in a book as a Markdown file: highlights as quotes with what they wrote under
//! them, bookmarks, and where handwriting is, chapter by chapter.

/// One of a person's notes, as the pages and the export show it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mark {
    /// Its number.
    pub id: i64,
    /// `bookmark`, `highlight` or `ink`.
    pub kind: String,
    /// The chapter or page it is in, from 0.
    pub chapter: i64,
    /// What it quotes.
    pub quote: String,
    /// What the person wrote.
    pub note: String,
    /// Its colour.
    pub color: String,
}

/// Text on one line, with what Markdown would read as its own marks escaped.
fn line(s: &str) -> String {
    let mut out = String::new();
    for c in s.split_whitespace().collect::<Vec<_>>().join(" ").chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The notes as Markdown. `heading` names a chapter or page by its number, from 0.
pub fn markdown(title: &str, by: &str, marks: &[Mark], heading: impl Fn(i64) -> String) -> String {
    let mut out = format!("# {}\n", line(title));
    if !by.is_empty() {
        out.push_str(&format!("\n{}\n", line(by)));
    }
    let mut chapter = None;
    for m in marks {
        if chapter != Some(m.chapter) {
            chapter = Some(m.chapter);
            out.push_str(&format!("\n## {}\n", line(&heading(m.chapter))));
        }
        match m.kind.as_str() {
            "bookmark" => out.push_str("\n- Bookmark\n"),
            "ink" => out.push_str("\n- Handwriting\n"),
            _ if m.quote.is_empty() => out.push_str("\n- Highlight\n"),
            _ => out.push_str(&format!("\n> {}\n", line(&m.quote))),
        }
        if !m.note.trim().is_empty() {
            let words: Vec<String> = m.note.lines().map(line).filter(|l| !l.is_empty()).collect();
            out.push_str(&format!("\n{}\n", words.join("\n\n")));
        }
    }
    out
}

/// A file name every system takes, made of the book's title.
pub fn file_name(title: &str) -> String {
    let safe: String = title
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c })
        .collect();
    let safe: String = safe.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let safe = safe.trim_matches(['.', ' ']);
    format!("{} notes.md", if safe.is_empty() { "Book" } else { safe })
}
