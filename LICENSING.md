# Licensing

Bosh is free software under the GNU Affero General Public License, version
3 only ([LICENSE](LICENSE), `AGPL-3.0-only`). Copyright (c) 2026 the Bosh
authors.

- **Code from Pley** ([pley-media-server/pley](https://github.com/pley-media-server/pley),
  also `AGPL-3.0-only`) keeps its copyright notice, "Copyright (c) 2026 the
  Pley authors", and says in the file where it came from.
- **Dependencies** are permissively licensed only: no crate or package
  available only under a copyleft license, nor weak copyleft such as the
  MPL, so any crate can be made permissive later. `deny.toml` holds the
  list, and any exception, one library at a time, with its reason. CI
  checks it on every change.
- **FFmpeg** runs as a separate program, behind the transcoder's protocol,
  and is never linked.
