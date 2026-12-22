# Notes for Claude

- Work on the `testing` branch. `beta` and `stable` stay blank until a release is promoted to them; releases and pushes need the owner's explicit OK.
- Alpha: no backwards compatibility. Move, don't copy, and update everything that used the old way.
- The core crate holds reading, scanning and the data model, with no SDK, HTTP or server types; the module is a thin layer. A file opens straight from a path. What only a server can give is left out when it isn't there; permissions and age limits fail closed.
- A module owns its code: its pages, routes, data and settings. What it needs of a server is a general part of the module API.
- Never name copyrighted media in code, docs, commits, issues or pull requests, and never commit screenshots of it.
- Tests never play sound.
