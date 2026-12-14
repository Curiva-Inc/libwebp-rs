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

## libwebp-test-data (test input only)

- `scripts/fetch-test-data.sh` clones Google's `libwebp-test-data` repository (https://chromium.googlesource.com/webm/libwebp-test-data) at commit 06ddd96e276c2c638a72d39d3c0f340afd61978c into the git-ignored `third_party/libwebp-test-data/`. The real-corpus tests read the files from there (`$WEBP_TEST_DATA`) and never copy, commit or redistribute them.
- The repository carries no licence file of its own; its files are the test vectors of the libwebp project. Nothing from it is part of this repository or of a published crate.
