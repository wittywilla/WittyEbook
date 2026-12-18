//! FictionBook, as XML or zipped. Sections become chapters.

use std::collections::HashMap;

use super::office::open_zip;
use super::{Conv, attr_or_empty, xml_events};
use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::{Tok, decode_text, local, push_xml_text, unescape, xml_text};
use crate::sanitize::{Pass, sanitize};
use crate::source::Source;
use crate::util::b64_decode;

/// The annotation (description) is kept to this many bytes.
const MAX_DESCRIPTION: usize = 8000;

/// Stores the book's pictures, and maps their ids to stored names.
fn images(text: &str, b: &mut Conv) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut events = xml_events(text).peekable();
    while let Some(t) = events.next() {
        let Tok::Start { name, attrs, .. } = t else { continue };
        if local(name) != "binary" {
            continue;
        }
        let id = attr_or_empty(&attrs, "id");
        let mut raw = String::new();
        while raw.len() < MAX_IMAGE * 2 {
            match events.peek() {
                Some(Tok::Text(r)) => {
                    raw.push_str(r);
                    events.next();
                }
                Some(Tok::CData(r)) => {
                    raw.push_str(r);
                    events.next();
                }
                _ => break,
            }
        }
        let clean: String = raw.chars().filter(|c| !matches!(c, ' ' | '\n' | '\r' | '\t')).collect();
        if let Some(img) = b64_decode(&clean) {
            if !id.is_empty() {
                let name = b.add_image(img);
                if !name.is_empty() {
                    out.insert(id, name);
                }
            }
        }
    }
    out
}

pub(super) fn from_fb2(data: &[u8]) -> Result<Conv> {
    let unzipped;
    let data = if data.starts_with(b"PK\x03\x04") {
        let zip = open_zip(data)?;
        let inner = zip.entries.iter().position(|e| e.name.to_lowercase().ends_with(".fb2")).ok_or(Error::NotABook)?;
        let src: &dyn Source = &data;
        unzipped = zip.read(src, inner, MAX_ENTRY)?;
        &unzipped[..]
    } else {
        data
    };
    let text = decode_text(data);
    let mut b = Conv::default();
    // Pictures are at the end of the file and chapters refer to them, so they go first.
    let imgs = images(&text, &mut b);
    let mut body = String::new();
    let mut stack: Vec<String> = Vec::new();
    let mut chapter_title = String::new();
    let (mut in_title, mut in_info, mut in_body) = (false, false, false);
    let mut section_depth = 0usize;
    let mut cover_href = String::new();
    let mut field = "";
    let (mut first, mut last) = (String::new(), String::new());
    // Titles are collected between flushes.
    macro_rules! flush {
        () => {{
            b.add_chapter(chapter_title.trim(), &body);
            body.clear();
            chapter_title.clear();
        }};
    }
    for t in xml_events(&text) {
        match t {
            Tok::Start { name, attrs, .. } => {
                if stack.len() > MAX_XML_DEPTH {
                    return Err(Error::TooBig);
                }
                let n = local(name).to_string();
                match n.as_str() {
                    "title-info" => in_info = true,
                    "body" => in_body = true,
                    "section" if in_body => {
                        section_depth += 1;
                        if section_depth == 1 {
                            flush!();
                        }
                    }
                    "book-title" | "first-name" | "last-name" | "annotation" | "date" | "lang" if in_info => {
                        field = match n.as_str() {
                            "book-title" => "book-title",
                            "first-name" => "first-name",
                            "last-name" => "last-name",
                            "annotation" => "annotation",
                            "date" => "date",
                            _ => "lang",
                        };
                    }
                    "image" => {
                        let href = attr_or_empty(&attrs, "href");
                        let href = href.strip_prefix('#').unwrap_or(&href).to_string();
                        if in_info {
                            cover_href = href;
                        } else if in_body {
                            if let Some(n) = imgs.get(&href) {
                                body.push_str(&format!("<img src=\"images/{}\" alt=\"\"/>", xml_text(n)));
                            }
                        }
                    }
                    "title" if in_body => {
                        in_title = true;
                        body.push_str("<h2>");
                    }
                    "p" if in_body && !in_title => body.push_str("<p>"),
                    "subtitle" if in_body => body.push_str("<h3>"),
                    "emphasis" if in_body => body.push_str("<em>"),
                    "strong" if in_body => body.push_str("<strong>"),
                    "cite" | "epigraph" if in_body => body.push_str("<blockquote>"),
                    "v" if in_body => body.push_str("<p>"),
                    "empty-line" if in_body => body.push_str("<br/>"),
                    _ => {}
                }
                stack.push(n);
            }
            Tok::End { name } => {
                stack.pop();
                match local(name) {
                    "title-info" => in_info = false,
                    "body" => {
                        flush!();
                        in_body = false;
                    }
                    "section" if in_body => {
                        section_depth = section_depth.saturating_sub(1);
                        if section_depth == 0 {
                            flush!();
                        }
                    }
                    "book-title" | "first-name" | "last-name" | "annotation" | "date" | "lang" if in_info => field = "",
                    "title" if in_body => {
                        in_title = false;
                        body.push_str("</h2>");
                    }
                    "p" => {
                        if in_body && !in_title {
                            body.push_str("</p>");
                        } else if in_title {
                            body.push(' ');
                            chapter_title.push(' ');
                        }
                    }
                    "subtitle" if in_body => body.push_str("</h3>"),
                    "emphasis" if in_body => body.push_str("</em>"),
                    "strong" if in_body => body.push_str("</strong>"),
                    "cite" | "epigraph" if in_body => body.push_str("</blockquote>"),
                    "v" if in_body => body.push_str("</p>"),
                    _ => {}
                }
            }
            Tok::Text(raw) => text_event(
                &unescape(raw),
                &mut b,
                &mut body,
                &mut chapter_title,
                &stack,
                in_info,
                in_body,
                in_title,
                field,
                &mut first,
                &mut last,
            ),
            Tok::CData(c) => {
                text_event(c, &mut b, &mut body, &mut chapter_title, &stack, in_info, in_body, in_title, field, &mut first, &mut last)
            }
        }
    }
    flush!();
    b.title = b.title.trim().to_string();
    b.date = b.date.trim().to_string();
    b.language = b.language.trim().to_string();
    b.description = b.description.trim().to_string();
    b.author = format!("{} {}", first.trim(), last.trim()).trim().to_string();
    if let Some(n) = imgs.get(&cover_href) {
        b.cover = n.clone();
    }
    // Balance whatever a damaged file left open.
    for c in &mut b.chapters {
        c.body = sanitize(&c.body, &mut Pass, MAX_BOOK_TEXT);
    }
    Ok(b)
}

#[allow(clippy::too_many_arguments)]
fn text_event(
    text: &str,
    b: &mut Conv,
    body: &mut String,
    chapter_title: &mut String,
    stack: &[String],
    in_info: bool,
    in_body: bool,
    in_title: bool,
    field: &str,
    first: &mut String,
    last: &mut String,
) {
    if in_info && field == "book-title" {
        b.title.push_str(text);
    } else if in_info && field == "first-name" {
        first.push_str(text);
    } else if in_info && field == "last-name" {
        last.push_str(text);
    } else if in_info && field == "date" {
        b.date.push_str(text);
    } else if in_info && field == "lang" {
        b.language.push_str(text);
    } else if in_info && stack.iter().any(|s| s == "annotation") {
        if b.description.len() < MAX_DESCRIPTION {
            b.description.push_str(text);
        }
    } else if in_body && stack.last().is_some_and(|s| s != "binary") {
        if body.len() < MAX_BOOK_TEXT {
            push_xml_text(body, text);
        }
        if in_title {
            chapter_title.push_str(text);
        }
    }
}
