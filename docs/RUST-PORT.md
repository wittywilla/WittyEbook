# WittyEbook on module API 7 (0.6.0-alpha)

What went where when WittyEbook moved from a React bundle of module API 6 to a Rust module process and a web view of module API 7, and what is still waiting on the SDK or the host. The crate that takes a book apart is `crates/witty-ebook` (see its `PORT.md`); this file is the module around it.

## Where things are

| 0.9 | 0.10 |
|---|---|
| `module.json`, `integration.json` | `witty.json` (`extends.readers`, `extends.scan`, events, views, process) |
| `sdui.json`, `sdui/` | `settings.json` (the person's ten reader rows, the administrator's dictionary switch) and `screens.json` (the administrator's page) |
| `register.ts`, `index.ts` | `web/read/reader.tsx` (boot) and the reader kit `web/read/witty-reader.js` |
| `EpubReader.tsx`, `ebook.css`, `turnKeys.ts` | `web/read/` (same names; the chapter is shown by `chapterBox.ts`) |
| Go `api_books.go`, `api_reading.go`, `library/reading.go` | `crates/wittyebook/src/{reader,notes,prefs,define,scan}.rs` |
| Go `/api/dictionary` | `define.rs`, `GET /reader/define` |

The routes are in `api.json`: four host-only (`readerInfo`, `readerPage` (409 WM4016: a book has no page pictures), `readerChapter` (sanitised HTML, at most 8 MB), `readerSearch` (at most 200 hits)) and the person's (`listAnnotations`, `addAnnotation`, `updateAnnotation`, `deleteAnnotation`, `getReaderSettings`, `putReaderSettings`, `defineWord`).

## How it behaves

- The book is read with `readItemFile` and a `Range` header, at most 4 MiB a call; the scan uses `readScanFile`, at most 1 MiB a call. Nothing reads a whole file unless the format must be converted (MOBI family, Word, OpenDocument and so on), and a converted book above 24 MiB is refused (422).
- Open books are kept in a small cache (three at most, 32 MiB of weight; key: item id, size and modified time). At most two books are counted, searched or described at once. The process has 120 MB and half a CPU, starts on demand and stops after two idle minutes.
- The study tools' choices (pen, handwriting, colour meanings) are WittyInk's `reader.ink` feature: `GET /reader/settings` merges them in with `witty_ink::fetch`, `PUT` sends them on with `witty_ink::store` (a refused value is the reader's own 400 and nothing of that save is kept), and without WittyInk (`uses` is optional) they are the kit's defaults and are not kept here. `getReaderSettings` answers `define: true` while the administrator has the dictionary on.
- Notes: 20,000 a person and book, 256 KB of ink each. Reader settings: the ten rows go to the server's person settings, the rest of what the reader keeps to the module's own database, at most 16 KB. `user.deleted` removes both.
- Definitions: `api.dictionaryapi.dev` only (the module's optional network permission), one word, cached, off when the administrator switches the dictionary off (404 WM4017).
- Covers: on `library.item.added` and `changed` a book's own cover becomes its poster when it is a PNG, JPEG or WebP of at most 2 MB. A poster an administrator chose (409) is left alone.

## What waits on the SDK or the host

These are named exactly so the next revision can close them.

1. **`extends.readers[].book: true`** is not in the manifest schema at the pinned rev (ac2013e; `additionalProperties: false`, only `formats` and `view`), so `witty.json` leaves it out. The host routes are written and carry `x-witty-auth: host`. TODO: add `"book": true` when the revision that has it is pinned.
2. **`putItemPicture` on a claimed item** can answer 403 (WM4009) at the pinned rev. The cover code writes it and treats 403 as "not mine to set" (`scan.rs`, `Put::Refused`); it works once the host lets a scan module set the poster of items it claims.
3. **`witty.copy` and `witty.open`** are not in `bridge.js` at the pinned rev. WittyInk's `adaptHost` calls them when they exist and answers `false` until then, so Cite and outside links do nothing visible. TODO: nothing to change here once the SDK revision lands.
4. **The host bridge drops `reader.annotations`, `reader.settings` and `reader.define`**, so WittyInk's `adaptHost` calls the module's own routes with `witty.call` (operation ids `listAnnotations`, `addAnnotation`, `updateAnnotation`, `removeAnnotation`, `getReaderSettings`, `putReaderSettings`, `define`). `web/read/witty-reader.js` is the SDK's base `readerHost` with two changes: every format but PDF and CBZ gets chapters (the SDK builds them only for `epub`), and progress is saved a moment after the last turn. TODO: use the SDK's own once it has both.
5. **0.9's browser storage** cannot be reached from a view whose page has no origin, so the one-time move of the old per-device choices into the person's settings (`migrate` in `EpubReader.tsx`) only runs where storage is reachable. Nothing is lost that was server-side.
6. **Covers** of GIF, BMP and SVG, or above 2 MB, are skipped (no image codec in the process). A converted book's cover is read by opening the whole book, which costs on a scan of many large MOBI files.
7. **Per-book display choices** (0.9 kept some per book) are stored by the module (`books[key]` in the settings blob) but the view does not offer them yet.

## Tests

| What | Where |
|---|---|
| The crate: EPUB, every conversion, the sanitiser, protection, limits, fuzz, details, cover | `crates/witty-ebook/src/tests/` |
| Routes, notes, settings, definitions, scan identify and describe, covers, the manifest files | `crates/wittyebook/src/tests.rs` (a made-up host and books built in code) |
| turnKeys, link mapping, locator, shadow-root selection, the kit's routes and progress saving | `web/read/*.test.mjs` |
| The built page, the manifest, the routes the view calls, screens and icons | `scripts/test-web.mjs` |
| The view in a browser against a made-up host (muted): `npm run browser` | `scripts/browser.mjs`, `scripts/browser-host.mjs` |

`docs/plans/parity/wittyebook.md` has every row with its status and test.

## Owner changes still to build (asked after the first build; not built yet)

Written here so the next session starts from them. `profile.release` now has `opt-level = 3` (with lto, one codegen unit and strip), which is done.

1. **Chapter resources by path, not inline.** Today `crates/witty-ebook/src/epub.rs` puts a chapter's pictures and fonts inline as `data:` addresses and drops fonts, then pictures, then text past 8 MB. To build: rewrite their URLs to `readerChapter?path=<resource path>` (the route already serves any path of the book; a resource would answer its own type, up to the per-call cap, which is raised if one resource is larger, with a one-line reason), so only the HTML counts toward 8 MB and nothing is cut. `css.rs` `url()` rewriting follows the same way. The view's content rules must then allow `img-src`/`font-src` for the reader route (browser-host.mjs already allows `/api/`).
2. **The sanitiser on `ammonia`** (html5ever) in place of `crates/witty-ebook/src/sanitize.rs`, with the same allow-list: no scripts, frames, forms, outside URLs in styles or `javascript:` links; the crate's `tests/` and `fuzz.rs` say what must stay true.
3. **Beyond Go parity**: preloading the next chapter (the view's `chapterHtml` is already a promise and the kit keeps addresses for eight minutes, so a prefetch of `chapter + 1` is one call), smoother paged and scrolled turns, and more typography settings.
