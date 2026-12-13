// Flat shims over the ORIGINAL lossless decoder (src/dec/vp8l_dec.c) for the dec-vp8l differential tests.
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/dec/vp8li_dec.h"
#include "src/dec/webpi_dec.h"
#include "src/dec/vp8_dec.h"
#include "src/webp/decode.h"

// out[0] = VP8LCheckSignature, out[1] = VP8LGetInfo ok, out[2] = width, out[3] = height, out[4] = has_alpha
void shim_dec_vp8l_info(const uint8_t* d, size_t n, int32_t* out) {
  int w = -1, h = -1, a = -1;
  out[0] = VP8LCheckSignature(d, n);
  out[1] = VP8LGetInfo(d, n, &w, &h, &a);
  out[2] = w; out[3] = h; out[4] = a;
}

static int bpp_of(int mode) {
  switch (mode) {
    case MODE_RGB: case MODE_BGR: return 3;
    case MODE_RGBA: case MODE_BGRA: case MODE_ARGB:
    case MODE_rgbA: case MODE_bgrA: case MODE_Argb: return 4;
    case MODE_RGBA_4444: case MODE_RGB_565: case MODE_rgbA_4444: return 2;
    default: return 0;
  }
}

// Mirrors the lossless branch of DecodeInto() (webp_dec.c) on the raw VP8L chunk payload `d`.
// params: 0 use_cropping 1 crop_left 2 crop_top 3 crop_w 4 crop_h 5 use_scaling 6 scaled_w 7 scaled_h
// info[0] = header_ok, info[1] = width, info[2] = height, info[3] = last_y, info[4] = dec status after
// header/decode (the value DecodeInto reports), info[5] = decode_ok.
// Returns the final status code; *written = bytes written to `out` (tightly packed planes / rows).
int shim_dec_vp8l_decode(const uint8_t* d, size_t n, int mode, const int32_t* p, int np, uint8_t* out,
                         size_t cap, int32_t* info, size_t* written) {
#define P(i, def) ((i) < np ? p[i] : (def))
  WebPDecParams params;
  WebPDecBuffer buf;
  WebPDecoderOptions opts;
  VP8Io io;
  VP8StatusCode status = VP8_STATUS_OK;
  VP8LDecoder* dec;
  int i;
  *written = 0;
  for (i = 0; i < 6; ++i) info[i] = 0;
  memset(&opts, 0, sizeof(opts));
  opts.use_cropping = P(0, 0);
  opts.crop_left = P(1, 0); opts.crop_top = P(2, 0);
  opts.crop_width = P(3, 0); opts.crop_height = P(4, 0);
  opts.use_scaling = P(5, 0);
  opts.scaled_width = P(6, 0); opts.scaled_height = P(7, 0);
  if (!WebPInitDecBuffer(&buf)) return -1;
  WebPResetDecParams(&params);
  params.output = &buf;
  params.options = &opts;
  buf.colorspace = (WEBP_CSP_MODE)mode;
  VP8InitIo(&io);
  io.data = d;
  io.data_size = n;
  WebPInitCustomIo(&params, &io);
  dec = VP8LNew();
  if (dec == NULL) return VP8_STATUS_OUT_OF_MEMORY;
  if (!VP8LDecodeHeader(dec, &io)) {
    status = dec->status;
  } else {
    info[0] = 1;
    info[1] = io.width; info[2] = io.height;
    status = WebPAllocateDecBuffer(io.width, io.height, &opts, &buf);
    if (status == VP8_STATUS_OK) {
      if (!VP8LDecodeImage(dec)) {
        status = dec->status;
      } else {
        info[5] = 1;
        info[3] = params.last_y;
      }
    }
  }
  info[4] = (int)dec->status;
  VP8LDelete(dec);
  if (status == VP8_STATUS_OK) {
    size_t off = 0;
    int y;
    if (mode != MODE_YUV && mode != MODE_YUVA) {
      const int w = buf.width, h = buf.height, rb = w * bpp_of(mode);
      for (y = 0; y < h && off + rb <= cap; ++y) {
        memcpy(out + off, buf.u.RGBA.rgba + (ptrdiff_t)y * buf.u.RGBA.stride, rb);
        off += rb;
      }
    } else {
      const int w = buf.width, h = buf.height, uvw = (w + 1) / 2, uvh = (h + 1) / 2;
      for (y = 0; y < h && off + w <= cap; ++y) { memcpy(out + off, buf.u.YUVA.y + (ptrdiff_t)y * buf.u.YUVA.y_stride, w); off += w; }
      for (y = 0; y < uvh && off + uvw <= cap; ++y) { memcpy(out + off, buf.u.YUVA.u + (ptrdiff_t)y * buf.u.YUVA.u_stride, uvw); off += uvw; }
      for (y = 0; y < uvh && off + uvw <= cap; ++y) { memcpy(out + off, buf.u.YUVA.v + (ptrdiff_t)y * buf.u.YUVA.v_stride, uvw); off += uvw; }
      if (mode == MODE_YUVA && buf.u.YUVA.a != NULL) {
        for (y = 0; y < h && off + w <= cap; ++y) { memcpy(out + off, buf.u.YUVA.a + (ptrdiff_t)y * buf.u.YUVA.a_stride, w); off += w; }
      }
    }
    *written = off;
    info[1] = buf.width; info[2] = buf.height;
  }
  WebPFreeDecBuffer(&buf);
  return (int)status;
#undef P
}
