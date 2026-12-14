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

## Third-party sources used only by the upstream-test harness (appended, upstream-tests branch)

These are fetched by `scripts/fetch-upstream-test-deps.sh` / `scripts/build-upstream-test-deps.sh` into the git-ignored `third_party/` and used only to build and run upstream libwebp's own test suite (`scripts/run-upstream-tests.sh`). None of them is linked into the ported library crates, which keep zero third-party dependencies. Their licence texts are kept in the repository root:

| Component | Pin | Licence | File |
| --- | --- | --- | --- |
| googletest | 063de7e9578f82b369302001269680b4b1553359 (v1.18.0) | BSD-3-Clause | `LICENSE.googletest` |
| abseil-cpp | 2065f4ded0558c6f89fee67c8e5228feb4eb960e | Apache-2.0 | `LICENSE.abseil` |
| libyuv | 6c353fe691509afe8501424e8ac6845712eb6d83 | BSD-3-Clause | `LICENSE.libyuv` |
| libpng | 1.6.50 (tarball sha256-pinned) | libpng licence | `LICENSE.libpng` |
| libjpeg-turbo | 3.1.1 (tarball sha256-pinned) | IJG + BSD-3-Clause (+ zlib) | `LICENSE.libjpeg-turbo` |
| libtiff | 4.7.0 (tarball sha256-pinned) | libtiff licence (BSD-style) | `LICENSE.libtiff` |
| giflib | 5.2.2 (tarball sha256-pinned) | MIT | `LICENSE.giflib` |
| libwebp-test-data | 06ddd96e276c2c638a72d39d3c0f340afd61978c plus 13 sha256-checked files | test images, as published by upstream | not redistributed (fetched at test time) |
