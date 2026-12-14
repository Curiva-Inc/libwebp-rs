author: lead (port session)
created: 2026-12-13
sources: oracle/libwebp/COPYING, oracle/libwebp/PATENTS, oracle/libwebp/AUTHORS
---
# Licence record: webmproject/libwebp

- Licence: BSD-3-Clause ("COPYING": Copyright (c) 2010, Google Inc.). Additional IP grant in `PATENTS` (Google's patent licence for WebM/libwebp; terminates if the licensee sues over the code).
- A Rust translation is a derivative work: the BSD-3-Clause conditions apply. This repository keeps the copyright notice and licence text (`LICENSE.libwebp`), the `PATENTS` grant (`PATENTS.libwebp`) and `AUTHORS` (`AUTHORS.libwebp`); every ported file carries a header naming the C file it is ported from. The names of Google or the contributors are not used to endorse this port.
- Decision to port and to publish as an open-source repository: given by the human owner (the user of this session) on 2026-12-13 ("port to rust the following library: libwebp ... push to its own open source repo"). Recorded by the lead; no worker decided it.
- Pinned original: commit ad9b751336569443faf5ce8a8307d4b17a176af8 (main, 2026-12-11, after v1.6.0).
- Not legal advice: the patent grant's termination clause and trademark ("WebP") naming are for the human owner / counsel to confirm before announcing the repository.

# Licence record: libtiff (v4.7.2)

- Licence: libtiff licence, a permissive BSD-style licence (Copyright (c) 1988-1997 Sam Leffler, Copyright (c) 1991-1997 Silicon Graphics, Inc.): use, copy, modify, distribute and sell without fee, provided the copyright notice and the permission notice appear in all copies and supporting documentation, and the names Sam Leffler and Silicon Graphics are not used in advertising or publicity without specific prior written permission. The text is kept in `LICENSE.libtiff`.
- `crates/rs-libtiff` is a Rust translation of parts of libtiff (directory reading, strip/tile decoding, the `tif_getimage.c` RGBA reader, the CCITT, LZW, PackBits, ThunderScan and NeXT decoders, the predictors, `tif_color.c`, and the field tables) and is a derivative work of it: the licence above applies to that crate (`license = "libtiff"` in its `Cargo.toml`); every ported file names the C file it follows. The code translated from libtiff was fetched from the pinned release below; no third-party Rust TIFF code is used.
- Oracle: the original libtiff sources are NOT vendored. `scripts/fetch-libtiff.sh` downloads the pinned release into `third_party/libtiff` (git-ignored); `crates/libtiff-oracle` compiles them (with a hand-written configuration header) for differential tests only, and nothing from that crate is linked into the ported crates. The libtiff test build also compiles zlib and libjpeg from source through the `libz-sys` and `mozjpeg-sys` crates (their own licences apply to those test-only builds).
- Pinned original: libtiff v4.7.2, commit d01a94be176f5f6a87f7ee1c0b32e65416aa2b4d.
- Not legal advice: the human owner / counsel should confirm the attribution wording before the repository is announced.
