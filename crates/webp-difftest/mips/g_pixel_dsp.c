// Case handlers for the original libwebp pixel_dsp code (build variant DSP): alpha_processing_mips_dsp_r2.c,
// filters_mips_dsp_r2.c, rescaler_mips_dsp_r2.c, upsampling_mips_dsp_r2.c, yuv_mips_dsp_r2.c.
// See runner.h for the handler contract; the buffer/param layouts are mirrored by tests/mips_pixel.rs.
#include "runner.h"

#if defined(MIPS_VARIANT_DSP)

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/dsp/yuv.h"
#include "src/utils/rescaler_utils.h"
#include "src/webp/decode.h"

// ---------------------------------------------------------------------------------------------------------------
// Alpha processing.

// params: [width, height, alpha_stride, dst_stride]
// buf:    result (u32 LE, the function's return value) | alpha (alpha_stride * height + 4) | dst (dst_stride * height + 4)
static void h_dispatch_alpha(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int width = p[0], height = p[1], alpha_stride = p[2], dst_stride = p[3];
  const uint32_t alpha_len = (uint32_t)(alpha_stride * height + 4);
  int r;
  (void)np; (void)len;
  r = WebPDispatchAlpha(buf + 4, alpha_stride, width, height, buf + 4 + alpha_len, dst_stride);
  buf[0] = (uint8_t)r;
  buf[1] = (uint8_t)(r >> 8);
  buf[2] = (uint8_t)(r >> 16);
  buf[3] = (uint8_t)(r >> 24);
}

// params: [width, inverse]; buf: width u32 pixels (LE)
static void h_mult_argb_row(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  WebPMultARGBRow((uint32_t*)buf, p[0], p[1]);
}

// params: [len, step]; buf: out[len] u32 | interleaved source (len * step + 4 bytes); r/g/b = source + 0/1/2
static void h_pack_rgb(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int n = p[0], step = p[1];
  const uint8_t* const src = buf + 4u * (uint32_t)n;
  (void)np; (void)len;
  WebPPackRGB(src, src + 1, src + 2, n, step, (uint32_t*)buf);
}

// ---------------------------------------------------------------------------------------------------------------
// Filters (through WebPFilters[] / WebPUnfilters[]).

// params: [which, width, height, stride]; buf: in (stride * height) | out (stride * height)
static void h_filter(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int which = p[0], width = p[1], height = p[2], stride = p[3];
  const uint32_t n = (uint32_t)(stride * height);
  (void)np; (void)len;
  WebPFilters[which](buf, width, height, stride, buf + n);
}

// params: [which, width, has_prev, in_place]; buf: prev (width) | in (width) | out (width)
static void h_unfilter(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int which = p[0];
  const uint32_t w = (uint32_t)p[1];
  uint8_t* const in = buf + w;
  (void)np; (void)len;
  WebPUnfilters[which](p[2] ? buf : NULL, in, p[3] ? in : buf + 2 * w, (int)w);
}

// ---------------------------------------------------------------------------------------------------------------
// Rescaler (see g_pixel_mips32.c; here ExportRowExpand is the DSP R2 one, installed over the MIPS32 one).

// params: [dst_width, num_channels, y_accum, y_sub, fy_scale]; buf: frow[n] | irow[n] | dst bytes
static void h_export_expand(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  const uint32_t n = (uint32_t)(p[0] * p[1]);
  (void)np; (void)len;
  memset(&w, 0, sizeof(w));
  w.y_expand = 1;
  w.dst_width = p[0];
  w.num_channels = p[1];
  w.y_accum = p[2];
  w.y_sub = p[3];
  w.fy_scale = (uint32_t)p[4];
  w.dst_height = 1;
  w.frow = (rescaler_t*)buf;
  w.irow = (rescaler_t*)(buf + 4u * n);
  w.dst = buf + 8u * n;
  WebPRescalerExportRowExpand(&w);
}

// params: [src_width, src_height, dst_width, dst_height, num_channels, dst_stride, src_stride]
// buf:    src (src_stride * src_height + 8 bytes) | dst (dst_stride * dst_height + 8 bytes)
static void h_pipeline(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  WebPRescaler w;
  const int sw = p[0], sh = p[1], dw = p[2], dh = p[3], nch = p[4], dst_stride = p[5], src_stride = p[6];
  const uint32_t src_len = (uint32_t)(src_stride * sh + 8);
  uint8_t* const dst = buf + src_len;
  const uint64_t work_size = WebPRescalerWorkSize(sw, sh, dw, dh, nch);
  rescaler_t* const work = (rescaler_t*)malloc((size_t)work_size + 64);
  int y = 0, iters = 0;
  (void)np; (void)len;
  if (work == NULL) return;
  if (!WebPRescalerInit(&w, sw, sh, dst, dw, dh, dst_stride, nch, work)) {
    free(work);
    return;
  }
  while (!WebPRescalerOutputDone(&w) && iters++ < 100000) {
    const int n = WebPRescalerImport(&w, sh - y, buf + (uint32_t)(y * src_stride), src_stride);
    int e;
    y += n;
    e = WebPRescalerExport(&w);
    if (n == 0 && e == 0) break;
  }
  free(work);
}

// ---------------------------------------------------------------------------------------------------------------
// Point-sampling row converters, through WebPSamplers[mode].
// params: [mode, len]; buf: y[len] | u[(len+1)/2] | v[(len+1)/2] | dst bytes
static void h_sampler(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int mode = p[0], n = p[1], h = (n + 1) / 2;
  (void)np; (void)len;
  WebPSamplers[mode](buf, buf + n, buf + n + h, buf + n + 2 * h, n);
}

// ---------------------------------------------------------------------------------------------------------------
// Fancy upsamplers (WebPUpsamplers[mode]) and YUV444 converters (WebPYUV444Converters[mode]).

// params: [mode, len, has_bottom]
// buf:    top_y[len] | bottom_y[len] | top_u[h] | top_v[h] | cur_u[h] | cur_v[h] | top_dst[4 len + 8] | bottom_dst[4 len + 8]
//         (h = (len + 1) / 2)
static void h_upsample(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const uint32_t mode = (uint32_t)p[0], n = (uint32_t)p[1], h = (n + 1) / 2;
  uint8_t* const top_y = buf;
  uint8_t* const bottom_y = buf + n;
  uint8_t* const top_u = buf + 2 * n;
  uint8_t* const top_v = top_u + h;
  uint8_t* const cur_u = top_v + h;
  uint8_t* const cur_v = cur_u + h;
  uint8_t* const top_dst = cur_v + h;
  uint8_t* const bottom_dst = top_dst + 4 * n + 8;
  (void)np; (void)len;
  WebPUpsamplers[mode](top_y, p[2] ? bottom_y : NULL, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, (int)n);
}

// params: [mode, len]; buf: y[len] | u[len] | v[len] | dst[4 len + 8]
static void h_yuv444(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const uint32_t mode = (uint32_t)p[0], n = (uint32_t)p[1];
  (void)np; (void)len;
  WebPYUV444Converters[mode](buf, buf + n, buf + 2 * n, buf + 3 * n, (int)n);
}

void mips_reg_pixel_dsp(void) {
  mips_register("dsp/DispatchAlpha", h_dispatch_alpha);
  mips_register("dsp/MultARGBRow", h_mult_argb_row);
  mips_register("dsp/PackRGB", h_pack_rgb);
  mips_register("dsp/Filter", h_filter);
  mips_register("dsp/Unfilter", h_unfilter);
  mips_register("dsp/ExportRowExpand", h_export_expand);
  mips_register("dsp/RescalerPipeline", h_pipeline);
  mips_register("dsp/Sampler", h_sampler);
  mips_register("dsp/UpsampleLinePair", h_upsample);
  mips_register("dsp/Yuv444", h_yuv444);
}
#else
void mips_reg_pixel_dsp(void) {}
#endif
