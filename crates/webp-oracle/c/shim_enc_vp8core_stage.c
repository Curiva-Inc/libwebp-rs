// Flat shim over the ORIGINAL libwebp lossy analysis / quantization / mode decision (analysis_enc.c,
// quant_enc.c, iterator_enc.c, cost_enc.c): runs the real C stages on a YUV picture and dumps their state.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include "src/enc/vp8i_enc.h"
#include "src/enc/cost_enc.h"
#include "src/webp/encode.h"
#include "src/dsp/dsp.h"

typedef struct { int32_t* p; size_t n, cap; } Out;
static void put(Out* o, int64_t v) { if (o->n < o->cap) o->p[o->n] = (int32_t)v; o->n++; }
static void put64(Out* o, int64_t v) { put(o, (int32_t)(v & 0xffffffff)); put(o, (int32_t)(v >> 32)); }

enum { P_WIDTH, P_HEIGHT, P_METHOD, P_SEGMENTS, P_SNS, P_FILTER_STRENGTH, P_FILTER_SHARPNESS,
       P_FILTER_TYPE, P_PREPROCESSING, P_PARTITION_LIMIT, P_EMULATE_JPEG, P_PASS, P_RD_OPT,
       P_COUNT };

static void DumpMatrix(Out* o, const VP8Matrix* m) {
  int i;
  for (i = 0; i < 16; ++i) put(o, m->q[i]);
  for (i = 0; i < 16; ++i) put(o, m->iq[i]);
  for (i = 0; i < 16; ++i) put(o, (int32_t)m->bias[i]);
  for (i = 0; i < 16; ++i) put(o, (int32_t)m->zthresh[i]);
  for (i = 0; i < 16; ++i) put(o, m->sharpen[i]);
}

static void DumpDqm(Out* o, const VP8Encoder* enc) {
  int i;
  put(o, enc->base_quant);
  put(o, enc->dq_y1_dc); put(o, enc->dq_y2_dc); put(o, enc->dq_y2_ac);
  put(o, enc->dq_uv_dc); put(o, enc->dq_uv_ac);
  put(o, enc->filter_hdr.simple); put(o, enc->filter_hdr.level);
  put(o, enc->filter_hdr.sharpness); put(o, enc->filter_hdr.i4x4_lf_delta);
  put(o, enc->segment_hdr.num_segments); put(o, enc->segment_hdr.update_map);
  for (i = 0; i < NUM_MB_SEGMENTS; ++i) {
    const VP8SegmentInfo* const m = &enc->dqm[i];
    DumpMatrix(o, &m->y1); DumpMatrix(o, &m->y2); DumpMatrix(o, &m->uv);
    put(o, m->alpha); put(o, m->beta); put(o, m->quant); put(o, m->fstrength);
    put(o, m->max_edge); put(o, m->min_disto);
    put(o, m->lambda_i16); put(o, m->lambda_i4); put(o, m->lambda_uv);
    put(o, m->lambda_mode); put(o, m->tlambda);
    put(o, m->lambda_trellis_i16); put(o, m->lambda_trellis_i4); put(o, m->lambda_trellis_uv);
    put64(o, m->i4_penalty);
  }
}

static void DumpMBInfos(Out* o, const VP8Encoder* enc) {
  int i;
  for (i = 0; i < enc->mb_w * enc->mb_h; ++i) {
    const VP8MBInfo* const mb = &enc->mb_info[i];
    put(o, mb->type); put(o, mb->uv_mode); put(o, mb->skip); put(o, mb->segment); put(o, mb->alpha);
  }
}

// Same as frame_enc.c RecordResiduals.
static void RecordResiduals(VP8EncIterator* const it, const VP8ModeScore* const rd) {
  int x, y, ch;
  VP8Residual res;
  VP8Encoder* const enc = it->enc;

  VP8IteratorNzToBytes(it);
  if (it->mb->type == 1) {
    VP8InitResidual(0, 1, enc, &res);
    VP8SetResidualCoeffs(rd->y_dc_levels, &res);
    it->top_nz[8] = it->left_nz[8] = VP8RecordCoeffs(it->top_nz[8] + it->left_nz[8], &res);
    VP8InitResidual(1, 0, enc, &res);
  } else {
    VP8InitResidual(0, 3, enc, &res);
  }
  for (y = 0; y < 4; ++y) {
    for (x = 0; x < 4; ++x) {
      const int ctx = it->top_nz[x] + it->left_nz[y];
      VP8SetResidualCoeffs(rd->y_ac_levels + (x + y * 4) * 16, &res);
      it->top_nz[x] = it->left_nz[y] = VP8RecordCoeffs(ctx, &res);
    }
  }
  VP8InitResidual(0, 2, enc, &res);
  for (ch = 0; ch <= 2; ch += 2) {
    for (y = 0; y < 2; ++y) {
      for (x = 0; x < 2; ++x) {
        const int ctx = it->top_nz[4 + ch + x] + it->left_nz[4 + ch + y];
        VP8SetResidualCoeffs(rd->uv_levels + (ch * 2 + x + y * 2) * 16, &res);
        it->top_nz[4 + ch + x] = it->left_nz[4 + ch + y] = VP8RecordCoeffs(ctx, &res);
      }
    }
  }
  VP8IteratorBytesToNz(it);
}

// Runs: InitVP8Encoder-like setup, VP8EncAnalyze, VP8SetSegmentParams, one OneStatPass-like loop.
// Returns the number of int32 produced (may exceed `cap`: then the dump is truncated).
size_t shim_vp8core_run(const int32_t* P, float quality, const uint8_t* y, int y_stride,
                        const uint8_t* u, const uint8_t* v, int uv_stride,
                        int32_t* out_buf, size_t cap) {
  Out o = {out_buf, 0, cap};
  WebPConfig config;
  WebPPicture pic;
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  const int mb_w = (P[P_WIDTH] + 15) >> 4, mb_h = (P[P_HEIGHT] + 15) >> 4;
  const int preds_w = 4 * mb_w + 1, preds_h = 4 * mb_h + 1;
  uint8_t* const preds_mem = (uint8_t*)calloc(preds_w * preds_h, 1);
  uint32_t* const nz_mem = (uint32_t*)calloc(mb_w + 1, sizeof(uint32_t));
  VP8EncIterator it;
  int i, n, ok;
  int rd_opt = P[P_RD_OPT];

  WebPConfigInit(&config);
  config.quality = quality;
  config.method = P[P_METHOD];
  config.segments = P[P_SEGMENTS];
  config.sns_strength = P[P_SNS];
  config.filter_strength = P[P_FILTER_STRENGTH];
  config.filter_sharpness = P[P_FILTER_SHARPNESS];
  config.filter_type = P[P_FILTER_TYPE];
  config.preprocessing = P[P_PREPROCESSING];
  config.partition_limit = P[P_PARTITION_LIMIT];
  config.emulate_jpeg_size = P[P_EMULATE_JPEG];
  config.pass = P[P_PASS];

  WebPPictureInit(&pic);
  pic.width = P[P_WIDTH];
  pic.height = P[P_HEIGHT];
  pic.use_argb = 0;
  pic.y = (uint8_t*)y; pic.u = (uint8_t*)u; pic.v = (uint8_t*)v;
  pic.y_stride = y_stride; pic.uv_stride = uv_stride;

  enc->config = &config;
  enc->pic = &pic;
  enc->mb_w = mb_w; enc->mb_h = mb_h; enc->preds_w = preds_w;
  enc->num_parts = 1;
  enc->mb_info = (VP8MBInfo*)calloc(mb_w * mb_h, sizeof(VP8MBInfo));
  enc->preds = preds_mem + 1 + preds_w;
  enc->nz = nz_mem + 1;
  enc->y_top = (uint8_t*)calloc(2 * mb_w * 16, 1);
  enc->uv_top = enc->y_top + mb_w * 16;
  if (config.quality <= ERROR_DIFFUSION_QUALITY || config.pass > 1) {
    enc->top_derr = (DError*)calloc(mb_w, sizeof(*enc->top_derr));
  }
  // MapConfigToTools
  {
    const int method = config.method;
    const int limit = 100 - config.partition_limit;
    enc->method = method;
    enc->rd_opt_level = (method >= 6) ? RD_OPT_TRELLIS_ALL : (method >= 5) ? RD_OPT_TRELLIS
                        : (method >= 3) ? RD_OPT_BASIC : RD_OPT_NONE;
    enc->max_i4_header_bits = 256 * 16 * 16 * (limit * limit) / (100 * 100);
    enc->mb_header_limit = (score_t)256 * 510 * 8 * 1024 / (enc->mb_w * enc->mb_h);
  }
  VP8EncDspInit();
  VP8DefaultProbas(enc);
  enc->segment_hdr.num_segments = config.segments;
  enc->segment_hdr.update_map = (config.segments > 1);
  enc->filter_hdr.simple = 1;
  {  // ResetBoundaryPredictions
    uint8_t* const top = enc->preds - enc->preds_w;
    uint8_t* const left = enc->preds - 1;
    for (i = -1; i < 4 * enc->mb_w; ++i) top[i] = B_DC_PRED;
    for (i = 0; i < 4 * enc->mb_h; ++i) left[i * enc->preds_w] = B_DC_PRED;
    enc->nz[-1] = 0;
  }
  VP8EncDspCostInit();

  // ---- Analysis
  ok = VP8EncAnalyze(enc);
  put(&o, ok); put(&o, enc->alpha); put(&o, enc->uv_alpha);
  DumpDqm(&o, enc);
  DumpMBInfos(&o, enc);
  for (i = 0; i < preds_w * preds_h; ++i) put(&o, preds_mem[i]);

  // ---- Segment params
  {
    float q = quality;
    if (q < 0.f) q = 0.f;
    if (q > 100.f) q = 100.f;
    VP8SetSegmentParams(enc, q);
  }
  VP8CalculateLevelCosts(&enc->proba);
  enc->proba.nb_skip = 0;
  DumpDqm(&o, enc);
  DumpMBInfos(&o, enc);
  for (n = 0; n < NUM_TYPES; ++n) for (i = 0; i < NUM_BANDS; ++i) {
    int c, k;
    for (c = 0; c < NUM_CTX; ++c) for (k = 0; k <= MAX_VARIABLE_LEVEL; ++k) {
      put(&o, enc->proba.level_cost[n][i][c][k]);
    }
  }

  // ---- One stat-pass-like loop
  VP8IteratorInit(enc, &it);
  do {
    VP8ModeScore info;
    int x, yy, k;
    memset(&info, 0, sizeof(info));
    VP8IteratorImport(&it, NULL);
    ok = VP8Decimate(&it, &info, (VP8RDLevel)rd_opt);
    put(&o, ok);
    put64(&o, info.D); put64(&o, info.SD); put64(&o, info.H); put64(&o, info.R); put64(&o, info.score);
    put(&o, (int32_t)info.nz); put(&o, info.mode_i16); put(&o, info.mode_uv);
    // modes_i4 is only meaningful for i4x4 macroblocks (C copies uninitialised stack for i16 ones).
    for (k = 0; k < 16; ++k) put(&o, it.mb->type == 0 ? info.modes_i4[k] : 0);
    for (k = 0; k < 16; ++k) put(&o, info.y_dc_levels[k]);
    for (k = 0; k < 256; ++k) put(&o, info.y_ac_levels[k]);
    for (k = 0; k < 128; ++k) put(&o, info.uv_levels[k]);
    if (it.top_derr != NULL) for (k = 0; k < 6; ++k) put(&o, info.derr[k / 3][k % 3]);
    put(&o, it.mb->type); put(&o, it.mb->uv_mode); put(&o, it.mb->skip); put(&o, it.mb->segment);
    put(&o, it.mb->alpha);
    for (yy = 0; yy < 4; ++yy) for (x = 0; x < 4; ++x) put(&o, it.preds[yy * enc->preds_w + x]);
    for (yy = 0; yy < 16; ++yy) for (x = 0; x < 16; ++x) put(&o, it.yuv_out[Y_OFF_ENC + yy * BPS + x]);
    for (yy = 0; yy < 8; ++yy) for (x = 0; x < 8; ++x) put(&o, it.yuv_out[U_OFF_ENC + yy * BPS + x]);
    for (yy = 0; yy < 8; ++yy) for (x = 0; x < 8; ++x) put(&o, it.yuv_out[V_OFF_ENC + yy * BPS + x]);
    if (ok) ++enc->proba.nb_skip;
    RecordResiduals(&it, &info);
    put(&o, (int32_t)*it.nz);
    for (k = 0; k < 9; ++k) put(&o, it.top_nz[k]);
    for (k = 0; k < 9; ++k) put(&o, it.left_nz[k]);
    if (it.top_derr != NULL) {
      for (k = 0; k < 4; ++k) put(&o, it.left_derr[k / 2][k % 2]);
      for (k = 0; k < 4; ++k) put(&o, it.top_derr[it.x][k / 2][k % 2]);
    }
    VP8IteratorSaveBoundary(&it);
    for (k = 0; k < 17; ++k) put(&o, it.y_left[k - 1]);
    for (k = 0; k < 9; ++k) put(&o, it.u_left[k - 1]);
    for (k = 0; k < 9; ++k) put(&o, it.v_left[k - 1]);
  } while (VP8IteratorNext(&it));

  // ---- final state
  for (n = 0; n < NUM_TYPES; ++n) for (i = 0; i < NUM_BANDS; ++i) {
    int c, k;
    for (c = 0; c < NUM_CTX; ++c) for (k = 0; k < NUM_PROBAS; ++k) put(&o, (int32_t)enc->proba.stats[n][i][c][k]);
  }
  put(&o, enc->proba.nb_skip);
  for (i = 0; i < NUM_MB_SEGMENTS; ++i) put(&o, enc->dqm[i].max_edge);
  for (i = 0; i < mb_w * 16 * 2; ++i) put(&o, enc->y_top[i]);

  free(enc->mb_info); free(preds_mem); free(nz_mem); free(enc->y_top); free(enc->top_derr); free(enc);
  return o.n;
}
