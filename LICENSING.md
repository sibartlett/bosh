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
- **The Docker image** carries FFmpeg and libplacebo beside Bosh, from
  Pley's pley-ffmpeg image ([deploy/docker](deploy/docker/Dockerfile)),
  each under its own license, with its source in `/usr/share/doc/ffmpeg`
  and `/usr/share/doc/libplacebo`. Its license label says what it holds,
  per platform:
  - **x86-64**: FFmpeg is GPLv2 (`--enable-gpl`), libplacebo LGPLv2.1;
    the label is `AGPL-3.0-only AND GPL-2.0-or-later AND LGPL-2.1-or-later`.
  - **ARM64**: FFmpeg also takes Rockchip's MPP (Apache-2.0 and MIT) and
    RGA (Apache-2.0), for Rockchip's hardware transcoding. Apache-2.0
    isn't compatible with GPLv2, so that FFmpeg is GPLv3
    (`--enable-version3`); MPP's and RGA's licenses and sources are in
    `/usr/share/doc/rockchip-mpp` and `/usr/share/doc/librga`. The label
    is `AGPL-3.0-only AND GPL-3.0-or-later AND LGPL-2.1-or-later AND
    Apache-2.0 AND MIT`.
