// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (rescaler.c,
// rescaler_utils.c). A handle owns the WebPRescaler, its work buffer and its destination buffer.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/utils/rescaler_utils.h"

typedef struct {
  WebPRescaler r;
  void* work;
  uint8_t* dst;
  size_t dst_size;
  uint8_t* dst_base;
} ShimRescaler;

// Returns NULL if WebPRescalerInit fails. The destination buffer has dst_stride * dst_height bytes.
ShimRescaler* shim_rescaler_new(int src_width, int src_height, int dst_width, int dst_height,
                                int dst_stride, int num_channels) {
  ShimRescaler* h = (ShimRescaler*)calloc(1, sizeof(*h));
  uint64_t work_size =
      WebPRescalerWorkSize(src_width, src_height, dst_width, dst_height, num_channels);
  h->work = calloc((size_t)(work_size / 8 + 2), 8);
  h->dst_size = (size_t)dst_stride * (size_t)dst_height + 64;
  h->dst = (uint8_t*)calloc(h->dst_size, 1);
  h->dst_base = h->dst;
  if (!WebPRescalerInit(&h->r, src_width, src_height, h->dst, dst_width, dst_height,
                        dst_stride, num_channels, (rescaler_t*)h->work)) {
    free(h->work); free(h->dst); free(h);
    return NULL;
  }
  return h;
}
void shim_rescaler_free(ShimRescaler* h) { free(h->work); free(h->dst); free(h); }

int shim_rescaler_import(ShimRescaler* h, int num_lines, const uint8_t* src, int src_stride) {
  return WebPRescalerImport(&h->r, num_lines, src, src_stride);
}
int shim_rescaler_export(ShimRescaler* h) { return WebPRescalerExport(&h->r); }
int shim_rescaler_needed_lines(ShimRescaler* h, int max_lines) {
  return WebPRescaleNeededLines(&h->r, max_lines);
}
void shim_rescaler_import_row(ShimRescaler* h, const uint8_t* src) {
  WebPRescalerImportRow(&h->r, src);
}
void shim_rescaler_export_row(ShimRescaler* h) { WebPRescalerExportRow(&h->r); }

// 20 int64 values.
void shim_rescaler_state(ShimRescaler* h, int64_t* o) {
  const WebPRescaler* r = &h->r;
  o[0] = r->x_expand; o[1] = r->y_expand; o[2] = r->use_64bit; o[3] = r->num_channels;
  o[4] = r->fx_scale; o[5] = r->fy_scale; o[6] = r->fxy_scale; o[7] = r->y_accum;
  o[8] = r->y_add; o[9] = r->y_sub; o[10] = r->x_add; o[11] = r->x_sub;
  o[12] = r->src_width; o[13] = r->src_height; o[14] = r->dst_width; o[15] = r->dst_height;
  o[16] = r->src_y; o[17] = r->dst_y; o[18] = (int64_t)(r->dst - h->dst_base);
  o[19] = r->dst_stride;
}
// Copies the work rows out (irow/irow64 may be absent: then left untouched).
void shim_rescaler_get_rows(ShimRescaler* h, uint32_t* irow, uint32_t* frow, uint64_t* irow64) {
  size_t n = (size_t)h->r.num_channels * h->r.dst_width;
  if (h->r.irow != NULL) memcpy(irow, h->r.irow, n * sizeof(uint32_t));
  memcpy(frow, h->r.frow, n * sizeof(uint32_t));
  if (h->r.irow64 != NULL) memcpy(irow64, h->r.irow64, n * sizeof(uint64_t));
}
void shim_rescaler_set_rows(ShimRescaler* h, const uint32_t* irow, const uint32_t* frow,
                            const uint64_t* irow64) {
  size_t n = (size_t)h->r.num_channels * h->r.dst_width;
  if (h->r.irow != NULL) memcpy(h->r.irow, irow, n * sizeof(uint32_t));
  memcpy(h->r.frow, frow, n * sizeof(uint32_t));
  if (h->r.irow64 != NULL) memcpy(h->r.irow64, irow64, n * sizeof(uint64_t));
}
void shim_rescaler_set_counters(ShimRescaler* h, int y_accum, int src_y, int dst_y) {
  h->r.y_accum = y_accum; h->r.src_y = src_y; h->r.dst_y = dst_y;
}
size_t shim_rescaler_dst_size(ShimRescaler* h) { return h->dst_size; }
void shim_rescaler_get_dst(ShimRescaler* h, uint8_t* out) { memcpy(out, h->dst_base, h->dst_size); }
