// Flat shims over the ORIGINAL libwebp token_enc.c (paginated token buffer).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include "src/enc/vp8i_enc.h"
#include "src/enc/cost_enc.h"

// blocks: nblocks entries of {coeff_type, first, ctx} (3 ints each) + 16 int16 coeffs each.
// probas: flat [4][8][3][11] (1056 bytes). stats_out: 4*8*3*11 u32. out: bit-writer bytes.
// Returns emitted size (or -1), *est_out gets VP8EstimateTokenSize.
int shim_vp8frame_token_roundtrip(const int* hdr, const int16_t* coeffs, int nblocks,
                                  const uint8_t* probas, int page_size, int final_pass,
                                  uint32_t* stats_out, uint8_t* out, int out_cap,
                                  uint64_t* est_out, int* ret_bits) {
  VP8TBuffer tb;
  static StatsArray stats[NUM_TYPES][NUM_BANDS];
  VP8BitWriter bw;
  int i, n;
  memset(stats, 0, sizeof(stats));
  VP8TBufferInit(&tb, page_size);
  for (i = 0; i < nblocks; ++i) {
    VP8Residual res;
    const int16_t* c = coeffs + 16 * i;
    res.coeff_type = hdr[3 * i + 0];
    res.first = hdr[3 * i + 1];
    res.coeffs = c;
    res.stats = stats[res.coeff_type];
    res.prob = NULL;
    res.costs = NULL;
    res.last = -1;
    for (n = 15; n >= 0; --n) {
      if (c[n]) { res.last = n; break; }
    }
    ret_bits[i] = VP8RecordCoeffTokens(hdr[3 * i + 2], &res, &tb);
  }
  *est_out = VP8EstimateTokenSize(&tb, probas);
  memcpy(stats_out, stats, sizeof(stats));
  if (!VP8BitWriterInit(&bw, 0)) return -1;
  if (!VP8EmitTokens(&tb, &bw, probas, final_pass)) return -1;
  VP8BitWriterFinish(&bw);
  n = (int)VP8BitWriterSize(&bw);
  if (n > out_cap) n = -1; else memcpy(out, VP8BitWriterBuf(&bw), n);
  VP8BitWriterWipeOut(&bw);
  VP8TBufferClear(&tb);
  return n;
}
