// Flat, byte-oriented facade over the ORIGINAL libwebp decoder.
// Used (a) by the webp-oracle crate as the differential reference and
// (b) as the signature shape rust-anything can record (scalars + byte buffers).
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "src/webp/decode.h"

int facade_get_info(const uint8_t* d, size_t n, int* w, int* h) {
  return WebPGetInfo(d, n, w, h);
}

// out[0..6] = status, width, height, has_alpha, has_animation, format
int facade_get_features(const uint8_t* d, size_t n, int32_t* out) {
  WebPBitstreamFeatures f;
  memset(&f, 0, sizeof(f));
  int s = (int)WebPGetFeatures(d, n, &f);
  out[0] = s; out[1] = f.width; out[2] = f.height;
  out[3] = f.has_alpha; out[4] = f.has_animation; out[5] = f.format;
  return s;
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

// params (all optional; np may be 0):
//  0 use_cropping 1 crop_left 2 crop_top 3 crop_w 4 crop_h 5 use_scaling
//  6 scaled_w 7 scaled_h 8 bypass_filtering 9 no_fancy_upsampling
// 10 dithering_strength 11 alpha_dithering_strength 12 external_memory(0/1)
// 13 extra_stride_bytes (external only) 14 use_threads
// mode: WEBP_CSP_MODE (0..12; 11 = YUV, 12 = YUVA planar: Y, U, V[, A] packed)
// wh[0..2] = output width, height. *written = bytes put in `out` (packed, no padding).
// returns the VP8StatusCode of WebPDecode.
int facade_decode(const uint8_t* d, size_t n, int mode, const int32_t* p, int np,
                  uint8_t* out, size_t cap, int32_t* wh, size_t* written) {
#define P(i, def) ((i) < np ? p[i] : (def))
  WebPDecoderConfig c;
  *written = 0; wh[0] = wh[1] = 0;
  if (!WebPInitDecoderConfig(&c)) return -1;
  VP8StatusCode st = WebPGetFeatures(d, n, &c.input);
  if (st != VP8_STATUS_OK) return (int)st;
  c.options.use_cropping = P(0, 0);
  c.options.crop_left = P(1, 0); c.options.crop_top = P(2, 0);
  c.options.crop_width = P(3, 0); c.options.crop_height = P(4, 0);
  c.options.use_scaling = P(5, 0);
  c.options.scaled_width = P(6, 0); c.options.scaled_height = P(7, 0);
  c.options.bypass_filtering = P(8, 0);
  c.options.no_fancy_upsampling = P(9, 0);
  c.options.dithering_strength = P(10, 0);
  c.options.alpha_dithering_strength = P(11, 0);
  c.options.use_threads = P(14, 0);
  int external = P(12, 0), extra = P(13, 0);
  c.output.colorspace = (WEBP_CSP_MODE)mode;
  int w = c.input.width, h = c.input.height;
  if (c.options.use_cropping) {
    // libwebp crops at even offsets for lossy; the decoder reports the real size
    w = c.options.crop_width; h = c.options.crop_height;
  }
  if (c.options.use_scaling) { w = c.options.scaled_width; h = c.options.scaled_height; }
  uint8_t* ext = NULL;
  size_t total = 0;
  int yuv = (mode == MODE_YUV || mode == MODE_YUVA);
  if (external) {
    if (w <= 0 || h <= 0 || w > 16384 || h > 16384) return (int)VP8_STATUS_INVALID_PARAM;
    c.output.is_external_memory = 1;
    if (!yuv) {
      int stride = w * bpp_of(mode) + extra;
      total = (size_t)stride * h;
      ext = (uint8_t*)calloc(total + 1, 1);
      c.output.u.RGBA.rgba = ext; c.output.u.RGBA.stride = stride; c.output.u.RGBA.size = total;
    } else {
      int uvw = (w + 1) / 2, uvh = (h + 1) / 2;
      int ys = w + extra, uvs = uvw + extra, as = w + extra;
      size_t ysz = (size_t)ys * h, usz = (size_t)uvs * uvh, asz = mode == MODE_YUVA ? (size_t)as * h : 0;
      total = ysz + usz * 2 + asz;
      ext = (uint8_t*)calloc(total + 1, 1);
      c.output.u.YUVA.y = ext; c.output.u.YUVA.y_stride = ys; c.output.u.YUVA.y_size = ysz;
      c.output.u.YUVA.u = ext + ysz; c.output.u.YUVA.u_stride = uvs; c.output.u.YUVA.u_size = usz;
      c.output.u.YUVA.v = ext + ysz + usz; c.output.u.YUVA.v_stride = uvs; c.output.u.YUVA.v_size = usz;
      if (mode == MODE_YUVA) {
        c.output.u.YUVA.a = ext + ysz + 2 * usz; c.output.u.YUVA.a_stride = as; c.output.u.YUVA.a_size = asz;
      }
    }
  }
  st = WebPDecode(d, n, &c);
  if (st == VP8_STATUS_OK) {
    int ow = c.output.width, oh = c.output.height;
    wh[0] = ow; wh[1] = oh;
    size_t o = 0;
#define COPY_PLANE(ptr, stride, rowbytes, rows) do { \
      for (int y = 0; y < (rows); ++y) { \
        if (o + (rowbytes) > cap) { st = VP8_STATUS_NOT_ENOUGH_DATA; goto done; } \
        memcpy(out + o, (ptr) + (size_t)y * (stride), (rowbytes)); o += (rowbytes); } } while (0)
    if (!yuv) {
      COPY_PLANE(c.output.u.RGBA.rgba, c.output.u.RGBA.stride, (size_t)ow * bpp_of(mode), oh);
    } else {
      int uvw = (ow + 1) / 2, uvh = (oh + 1) / 2;
      COPY_PLANE(c.output.u.YUVA.y, c.output.u.YUVA.y_stride, (size_t)ow, oh);
      COPY_PLANE(c.output.u.YUVA.u, c.output.u.YUVA.u_stride, (size_t)uvw, uvh);
      COPY_PLANE(c.output.u.YUVA.v, c.output.u.YUVA.v_stride, (size_t)uvw, uvh);
      if (mode == MODE_YUVA && c.output.u.YUVA.a != NULL)
        COPY_PLANE(c.output.u.YUVA.a, c.output.u.YUVA.a_stride, (size_t)ow, oh);
    }
    *written = o;
  }
done:
  WebPFreeDecBuffer(&c.output);
  free(ext);
  return (int)st;
}

// Incremental decoding: feed `chunks` byte-slices in sequence; statuses[i] = status after chunk i.
// The final picture (RGBA modes only) is copied packed into out. Returns the last status.
int facade_idecode(const uint8_t* d, size_t n, const int32_t* chunk_sizes, int nchunks,
                   int mode, int use_append, uint8_t* out, size_t cap, int32_t* wh,
                   int32_t* statuses, size_t* written) {
  *written = 0; wh[0] = wh[1] = 0;
  WebPIDecoder* idec = WebPINewRGB((WEBP_CSP_MODE)mode, NULL, 0, 0);
  if (!idec) return -1;
  size_t pos = 0;
  int st = (int)VP8_STATUS_SUSPENDED;
  for (int i = 0; i < nchunks; ++i) {
    size_t cs = (size_t)chunk_sizes[i];
    if (pos + cs > n) cs = n - pos;
    if (use_append) st = (int)WebPIAppend(idec, d + pos, cs);
    else { pos += cs; st = (int)WebPIUpdate(idec, d, pos); pos -= 0; statuses[i] = st; continue; }
    pos += cs;
    statuses[i] = st;
  }
  int last_y = 0, w = 0, h = 0, stride = 0;
  uint8_t* rgba = WebPIDecGetRGB(idec, &last_y, &w, &h, &stride);
  if (rgba && w > 0 && h > 0) {
    size_t rb = (size_t)w * bpp_of(mode);
    wh[0] = w; wh[1] = h;
    size_t o = 0;
    for (int y = 0; y < last_y; ++y) {
      if (o + rb > cap) break;
      memcpy(out + o, rgba + (size_t)y * stride, rb); o += rb;
    }
    *written = o;
    wh[2] = last_y;
  }
  WebPIDelete(idec);
  return st;
}
