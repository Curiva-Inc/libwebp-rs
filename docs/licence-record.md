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
- `man/*.1` and `doc/*` (API, building, tools, container and lossless bitstream specifications, `TODO`, `specs_generation.md`, `template.html`) are copied verbatim from the pinned original (`oracle/libwebp/man`, `oracle/libwebp/doc`): Copyright Google Inc., BSD-3-Clause (the specification texts are distributed with libwebp under the same `COPYING`). `crates/webp-wasm/www/test_webp_wasm.webp` is upstream's `webp_js/test_webp_wasm.webp` sample (same terms); `crates/webp-wasm/www/index.html` is adapted from upstream's `webp_js/index_wasm.html`. The man pages are unchanged: the option names extracted from each page were all found in the corresponding Rust tool's help text or option parser (a name-level check, not a behavioural one).


# Licence record: libjpeg-turbo (decoder port and oracle)

- Licence: the libjpeg API library is covered by the IJG (Independent JPEG Group) licence ("README.ijg"); libjpeg-turbo's own additions and its build/test system by the modified (3-clause) BSD licence ("LICENSE.md"). Both texts are kept in `LICENSE.libjpeg-turbo`.
- `crates/rs-libjpeg` is a translation of the libjpeg-turbo decoder (jdapimin, jdapistd, jdmarker, jdmaster, jdinput, jdhuff, jdphuff, jdarith, jdlhuff, jdcoefct, jddiffct, jdlossls, jdmainct, jdpostct, jddctmgr, jidct*, jdsample, jdcolor, jdmerge, jdicc, jerror, jutils). It is a derivative work: the IJG conditions apply, in particular that the accompanying documentation states the software is based in part on the work of the Independent JPEG Group. Every ported file names the C file it comes from.
- The original C sources are not vendored: `scripts/fetch-libjpeg.sh` fetches the pinned tag (3.2.1, commit 7b4993786d856cbccabfc0ed2f923ba000e326cc) into the git-ignored `third_party/libjpeg-turbo/`, where `crates/libjpeg-oracle` compiles it (SIMD off) as the test oracle. The oracle is a test-only dependency and is never linked into the port.
- Not legal advice: the IJG attribution wording for a published binary or documentation is for the human owner / counsel to confirm.
