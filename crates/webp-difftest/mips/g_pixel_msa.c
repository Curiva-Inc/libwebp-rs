// Case handlers for the original libwebp pixel_msa code (build variant MSA): upsampling_msa.c, rescaler_msa.c and
// filters_msa.c. See runner.h for the handler contract; the buffer/param layouts are mirrored by tests/mips_msa_pixel.rs.
// All handlers call through the libwebp dispatch pointers (WebPUpsamplers[], WebPRescalerExportRowExpand, WebPFilters[]),
// which after mips_init_libwebp() point at the MSA code (see the "msa/pointers_pixel" handler).
#include "runner.h"

#if defined(MIPS_VARIANT_MSA)

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/utils/rescaler_utils.h"
#include "src/webp/decode.h"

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
// The whole WebPRescaler pipeline of the original (ImportRow* from MIPS32, ExportRowExpand from MSA, ExportRowShrink
// scalar).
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

// params: [which, width, height, stride]; buf: in (stride * height) | out (stride * height)
// which: 1 horizontal, 2 vertical, 3 gradient (WEBP_FILTER_TYPE)
static void h_filter(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  const int which = p[0], width = p[1], height = p[2], stride = p[3];
  const uint32_t n = (uint32_t)(stride * height);
  (void)np; (void)len;
  WebPFilters[which](buf, width, height, stride, buf + n);
}

// Reports where the pixel dispatch pointers point (u32 addresses; the Rust test maps them to symbol names with nm).
// Order: WebPUpsamplers[0..11], WebPRescalerExportRowExpand, WebPRescalerExportRowShrink, WebPRescalerImportRowExpand,
// WebPRescalerImportRowShrink, WebPFilters[1..3], WebPUnfilters[1..3], WebPYUV444Converters[0..11], WebPSamplers[0..11].
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  uint32_t* v = (uint32_t*)buf;
  int k = 0, i;
  (void)p; (void)np; (void)len;
  for (i = 0; i < 11; ++i) v[k++] = (uint32_t)(uintptr_t)WebPUpsamplers[i];
  v[k++] = (uint32_t)(uintptr_t)WebPRescalerExportRowExpand;
  v[k++] = (uint32_t)(uintptr_t)WebPRescalerExportRowShrink;
  v[k++] = (uint32_t)(uintptr_t)WebPRescalerImportRowExpand;
  v[k++] = (uint32_t)(uintptr_t)WebPRescalerImportRowShrink;
  for (i = 1; i <= 3; ++i) v[k++] = (uint32_t)(uintptr_t)WebPFilters[i];
  for (i = 1; i <= 3; ++i) v[k++] = (uint32_t)(uintptr_t)WebPUnfilters[i];
  for (i = 0; i < 11; ++i) v[k++] = (uint32_t)(uintptr_t)WebPYUV444Converters[i];
  for (i = 0; i < 11; ++i) v[k++] = (uint32_t)(uintptr_t)WebPSamplers[i];
}

void mips_reg_pixel_msa(void) {
  mips_register("msa/UpsampleLinePair", h_upsample);
  mips_register("msa/ExportRowExpand", h_export_expand);
  mips_register("msa/RescalerPipeline", h_pipeline);
  mips_register("msa/Filter", h_filter);
  mips_register("msa/pointers_pixel", h_pointers);
}
#else
void mips_reg_pixel_msa(void) {}
#endif
