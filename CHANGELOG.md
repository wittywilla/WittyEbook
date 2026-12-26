# Changelog

What changed in WittyEbook, newest first. What changed before it had a repository of its own is in the
[WittyMediaServer changelog](https://github.com/wittywilla/WittyMediaServer/blob/master/CHANGELOG.md).

## 0.6.0-alpha

### What's new

- **Setting up is in one place**: book libraries are added and scanned in the server's Settings, Libraries, and the extra Books reader page is gone. With no library, Ebooks says what it is for and how to start. The pages of a series, an author, a format and a genre show their name again.
- The reader takes the look's button corner, and light or dark with it.
- Pictures inside a book show: title pages too, also ones drawn as a picture or named in another case.
- A book's dark-mode rules follow the page color, the bars keep the app's colors, a spread never stands between pages, and bars held open by a keyboard or remote cover no line.
- A damaged cover picture is left out, so no broken picture is shown.
- **Settings read as plain words:** every choice has a name, and explanations are full sentences.
- A book whose cover is only the picture on its first page shows it.
- Books already in the library get their covers when the module is updated.
- **Covers come after a later scan too:** each book left without one is offered one when a scan of its library finishes.
- **A cover that can't be made is said in the server's log**, once for each file, with the reason.
- **With no books library the shelf says so**, and an administrator has a button to add one.
- **Rewritten in Rust for WittyMediaServer 0.10 (module API 7).** A module process of its own (`wittyebook`, started when a book is opened or scanned, stopped after two idle minutes) reads EPUB and every format converted to it: MOBI, AZW, AZW3, PDB, FB2, DOCX, ODT, DOC, RTF, Markdown, HTML and plain text. It makes the chapters, the contents, the search and the cover, keeps each person's notes, highlights and handwriting and their reader settings, and looks up words.
- **The reader is a view** (`views.read`). A chapter is fetched as safe HTML and shown in a shadow root of the view's page; pages, selections, links, footnotes, notes, handwriting and read aloud work as in 0.9. Read aloud is left out where the device has no voice.
- **Contents of an EPUB 3 book** are read from its navigation document when the book has no NCX.
- **The scan** names every book's title, author, language, description and year from the start of the file, and sets its cover.
- **Ebooks has a shelf of its own**, drawn by the app on every device: continue reading, then every book with its cover and how far you are, by series, author, genre and format, sorted, searched and filtered by read, reading and unread. A book's page has its details, what comes next in the series, your notes with a file of them to save, and Mark as read and Mark as unread. A profile that may not see a book in its library doesn't see it here, and one kept from reading sees nothing.
- **The scan says more.** Subjects, series and number, genres and chapter names are read from the book, so the shelf has them.
- **The reader says plainly what is wrong**: a book that can't be opened, or a format it has no reader for, shows the reason with Try again and Close.
- **A chapter that can't be fetched** can be tried again or passed over.

### Changed and fixed

- The files 0.9 had (`module.json`, `integration.json`, `sdui.json`, `register.ts`, `index.ts`) are replaced by `witty.json`, `api.json`, `settings.json` and `screens.json`.
- Notes are kept by the module (20,000 a person and book; 256 KB of ink each), not by the server.

### Developer notes

- `docs/RUST-PORT.md` says what went where and what is left.

## 0.5.0

### What's new

- **Made for WittyMediaServer 0.9.** Module API 6, built with WittyModule 0.6.0, for servers 0.9.0-alpha to 0.9.x. Servers 0.8.x keep the 0.4.x line.

### Changed and fixed

- **An open panel keeps its keys** (#23): with the contents, search, notes, a definition or a selection's menu open, the arrows, space and page keys no longer move the pages behind it, so a TV remote can move through the panel.
- **A TV remote's Channel up and down turn pages** (#23).
- **The page shows a focus ring** when Tab reaches it, so a keyboard reader can see where they are (#25).

### Developer notes

- `turnKeys.ts` says which key moves the pages, and none while a panel is open; tested in `turnKeys.test.mjs`, now part of `npm test` (with `--experimental-strip-types` for Node 22).

## 0.4.3

- **Back on any TV remote closes the book** (or the open panel first). Some remotes' Back button did nothing in the reader. Back no longer also leaves the page before it, as it could with some remotes.

## Developer notes for 0.4.3

- Back keys (`preventDefault`, so the browser does not go back as well): `Escape`, `GoBack`, `BrowserBack`, `Back` and `XF86Back`, as WittyPlay and the server's player take them.

## 0.4.2

- The README's pictures are retaken from WittyMediaServer 0.8.0-alpha.

## 0.4.1

- The first release on module API 5. The tag v0.4.0 was made before these build changes and was never published.

- Built on WittyModule 0.5.4 and module API 5: its workflows and SDUI kit are WittyModule 0.5.4's.
- **WittyEbook 0.4.0: module API 5.** `integration.json` claims the `epub` format with the readers hook (`web.readers`), and the bundle exports `register(host)`, which hands the app the reader for it (`{ readers: { epub: … } }`). The app finds a reader by what the modules in use claim, loading WittyInk first; it no longer keeps a map of formats to readers of its own. The default export stays, for apps that embed the reader (WittyReader).
- Built with WittyModule's one builder (`kit/web/build-bundle.mjs`, Vite 8); this repository's own copy of the builder is gone. `npm test` checks that `register` hands over exactly the formats `integration.json` claims.
- **Settings in every app's Settings, under Modules** (`sdui.json`, each profile's own): layout, page colour, font, text size, line spacing, margins, justifying, brightness, warmth and the read-aloud speed. A book opens with them on every device, and changes made while reading are saved to them. The reading surface itself stays in the reader.
- A chapter that can't be loaded and a search that fails are now reported to the host's log (`host.report`), once each rather than on every retry.
- **Module API 4**, for WittyMediaServer 0.8.0-alpha and later: the module carries its own server-driven UI in `sdui.json`, which `wittymodule pack` puts in every archive.
- Carries `sdui.json` with its theme scope, so an administrator can give the EPUB reader colours of its own. Its pages come with WittyInk, which every reader shares.
- **WittyEbook 0.3.0:** Fits WittyMediaServer 0.8.x.

- Module API 3 and WittyMediaServer 0.6.0-alpha: this is how a server gets it now, with no copy compiled in.
- WittyEbook is now a project of its own, developed and released from this repository.
