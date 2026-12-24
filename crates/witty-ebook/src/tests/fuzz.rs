//! Fuzz-style tests: truncated and garbled books must end with a book or an error, quickly, with no
//! panic and no script in what comes out. (A real fuzzer needs a second toolchain; these run in CI.)

use std::time::{Duration, Instant};

use super::*;
use crate::{Book, Format};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn seeds() -> Vec<(Format, Vec<u8>)> {
    let fb2 = format!(
        r##"<FictionBook xmlns:l="x"><description><title-info><book-title>T</book-title></title-info></description><body><section><title><p>x</p></title><p>y <image l:href="#c.png"/></p></section></body><binary id="c.png" content-type="image/png">{PNG_B64}</binary></FictionBook>"##
    );
    vec![
        (Format::Epub, sample_epub()),
        (Format::Epub, minimal_epub(b"<p>word <script>x</script></p>", true)),
        (Format::Rtf, br"{\rtf1 hello\b bold\par}".to_vec()),
        (Format::Fb2, fb2.into_bytes()),
        (Format::Md, b"# t\n\nx *y* [a](https://e.test)\n\n- a\n".to_vec()),
        (Format::Html, b"<p>x<b>y</p><script>z".to_vec()),
        (Format::Txt, b"Chapter 1\n\nword".to_vec()),
        (Format::Mobi, palm("BOOKMOBI", &mobi_header(2, 0, 1, "x"), &[&[0x80, 0x10, b'a'], b"x"])),
        (Format::Mobi, palm("BOOKMOBI", &mobi_header(17480, 0, 1, "x"), &[&[1, 2, 3]])),
        (Format::Mobi, palm("BOOKMOBI", &mobi_header(1, 0, 1, "x"), &[b"<html><body><h1>a</h1><p>b</p></body></html>"])),
        (Format::Doc, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec()),
        (Format::Docx, zip_map(&[("word/document.xml", "<w:document><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>")])),
        (Format::Odt, zip_map(&[("content.xml", "<o><t:text><t:p>x</t:p></t:text></o>")])),
    ]
}

fn exercise(bytes: Vec<u8>, format: Format) {
    let start = Instant::now();
    if let Ok(book) = Book::open_bytes(bytes, format) {
        let info = book.info();
        for p in info.spine.iter().take(20) {
            if let Ok(html) = book.chapter(p) {
                assert!(!html.to_lowercase().contains("<script"), "a script got through: {html}");
                assert!(html.len() <= crate::limits::MAX_CHAPTER_OUTPUT);
            }
        }
        let _ = book.search("word", 10);
        let _ = book.chapter("nothing");
    }
    assert!(start.elapsed() < Duration::from_secs(5), "{format:?} took {:?}", start.elapsed());
}

#[test]
fn garbled_and_truncated_books_never_panic() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for (format, seed) in seeds() {
        exercise(seed.clone(), format);
        // Every prefix, up to a few hundred of them.
        let step = (seed.len() / 200).max(1);
        for n in (0..seed.len()).step_by(step) {
            exercise(seed[..n].to_vec(), format);
        }
        // Flipped, overwritten and inserted bytes.
        for _ in 0..150 {
            let mut m = seed.clone();
            for _ in 0..=rng.below(6) {
                match rng.below(3) {
                    0 if !m.is_empty() => {
                        let i = rng.below(m.len());
                        m[i] ^= 1 << rng.below(8);
                    }
                    1 if !m.is_empty() => {
                        let i = rng.below(m.len());
                        m[i] = [0x00, 0xFF, 0x7F, 0x80][rng.below(4)];
                    }
                    _ => {
                        let i = rng.below(m.len() + 1);
                        m.insert(i, rng.below(256) as u8);
                    }
                }
            }
            exercise(m, format);
        }
    }
}

#[test]
fn random_bytes_as_every_format_never_panic() {
    let mut rng = Rng(12345);
    for format in [
        Format::Epub,
        Format::Txt,
        Format::Md,
        Format::Html,
        Format::Rtf,
        Format::Fb2,
        Format::Docx,
        Format::Odt,
        Format::Doc,
        Format::Mobi,
    ] {
        for _ in 0..40 {
            let n = rng.below(2000);
            let bytes: Vec<u8> = (0..n).map(|_| rng.below(256) as u8).collect();
            exercise(bytes, format);
        }
    }
}

#[test]
fn hostile_markup_ends_quickly_and_safely() {
    for tag in [
        "<div>",
        "<p>",
        "<b>",
        "<a href=x>",
        "<table><tr><td>",
        "<li>",
        "<script>",
        "<svg>",
        "<!--",
        "<![CDATA[",
        "&amp",
        "&#x",
        "&nbsp;",
        "\u{a9}",
        "\u{a0}",
        "<img src=a ",
        "<a ",
        "</",
    ] {
        let text = tag.repeat(200_000);
        let start = Instant::now();
        let out = crate::sanitize::sanitize(&text, &mut crate::sanitize::Plain, 8_000_000);
        assert!(start.elapsed() < Duration::from_secs(10), "{tag:?}: {:?}", start.elapsed());
        assert!(!out.contains("<script"), "{tag:?}");
        let _ = crate::reading::plain_text(&text);
    }
}

#[test]
fn deep_xml_is_refused_not_followed() {
    let deep = "<a>".repeat(100_000);
    let z = zip_map(&[("word/document.xml", &deep)]);
    assert_eq!(Book::open_bytes(z, Format::Docx).err(), Some(crate::Error::TooBig));
    let deep_fb2 = format!("<FictionBook><body>{}</body></FictionBook>", "<section>".repeat(100_000));
    assert!(Book::open_bytes(deep_fb2.into_bytes(), Format::Fb2).is_err());
}

#[test]
fn a_named_space_is_the_space_it_stands_for() {
    let clean = |s: &str| crate::sanitize::sanitize(s, &mut crate::sanitize::Plain, 8_000_000);
    assert_eq!(
        clean("<p title=\"a&nbsp;b\">x&nbsp;y &amp;nbsp; &nbsp</p>"),
        clean("<p title=\"a\u{a0}b\">x\u{a0}y &amp;nbsp; &amp;nbsp</p>")
    );
}
