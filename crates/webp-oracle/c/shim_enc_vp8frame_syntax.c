// Flat shims over the ORIGINAL libwebp syntax_enc.c (VP8EncWrite) and filter_enc.c.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include "src/enc/vp8i_enc.h"
#include "src/webp/encode.h"
#include "src/dsp/dsp.h"

typedef struct {
  uint8_t* buf;
  size_t size, cap;
  int calls, fail_at;
} TestWriter;

static int TestWrite(const uint8_t* data, size_t size, const WebPPicture* pic) {
  TestWriter* const w = (TestWriter*)pic->custom_ptr;
  ++w->calls;
  if (w->fail_at > 0 && w->calls == w->fail_at) return 0;
  if (w->size + size > w->cap) {
    w->cap = (w->size + size) * 2 + 64;
    w->buf = (uint8_t*)realloc(w->buf, w->cap);
  }
  memcpy(w->buf + w->size, data, size);
  w->size += size;
  return 1;
}

typedef struct {
  int calls, abort_at;
} TestHook;
static TestHook g_hook;
static int TestProgress(int percent, const WebPPicture* pic) {
  (void)percent; (void)pic;
  ++g_hook.calls;
  return !(g_hook.abort_at > 0 && g_hook.calls == g_hook.abort_at);
}

// P layout (all ints):
enum {
  P_MB_W, P_MB_H, P_NUM_PARTS, P_PROFILE, P_HAS_ALPHA, P_SIMPLE, P_LEVEL, P_SHARPNESS,
  P_I4X4_LF_DELTA, P_NUM_SEGMENTS, P_UPDATE_MAP, P_BASE_QUANT, P_DQ_Y1_DC, P_DQ_Y2_DC,
  P_DQ_Y2_AC, P_DQ_UV_DC, P_DQ_UV_AC, P_USE_SKIP, P_SKIP_PROBA, P_WITH_STATS, P_WIDTH,
  P_HEIGHT, P_PERCENT, P_ALPHA_SIZE, P_FAIL_AT, P_ABORT_AT, P_WITH_HOOK, P_COUNT
};

// part_ops: for each partition: count, then count pairs (bit, proba).
// mbinfo: 4 bytes per mb (type, uv_mode, skip, segment). preds: preds_w*preds_h bytes.
// out_info: [error_code, ret, coded_size, percent, header_bytes0, header_bytes1, alpha_data_size, out_size,
//            segment_size0..3]
int shim_vp8frame_enc_write(const int* P, const int* dqm_quant, const int* dqm_fstrength,
                            const uint8_t* segments, const uint8_t* coeffs, const uint8_t* mbinfo,
                            const uint8_t* preds, const int* part_ops, const uint8_t* alpha,
                            uint8_t* out, int out_cap, int* out_info) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  WebPPicture pic;
  WebPAuxStats stats;
  TestWriter w;
  const int mb_w = P[P_MB_W], mb_h = P[P_MB_H];
  const int preds_w = 4 * mb_w + 1, preds_h = 4 * mb_h + 1;
  uint8_t* preds_mem = (uint8_t*)calloc(preds_w * preds_h, 1);
  uint32_t* nz_mem = (uint32_t*)calloc(mb_w + 2, sizeof(uint32_t));
  int p, i, ret;
  const int* ops = part_ops;

  memset(&w, 0, sizeof(w));
  w.fail_at = P[P_FAIL_AT];
  memset(&stats, 0, sizeof(stats));
  WebPPictureInit(&pic);
  pic.width = P[P_WIDTH];
  pic.height = P[P_HEIGHT];
  pic.writer = TestWrite;
  pic.custom_ptr = &w;
  pic.stats = P[P_WITH_STATS] ? &stats : NULL;
  g_hook.calls = 0;
  g_hook.abort_at = P[P_ABORT_AT];
  pic.progress_hook = P[P_WITH_HOOK] ? TestProgress : NULL;

  enc->pic = &pic;
  enc->mb_w = mb_w;
  enc->mb_h = mb_h;
  enc->preds_w = preds_w;
  enc->num_parts = P[P_NUM_PARTS];
  enc->profile = P[P_PROFILE];
  enc->has_alpha = P[P_HAS_ALPHA];
  enc->alpha_data_size = P[P_ALPHA_SIZE];
  enc->alpha_data = (uint8_t*)alpha;
  enc->filter_hdr.simple = P[P_SIMPLE];
  enc->filter_hdr.level = P[P_LEVEL];
  enc->filter_hdr.sharpness = P[P_SHARPNESS];
  enc->filter_hdr.i4x4_lf_delta = P[P_I4X4_LF_DELTA];
  enc->segment_hdr.num_segments = P[P_NUM_SEGMENTS];
  enc->segment_hdr.update_map = P[P_UPDATE_MAP];
  enc->base_quant = P[P_BASE_QUANT];
  enc->dq_y1_dc = P[P_DQ_Y1_DC];
  enc->dq_y2_dc = P[P_DQ_Y2_DC];
  enc->dq_y2_ac = P[P_DQ_Y2_AC];
  enc->dq_uv_dc = P[P_DQ_UV_DC];
  enc->dq_uv_ac = P[P_DQ_UV_AC];
  enc->proba.use_skip_proba = P[P_USE_SKIP];
  enc->proba.skip_proba = P[P_SKIP_PROBA];
  enc->percent = P[P_PERCENT];
  for (i = 0; i < 4; ++i) {
    enc->dqm[i].quant = dqm_quant[i];
    enc->dqm[i].fstrength = dqm_fstrength[i];
  }
  memcpy(enc->proba.segments, segments, 3);
  memcpy(enc->proba.coeffs, coeffs, sizeof(enc->proba.coeffs));
  enc->mb_info = (VP8MBInfo*)calloc(mb_w * mb_h, sizeof(VP8MBInfo));
  for (i = 0; i < mb_w * mb_h; ++i) {
    enc->mb_info[i].type = mbinfo[4 * i + 0];
    enc->mb_info[i].uv_mode = mbinfo[4 * i + 1];
    enc->mb_info[i].skip = mbinfo[4 * i + 2];
    enc->mb_info[i].segment = mbinfo[4 * i + 3];
  }
  memcpy(preds_mem, preds, preds_w * preds_h);
  enc->preds = preds_mem + 1 + preds_w;
  enc->nz = nz_mem + 1;
  enc->y_top = (uint8_t*)calloc(2 * mb_w * 16 + 64, 1);
  enc->uv_top = enc->y_top + mb_w * 16;
  for (p = 0; p < enc->num_parts; ++p) {
    const int cnt = *ops++;
    VP8BitWriterInit(&enc->parts[p], 0);
    for (i = 0; i < cnt; ++i) {
      VP8PutBit(&enc->parts[p], ops[0], ops[1]);
      ops += 2;
    }
    VP8BitWriterFinish(&enc->parts[p]);
  }

  ret = VP8EncWrite(enc);
  out_info[0] = (int)pic.error_code;
  out_info[1] = ret;
  out_info[2] = enc->coded_size;
  out_info[3] = enc->percent;
  out_info[4] = stats.header_bytes[0];
  out_info[5] = stats.header_bytes[1];
  out_info[6] = stats.alpha_data_size;
  out_info[7] = (int)w.size;
  if (w.size <= (size_t)out_cap) memcpy(out, w.buf, w.size);
  VP8EncFreeBitWriters(enc);
  free(w.buf);
  free(enc->mb_info);
  free(preds_mem);
  free(nz_mem);
  free(enc->y_top);
  free(enc);
  return ret;
}

int shim_vp8frame_filter_strength_from_delta(int sharpness, int delta) {
  return VP8FilterStrengthFromDelta(sharpness, delta);
}

// Filter stats: one macroblock sequence. P: [simple, sharpness, filter_strength, with_autofilter, n_mbs]
// per-mb input: segment, type, skip (3 ints) + yuv_in/yuv_out (2*512 bytes).
// dqm_*: per segment quant, fstrength, max_edge, y2q1. Outputs: lf_stats[4*64] doubles, fstrength[4],
// filter level, and the last yuv_out2 (512 bytes).
void shim_vp8frame_filter_stats(const int* P, const int* dqm, const int* mbs, const uint8_t* yuvs,
                                double* lf_out, int* fstrength_out, int* level_out,
                                uint8_t* yuv_out2_out) {
  VP8Encoder* const enc = (VP8Encoder*)calloc(1, sizeof(*enc));
  WebPConfig cfg;
  VP8EncIterator* it = (VP8EncIterator*)calloc(1, sizeof(*it));
  VP8MBInfo mb;
  LFStats* lf = (LFStats*)calloc(1, sizeof(LFStats));
  uint8_t* mem = (uint8_t*)calloc(3 * YUV_SIZE_ENC, 1);
  int i, s;
  VP8DspInit();
  VP8EncDspInit();
  memset(&cfg, 0, sizeof(cfg));
  cfg.filter_sharpness = P[1];
  cfg.filter_strength = P[2];
  enc->config = &cfg;
  enc->filter_hdr.simple = P[0];
  enc->filter_hdr.sharpness = P[1];
  for (s = 0; s < 4; ++s) {
    enc->dqm[s].quant = dqm[4 * s + 0];
    enc->dqm[s].fstrength = dqm[4 * s + 1];
    enc->dqm[s].max_edge = dqm[4 * s + 2];
    enc->dqm[s].y2.q[1] = dqm[4 * s + 3];
  }
  it->enc = enc;
  it->mb = &mb;
  it->yuv_in = mem;
  it->yuv_out = mem + YUV_SIZE_ENC;
  it->yuv_out2 = mem + 2 * YUV_SIZE_ENC;
  it->lf_stats = P[3] ? lf : NULL;
  VP8InitFilter(it);
  for (i = 0; i < P[4]; ++i) {
    memset(&mb, 0, sizeof(mb));
    mb.segment = mbs[3 * i + 0];
    mb.type = mbs[3 * i + 1];
    mb.skip = mbs[3 * i + 2];
    memcpy(it->yuv_in, yuvs + 2 * YUV_SIZE_ENC * i, YUV_SIZE_ENC);
    memcpy(it->yuv_out, yuvs + 2 * YUV_SIZE_ENC * i + YUV_SIZE_ENC, YUV_SIZE_ENC);
    VP8StoreFilterStats(it);
  }
  VP8AdjustFilterStrength(it);
  if (P[3]) memcpy(lf_out, lf, sizeof(LFStats));
  for (s = 0; s < 4; ++s) fstrength_out[s] = enc->dqm[s].fstrength;
  *level_out = enc->filter_hdr.level;
  memcpy(yuv_out2_out, it->yuv_out2, YUV_SIZE_ENC);
  free(enc);
  free(it);
  free(lf);
  free(mem);
}
