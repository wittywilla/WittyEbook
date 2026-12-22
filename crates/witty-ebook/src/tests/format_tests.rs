// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The formats whose parts need more than a few bytes to make: Word 97, zipped FictionBook,
//! pictures in Word files, KF8 and Huffman-compressed MOBI and AZW books, and the limits of a converted
//! book.

use super::*;
use crate::convert::{Conv, convert};
use crate::limits::*;
use crate::{Book, Error, Format};

/// Made by LibreOffice ("MS Word 97") from invented text.
const WORD97: &[u8] = include_bytes!("fixtures/word97.doc");

#[test]
fn a_word_97_file_is_read() {
    let b = convert(WORD97, Format::Doc).unwrap();
    let s = all_text(&b);
    for want in [
        "<p>The Paper Lantern</p>",
        "A made-up line about a lantern &amp; a kite.",
        "Second paragraph: café, naïve, Zürich — and Ω.",
        "Less &lt;than&gt; stays text.",
    ] {
        assert!(s.contains(want), "no {want} in {s}");
    }
}

const FB2: &str = r#"<?xml version="1.0" encoding="UTF-8"?><FictionBook><description><title-info><book-title>Zipped Tale</book-title></title-info></description><body><section><title><p>One</p></title><p>Words in a zip.</p></section></body></FictionBook>"#;

#[test]
fn a_zipped_fictionbook_is_read() {
    let z = zip_of(&[("readme.txt", b"other"), ("Tale.FB2", FB2.as_bytes())], true);
    let b = convert(&z, Format::Fb2).unwrap();
    assert_eq!(b.title, "Zipped Tale");
    assert!(all_text(&b).contains("Words in a zip."));
    assert_eq!(convert(&zip_of(&[("readme.txt", b"other")], false), Format::Fb2).unwrap_err(), Error::NotABook);
}

fn docx_with(rels: &str, media: &[(&str, &[u8])]) -> Vec<u8> {
    let doc = br#"<w:document xmlns:w="w" xmlns:a="a" xmlns:r="r"><w:body><w:p><w:r><w:t>See the picture</w:t></w:r><w:r><w:drawing><a:graphic><a:blip r:embed="rId5"/></a:graphic></w:drawing></w:r></w:p></w:body></w:document>"#;
    let mut entries: Vec<(&str, &[u8])> = vec![("word/document.xml", doc), ("word/_rels/document.xml.rels", rels.as_bytes())];
    entries.extend_from_slice(media);
    zip_of(&entries, true)
}

#[test]
fn a_word_picture_comes_through_its_relation() {
    let rels = r#"<Relationships xmlns="x"><Relationship Id="rId5" Type="t/image" Target="media/pic.png"/></Relationships>"#;
    let b = convert(&docx_with(rels, &[("word/media/pic.png", &png())]), Format::Docx).unwrap();
    assert_eq!(b.images.len(), 1);
    assert_eq!((b.images[0].mime, &b.images[0].data), ("image/png", &png()));
    assert!(all_text(&b).contains(&format!("images/{}", b.images[0].name)), "{}", all_text(&b));
    // A relation that points outside the file gives no picture.
    let away = r#"<Relationships xmlns="x"><Relationship Id="rId5" Type="t/image" Target="http://evil.test/p.png" TargetMode="External"/></Relationships>"#;
    let b = convert(&docx_with(away, &[]), Format::Docx).unwrap();
    assert!(b.images.is_empty() && !all_text(&b).contains("<img"), "{}", all_text(&b));
}

/// A MOBI first record with an extra header: the header, then the entries.
fn header_with(compression: u16, records: u16, version: u32, first_image: u32, exth: &[(u32, u32)]) -> Vec<u8> {
    let mut h = mobi_header(compression, 0, records, "");
    h[36..40].copy_from_slice(&version.to_be_bytes());
    h[108..112].copy_from_slice(&first_image.to_be_bytes());
    if !exth.is_empty() {
        h[128..132].copy_from_slice(&0x40u32.to_be_bytes());
        h.extend_from_slice(b"EXTH");
        h.extend_from_slice(&(12 + 12 * exth.len() as u32).to_be_bytes());
        h.extend_from_slice(&(exth.len() as u32).to_be_bytes());
        for (kind, value) in exth {
            h.extend_from_slice(&kind.to_be_bytes());
            h.extend_from_slice(&12u32.to_be_bytes());
            h.extend_from_slice(&value.to_be_bytes());
        }
    }
    h
}

#[test]
fn a_kindle_book_keeps_its_pictures_and_cover() {
    let text = br#"<html><body><p>Before.</p><img recindex="00002"/><p>After.</p></body></html>"#;
    let other = [&b"\xFF\xD8\xFF\xE0"[..], &[9u8; 40][..]].concat();
    // Records: header, text, picture 1, picture 2. The cover is the first picture.
    let head = header_with(1, 1, 6, 2, &[(201, 0)]);
    let b = convert(&palm("BOOKMOBI", &head, &[text, &other, &png()]), Format::Mobi).unwrap();
    let cover = b.images.iter().find(|i| i.name == b.cover).expect("a cover");
    assert_eq!(cover.data, other);
    let shown = b.images.iter().find(|i| i.data == png()).expect("the second picture");
    assert!(all_text(&b).contains(&format!("images/{}", shown.name)), "{}", all_text(&b));
}

/// KF8 (AZW3) text: whole HTML files one after another.
fn kf8_text() -> Vec<u8> {
    let filler = "Filler words. ".repeat(40);
    format!(
        r#"<?xml version="1.0"?><html><body><h1>First file</h1><p>{filler}</p><img src="kindle:embed:0001?mime=image/png"/></body></html><?xml version="1.0"?><html><body><h1>Second file</h1><p>Last words.</p></body></html>"#
    )
    .into_bytes()
}

fn assert_kf8(b: &Conv) {
    let titles: Vec<&str> = b.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["First file", "Second file"]);
    assert_eq!(b.images.len(), 1);
    assert!(b.chapters[0].body.contains(&format!("images/{}", b.images[0].name)), "{}", b.chapters[0].body);
}

#[test]
fn a_kf8_book_is_cut_into_its_files() {
    // An AZW3 by itself.
    let head = header_with(1, 1, 8, 2, &[]);
    assert_kf8(&convert(&palm("BOOKMOBI", &head, &[&kf8_text(), &png()]), Format::Mobi).unwrap());
    // A book with both editions: the old one first, then KF8 after the record EXTH 121 names.
    let old = b"<html><body><p>The old edition.</p></body></html>";
    let first = header_with(1, 1, 6, 4, &[(121, 2)]);
    let second = header_with(1, 1, 8, 4, &[]);
    let b = convert(&palm("BOOKMOBI", &first, &[old, &second, &kf8_text(), &png()]), Format::Mobi).unwrap();
    assert_kf8(&b);
    assert!(!all_text(&b).contains("old edition"));
}

/// Huffman tables with a code of 8 bits: the byte `c` stands for dictionary entry `255 - c`.
/// Each entry is its bytes and whether they are plain (or themselves coded).
fn huffman_book(entries: &[(Vec<u8>, bool)], text: &[&[u8]]) -> Vec<u8> {
    let mut huff = vec![0u8; 16 + 1024 + 512];
    huff[..4].copy_from_slice(b"HUFF");
    huff[8..12].copy_from_slice(&16u32.to_be_bytes());
    huff[12..16].copy_from_slice(&1040u32.to_be_bytes());
    for i in 0..256 {
        huff[16 + i * 4..20 + i * 4].copy_from_slice(&((255u32 << 8) | 0x80 | 8).to_be_bytes());
    }
    let mut cdic = b"CDIC".to_vec();
    cdic.extend_from_slice(&16u32.to_be_bytes());
    cdic.extend_from_slice(&256u32.to_be_bytes());
    cdic.extend_from_slice(&8u32.to_be_bytes());
    let (mut offsets, mut data) = (Vec::new(), Vec::new());
    for i in 0..256 {
        offsets.extend_from_slice(&((512 + data.len()) as u16).to_be_bytes());
        let (bytes, plain) = entries.get(i).map_or((&[][..], true), |(b, p)| (b.as_slice(), *p));
        data.extend_from_slice(&((bytes.len() as u16) | if plain { 0x8000 } else { 0 }).to_be_bytes());
        data.extend_from_slice(bytes);
    }
    cdic.extend(offsets);
    cdic.extend(data);
    let mut head = mobi_header(17480, 0, text.len() as u16, "Coded");
    head[112..116].copy_from_slice(&(text.len() as u32 + 1).to_be_bytes());
    head[116..120].copy_from_slice(&2u32.to_be_bytes());
    let mut records: Vec<&[u8]> = text.to_vec();
    records.push(&huff);
    records.push(&cdic);
    palm("BOOKMOBI", &head, &records)
}

/// The code for dictionary entry `n`.
const fn code(n: u8) -> u8 {
    255 - n
}

#[test]
fn a_huffman_compressed_book_is_read() {
    let entries = vec![
        (b"<html><body><p>".to_vec(), true),
        (b"round and ".to_vec(), true),
        // Itself coded: "round and " twice.
        (vec![code(1), code(1)], false),
        (b"about.</p></body></html>".to_vec(), true),
    ];
    let book = huffman_book(&entries, &[&[code(0), code(2)], &[code(2), code(3)]]);
    let b = convert(&book, Format::Mobi).unwrap();
    assert!(all_text(&b).contains("<p>round and round and round and round and about.</p>"), "{}", all_text(&b));
    // An entry that needs itself is damage, not a loop.
    let own = vec![(vec![code(0)], false)];
    assert_eq!(convert(&huffman_book(&own, &[&[code(0)]]), Format::Mobi).unwrap_err(), Error::Damaged);
}

#[test]
fn a_book_that_unpacks_past_the_text_limit_is_too_big() {
    // Entry 1 is almost 32 KiB of letters; 128 of its code make a record of almost 4 MiB, and 65 records pass 256 MiB.
    let entries = vec![(b"x".to_vec(), true), (vec![b'x'; (32 << 10) - 1], true)];
    let record = vec![code(1); 128];
    let records: Vec<&[u8]> = (0..MAX_BOOK_TEXT / (4 << 20) + 1).map(|_| record.as_slice()).collect();
    assert_eq!(convert(&huffman_book(&entries, &records), Format::Mobi).unwrap_err(), Error::TooBig);
}

#[test]
fn an_entry_past_its_limit_is_too_big() {
    let huge = vec![b' '; MAX_ENTRY + 1];
    let z = zip_of(&[("word/document.xml", &huge)], true);
    assert_eq!(convert(&z, Format::Docx).unwrap_err(), Error::TooBig);
}

/// A book that says it is this long and must not be read: the limit is looked at first.
struct Claims(u64);

impl crate::Source for Claims {
    fn len(&self) -> u64 {
        self.0
    }
    fn read_at(&self, _: u64, _: &mut [u8]) -> std::io::Result<usize> {
        panic!("a book over its limit must not be read")
    }
}

#[test]
fn a_source_over_its_limit_is_not_read() {
    let cases = [(Format::Mobi, MAX_INPUT), (Format::Docx, MAX_INPUT), (Format::Txt, MAX_PLAIN_INPUT), (Format::Fb2, MAX_PLAIN_INPUT)];
    for (format, most) in cases {
        assert_eq!(Book::open(Claims(most + 1), format).err(), Some(Error::TooBig), "{format:?}");
    }
}

#[test]
fn chapters_and_pictures_are_counted() {
    // More page breaks than there may be chapters: the rest stays in the last one.
    let text = "<p>a</p><mbp:pagebreak/>".repeat(MAX_CHAPTERS + 20);
    let b = convert(&palm("BOOKMOBI", &mobi_header(1, 0, 1, "x"), &[text.as_bytes()]), Format::Mobi).unwrap();
    assert_eq!(b.chapters.len(), MAX_CHAPTERS);
    let mut c = Conv::default();
    for _ in 0..MAX_IMAGES {
        assert!(!c.add_image(png()).is_empty());
    }
    assert!(c.add_image(png()).is_empty(), "one picture too many");
    let mut big = png();
    big.resize(MAX_IMAGE + 1, 0);
    assert!(Conv::default().add_image(big).is_empty(), "one picture too large");
}
