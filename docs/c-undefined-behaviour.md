# Places where the original C is undefined or nondeterministic

This file lists behaviour of the pinned original libwebp (upstream commit `ad9b751336569443faf5ce8a8307d4b17a176af8`)
that the port deliberately does not reproduce, and how the port behaves instead. It combines what the earlier
differential tests found with what the fuzz campaign (`docs/fuzzing-campaign.md`) found. It is not a complete audit
of the C: it lists only what the tests reached.

## Found by the earlier differential tests

- Out-of-range gamma sample in sharpyuv: the C indexes a table out of range. The port returns an error.
- Reads before the start of a buffer (negative strides, planes too small for the stated geometry): the C reads out of
  bounds. The port returns a failure status (sharpyuv, plane distortion) and has no negative strides for owned
  pictures.

## Found by the fuzz campaign

### 1. Partial incremental decode: chroma rows that were never written

- Where: `WebPIDecGetYUVA` after `WebPIUpdate` returned `SUSPENDED`, output colour space YUVA, with the decoder
  options of the reproducer: bypass_filtering 1, no_fancy_upsampling 1, cropping to 18x13 at (5, 7), scaling to
  90x68, flip 1, dithering 22 / alpha dithering 70. I did not isolate which of these options is needed.
- What the C does: the `u` and `v` rows the call reports as available (`(last_y + 1) / 2`) include memory the
  decoder has not written; it holds whatever the allocator returned (uninitialised memory). This explanation is
  inferred from the observation (two C runs differ, port deterministic), not from reading the C code path.
- Evidence: the same input gave different results in the same process after the heap was dirtied differently. Two C
  runs, chroma-row hash of the `u` plane: `310597498708437845` and `10312872163287255804`. The port's value was the
  same on every run. Reproducer: `crates/webp-fuzz/tests/fixtures/advanced_api--partial-idec-chroma-uninitialised.bin`
  (267 bytes; harness `advanced_api`; the original failure needs recycled heap memory to show up).
- Port behaviour: the port zero-fills decode buffers, so the unwritten row reads as zeros and the result is
  deterministic.
- Harness handling: the fuzz harness compares the partial `u`/`v` rows only once the decode has finished with
  `VP8_STATUS_OK`; the Y and alpha rows and the final full buffer are always compared.

### 2. Huffman table segments: entries the builder never writes

- Where: `ReadHuffmanCodesHelper` (lossless decoder), the first table segment, 9728 entries in the reproducer.
- What the C does: the segment is allocated without initialisation and the table builders fill only the entries a
  decoder can reach (root tables and second-level tables). The remaining entries keep whatever the allocator
  returned (in the reproducer: `bits` 248 and `value` 49408 in 768 entries).
- Evidence: dumping the segment from the C and from the port for the same 48-byte input: 9728 entries each, 768
  differing entries (entries 1280 and following), all in the unreachable part. Reproducer:
  `crates/webp-fuzz/tests/fixtures/huffman--unwritten-table-entries.bin`. Two C runs in one process did not differ
  here (the leftover bytes came from earlier frees, not from the dirtying), so this is evidence of unwritten entries
  from a direct entry-by-entry comparison, not from a repeat-run difference.
- Port behaviour: the port's tables are zero-initialised, so unused entries are `bits 0, value 0`.
- Harness handling: the harness compares the number of entries in use per segment and, for every tree, all entries
  reachable from its root table (including second-level tables), not the raw segment contents.

## Not undefined behaviour, but worth knowing

- libwebp's NEON paths and its scalar paths give different pixels for out-of-range transform coefficients (garbage
  VP8 streams). Both C levels are "correct" by upstream's definition; the port matches the level it is compared
  with (port scalar vs C scalar, port NEON vs C built with NEON). The fuzz harnesses therefore compare like with
  like; the `simd` feature of `webp-fuzz` selects the NEON/NEON pairing.
