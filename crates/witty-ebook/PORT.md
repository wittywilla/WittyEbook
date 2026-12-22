# Port of the Go book reading to Rust

`witty-ebook` is the library behind WittyEbook's server side in 0.10: no network, no async, no `witty`
dependency. The module layer (routes, manifest, views) is not in this crate. The Go it replaces is
`internal/ebook/{ebook,mobi,office,sanitize,text}.go`, `internal/library/reading.go`, and the EPUB parts
of `internal/library/books.go` and `internal/server/api_books.go`, `api_reading.go`.

## Public API

| Go | Rust |
| --- | --- |
| `ebook.Convert`, `ConvertBytes`, `Convertible` | `Book::open(source, Format)`, `Book::open_bytes`, `Format::from_id`, `Format::is_converted` |
| `library.ReadEPUB`, `parseEPUB`, `EPUBInfo` (handleBookInfo) | `Book::info()` -> `Info { spine, toc, words, title, author, language }`, `TocEntry { title, path, children }` |
| `library.WordCounts` | part of `Book::info()` (`Info::words`), `Book::text(chapter, &mut budget)` for the budgeted text |
| `handleEPUBFile` + `serveArchiveFile` | `Book::chapter(path)`: the chapter made safe with styles and pictures inline |
| `library.SearchBook`, `handleBookSearch` | `Book::search(q, max)` -> `Vec<Hit { chapter, snippet, quote, prefix }>` |
| `ErrProtected`, `ErrEncrypted`, `ErrTooBig` | `Error::{Protected, Encrypted, TooBig, ..}` with `Error::code()` |
| `Source` (new) | `trait Source { len, read_at }`, with impls for `[u8]`, `Vec<u8>`, `&T`, `Arc<T>` |

## Functions

| Go | Rust |
| --- | --- |
| `ebook.Book.addImage`, `imageType`, `addChapter`, `firstHeading` | `convert::Conv::add_image`, `util::image_type`, `Conv::add_chapter`, `convert::first_heading` |
| `ebook.sanitizeHTML`, `writeNode` (sanitize.go) | `sanitize::sanitize` (own tokenizer in `markup.rs`, see Differences) |
| `fromHTML`, `dataImage` | `convert::text::from_html`, `DataImages` |
| `decodeText`, `decodeNamed`, `decodeUTF16`, `xmlText` | `markup::decode_text`, `decode_named`, `decode_utf16`, `xml_text` |
| `fromText`, `fromMarkdown`, `mdInline` | `convert::text::{from_text, from_markdown, md_inline}` (the regular expressions are scanners) |
| `fromRTF`, `rtfReader` | `convert::rtf::from_rtf`, `Reader` |
| `fromFB2`, `fb2Images` | `convert::fb2::from_fb2`, `images` |
| `fromDOCX`, `readRels`, `headingLevel`, `fromODT` | `convert::office::{from_docx, read_rels, heading_level, from_odt}` |
| `openOLE`, `oleFile`, `fromDOC` | `convert::doc::{Ole, from_doc}` |
| `fromMobi`, `parseMobi`, `readEXTH`, `mobiText`, `trailing`, `palmDecompress`, `huffDecoder`, `kf8Parts` | `convert::mobi::{from_mobi, parse_header, read_exth, mobi_text, trailing, palm_decompress, Huff, kf8_parts}` |
| `readZip`, `readEntry`, `zipFile`, `zipBytes`, `newZipFile` + `zipsafe` limits | `zip::Zip` (own reader over `Source`: `open`, `find`, `find_ci`, `read`, `read_prefix`) |
| `library.epubProtection`, `epubLooksLocked`, `unreadableText`, `fontFile`, `bookDocument` | `epub::{protection, looks_locked, unreadable_text, font_file, book_document}` |
| `parseEPUB` (container, package, NCX) | `epub::Epub::open`, `parse_container`, `parse_opf`, `parse_ncx` |
| `library.stripTags`, `hidesItsInsides`, `chapterText` | `reading::{strip_tags, hides_its_insides, plain_text}`, `Book::text` |
| `library.SearchBook` | `reading::search_text`, `Book::search` |

## Tests

Go test -> Rust test (all in `src/tests/`).

| Go | Rust |
| --- | --- |
| `TestPlainText` | `convert_tests::plain_text` |
| `TestTextEncodings` | `convert_tests::text_encodings` |
| `TestMarkdownCantInject` | `convert_tests::markdown_cant_inject` |
| `TestSanitizer` | `convert_tests::sanitizer` |
| `TestHTMLBook` | `convert_tests::html_book` |
| `TestRTF` | `convert_tests::rtf` |
| `TestFB2` | `convert_tests::fb2` |
| `TestDOCX` | `convert_tests::docx` |
| `TestODT` | `convert_tests::odt` |
| `TestMobi` | `convert_tests::mobi` |
| `TestProtectedBooksAreRefused` | `convert_tests::protected_books_are_refused` |
| `TestPalmDecompress` | `convert_tests::palm_decompress_cases` |
| `TestEPUBOutputReads` | `convert_tests::epub_output_reads` (what is served from odd text is escaped; there is no `WriteEPUB`) |
| `TestLimits` | `convert_tests::limits` |
| `FuzzConvert` | `fuzz::garbled_and_truncated_books_never_panic`, `fuzz::random_bytes_as_every_format_never_panic`, `fuzz::hostile_markup_ends_quickly_and_safely` (seeded and deterministic, run on every `cargo test`) |
| `TestBookTextIsBudgeted` (reading_test.go) | `reading_tests::book_text_is_budgeted` |
| `FuzzReadEPUB` (books_test.go) | `fuzz::garbled_and_truncated_books_never_panic` (EPUB seeds) |
| `TestChapterTextIsLinear` | `reading_tests::chapter_text_is_linear` |
| `TestChapterTextOutput` | `reading_tests::chapter_text_output` |
| `TestSearchWithACharacterThatShrinks` | `reading_tests::search_with_a_character_that_shrinks` |
| `TestABooksDirectoryIsLimited` | `epub_tests::a_books_directory_is_limited` (names over `MAX_ZIP_NAME` are refused; there is no folder tree to build) |
| `TestALargeComicStillOpens` | `epub_tests::a_large_comic_still_opens` (the archive reader, not comics) |

New tests: `an_epub_has_its_spine_contents_and_details`, `a_chapter_keeps_the_publishers_look_and_loses_what_runs`
(footnote `epub:type="noteref"` link and class-styled paragraph), `css_that_reaches_out_is_cleaned`,
`a_chapter_over_budget_drops_pictures_not_text`, `a_book_is_read_with_few_reads`, `a_password_on_the_archive_is_refused`,
`copy_protection_is_refused_but_font_scrambling_is_not`, `what_is_not_an_epub_says_so`, `a_zip_bomb_costs_its_limit`,
`a_source_that_answers_short_or_fails_is_handled`, `errors_have_stable_codes_and_no_book_text`,
`search_finds_text_in_context_and_is_capped`, `search_snippets_never_cut_a_character`, `deep_xml_is_refused_not_followed`,
`doc_with_a_bad_container_is_damage`.

## Limits

Every number of the Go code is a named, documented constant in `src/limits.rs` (or next to its use for ones of a single
format: RTF groups, EXTH entries, Huffman tables, OLE directory entries). `MAX_FOLDERS` (1<<20) of the Go `zipsafe`
check is not carried over: it bounded a tree of folders Go's `zip.Reader.Open` builds, and this reader builds none.
New limits: `MAX_CHAPTER_OUTPUT` (8 MB, the module's answer cap), `MAX_CHAPTER_STYLES`, `MAX_STYLESHEETS`,
`MAX_STYLESHEET`, `MAX_CHAPTER_PICTURES`, `MAX_CHAPTER_PICTURE`, `MAX_CHAPTER_FONTS`, `MAX_CHAPTER_FONT`, `MAX_TOC_ENTRIES`,
`MAX_QUERY`, `MAX_READ` (4 MiB per `read_at`).

## Differences from Go

- **EPUB files are inlined.** Go served each file of an EPUB under a policy header. `Book::chapter` returns one sanitised
  chapter: linked style sheets and `<style>` blocks become one `<style>` block (with `html` and `body` selectors turned into
  `:host`, `@import` and every `url()` that isn't a picture or font of the book removed, `position: fixed` and
  `expression`, `behavior`, `-moz-binding` removed), pictures and fonts become `wkres:<path>` names the view resolves to addresses (`Book::resource` serves the bytes; nothing is inlined or dropped for size), links to other documents
  become the archive path of their target. The cleaner is the `ammonia` crate with an explicit allow-list; the book is asked about each picture, link and style first.
  Go's sanitiser kept no classes or styles; EPUB chapters now keep `class`, `id`, `lang`, `dir`, `epub:type`, `role`, `style`
  (cleaned), `width` and `height` of pictures. The converted formats keep Go's attribute list.
- **No `WriteEPUB`.** A converted book is not written out as an EPUB. `Book::open` converts, `Book::spill` may then move its chapters and pictures to files in a folder the caller gives (removed when the book is dropped), and `chapter` serves the converted chapters (`c0001.xhtml`, ...) with their pictures named by path. The converted book's title falls back to "" (the module knows the item's title; Go used the file name).
- **HTML 5 tree builder.** `ammonia` (html5ever) parses and rebuilds the markup as a browser would, so misnested formatting is repaired the browser's way. `<head>` is dropped with its `title`, `style`, `script`, `meta` and `link`. Added to the allow list: `mark`, `kbd`, `var`, `samp`, `big`, `tt`. `<a name>` becomes an id when ids are kept.
- **Regular expressions are scanners** (the crate has no `regex` dependency; it is large). Their bounded repeats keep their bounds.
- **ZIP.** Own reader: reads the end of the file and the central directory, then one entry per read (one `read_at` for small
  ones). Stored and deflated entries, ZIP64. It does not check CRC-32 (a damaged entry reads as damaged text, not as an
  error). Entry names are read as UTF-8 (lossily). Hrefs are matched as written, then percent-decoded (Go matched only as written).
- **Search** folds case one character at a time and keeps the match's place in the original text, so a character that changes
  width when lower-cased (the Kelvin sign) gives a real quote instead of Go's fallback hit that echoed the query. Snippets and
  prefixes are cut at character boundaries. Queries are cut at `MAX_QUERY` characters.
- **Word counts and search** read text as the file's own encoding says (`decode_text`), not only as UTF-8.
- **Not ported, because it is the module layer's:** `bookWork` (the two-at-once limit on counting and searching: the module
  decides how many requests it runs), the open-archive cache (`archiveCache`, `ArchiveEPUB*`: `Book` keeps its directory
  and word counts for as long as it is held), `bookConvert` (a lock around conversion), `BookEPUB` (cache file naming and
  trimming), `readEPUBMeta` (the item's scan fields and cover), annotations, `servePageFile` and comics (WittyComics).
  The EPUB 3 navigation document (`nav[epub:type=toc]`, nested `ol`/`li`/`a`) is read for contents before the NCX (Go read only the NCX); a book with neither has a spine and
  no contents.
- Errors: `Error::code()` is `protected`, `encrypted`, `too_big`, `not_a_book`, `damaged`, `unsupported`, `no_text`,
  `not_found` or `io`. Go's free-text messages are `Display` texts that never hold book text or paths.
