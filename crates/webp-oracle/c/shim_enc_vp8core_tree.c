// Flat shims over the ORIGINAL libwebp cost_enc.c / tree_enc.c.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include "src/enc/vp8i_enc.h"
#include "src/enc/cost_enc.h"
#include "src/webp/encode.h"
#include "src/dsp/dsp.h"

// Dumps the constant tables: VP8CoeffsProba0 (1056), VP8CoeffsUpdateProba (1056) as bytes,
// VP8FixedCostsI4 (1000 u16), VP8FixedCostsI16 (4), VP8FixedCostsUV (4).
void shim_vp8core_tables(uint8_t* proba0, uint8_t* update, uint16_t* i4, uint16_t* i16, uint16_t* uv) {
  memcpy(proba0, VP8CoeffsProba0, sizeof(VP8CoeffsProba0));
  memcpy(update, VP8CoeffsUpdateProba, sizeof(VP8CoeffsUpdateProba));
  memcpy(i4, VP8FixedCostsI4, sizeof(VP8FixedCostsI4));
  memcpy(i16, VP8FixedCostsI16, sizeof(VP8FixedCostsI16));
  memcpy(uv, VP8FixedCostsUV, sizeof(VP8FixedCostsUV));
}

// Levels costs for the given probabilities (4*8*3*11 bytes) -> level_cost (4*8*3*68 u16).
// Then, for each of the `nblocks` blocks (first, type, ctx, 16 coeffs as int16): residual cost and
// VP8RecordCoeffs on `stats` (4*8*3*11 u32, updated in place). out_costs[2*i] = cost, [2*i+1] = record ret.
void shim_vp8core_cost(const uint8_t* coeffs, uint16_t* level_cost, int nblocks, const int32_t* hdr,
                       const int16_t* blocks, uint32_t* stats, int32_t* out) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  int i;
  VP8EncDspCostInit();
  memcpy(enc->proba.coeffs, coeffs, sizeof(enc->proba.coeffs));
  enc->proba.dirty = 1;
  VP8CalculateLevelCosts(&enc->proba);
  memcpy(level_cost, enc->proba.level_cost, sizeof(enc->proba.level_cost));
  memcpy(enc->proba.stats, stats, sizeof(enc->proba.stats));
  for (i = 0; i < nblocks; ++i) {
    VP8Residual res;
    const int first = hdr[3 * i + 0], type = hdr[3 * i + 1], ctx = hdr[3 * i + 2];
    VP8InitResidual(first, type, enc, &res);
    VP8SetResidualCoeffs(blocks + 16 * i, &res);
    out[3 * i + 0] = VP8GetResidualCost(ctx, &res);
    out[3 * i + 1] = VP8RecordCoeffs(ctx, &res);
    out[3 * i + 2] = res.last;
  }
  memcpy(stats, enc->proba.stats, sizeof(enc->proba.stats));
  free(enc);
}

// VP8DefaultProbas + VP8WriteProbas + VP8CodeIntraModes. mbinfo: 4 bytes per mb (type, uv_mode, skip,
// segment). preds: preds_w*preds_h bytes (origin at 1 + preds_w). coeffs: probabilities to write.
// out_info: [size].
void shim_vp8core_write_modes(int mb_w, int mb_h, int update_map, int use_skip, int skip_proba,
                              const uint8_t* segments, const uint8_t* coeffs, const uint8_t* mbinfo,
                              const uint8_t* preds, uint8_t* out, int out_cap, int32_t* out_info,
                              uint8_t* default_coeffs) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  const int preds_w = 4 * mb_w + 1, preds_h = 4 * mb_h + 1;
  uint8_t* const preds_mem = (uint8_t*)calloc(preds_w * preds_h, 1);
  uint32_t* const nz_mem = (uint32_t*)calloc(mb_w + 1, sizeof(uint32_t));
  WebPConfig config;
  WebPPicture pic;
  int i;
  WebPConfigInit(&config);
  WebPPictureInit(&pic);
  enc->config = &config;
  enc->pic = &pic;
  enc->mb_w = mb_w; enc->mb_h = mb_h; enc->preds_w = preds_w; enc->num_parts = 1;
  enc->mb_info = (VP8MBInfo*)calloc(mb_w * mb_h, sizeof(VP8MBInfo));
  enc->preds = preds_mem + 1 + preds_w;
  enc->nz = nz_mem + 1;
  enc->y_top = (uint8_t*)calloc(2 * mb_w * 16, 1);
  enc->uv_top = enc->y_top + mb_w * 16;
  VP8DefaultProbas(enc);
  memcpy(default_coeffs, enc->proba.coeffs, sizeof(enc->proba.coeffs));
  default_coeffs[sizeof(enc->proba.coeffs)] = enc->proba.use_skip_proba;
  memcpy(default_coeffs + sizeof(enc->proba.coeffs) + 1, enc->proba.segments, 3);
  default_coeffs[sizeof(enc->proba.coeffs) + 4] = (uint8_t)enc->proba.dirty;

  memcpy(enc->proba.coeffs, coeffs, sizeof(enc->proba.coeffs));
  memcpy(enc->proba.segments, segments, 3);
  enc->proba.use_skip_proba = use_skip;
  enc->proba.skip_proba = (uint8_t)skip_proba;
  enc->segment_hdr.update_map = update_map;
  for (i = 0; i < mb_w * mb_h; ++i) {
    enc->mb_info[i].type = mbinfo[4 * i + 0];
    enc->mb_info[i].uv_mode = mbinfo[4 * i + 1];
    enc->mb_info[i].skip = mbinfo[4 * i + 2];
    enc->mb_info[i].segment = mbinfo[4 * i + 3];
  }
  memcpy(preds_mem, preds, preds_w * preds_h);
  VP8BitWriterInit(&enc->bw, 1 << 10);
  VP8WriteProbas(&enc->bw, &enc->proba);
  VP8CodeIntraModes(enc);
  {
    uint8_t* const buf = VP8BitWriterFinish(&enc->bw);
    const size_t size = VP8BitWriterSize(&enc->bw);
    out_info[0] = (int32_t)size;
    out_info[1] = enc->bw.error;
    if ((int)size <= out_cap) memcpy(out, buf, size);
  }
  VP8BitWriterWipeOut(&enc->bw);
  free(enc->mb_info); free(preds_mem); free(nz_mem); free(enc->y_top); free(enc);
}
