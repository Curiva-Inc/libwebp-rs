// Flat shims over the ORIGINAL libwebp frame_enc.c. The file is #included so that its static helpers
// (CodeResiduals, RecordResiduals, RecordTokens, FinalizeTokenProbas, ...) are callable; the non-static
// symbols are renamed to avoid clashing with the copy compiled by build.rs.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#define VP8Cat3 shimf_VP8Cat3
#define VP8Cat4 shimf_VP8Cat4
#define VP8Cat5 shimf_VP8Cat5
#define VP8Cat6 shimf_VP8Cat6
#define VP8EncLoop shimf_VP8EncLoop
#define VP8EncTokenLoop shimf_VP8EncTokenLoop
#include "src/enc/frame_enc.c"

// stats: 1056 u32 (flattened [4][8][3][11]). out_probas: 1056 bytes. out: [skip_size, token_size, dirty,
// skip_proba, use_skip_proba]
void shim_vp8frame_finalize_probas(int mb_w, int mb_h, int nb_skip, const uint32_t* stats,
                                   uint8_t* out_probas, int* out) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  enc->mb_w = mb_w;
  enc->mb_h = mb_h;
  enc->proba.nb_skip = nb_skip;
  memcpy(enc->proba.stats, stats, sizeof(enc->proba.stats));
  out[0] = FinalizeSkipProba(enc);
  out[1] = FinalizeTokenProbas(&enc->proba);
  out[2] = enc->proba.dirty;
  out[3] = enc->proba.skip_proba;
  out[4] = enc->proba.use_skip_proba;
  memcpy(out_probas, enc->proba.coeffs, sizeof(enc->proba.coeffs));
  free(enc);
}

// Convergence helper. in: target_size, qmin, qmax; fin: target_psnr, quality. values[n] fed to ComputeNextQ.
// out_f: per step [q, dq, last_q] floats; out_d: per step [value,last_value,target] + after-init
// [target] doubles.
void shim_vp8frame_pass_stats(int target_size, int qmin, int qmax, float target_psnr, float quality,
                              int n, const double* values, float* out_f, double* out_d, int* out_i) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  WebPConfig cfg;
  PassStats s;
  int i;
  memset(&cfg, 0, sizeof(cfg));
  cfg.target_size = target_size;
  cfg.qmin = qmin;
  cfg.qmax = qmax;
  cfg.target_PSNR = target_psnr;
  cfg.quality = quality;
  enc->config = &cfg;
  out_i[0] = InitPassStats(enc, &s);
  out_f[0] = s.q;
  out_f[1] = s.dq;
  out_f[2] = s.last_q;
  out_d[0] = s.target;
  for (i = 0; i < n; ++i) {
    s.value = values[i];
    out_f[3 + 3 * i + 0] = ComputeNextQ(&s);
    out_f[3 + 3 * i + 1] = s.dq;
    out_f[3 + 3 * i + 2] = s.last_q;
    out_d[1 + 2 * i + 0] = s.value;
    out_d[1 + 2 * i + 1] = s.last_value;
  }
  free(enc);
}

double shim_vp8frame_get_psnr(uint64_t mse, uint64_t size) { return GetPSNR(mse, size); }

// Residual coding over mb_w x mb_h macroblocks. mode: 0=CodeResiduals, 1=RecordResiduals, 2=RecordTokens
// (+ emit). mbs: per mb [type, segment]. levels: per mb 16 + 256 + 128 int16. probas: 1056 bytes (for the
// token emission and the CodeResiduals coding). out_nz: mb_w+1 u32; out_u64: 4*3 bit_count + luma + uv;
// out_stats: 1056 u32. Returns the number of bytes written to out_bytes.
int shim_vp8frame_residuals(int mode, int mb_w, int mb_h, int num_parts, const int* mbs,
                            const int16_t* levels, const uint8_t* probas, uint32_t* out_nz,
                            uint64_t* out_u64, uint32_t* out_stats, uint8_t* out_bytes, int out_cap) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  VP8EncIterator it;
  const int preds_w = 4 * mb_w + 1, preds_h = 4 * mb_h + 1;
  uint8_t* preds_mem = (uint8_t*)calloc(preds_w * preds_h, 1);
  uint32_t* nz_mem = (uint32_t*)calloc(mb_w + 2, sizeof(uint32_t));
  int n = 0, p, ret = 0;
  WebPPicture pic;
  VP8DspInit();
  VP8EncDspInit();
  VP8EncDspCostInit();
  WebPPictureInit(&pic);
  enc->pic = &pic;
  enc->mb_w = mb_w;
  enc->mb_h = mb_h;
  enc->preds_w = preds_w;
  enc->num_parts = num_parts;
  enc->mb_info = (VP8MBInfo*)calloc(mb_w * mb_h, sizeof(VP8MBInfo));
  enc->preds = preds_mem + 1 + preds_w;
  enc->nz = nz_mem + 1;
  enc->y_top = (uint8_t*)calloc(2 * mb_w * 16 + 64, 1);
  enc->uv_top = enc->y_top + mb_w * 16;
  memcpy(enc->proba.coeffs, probas, sizeof(enc->proba.coeffs));
  for (p = 0; p < num_parts; ++p) VP8BitWriterInit(&enc->parts[p], 0);
  VP8TBufferInit(&enc->tokens, 0);
  for (n = 0; n < mb_w * mb_h; ++n) {
    enc->mb_info[n].type = mbs[2 * n + 0];
    enc->mb_info[n].segment = mbs[2 * n + 1];
  }
  VP8IteratorInit(enc, &it);
  n = 0;
  do {
    VP8ModeScore rd;
    memset(&rd, 0, sizeof(rd));
    {
      const int16_t* l = levels + n * (16 + 256 + 128);
      memcpy(rd.y_dc_levels, l, 16 * 2);
      memcpy(rd.y_ac_levels, l + 16, 256 * 2);
      memcpy(rd.uv_levels, l + 16 + 256, 128 * 2);
    }
    if (mode == 0) {
      CodeResiduals(it.bw, &it, &rd);
    } else if (mode == 1) {
      RecordResiduals(&it, &rd);
    } else {
      RecordTokens(&it, &rd, &enc->tokens);
    }
    ++n;
  } while (VP8IteratorNext(&it));
  memcpy(out_nz, enc->nz, (mb_w + 1) * sizeof(uint32_t));
  {
    int s, i, k = 0;
    for (s = 0; s < 4; ++s)
      for (i = 0; i < 3; ++i) out_u64[k++] = it.bit_count[s][i];
    out_u64[k++] = it.luma_bits;
    out_u64[k++] = it.uv_bits;
  }
  memcpy(out_stats, enc->proba.stats, sizeof(enc->proba.stats));
  if (mode == 2) {
    VP8EmitTokens(&enc->tokens, &enc->parts[0], probas, 1);
  }
  for (p = 0; p < num_parts; ++p) VP8BitWriterFinish(&enc->parts[p]);
  for (p = 0; p < num_parts; ++p) {
    const int sz = (int)VP8BitWriterSize(&enc->parts[p]);
    if (ret + sz <= out_cap) memcpy(out_bytes + ret, VP8BitWriterBuf(&enc->parts[p]), sz);
    ret += sz;
    // separate partitions by size markers are not needed: sizes are covered by the concatenation order
    out_u64[14 + p] = sz;
  }
  VP8EncFreeBitWriters(enc);
  VP8TBufferClear(&enc->tokens);
  free(enc->mb_info);
  free(preds_mem);
  free(nz_mem);
  free(enc->y_top);
  free(enc);
  return ret;
}
