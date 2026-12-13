// Flat shims over the original libwebp VP8 lossy decoder (vp8_dec.c, frame_dec.c, tree_dec.c, quant_dec.c),
// used by webp-difftest (dec_vp8_* tests).
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>

#include "src/dec/vp8i_dec.h"
#include "src/dec/webpi_dec.h"
#include "src/webp/decode.h"

// ---- full decode into YUV planes through the real io hooks ----

typedef struct {
  uint8_t *y, *u, *v;
  int crop_left, crop_top, crop_right, crop_bottom;  // crop_right == 0: no cropping
  int bypass_filtering;
  int abort_after_rows;  // > 0: put() returns 0 after this many calls
  int calls;
  int last_mb_y_end;  // for monotonicity check
  int put_log[3 * 64];
  int nput;
} ShimCtx;

static int shim_setup(VP8Io* io) {
  ShimCtx* c = (ShimCtx*)io->opaque;
  io->bypass_filtering = c->bypass_filtering;
  if (c->crop_right > 0) {
    io->use_cropping = 1;
    io->crop_left = c->crop_left;
    io->crop_top = c->crop_top;
    io->crop_right = c->crop_right;
    io->crop_bottom = c->crop_bottom;
  }
  return 1;
}

static int shim_put(const VP8Io* io) {
  ShimCtx* c = (ShimCtx*)io->opaque;
  const int w = io->crop_right - io->crop_left;
  const int uvw = (w + 1) >> 1;
  const int uv_row0 = io->mb_y >> 1;
  int j;
  c->calls++;
  if (c->nput < 64) {
    c->put_log[3 * c->nput + 0] = io->mb_y;
    c->put_log[3 * c->nput + 1] = io->mb_w;
    c->put_log[3 * c->nput + 2] = io->mb_h;
    c->nput++;
  }
  for (j = 0; j < io->mb_h; ++j) {
    memcpy(c->y + (size_t)(io->mb_y + j) * w, io->y + (size_t)j * io->y_stride, w);
  }
  for (j = 0; j < (io->mb_h + 1) >> 1; ++j) {
    memcpy(c->u + (size_t)(uv_row0 + j) * uvw, io->u + (size_t)j * io->uv_stride, uvw);
    memcpy(c->v + (size_t)(uv_row0 + j) * uvw, io->v + (size_t)j * io->uv_stride, uvw);
  }
  if (c->abort_after_rows > 0 && c->calls >= c->abort_after_rows) return 0;
  return 1;
}

static void shim_teardown(const VP8Io* io) { (void)io; }

// out_info: [status, width, height, nput, put_log...(3 each)]. Planes must be sized for the (cropped)
// output: y = cw*ch, u/v = ((cw+1)/2)*((ch+1)/2). Returns the VP8 status code.
int shim_vp8dec_decode_yuv(const uint8_t* data, size_t size, int bypass_filtering,
                           int dithering_strength, int crop_left, int crop_top, int crop_right,
                           int crop_bottom, int abort_after_rows, uint8_t* y, uint8_t* u, uint8_t* v,
                           int32_t* out_info) {
  VP8Decoder* dec = VP8New();
  VP8Io io;
  ShimCtx ctx;
  WebPDecoderOptions opts;
  int ok;
  int status;
  memset(&ctx, 0, sizeof(ctx));
  memset(&opts, 0, sizeof(opts));
  opts.dithering_strength = dithering_strength;
  ctx.y = y; ctx.u = u; ctx.v = v;
  ctx.crop_left = crop_left; ctx.crop_top = crop_top;
  ctx.crop_right = crop_right; ctx.crop_bottom = crop_bottom;
  ctx.bypass_filtering = bypass_filtering;
  ctx.abort_after_rows = abort_after_rows;
  VP8InitIo(&io);
  io.data = data;
  io.data_size = size;
  io.opaque = &ctx;
  io.setup = shim_setup;
  io.put = shim_put;
  io.teardown = shim_teardown;
  if (!VP8GetHeaders(dec, &io)) {
    status = (int)VP8Status(dec);
    out_info[0] = status; out_info[1] = 0; out_info[2] = 0; out_info[3] = 0;
    VP8Delete(dec);
    return status;
  }
  // (no alpha) dithering options, as WebPDecode's DecodeInto does before VP8Decode()
  VP8InitDithering(&opts, dec);
  ok = VP8Decode(dec, &io);
  status = (int)VP8Status(dec);
  (void)ok;
  out_info[0] = status;
  out_info[1] = io.width;
  out_info[2] = io.height;
  out_info[3] = ctx.nput;
  memcpy(out_info + 4, ctx.put_log, sizeof(int) * 3 * ctx.nput);
  VP8Delete(dec);
  return status;
}

// ---- header parsing ----
// out layout (int32): see Rust side.
int shim_vp8dec_get_info(const uint8_t* data, size_t size, size_t chunk_size, int32_t* out) {
  int w = 0, h = 0;
  const int ok = VP8GetInfo(data, size, chunk_size, &w, &h);
  out[0] = w; out[1] = h;
  return ok;
}

static int dump_headers(VP8Decoder* dec, const VP8Io* io, int32_t* out) {
  int k = 0, s, t, b, c, p;
  out[k++] = (int)dec->status;
  out[k++] = dec->ready;
  out[k++] = dec->frm_hdr.key_frame; out[k++] = dec->frm_hdr.profile; out[k++] = dec->frm_hdr.show;
  out[k++] = (int)dec->frm_hdr.partition_length;
  out[k++] = dec->pic_hdr.width; out[k++] = dec->pic_hdr.height;
  out[k++] = dec->pic_hdr.xscale; out[k++] = dec->pic_hdr.yscale;
  out[k++] = dec->pic_hdr.colorspace; out[k++] = dec->pic_hdr.clamp_type;
  out[k++] = dec->mb_w; out[k++] = dec->mb_h;
  out[k++] = dec->segment_hdr.use_segment; out[k++] = dec->segment_hdr.update_map;
  out[k++] = dec->segment_hdr.absolute_delta;
  for (s = 0; s < NUM_MB_SEGMENTS; ++s) out[k++] = dec->segment_hdr.quantizer[s];
  for (s = 0; s < NUM_MB_SEGMENTS; ++s) out[k++] = dec->segment_hdr.filter_strength[s];
  out[k++] = dec->filter_hdr.simple; out[k++] = dec->filter_hdr.level;
  out[k++] = dec->filter_hdr.sharpness; out[k++] = dec->filter_hdr.use_lf_delta;
  for (s = 0; s < 4; ++s) out[k++] = dec->filter_hdr.ref_lf_delta[s];
  for (s = 0; s < 4; ++s) out[k++] = dec->filter_hdr.mode_lf_delta[s];
  out[k++] = dec->filter_type;
  out[k++] = (int)dec->num_parts_minus_one;
  for (s = 0; s < NUM_MB_SEGMENTS; ++s) {
    out[k++] = dec->dqm[s].y1_mat[0]; out[k++] = dec->dqm[s].y1_mat[1];
    out[k++] = dec->dqm[s].y2_mat[0]; out[k++] = dec->dqm[s].y2_mat[1];
    out[k++] = dec->dqm[s].uv_mat[0]; out[k++] = dec->dqm[s].uv_mat[1];
    out[k++] = dec->dqm[s].uv_quant; out[k++] = dec->dqm[s].dither;
  }
  for (s = 0; s < MB_FEATURE_TREE_PROBS; ++s) out[k++] = dec->proba.segments[s];
  out[k++] = dec->use_skip_proba; out[k++] = dec->skip_p;
  for (t = 0; t < NUM_TYPES; ++t)
    for (b = 0; b < NUM_BANDS; ++b)
      for (c = 0; c < NUM_CTX; ++c)
        for (p = 0; p < NUM_PROBAS; ++p) out[k++] = dec->proba.bands[t][b].probas[c][p];
  out[k++] = io->width; out[k++] = io->height; out[k++] = io->use_cropping;
  out[k++] = io->crop_left; out[k++] = io->crop_right; out[k++] = io->crop_top;
  out[k++] = io->crop_bottom; out[k++] = io->use_scaling;
  out[k++] = io->scaled_width; out[k++] = io->scaled_height; out[k++] = io->mb_w; out[k++] = io->mb_h;
  return k;
}

// Returns VP8GetHeaders' return value; `out` (>= 2048 ints) gets the parsed fields, count in *n.
int shim_vp8dec_headers(const uint8_t* data, size_t size, int incremental, int32_t* out, int* n) {
  VP8Decoder* dec = VP8New();
  VP8Io io;
  int ok;
  VP8InitIo(&io);
  io.data = data;
  io.data_size = size;
  dec->incremental = incremental;
  ok = VP8GetHeaders(dec, &io);
  *n = dump_headers(dec, &io, out);
  VP8Delete(dec);
  return ok;
}

// ---- per-macroblock stage dump (mirrors ParseFrame, without the reconstruction) ----
// Each MB record: 11 + 16 + 384 ints, see Rust side. Returns the status; *nmb = number of records.
#define MB_REC 411
int shim_vp8dec_mb_dump(const uint8_t* data, size_t size, int bypass_filtering, int32_t* out, int max_mb,
                        int* nmb) {
  VP8Decoder* dec = VP8New();
  VP8Io io;
  ShimCtx ctx;
  int rows_ok = 1, n = 0;
  memset(&ctx, 0, sizeof(ctx));
  ctx.bypass_filtering = bypass_filtering;
  VP8InitIo(&io);
  io.data = data; io.data_size = size; io.opaque = &ctx; io.setup = shim_setup;
  *nmb = 0;
  if (!VP8GetHeaders(dec, &io)) { int st = dec->status; VP8Delete(dec); return st; }
  if (VP8EnterCritical(dec, &io) != VP8_STATUS_OK) { int st = dec->status; VP8Delete(dec); return st; }
  if (!VP8InitFrame(dec, &io)) { int st = dec->status; VP8Delete(dec); return st; }
  for (dec->mb_y = 0; dec->mb_y < dec->br_mb_y && rows_ok; ++dec->mb_y) {
    VP8BitReader* const token_br = &dec->parts[dec->mb_y & dec->num_parts_minus_one];
    if (!VP8ParseIntraModeRow(&dec->br, dec)) {
      VP8SetError(dec, VP8_STATUS_NOT_ENOUGH_DATA, "Premature end-of-partition0 encountered.");
      break;
    }
    for (; dec->mb_x < dec->mb_w; ++dec->mb_x) {
      if (!VP8DecodeMB(dec, token_br)) {
        VP8SetError(dec, VP8_STATUS_NOT_ENOUGH_DATA, "Premature end-of-file encountered.");
        rows_ok = 0;
        break;
      }
      if (n < max_mb) {
        const VP8MBData* b = dec->mb_data + dec->mb_x;
        int32_t* r = out + (size_t)n * MB_REC;
        int i;
        r[0] = b->segment; r[1] = dec->use_skip_proba ? b->skip : 0;  // skip is undefined without use_skip_proba
        r[2] = b->is_i4x4; r[3] = b->uvmode;
        r[4] = (int32_t)b->non_zero_y; r[5] = (int32_t)b->non_zero_uv; r[6] = b->dither;
        if (dec->filter_type > 0) {
          const VP8FInfo* f = dec->f_info + dec->mb_x;
          r[7] = f->f_limit; r[8] = f->f_ilevel; r[9] = f->f_inner; r[10] = f->hev_thresh;
        } else {
          r[7] = r[8] = r[9] = r[10] = 0;
        }
        // only imodes[0] is defined for i16 macroblocks (the rest is uninitialised memory in C)
        for (i = 0; i < 16; ++i) r[11 + i] = (b->is_i4x4 || i == 0) ? b->imodes[i] : 0;
        // coeffs of a block without any non-zero coefficient are stale (uninitialised in C): not compared
        for (i = 0; i < 384; ++i) r[27 + i] = (b->non_zero_y | b->non_zero_uv) ? b->coeffs[i] : 0;
        n++;
      }
    }
    if (!rows_ok) break;
    VP8InitScanline(dec);
    // (reconstruction and filtering are skipped: this stage only checks parsing)
  }
  *nmb = n;
  {
    int st = (int)dec->status;
    VP8Delete(dec);
    return st;
  }
}
