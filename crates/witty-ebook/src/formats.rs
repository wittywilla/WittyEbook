// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which files are books this module reads: the server's format ids and the file endings they
//! have (`internal/mediatypes/formats.go`).

use crate::Format;

/// The kind of item a book is.
pub const BOOK_KIND: &str = "book";

/// The server's format ids and the endings of their files, with the dot.
pub const FORMATS: &[(&str, &[&str])] = &[
    ("epub", &[".epub", ".kepub"]),
    ("mobi", &[".mobi", ".prc"]),
    ("azw", &[".azw", ".azw1"]),
    ("azw3", &[".azw3", ".kf8"]),
    ("pdb", &[".pdb"]),
    ("fb2", &[".fb2", ".fbz"]),
    ("docx", &[".docx"]),
    ("odt", &[".odt"]),
    ("doc", &[".doc"]),
    ("rtf", &[".rtf"]),
    ("md", &[".md", ".markdown"]),
    ("html", &[".html", ".htm", ".xhtml"]),
    ("txt", &[".txt"]),
];

/// The server's format ids, as `extends.readers` lists them.
pub fn ids() -> Vec<&'static str> {
    FORMATS.iter().map(|(id, _)| *id).collect()
}

/// Every file ending, as `extends.scan` lists them.
pub fn extensions() -> Vec<&'static str> {
    FORMATS.iter().flat_map(|(_, e)| e.iter().copied()).collect()
}

/// The server's format id of a file, from its ending.
pub fn id_of(path: &str) -> Option<&'static str> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dot = name.rfind('.').filter(|&i| i > 0)?;
    let ending = name[dot..].to_ascii_lowercase();
    FORMATS.iter().find(|(_, e)| e.contains(&ending.as_str())).map(|(id, _)| *id)
}

/// What a format is called.
pub fn format_name(id: &str) -> &'static str {
    match id {
        "epub" => "EPUB",
        "mobi" => "Mobipocket",
        "azw" => "Kindle (AZW)",
        "azw3" => "Kindle (AZW3)",
        "pdb" => "Palm",
        "fb2" => "FictionBook",
        "docx" => "Word",
        "odt" => "OpenDocument",
        "doc" => "Word 97",
        "rtf" => "Rich Text",
        "md" => "Markdown",
        "html" => "Web page",
        "txt" => "Text",
        _ => "Other",
    }
}

/// The format of a file, from its ending.
pub fn format_of(path: &str) -> Option<Format> {
    id_of(path).and_then(Format::from_id)
}

/// The part of a path before its ending, and the file's name without it.
pub fn stem(path: &str) -> (&str, &str) {
    let name_at = path.rfind('/').map_or(0, |i| i + 1);
    let end = path[name_at..].rfind('.').filter(|&i| i > 0).map_or(path.len(), |i| name_at + i);
    (&path[..end], &path[name_at..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_name_formats() {
        assert_eq!(id_of("a/B.EPUB"), Some("epub"));
        assert_eq!(id_of("x.kf8"), Some("azw3"));
        assert_eq!(id_of("x.pdf"), None);
        assert_eq!(id_of(".epub"), None);
        assert_eq!(format_of("x.prc"), Some(Format::Mobi));
        assert_eq!(stem("a/b/Name.v2.epub"), ("a/b/Name.v2", "Name.v2"));
        assert_eq!(extensions().len(), 21);
    }
}
