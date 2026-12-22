//! Every limit of this crate, with its number. A real book is far below all of them; a crafted one
//! costs no more than these allow. The numbers are the Go server's unless a note says otherwise.

/// The source file of a book that is converted (MOBI, AZW, AZW3, PDB, Word, OpenDocument), in bytes.
pub const MAX_INPUT: u64 = 256 << 20;
/// The source file of a text format (txt, md, rtf, html, fb2): more than the longest novels by far.
pub const MAX_PLAIN_INPUT: u64 = 64 << 20;
/// One file inside a ZIP-based format, unpacked.
pub const MAX_ENTRY: usize = 96 << 20;
/// Pictures kept from one converted book.
pub const MAX_IMAGES: usize = 4096;
/// One picture of a converted book, in bytes.
pub const MAX_IMAGE: usize = 32 << 20;
/// All the pictures of a converted book together, in bytes.
pub const MAX_IMAGES_SUM: usize = 512 << 20;
/// Chapters kept from one converted book.
pub const MAX_CHAPTERS: usize = 4096;
/// The text of a book once unpacked, in bytes.
pub const MAX_BOOK_TEXT: usize = 256 << 20;
/// Plain text or Markdown with no headings is cut into chapters of about this many bytes, so that
/// opening a long file doesn't lay out all of it at once.
pub const TEXT_CHUNK: usize = 96 << 10;
/// How deep markup may nest before the rest is dropped: a file can nest a million spans.
pub const MAX_DEPTH: usize = 256;
/// How deep XML-based formats (FictionBook, Word, OpenDocument) may nest.
pub const MAX_XML_DEPTH: usize = 512;
/// Records in a PDB database.
pub const MAX_RECORDS: usize = 65535;
/// Entries in a ZIP-based format that is converted (FictionBook, Word, OpenDocument).
pub const MAX_CONVERT_ZIP_ENTRIES: usize = 100_000;
/// Entries in the archive of an EPUB (more than a book or comic ever holds).
pub const MAX_ZIP_ENTRIES: usize = 200_000;
/// The central directory of an archive, in bytes.
pub const MAX_ZIP_DIRECTORY: u64 = 16 << 20;
/// One entry's name, in bytes.
pub const MAX_ZIP_NAME: usize = 4 << 10;
/// An EPUB's small documents (container, package, contents, encryption list), in bytes.
pub const MAX_META: usize = 8 << 20;
/// How much text one request unpacks from a book. A real book comes nowhere near it; a crafted
/// archive can repeat a tiny, highly compressed chapter thousands of times.
pub const BOOK_BUDGET: i64 = 64 << 20;
/// One chapter's source that is read for counting words or searching, in bytes.
pub const MAX_CHAPTER_TEXT: i64 = 16 << 20;
/// Search hits a call can return.
pub const MAX_HITS: usize = 200;
/// Levels of the table of contents that are kept (a part, a chapter, a section).
pub const MAX_TOC_DEPTH: usize = 3;
/// Entries of the table of contents that are kept. (New: the Go server had no cap beyond the file.)
pub const MAX_TOC_ENTRIES: usize = 20_000;
/// The whole answer of [`crate::Book::chapter`], in bytes: the module's chapter answer is capped at
/// 8 MB. Past it, pictures are dropped first (the text is kept), then the text is cut where it is.
pub const MAX_CHAPTER_OUTPUT: usize = 8_000_000;
/// The part of [`MAX_CHAPTER_OUTPUT`] that styles (and the pictures in them) may take.
pub const MAX_CHAPTER_STYLES: usize = 1 << 20;
/// Style sheets read for one chapter.
pub const MAX_STYLESHEETS: usize = 32;
/// One style sheet's source, in bytes.
pub const MAX_STYLESHEET: usize = 512 << 10;
/// Pictures put into one chapter.
pub const MAX_CHAPTER_PICTURES: usize = 4096;
/// One picture put into a chapter, in bytes (before it is written as a `data:` address).
pub const MAX_INLINE_PICTURE: usize = 4 << 20;
/// One picture or font of a book answered at a time, in bytes. Large because a page scan can be many megabytes and only one is in memory
/// per call (the old 4 MB was for what was put inline).
pub const MAX_RESOURCE: usize = 32 << 20;
/// The longest a search query is (in characters); the rest is ignored. (New.)
pub const MAX_QUERY: usize = 200;
