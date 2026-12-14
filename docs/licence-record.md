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

# Licence record: madler/zlib and pnggroup/libpng (oracles and port sources)

- zlib 1.3.1 (tag v1.3.1, commit 51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf): zlib licence (`LICENSE.zlib`, Copyright Jean-loup Gailly and Mark Adler). `crates/rs-zlib` is a Rust translation of it; each ported file names its C source and the licence text is kept in the repository.
- libpng 1.6.59 (tag v1.6.59, commit cd952f49f95bb27154ae77dbb103032d95f6e580): PNG Reference Library License version 2 (`LICENSE.libpng`). `crates/rs-libpng` is a Rust translation of the read and write paths used by libwebp's imageio; each ported file names its C source.
- Both originals are fetched by `scripts/fetch-zlib-png.sh` into git-ignored `third_party/` and compiled only by `crates/zlib-png-oracle` for differential tests; they are never linked into the port.
