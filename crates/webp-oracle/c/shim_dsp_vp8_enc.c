// Flat shims over the original libwebp VP8 encoder DSP (enc.c, quant.h, cost.c tables), used by webp-difftest.
#include <stdint.h>
#include <stddef.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/dsp/quant.h"
#include "src/enc/vp8i_enc.h"

void shim_vp8enc_init(void) { VP8EncDspInit(); }

void shim_vp8enc_itransform(const uint8_t* ref, const int16_t* in,
                            uint8_t* dst, int do_two) {
  VP8ITransform(ref, in, dst, do_two);
}
void shim_vp8enc_ftransform(const uint8_t* src, const uint8_t* ref,
                            int16_t* out) {
  VP8FTransform(src, ref, out);
}
void shim_vp8enc_ftransform2(const uint8_t* src, const uint8_t* ref,
                             int16_t* out) {
  VP8FTransform2(src, ref, out);
}
void shim_vp8enc_ftransform_wht(const int16_t* in, int16_t* out) {
  VP8FTransformWHT(in, out);
}

void shim_vp8enc_collect_histogram(const uint8_t* ref, const uint8_t* pred,
                                   int start_block, int end_block,
                                   int* max_value, int* last_non_zero) {
  VP8Histogram h;
  h.max_value = -12345;
  h.last_non_zero = -12345;
  VP8CollectHistogram(ref, pred, start_block, end_block, &h);
  *max_value = h.max_value;
  *last_non_zero = h.last_non_zero;
}
void shim_vp8enc_set_histogram_data(const int* distribution, int* max_value,
                                    int* last_non_zero) {
  VP8Histogram h;
  VP8SetHistogramData(distribution, &h);
  *max_value = h.max_value;
  *last_non_zero = h.last_non_zero;
}

// left_c / top: when non-NULL, left_c points at the corner sample left[-1].
void shim_vp8enc_pred_luma16(uint8_t* dst, const uint8_t* left_c,
                             const uint8_t* top) {
  VP8EncPredLuma16(dst, left_c ? left_c + 1 : NULL, top);
}
void shim_vp8enc_pred_chroma8(uint8_t* dst, const uint8_t* left_c,
                              const uint8_t* top) {
  VP8EncPredChroma8(dst, left_c ? left_c + 1 : NULL, top);
}
// top_m5 points at top[-5].
void shim_vp8enc_pred_luma4(uint8_t* dst, const uint8_t* top_m5) {
  VP8EncPredLuma4(dst, top_m5 + 5);
}

int shim_vp8enc_sse16x16(const uint8_t* a, const uint8_t* b) { return VP8SSE16x16(a, b); }
int shim_vp8enc_sse16x8(const uint8_t* a, const uint8_t* b) { return VP8SSE16x8(a, b); }
int shim_vp8enc_sse8x8(const uint8_t* a, const uint8_t* b) { return VP8SSE8x8(a, b); }
int shim_vp8enc_sse4x4(const uint8_t* a, const uint8_t* b) { return VP8SSE4x4(a, b); }
void shim_vp8enc_mean16x4(const uint8_t* ref, uint32_t* dc) { VP8Mean16x4(ref, dc); }
int shim_vp8enc_tdisto4x4(const uint8_t* a, const uint8_t* b, const uint16_t* w) {
  return VP8TDisto4x4(a, b, w);
}
int shim_vp8enc_tdisto16x16(const uint8_t* a, const uint8_t* b, const uint16_t* w) {
  return VP8TDisto16x16(a, b, w);
}

// kind: 0 VP8EncQuantizeBlock, 1 VP8EncQuantizeBlockWHT, 2 VP8EncQuantize2Blocks
int shim_vp8enc_quantize(int kind, int16_t* in, int16_t* out,
                         const uint16_t* q, const uint16_t* iq,
                         const uint32_t* bias, const uint32_t* zthresh,
                         const uint16_t* sharpen) {
  VP8Matrix m;
  memcpy(m.q, q, sizeof(m.q));
  memcpy(m.iq, iq, sizeof(m.iq));
  memcpy(m.bias, bias, sizeof(m.bias));
  memcpy(m.zthresh, zthresh, sizeof(m.zthresh));
  memcpy(m.sharpen, sharpen, sizeof(m.sharpen));
  switch (kind) {
    case 0: return VP8EncQuantizeBlock(in, out, &m);
    case 1: return VP8EncQuantizeBlockWHT(in, out, &m);
    default: return VP8EncQuantize2Blocks(in, out, &m);
  }
}

void shim_vp8enc_copy4x4(const uint8_t* src, uint8_t* dst) { VP8Copy4x4(src, dst); }
void shim_vp8enc_copy16x8(const uint8_t* src, uint8_t* dst) { VP8Copy16x8(src, dst); }

// quant.h static inline helpers (scalar IsFlat_C: the oracle is built without NEON).
int shim_vp8enc_is_flat(const int16_t* levels, int num_blocks, int thresh) {
  return IsFlat(levels, num_blocks, thresh);
}
int shim_vp8enc_is_flat_source16(const uint8_t* src) { return IsFlatSource16(src); }

int shim_vp8enc_dsp_scan(int i) { return VP8DspScan[i]; }
