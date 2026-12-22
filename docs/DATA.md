# What the reader keeps

One SQLite database, `wittyebook.db`, in a folder the program names (`witty_ebook::store`). A server
names the module's data folder; an app names its own. People and books are ids of the program's own,
kept as text. In an app with no server there is one person.

| Table | One row for | Columns |
|---|---|---|
| `annotations` | a bookmark, highlight or piece of handwriting | `id`, `user_id`, `item_id`, `kind` (`bookmark`, `highlight`, `ink`), `chapter` (from 0), `pos` (the place in the book), `quote`, `prefix`, `suffix` (the quoted text and what is around it), `color` (a name or `#rrggbb`), `note`, `data` (handwriting, as the reader writes it), `created_at` (Unix seconds) |
| `places` | how far a person is in a book | `user_id`, `item_id`, `position` (chapter or page plus how far into it), `total`, `done`, `at` (Unix seconds) |
| `reader_settings` | a person's reader settings | `user_id`, `json` (one JSON object) |
| `schema` | the version of the above | `version` |
