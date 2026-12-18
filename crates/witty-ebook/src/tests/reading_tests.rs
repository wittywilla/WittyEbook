//! Ports of the Go server's reading tests: text, word counts and search.

use std::time::{Duration, Instant};

use super::*;
use crate::reading::{plain_text, search_text};
use crate::{Book, Format, Hit};

/// An opening tag with no closing one made every match look to the end of the text: a 488-byte book
/// pinned a core for a minute, and the largest chapter for days, per request.
#[test]
fn chapter_text_is_linear() {
    for tag in ["<script>", "<style>", "<head>", "<script x=1>", "<", "<a", "</", "<script"] {
        let text = tag.repeat((16 << 20) / tag.len());
        let start = Instant::now();
        let _ = plain_text(&text);
        assert!(start.elapsed() < Duration::from_secs(15), "{tag:?}: {:?}", start.elapsed());
    }
}

#[test]
fn chapter_text_output() {
    for (input, want) in [
        ("<p>One</p><p>Two</p>", "One Two"),
        ("<head><title>No</title></head><body>Yes</body>", "Yes"),
        ("a<script>var x = '<p>no</p>';</script>b", "a b"),
        ("a<style type='x'>p{}</style>b", "a b"),
        ("a<style>p{}</script>b</style>c", "a b c"),
        ("<script>never closed, and <b>this</b> stays", "never closed, and this stays"),
        ("one &amp; two", "one & two"),
        ("x < y and y > z", "x z"),
        ("<a href='q'>link</a>", "link"),
        ("<br/>after", "after"),
        ("<scripted>kept</scripted>", "kept"),
        ("<header>kept</header>", "kept"),
        ("unclosed <", "unclosed <"),
        ("a\n\n  b", "a b"),
        ("<head\n>h</head>body", "body"),
        ("<><a>t", "<> t"),
        ("a<header>one</header><head>two</head>b", "a one b"),
        ("<script></script><script></script>t", "t"),
    ] {
        assert_eq!(plain_text(input), want, "{input:?}");
    }
}

fn hits_for(chapter: &str, q: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    search_text(0, &plain_text(chapter), q, 200, &mut hits);
    hits
}

/// The search's place comes from lower-cased text, and its length has to as well: some characters
/// shrink when lowered. This panicked.
#[test]
fn search_with_a_character_that_shrinks() {
    assert_eq!(hits_for("<p>kk</p>", "\u{212A}\u{212A}").len(), 1);
    let hits = hits_for("<p>\u{212A}\u{212A} and more</p>", "kk");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].quote, "\u{212A}\u{212A}");
}

/// A small crafted book must not make one request unpack gigabytes.
#[test]
fn book_text_is_budgeted() {
    let chapter = "a ".repeat(1 << 16);
    let book = Book::open_bytes(minimal_epub(chapter.as_bytes(), true), Format::Epub).unwrap();
    let mut budget: i64 = 1 << 17;
    assert!(!book.text(0, &mut budget).is_empty(), "the first chapter should be read");
    assert!(budget <= 0, "{budget} bytes of budget left");
    assert!(book.text(0, &mut budget).is_empty(), "kept reading past the budget");
}

#[test]
fn search_finds_text_in_context_and_is_capped() {
    let book =
        Book::open_bytes(minimal_epub(format!("<p>{}</p>", "needle and hay. ".repeat(500)).as_bytes(), false), Format::Epub).unwrap();
    let hits = book.search("NEEDLE", 1000);
    assert_eq!(hits.len(), MAX_HITS_FOR_TEST);
    assert_eq!(hits[0].chapter, 0);
    assert_eq!(hits[0].quote, "needle");
    assert!(hits[0].snippet.starts_with('\u{2026}') && hits[0].snippet.contains("needle and hay"));
    assert_eq!(book.search("needle", 3).len(), 3);
    assert!(book.search("n", 10).is_empty(), "one character is too short");
    assert!(book.search("  ", 10).is_empty());
    assert!(book.search("absent words", 10).is_empty());
}

const MAX_HITS_FOR_TEST: usize = crate::limits::MAX_HITS;

#[test]
fn search_snippets_never_cut_a_character() {
    let text = format!("<p>{}needle{}</p>", "é".repeat(100), "ü".repeat(100));
    let hits = hits_for(&text, "needle");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].prefix.chars().all(|c| c == 'é'));
    assert!(hits[0].snippet.contains("needle"));
}
