// Flat shim over WebPINewYUV / WebPINewYUVA with caller-supplied planes (src/dec/idec_dec.c).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/decode.h"

// with_alpha: 0 WebPINewYUV, 1 WebPINewYUVA with `a`. Planes y/u/v/a are caller-owned (sizes/strides as given).
// Per chunk i: statuses[i], last_ys[i] (-1: no output). Returns the last status, or -1 when the decoder could not
// be created (invalid plane parameters).
int shim_dec_idec_yuv_ext(const uint8_t* d, size_t n, const int32_t* chunks, int nchunks, int use_append,
                          int with_alpha, uint8_t* y, int32_t y_size, int32_t y_stride, uint8_t* u,
                          int32_t u_size, int32_t u_stride, uint8_t* v, int32_t v_size, int32_t v_stride,
                          uint8_t* a, int32_t a_size, int32_t a_stride, int32_t* statuses, int32_t* last_ys) {
  WebPIDecoder* idec;
  size_t pos = 0;
  int st = (int)VP8_STATUS_SUSPENDED, i;
  if (with_alpha) {
    idec = WebPINewYUVA(y, (size_t)y_size, y_stride, u, (size_t)u_size, u_stride, v, (size_t)v_size, v_stride, a,
                        (size_t)a_size, a_stride);
  } else {
    idec = WebPINewYUV(y, (size_t)y_size, y_stride, u, (size_t)u_size, u_stride, v, (size_t)v_size, v_stride);
  }
  if (idec == NULL) return -1;
  for (i = 0; i < nchunks; ++i) {
    size_t cs = (size_t)chunks[i];
    int last_y = 0, w = 0, h = 0, s = 0, us = 0, as = 0;
    uint8_t *pu, *pv, *pa;
    if (pos + cs > n) cs = n - pos;
    if (use_append) {
      st = (int)WebPIAppend(idec, d + pos, cs);
      pos += cs;
    } else {
      pos += cs;
      st = (int)WebPIUpdate(idec, d, pos);
    }
    statuses[i] = st;
    last_ys[i] = WebPIDecGetYUVA(idec, &last_y, &pu, &pv, &pa, &w, &h, &s, &us, &as) != NULL ? last_y : -1;
  }
  WebPIDelete(idec);
  return st;
}
